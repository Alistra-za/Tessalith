pub mod background;
pub mod builtin;
mod bundled;
pub mod cache;
pub mod cbuffer;
pub mod collision;
pub mod compile;
pub mod composite;
mod convert;
pub mod counters;
pub mod cs_settings;
pub mod debug;
pub mod device;
pub mod draw;
pub mod effect;
pub mod floor;
pub mod glint_noise;
#[cfg(feature = "test-hooks")]
pub mod golden;
pub mod hdri;
pub mod includes;
pub mod material;
pub mod mesh;
pub mod parse;
pub mod particles;
pub mod permutation;
pub mod places;
pub mod pool;
#[cfg(feature = "test-hooks")]
pub mod replay;
pub mod scene;
pub mod shadow;
pub mod skin_file;
pub mod source;
mod sss;
pub mod textures;

pub use builtin::{builtin_mesh, Builtin};
pub use composite::Composite;
pub use debug::{Availability, DebugOutput};
pub use includes::ShaderSource;
pub use material::{
    classify, pbr_bit_meaning, pbr_flags, Bound, EditKind, Glint, Pipe, ProjectedLayer,
};
pub use parse::{parse, parse_again, ParsedBody, ParsedEffect, ParsedNif, ParsedShape, ShapeId};
pub use pool::{run_job, CompileDone, CompileJob, CompilePool};
#[cfg(feature = "test-hooks")]
pub use replay::{load_fixture, Replay, ReplayOut};

use background::{Backdrop, Gradient};
use compile::{cached, program_key, CompiledPair, ProgramKey, SrvKind};
use cs_settings::{CsSettings, FeatureCache, FeatureValues};
use device::{Gpu, Target};
use draw::{cbuffers, create_program, FrameInputs, Program, ShapeDraw};
use material::{
    perm_material, pipe, projected_eligible, shadow_receiver, write_bones, write_material,
    write_skin_flags,
};
use nif::graph::Mat3x4;
use nif::material::{MaterialState, SkinPreview};
use permutation::{defines, Defines, Stage};
pub use scene::Background;
use scene::{LightValues, PointValues, Scene, View, ViewValues};
use source::{ExpandedSource, SourceSet};

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11DepthStencilState, ID3D11RasterizerState, ID3D11SamplerState,
    ID3D11ShaderResourceView, D3D11_BLEND, D3D11_BLEND_DESC, D3D11_BLEND_DEST_ALPHA,
    D3D11_BLEND_DEST_COLOR, D3D11_BLEND_INV_DEST_ALPHA, D3D11_BLEND_INV_DEST_COLOR,
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_INV_SRC_COLOR, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
    D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_SRC_ALPHA_SAT, D3D11_BLEND_SRC_COLOR, D3D11_BLEND_ZERO,
    D3D11_CLEAR_DEPTH, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_LESS_EQUAL,
    D3D11_COMPARISON_NEVER, D3D11_CULL_BACK, D3D11_CULL_MODE, D3D11_CULL_NONE,
    D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_WRITE_MASK_ALL, D3D11_DEPTH_WRITE_MASK_ZERO,
    D3D11_FILL_SOLID, D3D11_FILTER_ANISOTROPIC, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_FLOAT32_MAX,
    D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_WRAP, D3D11_VIEWPORT,
};
#[cfg(feature = "test-hooks")]
use windows::Win32::Graphics::Direct3D11::{ID3D11Query, D3D11_QUERY_DESC, D3D11_QUERY_EVENT};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_BC5_UNORM, DXGI_FORMAT_R16_UINT};

/// What an env cube was built from: the HDRI's `Arc` (a `Weak`, so its address is not reused while it is the key) or
/// the ambient bits for the procedural environment; plus the bits of the yaw it was turned by (`yaw_of`).
struct EnvKey {
    source: EnvSource,
    yaw: u32,
}

enum EnvSource {
    Hdri(std::sync::Weak<hdri::Environment>),
    Ambient([u32; 18]),
}

impl EnvKey {
    fn of(scene: &Scene) -> EnvKey {
        let source = match &scene.background {
            Background::Hdri(e) | Background::Lit(_, e) => EnvSource::Hdri(Arc::downgrade(e)),
            Background::Solid(_) | Background::Gradient => {
                let mut bits = [0u32; 18];
                for (b, v) in bits.iter_mut().zip(scene.ambient6.iter().flatten()) {
                    *b = v.to_bits();
                }
                EnvSource::Ambient(bits)
            }
        };
        EnvKey {
            source,
            yaw: EnvKey::yaw_of(scene).to_bits(),
        }
    }

    /// The turn the cube is built with: an HDRI turns with `env_yaw`; the procedural environment stays unturned,
    /// as the solid background's ambient does (and a sun drag rebuilds nothing).
    fn yaw_of(scene: &Scene) -> f32 {
        match scene.background {
            Background::Hdri(_) | Background::Lit(..) => scene.env_yaw,
            Background::Solid(_) | Background::Gradient => 0.0,
        }
    }

    fn same(&self, other: &EnvKey) -> bool {
        self.yaw == other.yaw
            && match (&self.source, &other.source) {
                (EnvSource::Hdri(a), EnvSource::Hdri(b)) => a.ptr_eq(b),
                (EnvSource::Ambient(a), EnvSource::Ambient(b)) => a == b,
                _ => false,
            }
    }
}

/// Result of [`Renderer::load`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadReport {
    /// BSVER 83: nothing is rendered (00 §6.5).
    pub le_mesh: bool,
    /// Shapes that are drawing or will draw (waiting for a program counts: an async first load of an uncached
    /// mesh has none drawing yet, and the GUI must still send a camera, 03 §1.4).
    pub shapes: usize,
    /// Collision bodies that can be drawn ([`Scene::collision`]).
    pub collision: usize,
    /// Of `shapes`, how many are waiting for a background compile.
    pub pending: usize,
    /// Texture paths (canonical `textures/…`) the resolver did not return; their registers get defaults.
    pub missing_textures: Vec<String>,
    /// Paths the caller moved out of `missing_textures` because another tool supplies them at run time (the GUI's
    /// NIF edit Source side: PGPatcher's JSON names a replacement, Note GH1). Never filled here; drawn the same.
    pub supplied_textures: Vec<String>,
    /// Per-shape permutation compile errors (the shape is skipped, the others still draw).
    pub compile_errors: Vec<String>,
    /// Other per-shape problems: NIF scan/geometry errors, an invalid `Mesh`, unreadable DDS, GPU errors.
    pub errors: Vec<String>,
    /// Non-fatal notes: skipped non-Lighting shapes, cbuffer names this CS build lacks (logged once).
    pub warnings: Vec<String>,
}

/// Where the time of the last [`Renderer::render`] went, in milliseconds.
#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameTiming {
    /// CPU time to record the draws (cbuffer updates, state, `DrawIndexed`).
    pub draw_ms: f64,
    /// Waiting for the GPU to finish the draws (an event query after a flush).
    pub gpu_ms: f64,
    /// The half → RGBA8 conversion pass (Note IF), the copy to a staging texture, `Map`, and copying the rows
    /// out; the GPU is idle when it starts, so this is the readback cost alone (the B9 zero-copy gate).
    pub readback_ms: f64,
    /// The part of `readback_ms` before `Map` returned: the conversion pass, the staging copy and the transfer to
    /// CPU memory. The rest is copying the rows into the output buffer.
    pub map_ms: f64,
}

/// What a loaded shape is doing on screen.
#[derive(Debug, Clone, PartialEq)]
pub enum ShapeStatus {
    /// The current material is on screen.
    Drawing,
    /// `MaterialState::hidden` (PGPatcher `delete`, or the file's own flag) or heat haze (Note KP): not drawn.
    Hidden,
    /// Its shader program is compiling in the background. `showing_previous`: the draw of an earlier material
    /// is still on screen, with its old constants, until the program lands.
    Pending { showing_previous: bool },
    /// The current material could not be built (compile, mesh or GPU error). `showing_previous`: the draw of an
    /// earlier material stays on screen.
    Failed {
        error: String,
        showing_previous: bool,
    },
}

/// One loaded shape as the GUI sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeInfo {
    pub id: ShapeId,
    /// Shared with the parsed shape (Note GA1): `shapes()` hands out pointers, not copies of a long name.
    pub name: Arc<str>,
    /// The material last loaded or set (even when it failed to build).
    pub material: MaterialState,
    pub status: ShapeStatus,
}

/// One loaded shape: the CPU mesh (kept so an edit rebuilds the draw without re-parsing), the material last
/// loaded or set, and what is on screen (possibly built from an earlier material, see [`ShapeStatus`]).
struct ShapeState {
    name: Arc<str>,
    mesh: Arc<nif::geom::Mesh>,
    stand: Stand,
    material: MaterialState,
    draw: Option<ShapeDraw>,
    status: ShapeStatus,
    /// The program a `Pending` shape waits for.
    wanted: Option<Wanted>,
    /// `Failed` because the program did not compile (a `LoadReport::compile_errors` line), not for a mesh or
    /// GPU error (an `errors` line).
    compile_failed: bool,
}

/// Where a loaded shape, effect or collision body is for a while, from [`places::Rig::places`].
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub id: ShapeId,
    pub world: Mat3x4,
    /// Not drawn while it is so; the shape's status and material stay.
    pub hidden: bool,
    /// Where each bone of a skin holds its vertices, in the order the vertices count them; `world` counts without.
    pub bones: Option<Bones>,
}

type Bones = Arc<Vec<Mat3x4>>;

/// Where a shape or an effect is now, and where it was loaded.
struct Stand {
    rest: Mat3x4,
    world: Mat3x4,
    bones: Option<Bones>,
    hidden: bool,
}

impl Stand {
    fn at(rest: Mat3x4) -> Stand {
        Stand {
            rest,
            world: rest,
            bones: None,
            hidden: false,
        }
    }

    fn bones(&self) -> Option<&[Mat3x4]> {
        self.bones.as_deref().map(|b| &b[..])
    }

    /// Takes the place it is given, or its own; hidden where no camera can look. False when it was there.
    fn take(&mut self, p: Option<&Place>) -> bool {
        let (world, bones, hidden) = match p {
            Some(p) => (p.world, p.bones.clone(), p.hidden),
            None => (self.rest, None, false),
        };
        // A clip's keys can hold anything. Room for the vertices, and for a camera that squares distances.
        let near = |m: &Mat3x4| m.as_flattened().iter().all(|v| v.abs() < 1e12);
        let all = bones.iter().flat_map(|b| b.iter());
        let hidden = hidden || (p.is_some() && !all.chain([&world]).all(near));
        let same = (world, hidden) == (self.world, self.hidden) && bones == self.bones;
        (self.world, self.bones, self.hidden) = (world, bones, hidden);
        !same
    }
}

/// A permutation as the compile pool needs it: its pair key, the shared expanded source, both define sets.
struct Wanted {
    key: ProgramKey,
    src: Arc<ExpandedSource>,
    vs: Defines,
    ps: Defines,
}

impl Wanted {
    fn job(&self, cache_dir: &Path, load: &Arc<AtomicU64>) -> CompileJob {
        CompileJob {
            live: Some((load.clone(), load.load(Ordering::Relaxed))),
            key: self.key.clone(),
            src: self.src.clone(),
            vs: self.vs.clone(),
            ps: self.ps.clone(),
            cache_dir: cache_dir.to_path_buf(),
        }
    }
}

/// What a pass draws: a shape, or an effect by its place in `Renderer::effects`.
#[derive(Clone, Copy)]
enum Item {
    Shape(ShapeId),
    Effect(usize),
}

/// A loaded effect shape (Note KM).
struct EffectState {
    parsed: ParsedEffect,
    stand: Stand,
    sphere: ([f32; 3], f32),
    draw: Option<ShapeDraw>,
    wanted: Option<Wanted>,
    moving: Option<Moving>,
}

/// The particles of an effect as the GPU has them.
struct Moving {
    system: Arc<particles::System>,
    sim: particles::Sim,
    inputs: Vec<(String, u32, u32)>,
    /// The moment and the camera of the quads in the draw's buffers.
    drawn: Option<(f32, particles::Facing)>,
}

/// The game draws a decal a little nearer, so it does not fight with the surface it lies on. As captured.
fn decal_state(gpu: &Gpu, cull: D3D11_CULL_MODE) -> Result<ID3D11RasterizerState, String> {
    let d = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: cull,
        FrontCounterClockwise: true.into(),
        DepthClipEnable: true.into(),
        DepthBias: -1,
        SlopeScaledDepthBias: -0.65,
        ..Default::default()
    };
    let mut r = None;
    // SAFETY: descriptor and out-pointer are locals.
    unsafe { gpu.device.CreateRasterizerState(&d, Some(&mut r)) }
        .map_err(|e| gpu.fail("CreateRasterizerState", e))?;
    r.ok_or_else(|| "no rasterizer state".to_string())
}

/// A linear sampler by a NIF's clamp mode: bit 0 = V wraps, bit 1 = U wraps.
fn clamp_sampler(gpu: &Gpu, mode: u32) -> Result<ID3D11SamplerState, String> {
    let address = |wraps| match wraps {
        true => D3D11_TEXTURE_ADDRESS_WRAP,
        false => D3D11_TEXTURE_ADDRESS_CLAMP,
    };
    let d = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: address(mode & 2 != 0),
        AddressV: address(mode & 1 != 0),
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        MaxLOD: D3D11_FLOAT32_MAX,
        ..Default::default()
    };
    let mut s = None;
    // SAFETY: descriptor and out-pointer are locals.
    unsafe { gpu.device.CreateSamplerState(&d, Some(&mut s)) }
        .map_err(|e| gpu.fail("CreateSamplerState", e))?;
    s.ok_or_else(|| "no sampler".to_string())
}

/// The samplers of the effects, made with the first of them.
struct EffectStates {
    /// By the shape's clamp mode: bit 0 = V wraps, bit 1 = U wraps.
    samplers: [ID3D11SamplerState; 4],
}

impl EffectStates {
    fn new(gpu: &Gpu) -> Result<EffectStates, String> {
        let sampler = |mode| clamp_sampler(gpu, mode);
        Ok(EffectStates {
            samplers: [sampler(0)?, sampler(1)?, sampler(2)?, sampler(3)?],
        })
    }
}

enum Lookup {
    Ready(Arc<Program>),
    Failed(String),
    Waiting,
}

/// The floats of `var` as written in the first of `cbs` that has it.
#[cfg(feature = "test-hooks")]
fn cb_floats(cbs: &[draw::Cb], var: &str) -> Option<Vec<f32>> {
    let cb = cbs.iter().find(|c| c.writer.has(var))?;
    let f = cb.writer.resolve(var)?;
    let bytes = cb
        .writer
        .bytes()
        .get(f.off as usize..(f.off + f.size) as usize)?;
    Some(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect(),
    )
}

fn ready(r: &Result<Arc<Program>, String>) -> Lookup {
    match r {
        Ok(p) => Lookup::Ready(p.clone()),
        Err(e) => Lookup::Failed(e.clone()),
    }
}

/// A texture resolved once per load: its view and kind, or `None` (the resolver had no bytes, or they did
/// not decode).
type TexSlot = Option<(ID3D11ShaderResourceView, SrvKind)>;

/// Which of a path's two textures the draws use: the one the host's resolver returned at load (or a `Source`
/// swap), or the converter's encode of it. The set preview maps `PreviewMode` to this one to one (P1-B A/B, 03 §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Variant {
    #[default]
    Source,
    Encoded,
}

impl Variant {
    pub fn other(self) -> Variant {
        match self {
            Variant::Source => Variant::Encoded,
            Variant::Encoded => Variant::Source,
        }
    }
}

/// Both textures of one canonical path (`textures/…`) and the one the draws use. GPU textures are immutable, so a
/// swap makes a new texture and SRV and rebinds. Both `None` = the resolver had nothing (`absent`) or the file did not decode (kept so one load asks once).
#[derive(Clone, Default)]
struct TexEntry {
    source: Option<textures::Texture>,
    encoded: Option<textures::Texture>,
    active: Variant,
    /// A texture-set slot path the resolver did not return (a `LoadReport::missing_textures` line); never set for an
    /// RFAOS guess. Kept through swaps, so a dropped swap falls back to the missing-texture fill.
    missing: bool,
    /// The resolver returned no file for the path (whatever `report_missing` was); a failed decode is not absent.
    absent: bool,
}

impl TexEntry {
    fn slot(&self, v: Variant) -> &Option<textures::Texture> {
        match v {
            Variant::Source => &self.source,
            Variant::Encoded => &self.encoded,
        }
    }

    fn slot_mut(&mut self, v: Variant) -> &mut Option<textures::Texture> {
        match v {
            Variant::Source => &mut self.source,
            Variant::Encoded => &mut self.encoded,
        }
    }

    fn current(&self) -> Option<&textures::Texture> {
        self.slot(self.active).as_ref()
    }

    fn any(&self) -> bool {
        self.source.is_some() || self.encoded.is_some()
    }
}

/// Whether a cached entry answers a `texture()` request. A path the resolver found no file for and no request
/// has reported yet (an absent Auto guess: `absent`, not `missing`) is loaded again when a slot or pick names it
/// (`report_missing`), so the pick can bind a file that appeared since. A failed decode stays cached, and so does
/// an absent entry a swap has since filled (`replace_texture` clones `absent`; `any()`). No pure test for that
/// case: a `Texture` holds a D3D11 view.
fn reuse(e: &TexEntry, report_missing: bool) -> bool {
    !(report_missing && e.absent && !e.missing && !e.any())
}

/// The `tex_cache` key of `norm` read as data: a file a slot reads as colour too needs a second view. No swap
/// reaches it, as no swap rebinds the registers that read it.
fn data_key(norm: &str) -> String {
    format!("{norm}\0data")
}

/// A failure that is not a property of the program: a worker panic, or no compiler message.
fn passing(error: &str) -> bool {
    error.starts_with(pool::PANIC_PREFIX) || error.contains(compile::TRANSIENT)
}

/// [`Renderer::draw_diag`]: PS defines, PS reflection, (register, DXGI format) of every bound SRV.
#[cfg(feature = "test-hooks")]
pub type DrawDiag = (
    Vec<(String, String)>,
    Option<compile::Reflection>,
    Vec<(u32, i32)>,
);

/// One draw's FeatureData values: the settings against that draw's program (P1-D: exceptions keyed on its fields),
/// kept in `cache` (the draw's own) under the settings revision, the toggle and the effective head flag.
fn values_for(
    cache: &mut Option<FeatureCache>,
    s: &CsSettings,
    revision: u64,
    features_on: bool,
    head: bool,
    fields: &BTreeSet<String>,
    skin_file: Option<SkinParameters>,
) -> FeatureValues {
    FeatureCache::get(
        cache,
        s,
        revision,
        fields,
        features_on,
        head,
        skin_file.as_ref(),
    )
}

type SkinParameters = serde_json::Map<String, serde_json::Value>;

/// The files asked for in this load by path (Note ON); None = absent or ignored.
type SkinFiles = HashMap<String, Option<skin_file::SkinFile>>;

/// The `.csskin.json` that applies to `m`.
fn skin_file_of<'a>(files: &'a SkinFiles, m: &MaterialState) -> Option<&'a skin_file::SkinFile> {
    if !skin_file::compatible(m) {
        return None;
    }
    let norm = |i: usize| m.slots.get(i).map_or("", |p| p.norm.as_str());
    let found = skin_file::candidates(norm(1), norm(0));
    skin_file::active(found.iter().filter_map(|p| files.get(p)?.as_ref()))
}

/// What the applying file sets for a draw with `bound`: a `detail` map it names that did not bind turns detail off.
fn skin_parameters(files: &SkinFiles, m: &MaterialState, bound: &Bound) -> Option<SkinParameters> {
    let file = skin_file_of(files, m)?;
    let mut p = file.parameters.clone();
    if file.textures[2].is_some() && !bound.regs.contains(&72) {
        p.insert("EnableSkinDetail".into(), 0.0.into());
    }
    Some(p)
}

/// CS's head (bodyTiling = 1): a geometry under a `BSFaceGenNiNode` (advanced-skin Renderer.cpp:133-134). That
/// node exists only at runtime, so (Note BA) a shape is head when its shader type is FaceGen (4; the old shader's
/// own head split, 1.8 Lighting.hlsl:2047) or its NIF is a head part (`head_part`: a facegendata NIF or an HDPT
/// model; the mouth of capture 11178 ev 4269 is type 5 with head tiling).
fn is_head(m: &MaterialState, head_part: bool) -> bool {
    head_part || m.shader_type == 4
}

/// The t71 candidates: the skin card's pick (Note GN); else, with a material file, only its `controls` (Note ON);
/// else [`textures::rfaos_candidates`] of the material (slot 1 normal, slot 7 specular).
fn rfaos_candidates(m: &MaterialState, file: Option<&skin_file::SkinFile>) -> Vec<String> {
    let norm = |i: usize| m.slots.get(i).map_or("", |p| p.norm.as_str());
    match (&m.skin().rfaos, file) {
        (Some(p), _) if matches!(m.shader_type, 4 | 5) => vec![p.clone()],
        (_, Some(f)) => f.textures[0].iter().cloned().collect(),
        _ => textures::rfaos_candidates(m.shader_type, norm(1), norm(7)),
    }
}

/// The t74 wetness map candidates: the card's pick (Note GN); else, with a material file, only its `wet`
/// (Note ON); else, with the card's wetness on, [`textures::wet_candidates`] (a dry shape draws as loaded).
fn wet_candidates(m: &MaterialState, file: Option<&skin_file::SkinFile>) -> Vec<String> {
    let norm = |i: usize| m.slots.get(i).map_or("", |p| p.norm.as_str());
    let p = m.skin();
    match (&p.wet_map, file) {
        _ if !matches!(m.shader_type, 4 | 5) => vec![],
        (Some(w), _) => vec![w.clone()],
        (None, Some(f)) => f.textures[1].iter().cloned().collect(),
        (None, None) if p.wet_on() => textures::wet_candidates(m.shader_type, norm(1), norm(7)),
        (None, None) => vec![],
    }
}

/// The 3D preview renderer: message-shaped (load bytes → report, render scene → pixels) so it can later move
/// into a sidecar process. Single-threaded, like [`Gpu`].
pub struct Renderer {
    gpu: Gpu,
    /// Where the shader text comes from; kept for [`Renderer::rebuild_device_on`].
    source: ShaderSource,
    cache_dir: PathBuf,
    /// The CS feature defines every program is compiled with. `set_features` replaces it whole; `set_settings`
    /// and `set_features_on` replace only the settings defines (`ENABLE_LL` and [`cs_settings::PREVIEW_FEATURES`]).
    features: Vec<String>,
    /// The CS settings in force (P1-C C11): [`cs_settings::defaults`] until a test replaces them.
    settings: CsSettings,
    /// Advanced by every `set_settings`; with the toggle and the head flag it keys the kept FeatureData values
    /// ([`FeatureCache`]), so settings that compare equal still count as changed.
    settings_rev: u64,
    /// The "Community Shaders features" toggle (C8): off, the settings add no define.
    features_on: bool,
    /// The expanded entry files of the shader source (03 §5).
    sources: SourceSet,
    /// Device objects by pair key; dropped by a device rebuild.
    programs: HashMap<ProgramKey, Result<Arc<Program>, String>>,
    /// Plain-data results by pair key (a worker's answer or a disk hit). Content-addressed, so they survive
    /// a device rebuild: a rebuilt device compiles nothing.
    compiled: HashMap<ProgramKey, Result<Arc<CompiledPair>, String>>,
    /// Keys whose job was queued and has not been applied yet.
    inflight: HashSet<ProgramKey>,
    /// Queued, not yet taken by the host (`take_jobs`).
    jobs: Vec<CompileJob>,
    /// Bumped by every load; a job queued by an earlier load is dropped by the pool (trace #16).
    load_epoch: Arc<AtomicU64>,
    /// Hosts that drive a pool turn this on; the default settles every load and edit before returning.
    async_compile: bool,
    /// The missing-cbuffer-field check is done for this load (it waits until no shape is `Pending`). True while a
    /// load builds, so `apply_compiled` calls inside it stay quiet.
    fields_checked: bool,
    /// Warnings found after the load returned (async compiles landed); drained by [`Renderer::take_late_warnings`].
    late_warnings: Vec<String>,
    /// The loaded NIF is a head part (Note BA; [`ParsedNif::head_part`]), set by every load.
    head_part: bool,
    defaults: HashMap<(SrvKind, [u8; 4]), ID3D11ShaderResourceView>,
    /// Every Lighting shape of the loaded model, keyed by NIF block index (built-ins: `ShapeId(0)`).
    shapes: BTreeMap<ShapeId, ShapeState>,
    /// Shapes with a draw that are not hidden: opaque first, then alpha-blended, block order within each.
    draw_order: Vec<ShapeId>,
    effects: Vec<EffectState>,
    effect_states: Option<EffectStates>,
    /// The collision of the model, and what draws it.
    solids: Vec<collision::Solid>,
    collision: Option<collision::Pass>,
    /// Where every shape of a load that has effects is, for the far-to-near order.
    centres: HashMap<ShapeId, [f32; 3]>,
    /// Textures resolved or swapped in since the last load, by canonical path.
    tex_cache: HashMap<String, TexEntry>,
    skin_files: SkinFiles,
    /// Missing slot paths whose texture-less entry an edit evicted (so the resolver is asked again); a later
    /// `replace_texture` that recreates the entry keeps `TexEntry::missing` from here. Cleared per load.
    evicted_missing: HashSet<String>,
    /// The variant the resolver's bytes of the next loads count as ([`Renderer::set_load_variant`]).
    load_variant: Variant,
    /// The load's bounding sphere: what the camera frames ([`Renderer::bounds`]).
    bounds: Option<([f32; 3], f32)>,
    /// The bounding sphere of the shapes that draw now and their lowest vertex's world Z: what the Gradient floor and
    /// the sun's fit use (Note IH4). Taken again when that set of shapes changes (`sort_draw_order`).
    scene_bounds: Option<(([f32; 3], f32), f32)>,
    /// `scene_bounds` with every shape where it was loaded: the floor stays when they move.
    rest_bounds: Option<(([f32; 3], f32), f32)>,
    /// [`Renderer::set_places`] moved something.
    moved: bool,
    /// The shapes `scene_bounds` was taken from; `None` after a load, so the next `sort_draw_order` takes it.
    scene_shapes: Option<Vec<ShapeId>>,
    sampler: ID3D11SamplerState,
    /// For the slot textures of a shape whose clamp mode isn't wrap both ways, by mode.
    clamped: [ID3D11SamplerState; 3],
    /// CS's sampler for a bound skin detail map (s15).
    detail_sampler: ID3D11SamplerState,
    raster: ID3D11RasterizerState,
    /// Same as `raster` with back-face culling (a shape without Double_Sided).
    raster_back: ID3D11RasterizerState,
    /// No culling, then back faces culled.
    decals: [ID3D11RasterizerState; 2],
    /// Depth-stencil states indexed `z_test | z_write << 1`.
    depth_states: [ID3D11DepthStencilState; 4],
    /// Blend states by (src, dst) AlphaFunction, made on first use.
    blend_states: HashMap<(u8, u8), ID3D11BlendState>,
    /// The loaded model is a built-in: every draw keeps [`Pipe::FIXED`] (false after `load` and `load_parsed*`).
    fixed_pipeline: bool,
    target: Option<Target>,
    encode_srgb: bool,
    #[cfg(feature = "test-hooks")]
    timing: FrameTiming,
    /// Scratch for the bounds of a bent pose.
    bent: std::cell::RefCell<Vec<[f32; 3]>>,
    /// The GPU-idle event query, created once (03 §7).
    #[cfg(feature = "test-hooks")]
    query: ID3D11Query,
    /// Scene and view of the last rendered frame: what changed decides which fields are written.
    last_frame: Option<(Scene, View)>,
    /// Cbuffer uploads of the last frame.
    #[cfg(feature = "test-hooks")]
    uploads: usize,
    /// Depth pre-pass draws of the last frame (test hook, Note GX1).
    #[cfg(feature = "test-hooks")]
    prepass_draws: usize,
    /// Test hook: draw with P0's by-name writer (every field, every cbuffer, every frame).
    #[cfg(feature = "test-hooks")]
    reference_writer: bool,
    /// The HDRI background pass for the environment it was made from (a `Weak`, so the address cannot be reused while
    /// it is kept), made on the first `Background::Hdri` frame and again when the `Arc` changes.
    backdrop: Option<(std::sync::Weak<hdri::Environment>, Result<Backdrop, String>)>,
    /// The Gradient background pass and its floor (Note IH4), made on the first Gradient frame; a failure is kept, not
    /// retried, and the frame draws without it ([`Renderer::backdrop_error`]).
    gradient: Option<Result<Gradient, String>>,
    floor: Option<Result<floor::Floor, String>>,
    /// [`Renderer::set_missing_texture`]: the colour a missing colour-slot texture shows; `None` = neutral defaults.
    missing_fill: Option<[u8; 4]>,
    /// [`Renderer::set_debug_output`]: the term the next permutations write instead of the lit colour.
    debug: DebugOutput,
    /// Test hook (D6c): render_replay also reads the depth back.
    #[cfg(feature = "test-hooks")]
    replay_depth: bool,
    /// [`Renderer::set_deferred`]: opaque shapes draw the DEFERRED permutation into the 8 CS render targets.
    deferred: bool,
    /// CS's DeferredCompositeCS for deferred frames (v2 D4); rebuilt when its defines change, from the disk cache.
    composite: Option<Composite>,
    /// Why deferred mode is off ("Deferred preview unavailable: …"), if a composite failed.
    deferred_error: Option<String>,
    /// Successful composite builds (test hook).
    #[cfg(feature = "test-hooks")]
    composite_builds: usize,
    /// The env cube (v2 D5) from the loaded HDRI or, with a solid background, from [`hdri::procedural`] of the ambient;
    /// keyed by [`EnvKey`]. Built in `render` only when the composite or a drawn program reads one.
    env: Option<(EnvKey, composite::EnvMaps)>,
    /// CS's GPU env prefilter (Note GM1) and the defines it was built for; Err = it does not build from these shaders
    /// (the CPU [`hdri::specular_chain`] runs instead). Rebuilt with the composite's defines.
    prefilter: Option<(Vec<String>, Result<composite::Prefilter, String>)>,
    /// The skin blur and the defines it was built for; None in it = it does not build from these shaders (said once),
    /// and skin draws without it.
    sss: Option<(Vec<String>, Option<sss::Sss>)>,
    /// Env cube builds (test hook).
    #[cfg(feature = "test-hooks")]
    env_builds: usize,
    /// Side of the env cube ([`hdri::ENV_SIZE`]; a test hook can make it invalid to fake a failed build).
    env_size: u32,
    /// [`Renderer::set_projected_layer`]: the MATO layer every eligible shape compiles and writes. Not cleared by a load.
    projected: Option<ProjectedLayer>,
    /// Its diffuse is an sRGB format, which the shader must not decode again.
    projected_srgb: bool,
    /// The layer's textures that resolved, by register (bytes kept to re-upload on a new device).
    projected_tex: Vec<(u32, Arc<[u8]>, textures::Texture)>,
    /// [`Renderer::projected_missing`].
    projected_missing: Vec<String>,
    /// CS's glint noise map at t20 ([glint_noise]), uploaded on the first GLINT draw.
    glint_noise: Option<ID3D11ShaderResourceView>,
    /// [`textures::height_pyramids`], uploaded on the first draw that reads it.
    height_pyramids: Option<ID3D11ShaderResourceView>,
    /// The glint-noise failure was already logged ([glint_noise_or_fallback]).
    glint_noise_logged: bool,
    /// `Scene::shadows` of the last frame: what every material cbuffer's shadow bits were written for (Note IH3).
    shadows: bool,
    /// The light maps and the mask pass while shadows are on (Note IH3); `None` otherwise.
    shadow: Option<shadow::Shadows>,
    /// Sides of the sun map and of a cube face ([`shadow::SUN_SIZE`], [`shadow::POINT_SIZE`]; a test hook sets them).
    shadow_sizes: (u32, u32),
    /// Shadow resources this device could not make ([`Renderer::prepare_shadows`]).
    shadow_failed: ShadowFailures,
    /// The background of the last frame: the one [`Renderer::backdrop_error`] reports on.
    background: BgKind,
    /// Test hook ([`Renderer::set_fault`]): the resource every attempt to make fails, and the error it returns.
    #[cfg(feature = "test-hooks")]
    fault: Option<(Fault, String)>,
    /// Test hook: attempts the injected fault failed.
    #[cfg(feature = "test-hooks")]
    fault_hits: usize,
    /// Test hook: the floor the last frame drew, and the bounding sphere its sun map was fitted to.
    #[cfg(feature = "test-hooks")]
    last_floor: Option<floor::Plane>,
    #[cfg(feature = "test-hooks")]
    last_sun_fit: Option<([f32; 3], f32)>,
}

/// Shadow resources that could not be made (Note IH3), each with the configuration it was tried at: the mask with the
/// target's size, the sun map and the cube with their sides. One is not made again until its configuration changes,
/// and the frame draws without the shadows it serves. Kept per renderer, so a rebuilt device tries again.
#[derive(Default)]
struct ShadowFailures {
    mask: Option<((u32, u32), String)>,
    sun: Option<(u32, String)>,
    point: Option<(u32, String)>,
    /// The latest failure, until [`Renderer::take_shadow_error`] takes it.
    untold: Option<String>,
}

/// Which background a frame drew.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BgKind {
    Solid,
    Gradient,
    Hdri,
}

/// A resource the renderer makes on demand, for [`Renderer::set_fault`] (test hook).
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The target's shadow mask.
    ShadowMask,
    /// The sun's depth map and the mask pass ([`shadow::Shadows::new`]).
    SunMap,
    /// The point light's depth cube.
    PointCube,
    /// The HDRI backdrop.
    Backdrop,
    /// The Gradient background pass.
    Gradient,
    /// The Gradient floor.
    Floor,
}

impl Renderer {
    /// Creates the device (hardware, else WARP; see [`Gpu::new`]) and the fixed pipeline states, on the bundled
    /// shaders and CS's default settings.
    pub fn new(cache_dir: PathBuf) -> Result<Renderer, String> {
        cache::prune_in_background(cache_dir.clone());
        Renderer::with_gpu(Gpu::new()?, cache_dir)
    }

    pub fn with_gpu(gpu: Gpu, cache_dir: PathBuf) -> Result<Renderer, String> {
        Renderer::build(gpu, ShaderSource::Bundled, cache_dir)
    }

    /// [`Renderer::new`] on another shader source (a stand-in folder in tests).
    pub fn with_source(source: ShaderSource, cache_dir: PathBuf) -> Result<Renderer, String> {
        cache::prune_in_background(cache_dir.clone());
        Renderer::build(Gpu::new()?, source, cache_dir)
    }

    /// [`Renderer::with_gpu`] on another shader source.
    pub fn with_gpu_source(
        gpu: Gpu,
        source: ShaderSource,
        cache_dir: PathBuf,
    ) -> Result<Renderer, String> {
        Renderer::build(gpu, source, cache_dir)
    }

    fn build(gpu: Gpu, source: ShaderSource, cache_dir: PathBuf) -> Result<Renderer, String> {
        let sd = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_WRAP,
            AddressV: D3D11_TEXTURE_ADDRESS_WRAP,
            AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: D3D11_FLOAT32_MAX,
        };
        // Cull none: the forward capture draw (state_6544 Arch_Hair) has CullMode.NoCull, and P0 does not
        // model the per-shape Double_Sided flag.
        // Front = counter-clockwise: the captured camera basis (FrameBuffer::CameraView rows right = f × up,
        // up, forward; reproduced by `View::new`) mirrors the Z-up world, and the captured opaque draws use
        // CullMode.Back (state_4217.json) yet show their outer faces, so the engine's front faces are CCW.
        // With D3D's default (CW) every visible face reports SV_IsFrontFace = false and Lighting.hlsl flips
        // its TBN ("Fix incorrect vertex normals on double-sided meshes", iLH ~954): lit sides go dark.
        let rd = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            FrontCounterClockwise: true.into(),
            DepthClipEnable: true.into(),
            ..Default::default()
        };
        // A shape without Double_Sided culls back faces (v2 A14); same winding as above.
        let rd_back = D3D11_RASTERIZER_DESC {
            CullMode: D3D11_CULL_BACK,
            ..rd
        };
        let (mut s, mut r, mut rb) = (None, None, None);
        // SAFETY: descriptors and out-pointers are locals.
        unsafe {
            gpu.device
                .CreateSamplerState(&sd, Some(&mut s))
                .map_err(|e| format!("CreateSamplerState: {e}"))?;
            gpu.device
                .CreateRasterizerState(&rd, Some(&mut r))
                .map_err(|e| format!("CreateRasterizerState: {e}"))?;
            gpu.device
                .CreateRasterizerState(&rd_back, Some(&mut rb))
                .map_err(|e| format!("CreateRasterizerState: {e}"))?;
        }
        // Index = z_test | z_write << 1. G3 retest: the game tests LessEqual.
        let mut depth_states = Vec::with_capacity(4);
        for i in 0..4usize {
            let dd = D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: (i & 1 != 0).into(),
                DepthWriteMask: if i & 2 != 0 {
                    D3D11_DEPTH_WRITE_MASK_ALL
                } else {
                    D3D11_DEPTH_WRITE_MASK_ZERO
                },
                DepthFunc: D3D11_COMPARISON_LESS_EQUAL,
                ..Default::default()
            };
            let mut ds = None;
            // SAFETY: descriptor and out-pointer are locals.
            unsafe { gpu.device.CreateDepthStencilState(&dd, Some(&mut ds)) }
                .map_err(|e| format!("CreateDepthStencilState: {e}"))?;
            depth_states.push(ds.ok_or("no depth state")?);
        }
        let depth_states: [ID3D11DepthStencilState; 4] =
            depth_states.try_into().map_err(|_| "depth states")?;
        #[cfg(feature = "test-hooks")]
        let query = event_query(&gpu)?;
        let decals = [
            decal_state(&gpu, D3D11_CULL_NONE)?,
            decal_state(&gpu, D3D11_CULL_BACK)?,
        ];
        let clamped = [
            clamp_sampler(&gpu, 0)?,
            clamp_sampler(&gpu, 1)?,
            clamp_sampler(&gpu, 2)?,
        ];
        // CS Skin::SetupResources: it binds this one only while it has a detail map.
        let dd = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_ANISOTROPIC,
            MaxAnisotropy: 16,
            ..sd
        };
        let mut detail_sampler = None;
        // SAFETY: descriptor and out-pointer are locals.
        unsafe {
            gpu.device
                .CreateSamplerState(&dd, Some(&mut detail_sampler))
        }
        .map_err(|e| format!("CreateSamplerState: {e}"))?;
        let detail_sampler = detail_sampler.ok_or("no sampler")?;
        Ok(Renderer {
            bent: Default::default(),
            #[cfg(feature = "test-hooks")]
            query,
            last_frame: None,
            #[cfg(feature = "test-hooks")]
            uploads: 0,
            #[cfg(feature = "test-hooks")]
            prepass_draws: 0,
            #[cfg(feature = "test-hooks")]
            reference_writer: false,
            backdrop: None,
            gradient: None,
            floor: None,
            missing_fill: None,
            debug: DebugOutput::Lit,
            #[cfg(feature = "test-hooks")]
            replay_depth: false,
            deferred: false,
            composite: None,
            deferred_error: None,
            #[cfg(feature = "test-hooks")]
            composite_builds: 0,
            env: None,
            prefilter: None,
            sss: None,
            #[cfg(feature = "test-hooks")]
            env_builds: 0,
            env_size: hdri::ENV_SIZE,
            projected: None,
            projected_srgb: false,
            projected_tex: vec![],
            projected_missing: vec![],
            glint_noise: None,
            height_pyramids: None,
            glint_noise_logged: false,
            shadows: false,
            shadow: None,
            shadow_sizes: (shadow::SUN_SIZE, shadow::POINT_SIZE),
            shadow_failed: ShadowFailures::default(),
            background: BgKind::Solid,
            #[cfg(feature = "test-hooks")]
            fault: None,
            #[cfg(feature = "test-hooks")]
            fault_hits: 0,
            #[cfg(feature = "test-hooks")]
            last_floor: None,
            #[cfg(feature = "test-hooks")]
            last_sun_fit: None,
            gpu,
            sources: SourceSet::new(source.clone()),
            source,
            cache_dir,
            features: cs_settings::preview_defines(cs_settings::defaults(), true),
            settings: cs_settings::defaults().clone(),
            settings_rev: 0,
            features_on: true,
            programs: HashMap::new(),
            compiled: HashMap::new(),
            inflight: HashSet::new(),
            jobs: vec![],
            load_epoch: Arc::new(AtomicU64::new(0)),
            async_compile: false,
            fields_checked: false,
            late_warnings: vec![],
            head_part: false,
            defaults: HashMap::new(),
            shapes: BTreeMap::new(),
            draw_order: vec![],
            effects: vec![],
            effect_states: None,
            solids: vec![],
            collision: None,
            centres: HashMap::new(),
            tex_cache: HashMap::new(),
            skin_files: HashMap::new(),
            evicted_missing: HashSet::new(),
            load_variant: Variant::Source,
            bounds: None,
            scene_bounds: None,
            rest_bounds: None,
            moved: false,
            scene_shapes: None,
            sampler: s.ok_or("no sampler")?,
            clamped,
            detail_sampler,
            decals,
            raster: r.ok_or("no rasterizer state")?,
            raster_back: rb.ok_or("no rasterizer state")?,
            depth_states,
            blend_states: HashMap::new(),
            fixed_pipeline: false,
            target: None,
            encode_srgb: false,
            #[cfg(feature = "test-hooks")]
            timing: FrameTiming::default(),
        })
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    /// The whole CS feature define list for the next load or rebuilt draw (default: the pinned defaults' defines):
    /// tests and P0 callers. A later `set_settings` / [`Renderer::set_features_on`] replaces only the settings
    /// defines in it and keeps the rest (the stand-in STANDIN_* hooks) in order.
    pub fn set_features(&mut self, features: Vec<String>) {
        self.features = features;
    }

    pub fn features(&self) -> &[String] {
        &self.features
    }

    /// Test seam: replaces the bundled default CS settings (P1-C C11). The FeatureData values are recomputed per
    /// draw. If the settings defines are unchanged, the static block of every drawing shape is rewritten (a
    /// cbuffer edit, next frame). If they changed, every shape goes through the permutation path, and the old
    /// draws keep drawing with their old constants until their programs land. The display sRGB encode follows
    /// `ENABLE_LL`.
    #[cfg(feature = "test-hooks")]
    pub fn set_settings(&mut self, s: CsSettings) {
        self.settings = s;
        self.settings_rev += 1;
        self.clear_feature_values();
        self.apply_settings_defines();
    }

    pub fn settings(&self) -> &CsSettings {
        &self.settings
    }

    /// The "Community Shaders features" toggle (C8): off drops every settings define (LL included) and the sRGB
    /// encode; applied through `apply_settings_defines`.
    pub fn set_features_on(&mut self, on: bool) {
        self.features_on = on;
        self.clear_feature_values();
        self.apply_settings_defines();
    }

    /// Features of the bundled CS (the pinned feature list) that this preview does not compile, in name order, for
    /// the panel "off in preview" line. TruePBR is never listed: it has no define (TRUE_PBR is per material)
    /// and its settings are always written. Features in `NON_VISUAL` (tools, display, performance: nothing a
    /// frame shows) are never listed either.
    pub fn off_in_preview(&self) -> Vec<String> {
        self.settings
            .loaded
            .iter()
            .filter(|n| n.as_str() != "TruePBR" && !NON_VISUAL.contains(&n.as_str()))
            .filter(|n| !define_of(n).is_some_and(|d| self.features.iter().any(|f| f == d)))
            .cloned()
            .collect()
    }

    /// `set_settings` / `set_features_on`: the defines the settings do not manage, in their order, then
    /// `preview_defines`. Unchanged as a set (`program_key` sorts defines) -> the static block of every drawing
    /// shape is rewritten in place; changed -> every shape through [`Renderer::begin`].
    fn apply_settings_defines(&mut self) {
        let mut f: Vec<String> = self
            .features
            .iter()
            .filter(|d| !settings_define(d))
            .cloned()
            .collect();
        f.extend(cs_settings::preview_defines(
            &self.settings,
            self.features_on,
        ));
        let (mut old, mut new) = (self.features.clone(), f.clone());
        old.sort();
        new.sort();
        // Linear Lighting draws in linear working space: encode for display (was the GUI's apply_features).
        self.features = f;
        self.encode_srgb = self.linear_lighting();
        if old == new {
            self.rewrite_static();
        } else {
            self.begin_effects();
            self.begin_all();
        }
    }

    /// Drops the kept FeatureData values of every draw and of the composite (each rebuilds on its next use). Called
    /// by `set_settings`, `set_features_on` and `rebuild_device_on`; the texture edit, rebind and composite rebuild
    /// drop their own draw's or composite's values where they happen. All six count in `feature_cache_clears`.
    fn clear_feature_values(&mut self) {
        counters::bump(counters::Counter::FeatureCacheClears);
        for d in self.shapes.values_mut().filter_map(|s| s.draw.as_mut()) {
            d.fv = None;
        }
        if let Some(c) = self.composite.as_mut() {
            c.clear_feature_values();
        }
    }

    /// New FeatureData values on every `Drawing` shape: the cbuffer-edit path of `apply_in_place` with the
    /// shape's current material. Pending/failed shapes keep their old draw constants (P1-B); a pending one gets
    /// the new values when its program lands.
    fn rewrite_static(&mut self) {
        self.rewrite_effects();
        let ll = self.linear_lighting();
        let fixed = self.fixed_pipeline;
        for s in self.shapes.values_mut() {
            if s.status != ShapeStatus::Drawing {
                continue;
            }
            if let Some(d) = s.draw.as_mut() {
                let fv = values_for(
                    &mut d.fv,
                    &self.settings,
                    self.settings_rev,
                    self.features_on,
                    is_head(&s.material, self.head_part),
                    &d.fields,
                    skin_parameters(&self.skin_files, &s.material, &d.bound),
                );
                d.rewrite_material(
                    &s.material,
                    ll,
                    &fv,
                    fixed,
                    self.projected.as_ref().map(|l| (l, self.projected_srgb)),
                    self.shadows,
                );
            }
        }
    }

    /// [`Renderer::rewrite_static`] for the effects.
    fn rewrite_effects(&mut self) {
        for i in 0..self.effects.len() {
            // A draw kept until its successor lands holds the constants of its own features.
            if self.effects[i].wanted.is_some() {
                continue;
            }
            if let Some(mut d) = self.effects[i].draw.take() {
                self.write_effect(&mut d, &self.effects[i].parsed);
                self.effects[i].draw = Some(d);
            }
        }
    }

    /// Every shape that is not hidden through [`Renderer::begin`] (a define-set change, C11). A program that is at
    /// hand swaps now; the others queue one job each and stay `Pending { showing_previous }` on their old draw.
    /// The resolver is never asked: every slot of a shape's material is in `tex_cache` since its load or edit.
    fn begin_all(&mut self) {
        let todo: Vec<(ShapeId, MaterialState)> = self
            .shapes
            .iter()
            .filter(|(_, s)| s.status != ShapeStatus::Hidden)
            .map(|(id, s)| (*id, s.material.clone()))
            .collect();
        let mut scratch = LoadReport::default();
        for (id, m) in todo {
            self.begin(id, &m, &|_| None, &mut scratch);
        }
        self.sort_draw_order();
        if !self.async_compile {
            self.settle();
        }
    }

    /// The CS PBR material-object (MATO) layer for every shape it applies to ([`material::projected_eligible`]; Note GG).
    /// Some ↔ None, or glint Some ↔ None, is a permutation change: every shape through `begin_all`, the old draws
    /// stay on screen while programs compile. Any other value change rewrites the cbuffers of every `Drawing` shape in
    /// place, no compile. `textures` is asked for the four [`textures::PROJECTED`] paths only when the layer turns on;
    /// a path it does not return, or bytes that are not a 2D DDS, shows its fallback ([`textures::projected_default`])
    /// and is listed by [`Renderer::projected_missing`].
    pub fn set_projected_layer(
        &mut self,
        layer: Option<ProjectedLayer>,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) {
        let old = std::mem::replace(&mut self.projected, layer);
        if self.projected.is_none() {
            self.projected_tex.clear();
            self.projected_missing.clear();
        } else if old.is_none() {
            for (reg, path) in textures::PROJECTED {
                let t = textures(path).and_then(|b| {
                    let t = textures::load_dds(&self.gpu, &b).ok()?;
                    (t.kind == SrvKind::Tex2D).then(|| (reg, Arc::from(b), t))
                });
                match t {
                    Some(t) => self.projected_tex.push(t),
                    None => self.projected_missing.push(path.to_string()),
                }
            }
            self.projected_srgb = self
                .projected_tex
                .iter()
                .any(|(r, _, t)| *r == 3 && textures::without_srgb(t.format) != t.format);
        }
        let shape = |l: &Option<ProjectedLayer>| l.as_ref().map(|l| l.glint.is_some());
        if shape(&old) != shape(&self.projected) {
            self.begin_all();
        } else if old != self.projected {
            self.rewrite_static();
        }
    }

    /// The canonical paths of the projected textures the last [`Renderer::set_projected_layer`] could not resolve
    /// (empty while the layer is off).
    pub fn projected_missing(&self) -> Vec<String> {
        self.projected_missing.clone()
    }

    /// The glint noise map, generated and uploaded once per device.
    fn glint_noise_srv(&mut self) -> Result<ID3D11ShaderResourceView, String> {
        if let Some(v) = &self.glint_noise {
            return Ok(v.clone());
        }
        let s = glint_noise::SIZE;
        let v = textures::rgba32f_srv(&self.gpu, s, s, &glint_noise::noise_map())
            .map_err(|e| with_context("glint noise map", e))?;
        self.glint_noise = Some(v.clone());
        Ok(v)
    }

    /// The MATO layer's view at `reg` for a draw of `m`: its texture, else the register's fallback; `None` when the
    /// layer is off, does not apply to `m`, or `reg` is not one of its registers.
    fn projected_srv(
        &mut self,
        m: &MaterialState,
        reg: u32,
        kind: SrvKind,
    ) -> Result<Option<ID3D11ShaderResourceView>, String> {
        if self.projected.is_none()
            || !projected_eligible(m)
            || !textures::PROJECTED.iter().any(|(r, _)| *r == reg)
        {
            return Ok(None);
        }
        if let Some((.., t)) = self
            .projected_tex
            .iter()
            .find(|(r, _, t)| *r == reg && t.kind == kind)
        {
            return Ok(Some(t.srv.clone()));
        }
        self.default_srv(kind, textures::projected_default(reg))
            .map(Some)
    }

    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn encode_srgb(&self) -> bool {
        self.encode_srgb
    }

    /// sRGB-encode the frame on readback (off by default). Turn it on for display when the features include
    /// `ENABLE_LL`: Linear Lighting draws in linear working space; without it the output is already gamma-space.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn set_encode_srgb(&mut self, on: bool) {
        self.encode_srgb = on;
    }

    /// `Some(rgba)`: a slot path the resolver did not return shows `rgba` (1×1, 2D or cube as the register reads it) in
    /// colour registers only: t0, and t4 when it reflects as a cube (the env map). Data registers keep `default_for`.
    /// `Bound` is not changed (material flags stay those of a missing file). Applies from the next load or rebind.
    pub fn set_missing_texture(&mut self, fill: Option<[u8; 4]>) {
        self.missing_fill = fill;
    }

    /// The debug view for every shape (GUI suggestions item 1). Err, with nothing changed, when `d` is not Lit and this
    /// CS build has no usable anchor ([`Renderer::debug_supported`]). Otherwise stores `d` and re-permutes every shape
    /// (`begin_all`): the old draw stays on screen while programs compile. Never short-circuits on an unchanged value.
    pub fn set_debug_output(&mut self, d: DebugOutput) -> Result<(), String> {
        if d != DebugOutput::Lit {
            self.sources.get_debug(Path::new("Lighting.hlsl"))?;
        }
        self.debug = d;
        self.begin_all();
        Ok(())
    }

    /// Test hook (D6c): `render_replay` also returns the depth after the draw over the crop (`ReplayOut::depth`).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn set_replay_depth_readback(&mut self, on: bool) {
        self.replay_depth = on;
    }

    pub fn debug_output(&self) -> DebugOutput {
        self.debug
    }

    /// Deferred mode (v2 D3): opaque shapes compile DEFERRED and write CS's 8 render targets; blended shapes and
    /// built-ins stay forward. The frame shows RT0. A changed value re-permutes every shape (`begin_all`): the old
    /// draws stay on screen while programs compile. Err, with nothing changed, when the shaders have no
    /// `Lighting.hlsl`; the same value is always Ok and does nothing.
    ///
    /// Turning it on first builds CS's composite (v2 D4) synchronously (the disk cache makes later builds instant). If
    /// that fails (no or a broken `DeferredCompositeCS.hlsl`, no typed UAV load) the frame stays forward and the Err
    /// is "Deferred preview unavailable: <error>", also kept as [`Renderer::deferred_error`]. Off keeps the composite.
    pub fn set_deferred(&mut self, on: bool) -> Result<(), String> {
        if on == self.deferred {
            return Ok(());
        }
        self.sources.get(Path::new("Lighting.hlsl"))?;
        if on && self.composite_stale() {
            if let Err(e) = self.make_composite() {
                let n = format!("Deferred preview unavailable: {e}");
                self.deferred_error = Some(n.clone());
                return Err(n);
            }
        }
        if on {
            self.deferred_error = None;
        }
        self.deferred = on;
        self.begin_all();
        Ok(())
    }

    pub fn deferred(&self) -> bool {
        self.deferred
    }

    /// Why deferred mode is off after a composite failure (the one notice; cleared by a successful `set_deferred(true)`).
    pub fn deferred_error(&self) -> Option<&str> {
        self.deferred_error.as_deref()
    }

    /// The composite's defines: CSHADER (CS's compute stage define, ColorManagement.hlsli:189) + the feature defines.
    fn composite_defines(&self) -> Vec<String> {
        std::iter::once("CSHADER".to_string())
            .chain(self.features.iter().cloned())
            .collect()
    }

    fn composite_stale(&self) -> bool {
        self.composite
            .as_ref()
            .is_none_or(|c| c.defines != self.composite_defines())
    }

    fn make_composite(&mut self) -> Result<(), String> {
        // The old composite takes its kept FeatureData values with it; the new one starts with none.
        counters::bump(counters::Counter::FeatureCacheClears);
        self.composite = None;
        let c = Composite::new(
            &self.gpu,
            &self.sources,
            &self.composite_defines(),
            &self.cache_dir,
        )?;
        self.composite = Some(c);
        #[cfg(feature = "test-hooks")]
        {
            self.composite_builds += 1;
        }
        Ok(())
    }

    /// A composite that fails in `render` (after a features, settings or shaders change): deferred mode goes off with
    /// the notice and every shape re-permutes forward. Never an Err, never a blank frame.
    ///
    /// Ruling D-P12: the forward programs are built synchronously even in async mode (one blocking compile on a rare
    /// path), so the next frame is complete. A shape whose forward build fails is `Failed` without its old draw
    /// on screen: render never draws a DEFERRED program into a forward target.
    fn composite_failed(&mut self, e: String) {
        self.composite = None;
        self.deferred = false;
        self.deferred_error = Some(format!("Deferred preview unavailable: {e}"));
        self.forward_now();
    }

    /// Every shape re-permuted forward and settled on this thread whatever the async mode (D-P12, D-P14). A shape
    /// whose forward build fails is `Failed` without its old DEFERRED draw on screen.
    fn forward_now(&mut self) {
        self.begin_all();
        self.settle();
        self.drop_deferred_previous();
    }

    /// A forward frame never draws a DEFERRED program: a `Failed` shape holding one does not show its previous draw.
    fn drop_deferred_previous(&mut self) {
        for s in self.shapes.values_mut() {
            if let (
                Some(d),
                ShapeStatus::Failed {
                    showing_previous, ..
                },
            ) = (&s.draw, &mut s.status)
            {
                *showing_previous &= !d.deferred;
            }
        }
    }

    /// Test hook: the current composite.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn composite(&self) -> Option<&Composite> {
        self.composite.as_ref()
    }

    /// Test hook: env cube builds since this renderer was made (one per yaw while something reads it).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn env_builds(&self) -> usize {
        self.env_builds
    }

    /// Test hook: the env cube side for the next builds (a size that is not a power of two makes the build fail).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn set_env_size(&mut self, size: u32) {
        self.env_size = size;
    }

    /// Test hook: successful composite builds since this renderer was made.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn composite_builds(&self) -> usize {
        self.composite_builds
    }

    /// `m` draws the DEFERRED permutation: deferred mode, not a built-in, opaque.
    fn deferred_for(&self, m: &MaterialState) -> bool {
        self.deferred && !self.fixed_pipeline && pipe(m).blend.is_none()
    }

    /// The shader source's `Lighting.hlsl` has the single `return psout;` and the names the debug block reads.
    /// Without them (a test stand-in), `debug_output()` keeps the request but every shape compiles Lit.
    pub fn debug_supported(&self) -> bool {
        self.sources.get_debug(Path::new("Lighting.hlsl")).is_ok()
    }

    /// Why the last frame's background could not be fully drawn, if it could not: the HDRI backdrop of its environment,
    /// or the gradient or its floor (each kept, so it is tried once per environment, or once). A Solid frame has none.
    pub fn backdrop_error(&self) -> Option<&str> {
        match self.background {
            BgKind::Solid => None,
            BgKind::Hdri => self.backdrop.as_ref().and_then(|b| b.1.as_ref().err()),
            BgKind::Gradient => {
                let gradient = self.gradient.as_ref().and_then(|g| g.as_ref().err());
                gradient.or_else(|| self.floor.as_ref().and_then(|f| f.as_ref().err()))
            }
        }
        .map(String::as_str)
    }

    /// Timing of the last successful [`Renderer::render`].
    #[cfg(feature = "test-hooks")]
    pub fn last_timing(&self) -> FrameTiming {
        self.timing
    }

    /// Cbuffer uploads of the last [`Renderer::render`] (0 when neither the camera, the lights nor any material
    /// changed).
    #[cfg(feature = "test-hooks")]
    pub fn last_uploads(&self) -> usize {
        self.uploads
    }

    /// Test hook: depth pre-pass draws of the last [`Renderer::render`] (0 = no pre-pass and no t17 copy, Note GX1).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn last_prepass_draws(&self) -> usize {
        self.prepass_draws
    }

    /// Test hook: the current target holds a t17 depth copy (made on its first pre-pass frame, Note GX2).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn has_depth_copy(&self) -> bool {
        self.target.as_ref().is_some_and(|t| t.depth_copy.is_some())
    }

    /// Test hook: the sides of the sun map and of each point-cube face (default [`shadow::SUN_SIZE`],
    /// [`shadow::POINT_SIZE`]); maps of another size are made again on the next shadow frame.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn set_shadow_sizes(&mut self, sun: u32, point: u32) {
        self.shadow_sizes = (sun.max(1), point.max(1));
    }

    /// Test hook: the renderer holds shadow maps (made on a `Scene::shadows` frame, dropped on the next frame without).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn has_shadow_maps(&self) -> bool {
        self.shadow.is_some()
    }

    /// Test hook: the renderer holds the point light's cube map (only while shadows are on and the light is).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn has_point_shadow_map(&self) -> bool {
        self.shadow.as_ref().is_some_and(|s| s.maps.point.is_some())
    }

    /// Test hook: the last frame's shadow mask as (its width, its height, RGBA8 rows); Err when the frame had none.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn read_shadow_mask(&self) -> Result<(u32, u32, Vec<u8>), String> {
        let t = self.target.as_ref().ok_or("no frame rendered")?;
        t.read_shadow_mask(&self.gpu)
    }

    /// Test hook: every attempt to make `part` fails with `error` until this is called again (`None`: nothing fails).
    /// Only an attempt counts: a resource already made, or a failure already kept, is not made again.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn set_fault(&mut self, fault: Option<(Fault, &str)>) {
        self.fault = fault.map(|(f, e)| (f, e.to_owned()));
    }

    /// Test hook: how many attempts the injected fault has failed.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn fault_hits(&self) -> usize {
        self.fault_hits
    }

    /// Test hook: the Gradient floor's place in the last frame (`None`: no floor drawn or placed).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn last_floor(&self) -> Option<floor::Plane> {
        self.last_floor
    }

    /// Test hook: the bounding sphere the last frame's sun map was fitted to (`None`: no light pass).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn last_sun_fit(&self) -> Option<([f32; 3], f32)> {
        self.last_sun_fit
    }

    /// `Err` when `part` is the injected fault (test hook; always `Ok` in a build without the hooks).
    fn fault(&mut self, part: Fault) -> Result<(), String> {
        #[cfg(feature = "test-hooks")]
        if let Some((f, e)) = &self.fault {
            if *f == part {
                self.fault_hits += 1;
                return Err(e.clone());
            }
        }
        #[cfg(not(feature = "test-hooks"))]
        let _ = part;
        Ok(())
    }

    /// Why a shadow resource could not be made, once per failure (Note IH3): the frame drew without the shadows it
    /// serves. `None` when nothing failed since the last call.
    pub fn take_shadow_error(&mut self) -> Option<String> {
        self.shadow_failed.untold.take()
    }

    /// What a shadow frame needs: the target's mask, the sun's map at the set size and the point light's cube while it
    /// is on. True when the mask and the sun map are there, so the frame draws shadows; a cube that is not there
    /// leaves the point light unshadowed. A resource that fails is kept as failed for its configuration (the mask at
    /// the target's size, each map at its side) and not made again until that changes; a removed device is the error.
    fn prepare_shadows(&mut self, point_on: bool) -> Result<bool, String> {
        let t = self.target.as_ref().ok_or("no target")?;
        let size = (t.width, t.height);
        let (sun, point) = self.shadow_sizes;
        let mask_failed = self
            .shadow_failed
            .mask
            .as_ref()
            .is_some_and(|f| f.0 == size);
        if t.shadow_mask.is_none() && !mask_failed {
            let made = self.fault(Fault::ShadowMask).and_then(|()| {
                self.target
                    .as_mut()
                    .ok_or("no target")?
                    .ensure_shadow_mask(&self.gpu)
            });
            if let Err(e) = made {
                self.shadow_failed.mask = Some((size, self.shadow_error(e)?));
            }
        }
        if self.shadow.as_ref().is_some_and(|s| s.maps.sun_size != sun) {
            self.shadow = None;
        }
        let sun_failed = self.shadow_failed.sun.as_ref().is_some_and(|f| f.0 == sun);
        if self.shadow.is_none() && !sun_failed {
            match self
                .fault(Fault::SunMap)
                .and_then(|()| shadow::Shadows::new(&self.gpu, sun))
            {
                Ok(s) => self.shadow = Some(s),
                Err(e) => self.shadow_failed.sun = Some((sun, self.shadow_error(e)?)),
            }
        }
        let point_failed = self
            .shadow_failed
            .point
            .as_ref()
            .is_some_and(|f| f.0 == point);
        let mut cube = (point_on && !point_failed).then_some(point);
        let new_cube = cube.is_some()
            && self
                .shadow
                .as_ref()
                .is_some_and(|s| s.maps.point.as_ref().is_none_or(|c| c.size != point));
        if new_cube {
            if let Err(e) = self.fault(Fault::PointCube) {
                self.shadow_failed.point = Some((point, self.shadow_error(e)?));
                cube = None;
            }
        }
        let set = match self.shadow.as_mut() {
            Some(s) => s.set_point(&self.gpu, cube),
            None => Ok(()),
        };
        if let Err(e) = set {
            if let Some(s) = self.shadow.as_mut() {
                s.maps.point = None;
            }
            self.shadow_failed.point = Some((point, self.shadow_error(e)?));
        }
        let mask = self
            .target
            .as_ref()
            .is_some_and(|t| t.shadow_mask.is_some());
        Ok(mask && self.shadow.is_some())
    }

    /// A shadow resource's error: a removed device stays the error (the caller rebuilds on it); any other is kept to
    /// be told once ([`Renderer::take_shadow_error`]) and returned for the caller to keep with its configuration.
    fn shadow_error(&mut self, e: String) -> Result<String, String> {
        if e.starts_with(device::DEVICE_REMOVED) {
            return Err(e);
        }
        self.shadow_failed.untold = Some(e.clone());
        Ok(e)
    }

    /// Test hook: draw with P0's by-name writer (`Scene::write` into every cbuffer and every upload, every
    /// frame), the reference the resolved path must match pixel for pixel.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn set_reference_writer(&mut self, on: bool) {
        self.reference_writer = on;
    }

    /// Bounding sphere (centre, radius) of every shape drawn at load: `positions × world` (the parent NiNode
    /// chain × the shape's own transform, or the place of a skin). Material edits do not move it.
    pub fn bounds(&self) -> Option<([f32; 3], f32)> {
        self.bounds
    }

    /// The sphere around the collision, where it is now.
    pub fn collision_bounds(&self) -> Option<([f32; 3], f32)> {
        let all = self.solids.iter().map(|s| s.sphere);
        all.reduce(collision::both)
    }

    /// [`Renderer::bounds`] of the shapes that `is` picks by number and name, or `None` when none of them draws.
    pub fn bounds_of(&self, is: impl Fn(ShapeId, &str) -> bool) -> Option<([f32; 3], f32)> {
        self.compute_bounds(true, |id, s| {
            s.status != ShapeStatus::Hidden && is(id, &s.name)
        })
        .map(|b| b.0)
    }

    /// Linear Lighting on in the preview: the `ENABLE_LL` define.
    fn linear_lighting(&self) -> bool {
        self.features.iter().any(|f| f == "ENABLE_LL")
    }

    fn default_srv(
        &mut self,
        kind: SrvKind,
        rgba: [u8; 4],
    ) -> Result<ID3D11ShaderResourceView, String> {
        if let Some(v) = self.defaults.get(&(kind, rgba)) {
            return Ok(v.clone());
        }
        let v = textures::default_srv(&self.gpu, kind, rgba)?;
        self.defaults.insert((kind, rgba), v.clone());
        Ok(v)
    }

    /// The active texture at canonical `norm`, resolved and decoded once per load (stored as the `load_variant`
    /// copy). A path the resolver does not return is listed in `rep.missing_textures`; undecodable bytes are an
    /// `rep.errors` line. `linear`: an `_SRGB` file is uploaded as UNORM (a data map, [`textures::load_dds_as`]).
    fn texture(
        &mut self,
        norm: &str,
        linear: bool,
        report_missing: bool,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
        rep: &mut LoadReport,
    ) -> TexSlot {
        let key = if linear {
            data_key(norm)
        } else {
            norm.to_string()
        };
        if let Some(e) = self
            .tex_cache
            .get(&key)
            .filter(|e| reuse(e, report_missing))
        {
            return e.current().map(|t| (t.srv.clone(), t.kind));
        }
        let v = self.load_variant;
        self.evicted_missing.remove(&key);
        let mut entry = TexEntry {
            active: v,
            ..TexEntry::default()
        };
        match textures(norm) {
            None => {
                entry.absent = true;
                entry.missing = report_missing;
                if !rep.missing_textures.iter().any(|m| m == norm) {
                    rep.missing_textures.push(norm.to_string());
                }
            }
            Some(bytes) => match textures::load_dds_as(&self.gpu, &bytes, linear) {
                Ok(t) => *entry.slot_mut(v) = Some(t),
                Err(e) => rep.errors.push(format!("{norm}: {e}")),
            },
        }
        let slot = entry.current().map(|t| (t.srv.clone(), t.kind));
        self.tex_cache.insert(key, entry);
        slot
    }

    /// NIF slot → register for every slot the PS reads (taken from `tex_cache`, which `resolve_textures` filled),
    /// then a 1×1 default for every reflected register left without one. Returns `(register, view)` for every
    /// reflected SRV and the registers bound to a real texture.
    fn bind_textures(
        &mut self,
        name: &str,
        program: &Program,
        m: &MaterialState,
        rep: &mut LoadReport,
    ) -> Result<(Vec<(u32, ID3D11ShaderResourceView)>, Bound), String> {
        let pbr = m.is_pbr();
        let msn = m.slsf1 & (1 << 12) != 0;
        let mut real: HashMap<u32, ID3D11ShaderResourceView> = HashMap::new();
        let mut missing: HashSet<u32> = HashSet::new();
        for (slot, path) in m.slots.iter().enumerate() {
            if path.norm.is_empty() {
                continue;
            }
            let Some(reg) = textures::register_for_slot(m.shader_type, pbr, msn, slot) else {
                continue;
            };
            let Some(kind) = draw::srv_kind_at(&program.pair.ps.reflection, reg) else {
                continue;
            };
            let entry = self.tex_cache.get(&path.norm);
            match entry
                .and_then(TexEntry::current)
                .map(|t| (t.srv.clone(), t.kind))
            {
                Some((srv, k)) if k == kind => {
                    real.insert(reg, srv);
                }
                Some(_) => rep.warnings.push(format!(
                    "{}: {} is not a {kind:?} texture (t{reg}); default bound",
                    nif::text::label(name),
                    path.norm
                )),
                None => {
                    // Another shape's edit may have evicted the entry; `evicted_missing` keeps it. `rebind` applies the
                    // same missing fill from its entry's `missing` flag.
                    let gone = entry.is_none() && self.evicted_missing.contains(&path.norm);
                    if gone || entry.is_some_and(|e| e.missing) {
                        missing.insert(reg);
                    }
                }
            }
        }
        // CS_SKIN's t71: the first RFAOS candidate in `tex_cache` with a texture (resolve_textures asked for them,
        // linear). A hot-swap does not rebind it: sdc never encodes or swaps an RFAOS file (not a set member), and
        // a reload picks up an external edit. t74 (the skin card's wetness map, Note GN) the same way.
        // Note ON: only a build with the per-geometry profile reads the material file.
        let per_geometry = program.fields.contains("skinPerGeometryProfile.skinParams");
        let file = skin_file_of(&self.skin_files, m).filter(|_| per_geometry);
        let p = m.skin();
        let named = |i: usize| file.and_then(|f| f.textures[i].as_ref());
        // Note OT: where no file names a detail map, CS's `DetailTexture`.
        let detail = named(2).cloned().or_else(|| {
            (per_geometry && skin_file::compatible(m))
                .then(|| nif::path::CS_SKIN_DETAIL.to_string())
        });
        let mut detail_bc5 = false;
        for (reg, candidates, from_file) in [
            (
                71,
                rfaos_candidates(m, file),
                p.rfaos.is_none() && named(0).is_some(),
            ),
            (
                74,
                wet_candidates(m, file),
                p.wet_map.is_none() && named(1).is_some(),
            ),
            (72, detail.into_iter().collect(), true),
        ] {
            let Some(kind) = draw::srv_kind_at(&program.pair.ps.reflection, reg) else {
                continue;
            };
            let found = candidates
                .iter()
                .find_map(|c| self.tex_cache.get(&data_key(c)).and_then(TexEntry::current))
                .filter(|t| t.kind == kind)
                .filter(|t| !from_file || skin_file::usable(t.format, reg == 72));
            if let Some(t) = found {
                detail_bc5 |= reg == 72 && t.format == DXGI_FORMAT_BC5_UNORM;
                real.insert(reg, t.srv.clone());
            }
        }
        let mut srvs = vec![];
        for (srv_name, reg, kind) in &program.pair.ps.reflection.srvs {
            // Every GLINT permutation reads it (Glints2023.hlsli:230); a 1×1 default would give no glints.
            if *reg == 20 && *kind == SrvKind::Tex2D && srv_name.ends_with("Glint2023NoiseMap") {
                let r = self.glint_noise_srv();
                if let Some(v) = glint_noise_or_fallback(r, &mut self.glint_noise_logged)? {
                    srvs.push((20, v));
                    continue;
                }
            }
            if *reg == 24 && *kind == SrvKind::Tex2DArray && srv_name.ends_with("TexHeightPyramids")
            {
                if self.height_pyramids.is_none() {
                    self.height_pyramids = Some(textures::height_pyramids(&self.gpu)?);
                }
                srvs.extend(self.height_pyramids.clone().map(|v| (24, v)));
                continue;
            }
            // Not in `Bound`: no PBR flag or EnvmapData bit reads t3/t8/t10/t11.
            if let Some(v) = self.projected_srv(m, *reg, *kind)? {
                srvs.push((*reg, v));
                continue;
            }
            if let Some(v) = real.get(reg) {
                srvs.push((*reg, v.clone()));
                continue;
            }
            let rgba = match self.missing_fill {
                Some(fill) if missing.contains(reg) && colour_register(*reg, *kind) => fill,
                _ => textures::default_for(*reg, m.shader_type, pbr),
            };
            let v = self
                .default_srv(*kind, rgba)
                .map_err(|e| format!("default texture: {e}"))?;
            srvs.push((*reg, v));
        }
        let bound = Bound {
            regs: real.keys().copied().collect(),
            detail_bc5,
        };
        Ok((srvs, bound))
    }

    /// Resolves every slot of `m` that maps to a register through `textures` into `tex_cache` (once per path
    /// per load). Done at load/edit time because `apply_compiled` has no resolver.
    fn resolve_textures(
        &mut self,
        m: &MaterialState,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
        rep: &mut LoadReport,
    ) {
        let (pbr, msn) = (m.is_pbr(), m.slsf1 & (1 << 12) != 0);
        for (slot, path) in m.slots.iter().enumerate() {
            if !path.norm.is_empty()
                && textures::register_for_slot(m.shader_type, pbr, msn, slot).is_some()
            {
                self.texture(&path.norm, false, true, textures, rep);
            }
        }
        if skin_file::compatible(m) {
            let norm = |i: usize| m.slots.get(i).map_or("", |p| p.norm.as_str());
            for path in skin_file::candidates(norm(1), norm(0)) {
                self.skin_files.entry(path.clone()).or_insert_with(|| {
                    skin_file::parse(&textures(&path)?)
                        .map_err(|e| rep.errors.push(format!("{path}: {e}")))
                        .ok()
                });
            }
        }
        let file = skin_file_of(&self.skin_files, m);
        let named: [Option<String>; 3] = file.map(|f| f.textures.clone()).unwrap_or_default();
        // Named by the file, so one the resolver lacks is missing. A pick replaces it.
        let picks = [m.skin().rfaos.is_some(), m.skin().wet_map.is_some(), false];
        for (i, (path, picked)) in named.iter().zip(picks).enumerate() {
            let Some(path) = path.as_ref().filter(|_| !picked) else {
                continue;
            };
            self.texture(path, true, true, textures, rep);
            // Here, not where it is bound: a program that lands after the load reports nothing.
            let format = self
                .tex_cache
                .get(&data_key(path))
                .and_then(TexEntry::current);
            if format.is_some_and(|t| !skin_file::usable(t.format, i == 2)) {
                let path = nif::text::label(path);
                rep.warnings
                    .push(format!("{path}: CS does not load this format; not bound"));
            }
        }
        // Note OT: CS's own detail map. One that isn't there or isn't usable is the flat default, without a message,
        // so its report is dropped.
        if skin_file::compatible(m) && named[2].is_none() {
            let usable = |p: &str| textures(p).filter(|b| skin_file::single_2d(b));
            self.texture(
                nif::path::CS_SKIN_DETAIL,
                true,
                false,
                &usable,
                &mut LoadReport::default(),
            );
        }
        // The name guesses stand for a build that reads no file.
        let (t71, t74) = (rfaos_candidates(m, None), wet_candidates(m, None));
        // Derived guesses: a candidate the resolver lacks is not a missing texture (decode errors still count). A
        // skin card pick (Note GN) is asked for by name, so a pick the resolver lacks is missing.
        let p = m.skin();
        for (picked, candidates) in [(p.rfaos.is_some(), t71), (p.wet_map.is_some(), t74)] {
            let mut quiet = LoadReport::default();
            for c in candidates {
                let r = if picked { &mut *rep } else { &mut quiet };
                if self.texture(&c, true, picked, textures, r).is_some() {
                    break;
                }
            }
            rep.errors.append(&mut quiet.errors);
        }
    }

    /// Builds one shape's draw for material `m` on `program`: textures (already in `tex_cache`), vertex streams
    /// against the VS inputs, zero cbuffers from the reflection, then the material.
    fn build_draw(
        &mut self,
        name: &Arc<str>,
        mesh: &nif::geom::Mesh,
        world: &[[f32; 4]; 3],
        m: &MaterialState,
        program: &Program,
        rep: &mut LoadReport,
    ) -> Result<ShapeDraw, String> {
        let (srvs, bound) = self.bind_textures(name, program, m, rep)?;
        let gpu_mesh = mesh::build(
            &self.gpu,
            mesh,
            &program.pair.vs.reflection.inputs,
            &program.pair.vs.bytecode,
        )?;
        let (mut vs_cbs, mut ps_cbs) = match (
            cbuffers(&self.gpu, &program.pair.vs.reflection),
            cbuffers(&self.gpu, &program.pair.ps.reflection),
        ) {
            (Ok(v), Ok(p)) => (v, p),
            (Err(e), _) | (_, Err(e)) => return Err(e),
        };
        let ll = self.linear_lighting();
        let fields = program.fields.clone();
        let mut kept = None;
        let fv = values_for(
            &mut kept,
            &self.settings,
            self.settings_rev,
            self.features_on,
            is_head(m, self.head_part),
            &fields,
            skin_parameters(&self.skin_files, m, &bound),
        );
        let receives = self.shadows && shadow_receiver(m, self.fixed_pipeline);
        for cb in vs_cbs.iter_mut().chain(ps_cbs.iter_mut()) {
            write_material(
                &mut cb.writer,
                m,
                &bound,
                ll,
                self.projected
                    .as_ref()
                    .map(|l| (l, world, self.projected_srgb)),
                receives,
            );
            write_bones(&mut cb.writer, world, None);
            scene::write_static(&mut cb.writer, &fv);
            write_skin_flags(&mut cb.writer, m, &bound);
        }
        Ok(ShapeDraw {
            name: name.clone(),
            vs: program.vs_obj.clone(),
            ps: program.ps_obj.clone(),
            mesh: gpu_mesh,
            vs_cbs,
            ps_cbs,
            srvs,
            reads_depth: draw::reads_depth(&program.pair.ps.reflection),
            samplers: program
                .pair
                .ps
                .reflection
                .samplers
                .iter()
                .map(|s| s.1)
                .collect(),
            model: *world,
            bones: None,
            blend: m.blend(),
            pipe: if self.fixed_pipeline {
                Pipe::FIXED
            } else {
                pipe(m)
            },
            deferred: self.deferred_for(m),
            env_regs: env_regs(&program.pair.ps.reflection),
            skinned: m.skinned,
            bound,
            built: m.clone(),
            stale: true,
            fields,
            fv: kept,
        })
    }

    /// The program `m` needs: both stage keys over the shared expansion of `Lighting.hlsl`.
    fn wanted(&self, m: &MaterialState) -> Result<Wanted, String> {
        let mut pm = perm_material(m);
        pm.projected = self.projected.is_some() && projected_eligible(m);
        pm.projected_glint =
            pm.projected && self.projected.as_ref().is_some_and(|l| l.glint.is_some());
        let f: Vec<&str> = self.features.iter().map(String::as_str).collect();
        let deferred = self.deferred_for(m);
        let vs = defines(&pm, Stage::Vertex, &f, deferred);
        let mut ps = defines(&pm, Stage::Pixel, &f, deferred);
        let lighting = Path::new("Lighting.hlsl");
        // A debug view: the injected source for both stages (one extra VS compile per permutation, shared by the
        // five views) and SDC_DEBUG on the PS only. Without an anchor, Lit (no failure per shape).
        let debug = match self.debug.define() {
            Some(n) => self.sources.get_debug(lighting).ok().map(|s| (n, s)),
            None => None,
        };
        let src = match debug {
            Some((n, s)) => {
                ps.0.push(("SDC_DEBUG".into(), n.to_string()));
                if self.encode_srgb {
                    ps.0.push(("SDC_DEBUG_PRELINEAR".into(), "1".into()));
                }
                s
            }
            None => self.sources.get(lighting)?,
        };
        let key = ProgramKey::pair(
            &program_key(&src, "main", "vs_5_0", &vs.0),
            &program_key(&src, "main", "ps_5_0", &ps.0),
        );
        Ok(Wanted { key, src, vs, ps })
    }

    /// The program if it is at hand without compiling: device objects, a memoised result (made into device
    /// objects now), or a disk-cache hit for both stages (~1 ms). Otherwise `Waiting`.
    fn lookup(&mut self, w: &Wanted) -> Lookup {
        if let Some(p) = self.programs.get(&w.key) {
            return ready(p);
        }
        if !self.compiled.contains_key(&w.key) {
            let dir = &self.cache_dir;
            if let (Some(vs), Some(ps)) = (
                cached(&w.src, &w.vs, "vs_5_0", dir),
                cached(&w.src, &w.ps, "ps_5_0", dir),
            ) {
                self.compiled
                    .insert(w.key.clone(), Ok(Arc::new(CompiledPair { vs, ps })));
            }
        }
        match self.compiled.get(&w.key) {
            None => Lookup::Waiting,
            Some(Err(e)) => Lookup::Failed(e.clone()),
            Some(Ok(pair)) => {
                let built = create_program(&self.gpu, pair.clone()).map(Arc::new);
                // A refused object is asked for again: the program itself compiled.
                if built.is_ok() {
                    self.programs.insert(w.key.clone(), built.clone());
                }
                ready(&built)
            }
        }
    }

    fn fail(&mut self, id: ShapeId, error: String, compile: bool) {
        if let Some(s) = self.shapes.get_mut(&id) {
            s.status = ShapeStatus::Failed {
                error,
                showing_previous: s.draw.is_some(),
            };
            s.wanted = None;
            s.compile_failed = compile;
        }
    }

    /// Replaces shape `id`'s draw with one built for `m` on `p`, only on success (03 §1.3 `swap_program`):
    /// on error the old draw stays and the status becomes `Failed { showing_previous: true }`.
    fn swap(&mut self, id: ShapeId, p: &Program, m: &MaterialState, rep: &mut LoadReport) {
        let (name, mesh, world, bones) = match self.shapes.get(&id) {
            Some(s) => (
                s.name.clone(),
                s.mesh.clone(),
                s.stand.world,
                s.stand.bones.clone(),
            ),
            None => return,
        };
        match self.build_draw(&name, &mesh, &world, m, p, rep) {
            Ok(mut d) => {
                if bones.is_some() {
                    d.place(&world, bones, false);
                }
                if let Some(s) = self.shapes.get_mut(&id) {
                    s.draw = Some(d);
                    s.status = ShapeStatus::Drawing;
                    s.wanted = None;
                    s.compile_failed = false;
                }
            }
            Err(e) => self.fail(id, e, false),
        }
    }

    /// Starts building shape `id` for `m` (already stored as its material): swaps now when the program is at
    /// hand, else queues one job (deduplicated) and marks the shape `Pending`. The old draw, if any, stays.
    fn begin(
        &mut self,
        id: ShapeId,
        m: &MaterialState,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
        rep: &mut LoadReport,
    ) {
        self.resolve_textures(m, textures, rep);
        let wanted = match self.wanted(m) {
            Ok(w) => w,
            Err(e) => return self.fail(id, e, true),
        };
        match self.lookup(&wanted) {
            Lookup::Ready(p) => self.swap(id, &p, m, rep),
            Lookup::Failed(e) => self.fail(id, e, true),
            Lookup::Waiting => {
                if self.inflight.insert(wanted.key.clone()) {
                    self.jobs
                        .push(wanted.job(&self.cache_dir, &self.load_epoch));
                }
                if let Some(s) = self.shapes.get_mut(&id) {
                    s.status = ShapeStatus::Pending {
                        showing_previous: s.draw.is_some(),
                    };
                    s.wanted = Some(wanted);
                    s.compile_failed = false;
                }
            }
        }
    }

    /// Every effect built for the current features, as [`Renderer::begin`] does for a shape. Its textures are in
    /// `tex_cache` since the load.
    fn begin_effects(&mut self) {
        for i in 0..self.effects.len() {
            let wanted = match self.wanted_effect(&self.effects[i].parsed) {
                Ok(w) => w,
                Err(e) => {
                    self.effect_failed(i, &e);
                    continue;
                }
            };
            match self.lookup(&wanted) {
                Lookup::Ready(p) => self.swap_effect(i, &p),
                Lookup::Failed(e) => self.effect_failed(i, &e),
                Lookup::Waiting => {
                    if self.inflight.insert(wanted.key.clone()) {
                        self.jobs
                            .push(wanted.job(&self.cache_dir, &self.load_epoch));
                    }
                    self.effects[i].wanted = Some(wanted);
                }
            }
        }
    }

    /// How many effects draw (or would, were they switched on), and how many wait for their first or next program.
    /// [`Renderer::shapes`] doesn't list effects, so a host that waits for a load needs this too.
    pub fn effect_counts(&self) -> (usize, usize) {
        let waiting = self.effects.iter().filter(|e| e.wanted.is_some()).count();
        let all = self.effects.iter();
        let drawing = all.filter(|e| e.wanted.is_none() && e.draw.is_some());
        (drawing.count(), waiting)
    }

    /// The effect is left out and a note says why: the model is still worth seeing.
    fn effect_failed(&mut self, i: usize, why: &str) {
        let e = &mut self.effects[i];
        (e.draw, e.wanted) = (None, None);
        let name = nif::text::label(&e.parsed.name);
        self.late_warnings
            .push(format!("{name}: its effect is not drawn: {why}"));
    }

    fn wanted_effect(&self, e: &ParsedEffect) -> Result<Wanted, String> {
        let src = self.sources.get(Path::new(effect::SOURCE))?;
        let f: Vec<&str> = self.features.iter().map(String::as_str).collect();
        let vs = effect::defines(e, Stage::Vertex, &f);
        let ps = effect::defines(e, Stage::Pixel, &f);
        let key = ProgramKey::pair(
            &program_key(&src, "main", "vs_5_0", &vs.0),
            &program_key(&src, "main", "ps_5_0", &ps.0),
        );
        Ok(Wanted { key, src, vs, ps })
    }

    fn swap_effect(&mut self, i: usize, p: &Program) {
        let parsed = self.effects[i].parsed.clone();
        match self.build_effect(&parsed, p) {
            Ok(mut d) => {
                let e = &mut self.effects[i];
                if e.stand.bones.is_some() {
                    d.place(&e.stand.world, e.stand.bones.clone(), false);
                }
                e.draw = Some(d);
                e.wanted = None;
                if let Some(m) = &mut e.moving {
                    m.inputs.clone_from(&p.pair.vs.reflection.inputs);
                    m.drawn = None;
                }
            }
            Err(e) => self.effect_failed(i, &e),
        }
    }

    fn build_effect(&mut self, e: &ParsedEffect, p: &Program) -> Result<ShapeDraw, String> {
        let mut srvs = vec![];
        for (_, reg, kind) in &p.pair.ps.reflection.srvs {
            let v = self.effect_view(e, *reg, *kind)?;
            srvs.push((*reg, v));
        }
        let mesh = mesh::build(
            &self.gpu,
            &e.mesh,
            &p.pair.vs.reflection.inputs,
            &p.pair.vs.bytecode,
        )?;
        let mut d = ShapeDraw {
            name: e.name.clone(),
            vs: p.vs_obj.clone(),
            ps: p.ps_obj.clone(),
            mesh,
            vs_cbs: cbuffers(&self.gpu, &p.pair.vs.reflection)?,
            ps_cbs: cbuffers(&self.gpu, &p.pair.ps.reflection)?,
            srvs,
            reads_depth: false,
            samplers: p.pair.ps.reflection.samplers.iter().map(|s| s.1).collect(),
            model: e.world,
            bones: None,
            blend: e.state.blend(),
            pipe: material::pipe(&e.state),
            deferred: false,
            env_regs: vec![],
            skinned: e.state.skinned,
            bound: Bound::default(),
            built: e.state.clone(),
            stale: true,
            fields: p.fields.clone(),
            fv: None,
        };
        self.write_effect(&mut d, e);
        Ok(d)
    }

    /// What the effect's register reads: its texture, else one colour.
    fn effect_view(
        &mut self,
        e: &ParsedEffect,
        reg: u32,
        kind: SrvKind,
    ) -> Result<ID3D11ShaderResourceView, String> {
        let path = effect::texture(e, reg);
        let entry = self.tex_cache.get(path);
        let real = entry.and_then(TexEntry::current);
        if let Some(t) = real.filter(|t| t.kind == kind) {
            return Ok(t.srv.clone());
        }
        let missing = entry.is_some_and(|t| t.missing) || self.evicted_missing.contains(path);
        let fill = self.missing_fill.filter(|_| missing);
        self.default_srv(kind, fill.unwrap_or([255; 4]))
    }

    /// Points every effect that reads `path` at its texture as it is now.
    fn rebind_effects(&mut self, path: &str) -> Result<Vec<(ShapeId, u32)>, String> {
        let mut touched = vec![];
        if path.is_empty() {
            return Ok(touched);
        }
        for i in 0..self.effects.len() {
            let Some(mut d) = self.effects[i].draw.take() else {
                continue;
            };
            let e = self.effects[i].parsed.clone();
            let mut done = Ok(());
            for (reg, view) in &mut d.srvs {
                let kind = textures::view_kind(view).filter(|_| effect::texture(&e, *reg) == path);
                let Some(kind) = kind else { continue };
                match self.effect_view(&e, *reg, kind) {
                    Ok(v) => *view = v,
                    Err(why) => done = Err(why),
                }
                touched.push((e.id, *reg));
            }
            self.effects[i].draw = Some(d);
            done?;
        }
        Ok(touched)
    }

    /// Every constant of `d` that no frame writes.
    fn write_effect(&self, d: &mut ShapeDraw, e: &ParsedEffect) {
        let fv = cs_settings::feature_data(&self.settings, &d.fields, self.features_on, false);
        let ll = self.linear_lighting();
        let bones = d.bones.clone();
        for cb in d.vs_cbs.iter_mut().chain(&mut d.ps_cbs) {
            cb.writer.zero();
            scene::write_static(&mut cb.writer, &fv);
            effect::write(&mut cb.writer, e, ll);
            write_bones(&mut cb.writer, &d.model, bones.as_deref().map(|b| &b[..]));
            cb.dirty = true;
        }
        d.stale = true;
    }

    /// Hosts that run their own pool: the jobs queued by loads and edits since the last call.
    pub fn take_jobs(&mut self) -> Vec<CompileJob> {
        std::mem::take(&mut self.jobs)
    }

    /// Forgets a memoised failure that is not a property of the program (a worker panic, or no compiler message)
    /// so the next edit retries (Note IW). Called after the waiting shapes have read it; `pair` prefixes `vs: `,
    /// hence `contains`.
    fn forget_transient(&mut self, key: &ProgramKey) {
        if matches!(self.compiled.get(key), Some(Err(e)) if passing(e)) {
            self.compiled.remove(key);
        }
    }

    /// A finished job. Memoised under its key while the waiting shapes read it, then a worker panic or a compile with
    /// no compiler message is forgotten again (`forget_transient`); applied to every shape that waits for that key (a late
    /// result for a shape that moved on only warms the memo). True when a shape's draw or status changed (the
    /// host re-renders and refreshes its shape list).
    pub fn apply_compiled(&mut self, done: CompileDone) -> bool {
        let stale = !done.is_current();
        let CompileDone { key, result, .. } = done;
        // A replaced load's passing failure says nothing about the job this load queued for itself.
        if stale && matches!(&result, Err(e) if passing(e)) {
            return false;
        }
        self.inflight.remove(&key);
        self.compiled.insert(key.clone(), result);
        let waiting: Vec<ShapeId> = self
            .shapes
            .iter()
            .filter(|(_, s)| s.wanted.as_ref().is_some_and(|w| w.key == key))
            .map(|(id, _)| *id)
            .collect();
        for id in &waiting {
            let Some(w) = self.shapes.get_mut(id).and_then(|s| s.wanted.take()) else {
                continue;
            };
            let m = self.shapes[id].material.clone();
            match self.lookup(&w) {
                Lookup::Ready(p) => self.swap(*id, &p, &m, &mut LoadReport::default()),
                Lookup::Failed(e) => self.fail(*id, e, true),
                Lookup::Waiting => {
                    self.fail(*id, "the program is missing after its compile".into(), true)
                }
            }
        }
        let mut landed = false;
        for i in 0..self.effects.len() {
            if self.effects[i].wanted.as_ref().is_none_or(|w| w.key != key) {
                continue;
            }
            let Some(w) = self.effects[i].wanted.take() else {
                continue;
            };
            landed = true;
            match self.lookup(&w) {
                Lookup::Ready(p) => self.swap_effect(i, &p),
                Lookup::Failed(e) => self.effect_failed(i, &e),
                Lookup::Waiting => {
                    self.effect_failed(i, "the program is missing after its compile")
                }
            }
        }
        self.forget_transient(&key);
        if !waiting.is_empty() {
            self.sort_draw_order();
        }
        if !self.fields_checked && !self.any_pending() {
            let mut rep = LoadReport::default();
            self.warn_missing_fields(&mut rep);
            self.late_warnings.extend(rep.warnings);
            self.fields_checked = true;
        }
        landed || !waiting.is_empty()
    }

    /// Warnings the load report could not carry: the missing-field check runs once the load's last program lands.
    pub fn take_late_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.late_warnings)
    }

    fn any_pending(&self) -> bool {
        self.shapes
            .values()
            .any(|s| matches!(s.status, ShapeStatus::Pending { .. }))
    }

    /// Runs every queued job on this thread and applies it: the synchronous mode (tests, the Meshes view's
    /// `load`). A key the host's pool already took (in flight) is compiled here too, so no shape stays `Pending`.
    pub fn settle(&mut self) {
        loop {
            let mut jobs = self.take_jobs();
            if jobs.is_empty() {
                let mut seen = HashSet::new();
                jobs = self
                    .shapes
                    .values()
                    .filter_map(|s| s.wanted.as_ref())
                    .chain(self.effects.iter().filter_map(|e| e.wanted.as_ref()))
                    .filter(|w| seen.insert(w.key.clone()))
                    .map(|w| w.job(&self.cache_dir, &self.load_epoch))
                    .collect();
            }
            if jobs.is_empty() {
                break;
            }
            for j in jobs {
                self.apply_compiled(run_job(j));
            }
        }
    }

    /// Turns the pool-driven mode on or off (default off). On: `load_parsed`, `load_builtin` and
    /// `set_material` return with `Pending` shapes and jobs for `take_jobs`; off: they settle before returning.
    pub fn set_async_compile(&mut self, on: bool) {
        self.async_compile = on;
    }

    /// After a device loss: a fresh device (the caller makes it, WARP if need be) with the same shaders, cache
    /// dir, features, CS settings and toggle, sRGB mode and `compiled` results. Everything that lived on the old
    /// device is gone, including the loaded model: load it again, and every program comes from `compiled` with no compile.
    pub fn rebuild_device_on(&mut self, gpu: Gpu) -> Result<(), String> {
        let mut n = Renderer::build(gpu, self.source.clone(), self.cache_dir.clone())?;
        n.features = std::mem::take(&mut self.features);
        n.settings = std::mem::take(&mut self.settings);
        n.settings_rev = self.settings_rev;
        n.features_on = self.features_on;
        // Every draw and the composite die with the old device; the new renderer holds no kept values.
        n.clear_feature_values();
        n.encode_srgb = self.encode_srgb;
        n.async_compile = self.async_compile;
        n.load_variant = self.load_variant;
        #[cfg(feature = "test-hooks")]
        {
            n.reference_writer = self.reference_writer;
        }
        n.compiled = std::mem::take(&mut self.compiled);
        n.missing_fill = self.missing_fill;
        n.debug = self.debug;
        n.deferred = self.deferred;
        n.projected = self.projected.take();
        n.projected_srgb = self.projected_srgb;
        n.shadow_sizes = self.shadow_sizes;
        n.projected_missing = std::mem::take(&mut self.projected_missing);
        for (reg, bytes, _) in std::mem::take(&mut self.projected_tex) {
            match textures::load_dds(&n.gpu, &bytes) {
                Ok(t) => n.projected_tex.push((reg, bytes, t)),
                Err(e) => eprintln!("render3d: projected t{reg} dropped on the new device: {e}"),
            }
        }
        *self = n;
        Ok(())
    }

    /// Parses the NIF and loads it, then settles: `load_parsed` in sync mode whatever the renderer's mode.
    /// `textures` resolves a canonical texture path (`textures/…`, lower case, `/`) to DDS bytes.
    pub fn load(
        &mut self,
        nif_bytes: &[u8],
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> LoadReport {
        self.load_parsed_sync(&parse(nif_bytes), textures)
    }

    /// `load_parsed` in sync mode whatever the renderer's mode (`load` for an already parsed NIF).
    pub fn load_parsed_sync(
        &mut self,
        parsed: &ParsedNif,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> LoadReport {
        self.load_inner(parsed, textures, true, false)
    }

    /// Replaces the loaded model with `parsed`: geometry and textures now, one program per distinct
    /// permutation. A program that is at hand (in memory or a disk-cache hit) is applied now; the others are
    /// queued (`take_jobs`) and their shapes are `Pending` with no draw. In sync mode (the default) the queue
    /// is run before returning, so no shape is `Pending` and `LoadReport::compile_errors` is filled.
    pub fn load_parsed(
        &mut self,
        parsed: &ParsedNif,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> LoadReport {
        self.load_inner(parsed, textures, !self.async_compile, false)
    }

    fn load_inner(
        &mut self,
        parsed: &ParsedNif,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
        sync: bool,
        fixed: bool,
    ) -> LoadReport {
        // Jobs of the replaced load: the unsent ones go, the pool drops the sent ones (a running one only warms
        // the memo). Clearing `inflight` lets this load queue what it needs again.
        self.load_epoch.fetch_add(1, Ordering::Relaxed);
        self.jobs.clear();
        self.inflight.clear();
        self.shapes.clear();
        self.draw_order.clear();
        self.effects.clear();
        self.solids = (parsed.collision.iter())
            .filter_map(collision::Solid::new)
            .collect();
        self.centres.clear();
        self.tex_cache.clear();
        self.skin_files.clear();
        self.evicted_missing.clear();
        self.bounds = None;
        self.scene_bounds = None;
        self.rest_bounds = None;
        self.moved = false;
        self.scene_shapes = None;
        self.fields_checked = true;
        self.late_warnings.clear();
        self.fixed_pipeline = fixed;
        self.head_part = parsed.head_part;
        let mut rep = LoadReport {
            le_mesh: parsed.le_mesh,
            collision: self.solids.len(),
            errors: parsed.errors.clone(),
            warnings: parsed.warnings.clone(),
            ..LoadReport::default()
        };
        if parsed.le_mesh {
            return rep;
        }
        let too_far = |name: &str| {
            format!(
                "{}: not drawn, its transform puts it too far away",
                nif::text::label(name)
            )
        };
        for s in &parsed.shapes {
            // One such shape would leave the camera no place to stand, and so draw none.
            if !s.mesh.positions.is_empty() && effect::sphere(&s.mesh, &s.world, None).is_none() {
                rep.warnings.push(too_far(&s.name));
                continue;
            }
            let hidden = !s.material.drawn();
            self.shapes.insert(
                s.id,
                ShapeState {
                    name: s.name.clone(),
                    mesh: s.mesh.clone(),
                    stand: Stand::at(s.world),
                    material: s.material.clone(),
                    draw: None,
                    status: if hidden {
                        ShapeStatus::Hidden
                    } else {
                        ShapeStatus::Pending {
                            showing_previous: false,
                        }
                    },
                    wanted: None,
                    compile_failed: false,
                },
            );
            if !hidden {
                self.begin(s.id, &s.material, textures, &mut rep);
            }
        }
        for e in &parsed.effects {
            let Some(sphere) = effect::sphere(&e.mesh, &e.world, None) else {
                rep.warnings.push(too_far(&e.name));
                continue;
            };
            for path in [&e.effect.source, &e.effect.greyscale] {
                if !path.norm.is_empty() {
                    self.texture(&path.norm, false, true, textures, &mut rep);
                }
            }
            self.effects.push(EffectState {
                parsed: e.clone(),
                stand: Stand::at(e.world),
                sphere,
                draw: None,
                wanted: None,
                moving: e.particles.as_ref().map(|s| Moving {
                    system: s.clone(),
                    sim: particles::Sim::new(s),
                    inputs: vec![],
                    drawn: None,
                }),
            });
        }
        if !self.effects.is_empty() {
            let lit = parsed.shapes.iter();
            let lit = lit.map(|s| (s.id, &s.mesh, &s.world));
            let fx = parsed.effects.iter();
            let fx = fx.map(|e| (e.id, &e.mesh, &e.world));
            self.centres = lit
                .chain(fx)
                .filter_map(|(id, m, w)| Some((id, effect::sort_centre(m, w, None)?)))
                .collect();
        }
        self.begin_effects();
        if sync {
            self.settle();
        }
        rep.warnings.append(&mut self.late_warnings);
        for s in self.shapes.values() {
            if let ShapeStatus::Failed { error, .. } = &s.status {
                let line = format!("{}: {error}", nif::text::label(&s.name));
                if s.compile_failed {
                    rep.compile_errors.push(line);
                } else {
                    rep.errors.push(line);
                }
            }
        }
        // Effects don't count for the framing: a wide haze would make the model small. Alone, they are the model.
        // Hidden shapes come last: an edit can show one, and the camera needs a place for it.
        let shown = self.compute_bounds(true, |_, s| s.status != ShapeStatus::Hidden);
        let effects = || {
            let all = self.effects.iter().map(|e| e.sphere);
            all.max_by(|a, b| a.1.total_cmp(&b.1))
        };
        let shown = shown.map(|b| b.0).or_else(effects);
        self.bounds = (shown.or_else(|| self.compute_bounds(true, |_, _| true).map(|b| b.0)))
            .or_else(|| self.collision_bounds());
        // The check needs every shape's program: with some still pending, the last landing runs it (`apply_compiled`).
        if self.any_pending() {
            self.fields_checked = false;
        } else {
            self.warn_missing_fields(&mut rep);
        }
        self.sort_draw_order();
        rep.pending = self
            .shapes
            .values()
            .filter(|s| matches!(s.status, ShapeStatus::Pending { .. }))
            .count();
        rep.shapes = rep.pending
            + self
                .shapes
                .values()
                .filter(|s| s.status == ShapeStatus::Drawing)
                .count();
        let (drawing, waiting) = self.effect_counts();
        rep.pending += waiting;
        rep.shapes += drawing + waiting;
        rep
    }

    /// Replaces the loaded model with one built-in shape: `ShapeId(0)`, named after the shape. The
    /// geometry-bound fields are forced to match the mesh (no bones, no vertex colours).
    pub fn load_builtin(
        &mut self,
        b: Builtin,
        m: MaterialState,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> LoadReport {
        let mut material = m;
        material.skinned = false;
        material.has_vertex_colors = false;
        let mesh = builtin_mesh(b);
        let parsed = ParsedNif {
            shapes: vec![ParsedShape {
                id: ShapeId(0),
                name: format!("{b:?}").into(),
                world: mesh.transform,
                mesh: Arc::new(mesh),
                material,
            }],
            ..ParsedNif::default()
        };
        self.load_inner(&parsed, textures, !self.async_compile, true)
    }

    /// Every loaded shape in id order, with the material last loaded or set and its status.
    pub fn shapes(&self) -> Vec<ShapeInfo> {
        self.shapes
            .iter()
            .map(|(id, s)| ShapeInfo {
                id: *id,
                name: s.name.clone(),
                material: s.material.clone(),
                status: s.status.clone(),
            })
            .collect()
    }

    /// Replaces shape `id`'s material and applies it the cheapest way [`classify`] allows (03 §1.3):
    /// - `Cbuffer`: every cbuffer of the draw back to zero, then the material; on the next frame, no compile;
    /// - `Textures`: the slots resolved again through `textures` and rebound, then the `Cbuffer` path (the PBR
    ///   flags and `EnvmapData.y` depend on what is bound);
    /// - `Permutation`: the new program at hand is swapped in now; otherwise a job is queued (`take_jobs`) and
    ///   the shape is `Pending { showing_previous: true }`. The old draw keeps drawing, with its old
    ///   constants, until the program lands. In sync mode the queue is run before returning.
    ///
    /// A shape that is not `Drawing` (pending, failed, hidden) is always rebuilt. On any build error the
    /// previous draw stays on screen and the status is `Failed { showing_previous: true }`; the result is still
    /// `Ok(kind)`. A hidden material stops drawing the shape and keeps its draw for later. Slot paths the
    /// resolver did not return before are asked for again (bytes that did not decode are not). `Err` only for an id that is not loaded.
    ///
    /// `m.skin_preview` is ignored: the shape keeps the one [`Renderer::set_skin_preview`] set (Note GN).
    pub fn set_material(
        &mut self,
        id: ShapeId,
        mut m: MaterialState,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<EditKind, String> {
        if let Some(s) = self.shapes.get(&id) {
            m.skin_preview.clone_from(&s.material.skin_preview);
        }
        self.apply_material(id, m, textures)
    }

    /// The Meshes view's Advanced Skin card (Note GN): shape `id`'s preview-only RFAOS / wetness picks and wetness,
    /// applied like a [`Renderer::set_material`] edit (a pick → `Textures`; wetness on/off → `Permutation`, or
    /// `Textures` with the CS features off; a slider move → `Cbuffer`). It lasts until the next load. A non-skin shape
    /// ignores it. Picks are resolved through `textures`; one it lacks is a missing texture.
    pub fn set_skin_preview(
        &mut self,
        id: ShapeId,
        p: SkinPreview,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<EditKind, String> {
        let mut m = self
            .shapes
            .get(&id)
            .ok_or_else(|| format!("no shape with id {} is loaded", id.0))?
            .material
            .clone();
        m.set_skin(p);
        self.apply_material(id, m, textures)
    }

    fn apply_material(
        &mut self,
        id: ShapeId,
        m: MaterialState,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<EditKind, String> {
        let (kind, rebuild) = {
            let state = self
                .shapes
                .get(&id)
                .ok_or_else(|| format!("no shape with id {} is loaded", id.0))?;
            let features: Vec<&str> = self.features.iter().map(String::as_str).collect();
            let kind = classify(
                &state.material,
                &m,
                &features,
                self.deferred && !self.fixed_pipeline,
            );
            // `classify` cannot see the layer: an edit that makes it apply or stop applying (type 0 ↔ 14, SLSF2.24)
            // changes PROJECTED_UV without any other define, and type 0 ↔ 7 PBR_MATO.
            let kind = if self.projected.is_some()
                && kind != EditKind::Same
                && [&state.material, &m]
                    .map(|m| {
                        let on = projected_eligible(m);
                        (
                            on,
                            on && !m.is_pbr() && material::projected_pbr_type(m.shader_type),
                        )
                    })
                    .windows(2)
                    .any(|w| w[0] != w[1])
            {
                EditKind::Permutation
            } else {
                kind
            };
            let rebuild = state.draw.is_none()
                || state.status != ShapeStatus::Drawing
                || kind == EditKind::Permutation;
            (kind, rebuild)
        };
        if !m.drawn() {
            if let Some(state) = self.shapes.get_mut(&id) {
                state.material = m;
                state.status = ShapeStatus::Hidden;
                // A program still compiling for it is memoised when it lands, not applied.
                state.wanted = None;
                // Not updated while hidden: whatever returns it to the draw order must rewrite its fields.
                if let Some(d) = state.draw.as_mut() {
                    d.stale = true;
                }
            }
            self.sort_draw_order();
            return Ok(kind);
        }
        if kind == EditKind::Same && !rebuild {
            return Ok(kind);
        }
        let evicted = &mut self.evicted_missing;
        // Only missing entries are asked again; a decode error stays (begin_all never asks, so it would turn missing).
        self.tex_cache.retain(|p, e| {
            let evict = e.missing && !e.any();
            if evict {
                evicted.insert(p.clone());
            }
            !evict
        });
        let mut scratch = LoadReport::default();
        let mut resort = true;
        if rebuild {
            if let Some(s) = self.shapes.get_mut(&id) {
                s.material = m.clone();
            }
            self.begin(id, &m, textures, &mut scratch);
        } else {
            let blend = |r: &Renderer| {
                r.shapes
                    .get(&id)
                    .and_then(|s| s.draw.as_ref())
                    .map(|d| d.blend)
            };
            let was = blend(self);
            let outcome = self.apply_in_place(id, kind, &m, textures, &mut scratch);
            // The shape was Drawing with a draw and is not hidden: a successful in-place edit leaves it in the
            // order, so only a move to the other blend bucket changes it. A failed one keeps the full path.
            resort = outcome.is_err() || blend(self) != was;
            if let Some(state) = self.shapes.get_mut(&id) {
                state.status = match outcome {
                    Ok(()) => ShapeStatus::Drawing,
                    Err(error) => ShapeStatus::Failed {
                        error,
                        showing_previous: state.draw.is_some(),
                    },
                };
                state.material = m;
            }
        }
        if resort {
            self.sort_draw_order();
        }
        if !self.async_compile {
            self.settle();
        }
        Ok(kind)
    }

    /// A `Cbuffer` or `Textures` edit on the shape's existing draw (same permutation, so the program is at
    /// hand).
    fn apply_in_place(
        &mut self,
        id: ShapeId,
        kind: EditKind,
        m: &MaterialState,
        textures: &dyn Fn(&str) -> Option<Vec<u8>>,
        rep: &mut LoadReport,
    ) -> Result<(), String> {
        if kind == EditKind::Textures {
            self.resolve_textures(m, textures, rep);
            let name = self.shapes[&id].name.clone();
            let w = self.wanted(m)?;
            let program = match self.lookup(&w) {
                Lookup::Ready(p) => p,
                Lookup::Failed(e) => return Err(e),
                // Sync mode (no pool) compiles inline, as the old `program()` did.
                Lookup::Waiting if !self.async_compile => {
                    let d = run_job(w.job(&self.cache_dir, &self.load_epoch));
                    self.compiled.insert(d.key.clone(), d.result);
                    let looked = self.lookup(&w);
                    self.forget_transient(&d.key);
                    match looked {
                        Lookup::Ready(p) => p,
                        Lookup::Failed(e) => return Err(e),
                        Lookup::Waiting => return Err("the program is not compiled".into()),
                    }
                }
                Lookup::Waiting => return Err("the program is not compiled".into()),
            };
            let (srvs, bound) = self.bind_textures(&name, &program, m, rep)?;
            let d = self
                .shapes
                .get_mut(&id)
                .and_then(|s| s.draw.as_mut())
                .ok_or("no draw")?;
            d.srvs = srvs;
            d.built = m.clone();
            d.bound = bound;
            // Rebound textures clear this draw's kept values (a clearing event of `FeatureCache`, even though
            // `feature_data` reads no texture): they are built again below.
            d.fv = None;
            counters::bump(counters::Counter::FeatureCacheClears);
        }
        let ll = self.linear_lighting();
        let fixed = self.fixed_pipeline;
        let d = self
            .shapes
            .get_mut(&id)
            .and_then(|s| s.draw.as_mut())
            .ok_or("no draw")?;
        let fv = values_for(
            &mut d.fv,
            &self.settings,
            self.settings_rev,
            self.features_on,
            is_head(m, self.head_part),
            &d.fields,
            skin_parameters(&self.skin_files, m, &d.bound),
        );
        d.rewrite_material(
            m,
            ll,
            &fv,
            fixed,
            self.projected.as_ref().map(|l| (l, self.projected_srgb)),
            self.shadows,
        );
        Ok(())
    }

    /// Which variant the resolver's bytes count as for the loads that follow (default `Source`). The set preview
    /// sets it to its current mode before a scene push, so the loaded textures are that mode's copy and the other
    /// mode's can be swapped in beside it.
    pub fn set_load_variant(&mut self, v: Variant) {
        self.load_variant = v;
    }

    /// Hot-swaps one texture (03 §2): a new immutable texture + SRV from `dds` is stored as variant `v` of `path`
    /// (empty `dds`: that copy is dropped). A variant that is the entry's only texture becomes the active one; a
    /// dropped active copy falls back to the other. When the bound texture changes, every shape still drawing (not hidden)
    /// that reads `path` gets the new view, and its material is written again where the set of real textures changed
    /// (`PBRFlags` HasEmissive/…, `EnvmapData.y`). No mesh, shader or cbuffer layout is touched.
    ///
    /// Returns the `(shape, register)` pairs rebound. `Err`, with nothing stored or changed, for a DDS that does
    /// not decode or a texture of another kind than a register reads (a cube into a 2D slot).
    pub fn replace_texture(
        &mut self,
        path: &str,
        dds: &[u8],
        v: Variant,
    ) -> Result<Vec<(ShapeId, u32)>, String> {
        let fresh = if dds.is_empty() {
            None
        } else {
            Some(textures::load_dds(&self.gpu, dds).map_err(|e| with_context(path, e))?)
        };
        let mut entry = self
            .tex_cache
            .get(path)
            .cloned()
            .unwrap_or_else(|| TexEntry {
                missing: self.evicted_missing.contains(path),
                ..TexEntry::default()
            });
        let was = entry.active;
        let dropped = fresh.is_none();
        *entry.slot_mut(v) = fresh;
        if !dropped && entry.slot(v.other()).is_none() {
            entry.active = v;
        } else if dropped && entry.active == v {
            entry.active = v.other();
        }
        if entry.active == v || entry.active != was {
            self.rebind(path, entry)
        } else {
            self.tex_cache.insert(path.to_string(), entry);
            Ok(vec![])
        }
    }

    /// Makes variant `v` of `path` the bound one (the A/B flip): a new view per bound register, no upload, no
    /// decode. False when `v` is already active, `path` has no `v` copy, no `Drawing` shape reads `path`, or the
    /// copy's kind does not fit (then nothing changes).
    pub fn set_texture_variant(&mut self, path: &str, v: Variant) -> bool {
        let Some(mut entry) = self.tex_cache.get(path).cloned() else {
            return false;
        };
        if entry.active == v || entry.slot(v).is_none() {
            return false;
        }
        entry.active = v;
        self.rebind(path, entry)
            .is_ok_and(|touched| !touched.is_empty())
    }

    /// `(shape, register, kind)` for every register a visible shape with a draw reads `path` through (the same slot →
    /// register rule as the load). Hidden shapes are left alone (their next build reads the entry). A pending or failed shape
    /// still draws its previous `ShapeDraw`, so it is rebound too, but its cbuffers are kept (its `material` is the
    /// newer, unapplied one).
    fn texture_targets(&self, path: &str) -> Vec<(ShapeId, u32, SrvKind)> {
        let mut out: Vec<(ShapeId, u32, SrvKind)> = vec![];
        for (id, s) in &self.shapes {
            let Some(d) = s.draw.as_ref().filter(|_| s.status != ShapeStatus::Hidden) else {
                continue;
            };
            let m = &d.built;
            let msn = m.slsf1 & (1 << 12) != 0;
            for (slot, p) in m.slots.iter().enumerate() {
                if p.norm != path {
                    continue;
                }
                let Some(reg) = textures::register_for_slot(m.shader_type, m.is_pbr(), msn, slot)
                else {
                    continue;
                };
                let Some(view) = d.srvs.iter().find(|(r, _)| *r == reg).map(|(_, v)| v) else {
                    continue;
                };
                let Some(kind) = textures::view_kind(view) else {
                    continue;
                };
                if !out.iter().any(|(i, r, _)| i == id && *r == reg) {
                    out.push((*id, reg, kind));
                }
            }
        }
        out
    }

    /// Stores `entry` for `path` and points every draw that reads it at the entry's active texture (a 1×1 default
    /// when it has none). All kinds are checked before anything changes.
    fn rebind(&mut self, path: &str, entry: TexEntry) -> Result<Vec<(ShapeId, u32)>, String> {
        for e in self.effects.iter().filter(|_| !path.is_empty()) {
            for (reg, view) in e.draw.iter().flat_map(|d| &d.srvs) {
                let kind = textures::view_kind(view);
                let (Some(t), Some(kind)) = (entry.current(), kind) else {
                    continue;
                };
                if effect::texture(&e.parsed, *reg) == path && t.kind != kind {
                    let name = nif::text::label(&e.parsed.name);
                    let is = t.kind;
                    return Err(format!(
                        "{path} is a {is:?} texture but {name} reads t{reg} as {kind:?}"
                    ));
                }
            }
        }
        let mut plan = vec![];
        for (id, reg, kind) in self.texture_targets(path) {
            let (shader_type, pbr, name) = {
                let s = &self.shapes[&id];
                let b = s.draw.as_ref().map_or(&s.material, |d| &d.built);
                (b.shader_type, b.is_pbr(), s.name.clone())
            };
            let real = match entry.current() {
                Some(t) if t.kind != kind => {
                    return Err(format!(
                        "{path} is a {:?} texture but {} reads t{reg} as {kind:?}",
                        t.kind,
                        nif::text::label(&name)
                    ))
                }
                Some(t) => Some(t.srv.clone()),
                None => None,
            };
            let srv = match &real {
                Some(v) => v.clone(),
                None => {
                    let rgba = match self.missing_fill {
                        Some(fill) if entry.missing && colour_register(reg, kind) => fill,
                        _ => textures::default_for(reg, shader_type, pbr),
                    };
                    self.default_srv(kind, rgba)?
                }
            };
            plan.push((id, reg, srv, real.is_some()));
        }
        self.tex_cache.insert(path.to_string(), entry);
        let ll = self.linear_lighting();
        let fixed = self.fixed_pipeline;
        let mut touched = vec![];
        for (id, reg, srv, real) in plan {
            let Some(s) = self.shapes.get_mut(&id) else {
                continue;
            };
            let material = s.material.clone();
            let applied = s.status == ShapeStatus::Drawing;
            let Some(d) = s.draw.as_mut() else {
                continue;
            };
            if let Some(slot) = d.srvs.iter_mut().find(|(r, _)| *r == reg) {
                slot.1 = srv;
            }
            let was = d.bound.regs.contains(&reg);
            if real {
                d.bound.regs.insert(reg);
            } else {
                d.bound.regs.remove(&reg);
            }
            // A rebind clears this draw's kept values (a clearing event of `FeatureCache`), whether or not they come
            // out equal.
            d.fv = None;
            counters::bump(counters::Counter::FeatureCacheClears);
            if was != real && applied {
                let fv = values_for(
                    &mut d.fv,
                    &self.settings,
                    self.settings_rev,
                    self.features_on,
                    is_head(&material, self.head_part),
                    &d.fields,
                    skin_parameters(&self.skin_files, &material, &d.bound),
                );
                d.rewrite_material(
                    &material,
                    ll,
                    &fv,
                    fixed,
                    self.projected.as_ref().map(|l| (l, self.projected_srgb)),
                    self.shadows,
                );
            }
            touched.push((id, reg));
        }
        touched.extend(self.rebind_effects(path)?);
        Ok(touched)
    }

    /// Diagnostic hook: the PS defines the shape's material compiles with, the PS reflection of that program (if it
    /// is at hand), and the shape's draw as (register, DXGI format of the bound view) pairs.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn draw_diag(&mut self, id: ShapeId) -> Option<DrawDiag> {
        let m = self.shapes.get(&id)?.material.clone();
        let w = self.wanted(&m).ok()?;
        let reflection = match self.programs.get(&w.key) {
            Some(Ok(p)) => Some(p.pair.ps.reflection.clone()),
            _ => None,
        };
        let srvs = self.shapes[&id].draw.as_ref().map_or(vec![], |d| {
            d.srvs
                .iter()
                .map(|(r, v)| {
                    let mut desc = Default::default();
                    // SAFETY: `desc` is a live local the call fills in; `v` is a live view.
                    unsafe { v.GetDesc(&mut desc) };
                    (*r, desc.Format.0)
                })
                .collect()
        });
        Some((w.ps.0, reflection, srvs))
    }

    /// Test hook: the floats of `var` as written in the shape's pixel-stage cbuffers (`None` without a draw or when
    /// the PS does not reflect `var`).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn draw_cb_floats(&self, id: ShapeId, var: &str) -> Option<Vec<f32>> {
        cb_floats(&self.shapes.get(&id)?.draw.as_ref()?.ps_cbs, var)
    }

    /// Test hook: [`Renderer::draw_cb_floats`] over the shape's vertex-stage cbuffers (v2 D6c).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn draw_vs_cb_floats(&self, id: ShapeId, var: &str) -> Option<Vec<f32>> {
        cb_floats(&self.shapes.get(&id)?.draw.as_ref()?.vs_cbs, var)
    }

    /// Test hook: every cbuffer of the shape's draw as last written, whole: (stage, slot, bytes), the vertex stage
    /// first. `None`: the shape has no draw.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn draw_cb_bytes(&self, id: ShapeId) -> Option<Vec<(&'static str, u32, Vec<u8>)>> {
        let d = self.shapes.get(&id)?.draw.as_ref()?;
        let stage = |tag, cbs: &[draw::Cb]| {
            cbs.iter()
                .map(|c| (tag, c.slot, c.writer.bytes().to_vec()))
                .collect::<Vec<_>>()
        };
        Some([stage("vs", &d.vs_cbs), stage("ps", &d.ps_cbs)].concat())
    }

    /// Test hook: the composite's cbuffers as last written, whole: (slot, bytes). `None`: no composite.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn composite_cb_bytes(&self) -> Option<Vec<(u32, Vec<u8>)>> {
        let c = self.composite.as_ref()?;
        Some(
            c.cbs
                .iter()
                .map(|c| (c.slot, c.writer.bytes().to_vec()))
                .collect(),
        )
    }

    /// The blend, cull and depth state the shape's current draw uses (`None`: no draw yet).
    #[cfg(feature = "test-hooks")]
    pub fn pipe_of(&self, id: ShapeId) -> Option<Pipe> {
        self.shapes.get(&id)?.draw.as_ref().map(|d| d.pipe)
    }

    /// Test hook: the COM pointer of the shape's index buffer. A hot-swap must leave it alone (no mesh reload).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn draw_identity(&self, id: ShapeId) -> Option<usize> {
        use windows::core::Interface;
        self.shapes
            .get(&id)?
            .draw
            .as_ref()
            .map(|d| d.mesh.index.as_raw() as usize)
    }

    /// Test hook: the `(kind, rgba)` of the 1×1 default bound at `reg` of the shape's draw; `None` when a real
    /// texture (or an override) is bound there, or there is no draw.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn draw_default_at(&self, id: ShapeId, reg: u32) -> Option<(SrvKind, [u8; 4])> {
        use windows::core::Interface;
        let d = self.shapes.get(&id)?.draw.as_ref()?;
        let bound = d.srvs.iter().find(|(r, _)| *r == reg)?.1.as_raw();
        self.defaults
            .iter()
            .find(|(_, v)| v.as_raw() == bound)
            .map(|(k, _)| *k)
    }

    /// Test hook: (filter, anisotropy, U addressing) of the pixel stage's sampler at `slot`, as the last draw left it.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn ps_sampler(&self, slot: u32) -> Option<(i32, u32, i32)> {
        let mut s = [None];
        // SAFETY: one out-slot for one sampler; `d` is a live local the call fills in.
        unsafe {
            self.gpu.ctx.PSGetSamplers(slot, Some(&mut s));
            let mut d = D3D11_SAMPLER_DESC::default();
            s[0].as_ref()?.GetDesc(&mut d);
            Some((d.Filter.0, d.MaxAnisotropy, d.AddressU.0))
        }
    }

    /// Test hook: the registers the shape's draw counts as real textures (`Bound`), sorted.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn draw_bound(&self, id: ShapeId) -> Option<Vec<u32>> {
        let d = self.shapes.get(&id)?.draw.as_ref()?;
        let mut v: Vec<u32> = d.bound.regs.iter().copied().collect();
        v.sort_unstable();
        Some(v)
    }

    /// Test hook: RT `rt` of the last frame's target, whole, as f32 RGBA ([`Target::read_f32`]). Err without a frame
    /// or for an RT the target does not have (1-7 on a forward target).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn read_mrt(&self, rt: usize) -> Result<Vec<f32>, String> {
        let t = self.target.as_ref().ok_or("no frame rendered")?;
        t.read_f32(&self.gpu, rt, [0, 0, t.width, t.height])
    }

    /// Test hook: the current target through the CPU conversion that [`Renderer::render`]'s bytes must equal
    /// (Note IF1).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn read_display_cpu(&self) -> Result<Vec<u8>, String> {
        let t = self.target.as_ref().ok_or("no frame rendered")?;
        t.readback_display_cpu(&self.gpu, self.encode_srgb)
    }

    /// Drops the current target (render's recreation branch). The context holds references to bound
    /// views, so they are unbound first: otherwise the old textures outlive this drop while the new ones are made.
    /// `render` leaves only the target's RTVs and DSV bound (it unbinds the t17 depth copy), and rebinds them every
    /// frame.
    fn release_target(&mut self) {
        // The composite binds the target's SRVs and UAV to the CS stage (and unbinds them); null them here too.
        let srvs: [Option<ID3D11ShaderResourceView>; 20] = Default::default();
        let uavs: [Option<windows::Win32::Graphics::Direct3D11::ID3D11UnorderedAccessView>; 8] =
            Default::default();
        // SAFETY: plain context calls; the arrays are live locals of the length passed.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
            // An error-path `?` in render skips its end-of-frame t17, t14 and t3 unbinds.
            self.gpu
                .ctx
                .PSSetShaderResources(effect::DEPTH_REGISTER, Some(&[None]));
            self.gpu
                .ctx
                .PSSetShaderResources(draw::DEPTH_TEXTURE, Some(&[None]));
            self.gpu
                .ctx
                .PSSetShaderResources(shadow::MASK_REGISTER, Some(&[None]));
            self.gpu.ctx.CSSetShaderResources(0, Some(&srvs));
            self.gpu
                .ctx
                .CSSetUnorderedAccessViews(0, 8, Some(uavs.as_ptr()), None);
        }
        self.target = None;
    }

    /// Test hook: [`Renderer::release_target`] on its own.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn drop_target(&mut self) {
        self.release_target();
    }

    /// Test hook: views bound to the compute stage (SRVs 0..20 + UAVs 0..8).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn bound_cs_views(&self) -> usize {
        let mut srvs: [Option<ID3D11ShaderResourceView>; 20] = Default::default();
        let mut uavs: [Option<windows::Win32::Graphics::Direct3D11::ID3D11UnorderedAccessView>; 8] =
            Default::default();
        // SAFETY: the out-arrays are live locals; the views they receive are released on drop.
        unsafe {
            self.gpu.ctx.CSGetShaderResources(0, Some(&mut srvs));
            self.gpu.ctx.CSGetUnorderedAccessViews(0, Some(&mut uavs));
        }
        srvs.iter().filter(|v| v.is_some()).count() + uavs.iter().filter(|v| v.is_some()).count()
    }

    /// Test hook: how many render target views the immediate context has bound.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn bound_rtvs(&self) -> usize {
        let mut rtvs: [Option<windows::Win32::Graphics::Direct3D11::ID3D11RenderTargetView>; 8] =
            Default::default();
        // SAFETY: the out-array is a live local; the views it receives are released on drop.
        unsafe { self.gpu.ctx.OMGetRenderTargets(Some(&mut rtvs), None) };
        rtvs.iter().filter(|v| v.is_some()).count()
    }

    /// Test hook: (width, height) of every texture of the current target: depth, colour, RT1-7, then the main UAV's
    /// resource.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn target_dims(&self) -> Vec<(u32, u32)> {
        use windows::core::Interface;
        use windows::Win32::Graphics::Direct3D11::{ID3D11Texture2D, D3D11_TEXTURE2D_DESC};
        let dims = |t: &ID3D11Texture2D| {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: `d` is a live local the call fills in; `t` is a live texture.
            unsafe { t.GetDesc(&mut d) };
            (d.Width, d.Height)
        };
        let Some(t) = self.target.as_ref() else {
            return vec![];
        };
        let mut out = vec![dims(&t.depth), dims(&t.color)];
        out.extend(t.mrt.iter().skip(1).map(|m| dims(&m.0)));
        if let Some(u) = &t.main_uav {
            // SAFETY: plain COM getter on a live view.
            let res = unsafe { u.GetResource() };
            if let Ok(tex) = res.and_then(|r| r.cast::<ID3D11Texture2D>()) {
                out.push(dims(&tex));
            }
        }
        out
    }

    /// The bounding sphere (box centre, farthest vertex) and the lowest vertex's world Z of the shapes that hold a draw
    /// or wait for their first program, of those `keep` passes: where they were loaded (`rest`), or where they are.
    fn compute_bounds(
        &self,
        rest: bool,
        keep: impl Fn(ShapeId, &ShapeState) -> bool,
    ) -> Option<(([f32; 3], f32), f32)> {
        let kept = || {
            let takes_part = self.shapes.iter().filter(|(_, s)| {
                let waits = matches!(s.status, ShapeStatus::Pending { .. } | ShapeStatus::Hidden);
                s.draw.is_some() || waits
            });
            takes_part.filter(|(id, s)| keep(**id, s))
        };
        let points = kept().flat_map(|(_, s)| {
            let (world, bones) = match rest {
                true => (&s.stand.rest, None),
                false => (&s.stand.world, s.stand.bones()),
            };
            effect::points(&s.mesh, world, bones)
        });
        counters::bump(counters::Counter::BoundsTaken);
        match !rest && kept().any(|(_, s)| s.stand.bones.is_some()) {
            true => {
                counters::bump(counters::Counter::BoundsBuffered);
                effect::around_once(points, &mut self.bent.borrow_mut())
            }
            false => effect::around(points),
        }
    }

    /// The bounds of the shapes that draw, where they are now.
    fn moved_bounds(&self) -> Option<(([f32; 3], f32), f32)> {
        self.compute_bounds(false, |_, s| {
            s.status != ShapeStatus::Hidden && !s.stand.hidden
        })
    }

    /// Puts loaded shapes, effects and collision elsewhere, hides them or bends their skins, until the next call or load (Note
    /// KU). Those that `places` doesn't name stand where they were loaded. The camera and the floor stay.
    pub fn set_places(&mut self, places: &[Place]) {
        let by: HashMap<ShapeId, &Place> = places.iter().map(|p| (p.id, p)).collect();
        let was = std::mem::replace(&mut self.moved, !places.is_empty());
        if !was && !self.moved {
            return;
        }
        let layer = self.projected.is_some();
        let mut hidden = false;
        let mut shapes_moved = was != self.moved;
        for (id, s) in &mut self.shapes {
            hidden |= s.stand.hidden;
            if !s.stand.take(by.get(id).copied()) {
                continue;
            }
            shapes_moved = true;
            hidden |= s.stand.hidden;
            if let Some(d) = s.draw.as_mut() {
                let up = layer && projected_eligible(&d.built);
                d.place(&s.stand.world, s.stand.bones.clone(), up);
            }
            if let Some(c) = self.centres.get_mut(id) {
                *c = effect::sort_centre(&s.mesh, &s.stand.world, s.stand.bones()).unwrap_or(*c);
            }
        }
        for s in &mut self.solids {
            s.place(by.get(&s.id).map(|p| &p.world));
        }
        for e in &mut self.effects {
            if !e.stand.take(by.get(&e.parsed.id).copied()) {
                continue;
            }
            e.parsed.world = e.stand.world;
            if let Some(d) = e.draw.as_mut() {
                d.place(&e.stand.world, e.stand.bones.clone(), false);
            }
            if let Some(m) = e.moving.as_mut() {
                m.drawn = None;
            }
            let (mesh, bones) = (&e.parsed.mesh, e.stand.bones());
            match effect::sphere(mesh, &e.stand.world, bones) {
                Some(s) => {
                    let c = effect::sort_centre(mesh, &e.stand.world, bones).unwrap_or(s.0);
                    e.sphere = s;
                    self.centres.insert(e.parsed.id, c);
                }
                None => e.stand.hidden = true,
            }
        }
        if hidden {
            self.sort_draw_order();
        }
        if shapes_moved {
            self.scene_bounds = match self.moved {
                true => self.moved_bounds(),
                false => self.rest_bounds,
            };
        }
    }

    /// Everything back to where it was loaded.
    pub fn clear_places(&mut self) {
        self.set_places(&[]);
    }

    /// `scene_bounds` taken again when the shapes that draw (not hidden, holding a draw or waiting for their first
    /// program) are not those it was taken from.
    fn refresh_scene_bounds(&mut self) {
        let drawing = |s: &ShapeState| {
            s.status != ShapeStatus::Hidden
                && (s.draw.is_some() || matches!(s.status, ShapeStatus::Pending { .. }))
        };
        let same = self.scene_shapes.as_ref().is_some_and(|ids| {
            ids.iter().copied().eq(self
                .shapes
                .iter()
                .filter(|(_, s)| drawing(s))
                .map(|(id, _)| *id))
        });
        if !same {
            self.scene_shapes = Some(
                self.shapes
                    .iter()
                    .filter(|(_, s)| drawing(s))
                    .map(|(id, _)| *id)
                    .collect(),
            );
            self.rest_bounds = self.compute_bounds(true, |_, s| s.status != ShapeStatus::Hidden);
            self.scene_bounds = match self.moved {
                true => self.moved_bounds(),
                false => self.rest_bounds,
            };
        }
    }

    /// A required name no drawn shape's cbuffers have: logged once per load (CS version drift, 03 §6). The
    /// skinned VS reads neither World nor EyePosition (bones + BonesPivot instead), so those two are only
    /// expected from non-skinned shapes.
    fn warn_missing_fields(&self, rep: &mut LoadReport) {
        let draws: Vec<&ShapeDraw> = self
            .shapes
            .values()
            .filter_map(|s| s.draw.as_ref())
            .collect();
        if draws.is_empty() {
            return;
        }
        for n in scene::REQUIRED {
            let world_only = matches!(*n, "World" | "EyePosition");
            let candidates: Vec<&&ShapeDraw> = draws
                .iter()
                .filter(|s| !(world_only && s.skinned))
                .collect();
            if candidates.is_empty() {
                continue;
            }
            let somewhere = candidates
                .iter()
                .any(|s| s.vs_cbs.iter().chain(&s.ps_cbs).any(|cb| cb.writer.has(n)));
            if !somewhere {
                rep.warnings
                    .push(format!("this CS build has no cbuffer field {n:?}"));
            }
        }
    }

    /// Opaque first, then alpha-blended (P0 does not sort blended shapes by depth); block order within each.
    /// Hidden shapes and shapes without a draw are left out.
    fn sort_draw_order(&mut self) {
        counters::bump(counters::Counter::DrawOrderSorts);
        let mut order: Vec<(bool, ShapeId)> = self
            .shapes
            .iter()
            .filter(|(_, s)| s.status != ShapeStatus::Hidden && !s.stand.hidden)
            .filter_map(|(id, s)| s.draw.as_ref().map(|d| (d.blend, *id)))
            .collect();
        order.sort_by_key(|(blend, _)| *blend);
        self.draw_order = order.into_iter().map(|(_, id)| id).collect();
        self.refresh_scene_bounds();
    }

    /// Renders the loaded model into a `w × h` RGBA8 frame (tightly packed, top row first, alpha 255: see
    /// [`Target::readback_display`]). Errors (device
    /// removed, allocation failure) are text; see [`device`] for the device-removed contract.
    pub fn render(&mut self, scene: &Scene, w: u32, h: u32) -> Result<Vec<u8>, String> {
        #[cfg(feature = "test-hooks")]
        let t0 = std::time::Instant::now();
        let (w, h) = (w.max(1), h.max(1));
        // Features, settings or shaders changed the composite's defines: rebuild (disk cache), or fall back forward.
        if self.deferred && self.composite_stale() {
            if let Err(e) = self.make_composite() {
                self.composite_failed(e);
            }
        }
        // D-P13: after a toggle-off (async), the frame stays deferred while any draw still holds a DEFERRED program
        // and the composite is valid, so opaque shapes stay visible until their forward programs land.
        let holds_deferred = |r: &Renderer| {
            r.shapes
                .values()
                .filter(|s| matches!(s.status, ShapeStatus::Drawing | ShapeStatus::Pending { .. }))
                .any(|s| s.draw.as_ref().is_some_and(|d| d.deferred))
        };
        // D-P14: a define change during that wait leaves no valid composite: build the forward programs now.
        if !self.deferred && self.composite_stale() && holds_deferred(self) {
            self.forward_now();
        }
        // D-P36 (F2): a frame with no DEFERRED draw (all blended, built-ins, nothing landed yet) is a forward frame.
        let draws_deferred = self.draw_order.iter().any(|id| {
            self.shapes
                .get(id)
                .and_then(|s| s.draw.as_ref())
                .is_some_and(|d| d.deferred)
        });
        let deferred_frame = if self.deferred {
            draws_deferred
        } else {
            !self.composite_stale() && holds_deferred(self)
        };
        if !deferred_frame {
            self.drop_deferred_previous(); // D-P36 (F4): e.g. a forward compile that failed after an async toggle-off
        }
        if self
            .target
            .as_ref()
            .is_none_or(|t| t.width != w || t.height != h || t.deferred() != deferred_frame)
        {
            self.release_target();
            self.target = Some(if deferred_frame {
                Target::new_deferred(&self.gpu, w, h)?
            } else {
                Target::new(&self.gpu, w, h)?
            });
        }
        // Note IH3: the shadow bits live in every material cbuffer (`PixelShaderDescriptor`), not in a per-frame field:
        // a flip rewrites them through the cbuffer-edit path. A draw kept while its shape's edit compiles or after it
        // failed gets only its bits, by its own state: its other constants stay those of the material it applied.
        if scene.shadows != self.shadows {
            self.shadows = scene.shadows;
            self.rewrite_static();
            for s in self.shapes.values_mut() {
                if s.status != ShapeStatus::Drawing {
                    if let Some(d) = s.draw.as_mut() {
                        d.set_shadow_bits(self.shadows);
                    }
                }
            }
        }
        // D5: the env cube, before `gpu` and `target` are borrowed below. Any background (R7): the loaded HDRI, or
        // with a solid background the procedural environment of the ambient, is what the preview reflects.
        let want_env = (deferred_frame
            && self.debug == DebugOutput::Lit
            && self.composite.as_ref().is_some_and(Composite::needs_env))
            || self.draw_order.iter().any(|id| {
                self.shapes
                    .get(id)
                    .and_then(|s| s.draw.as_ref())
                    .is_some_and(|d| !d.env_regs.is_empty())
            });
        let env_key = EnvKey::of(scene);
        let defines = self.composite_defines();
        // A rebuild per new source or yaw: CS's GGX levels on the GPU (Note GM1), else on the CPU (~40 ms in release,
        // Note GL1).
        if want_env
            && (self.env.as_ref().is_none_or(|e| !e.0.same(&env_key))
                || self.prefilter.as_ref().is_some_and(|p| p.0 != defines))
        {
            self.env = None;
            if self.prefilter.as_ref().is_none_or(|p| p.0 != defines) {
                let p =
                    composite::Prefilter::new(&self.gpu, &self.sources, &defines, &self.cache_dir);
                self.prefilter = Some((defines, p));
            }
            let procedural;
            let img = match &scene.background {
                Background::Hdri(e) | Background::Lit(_, e) => e.image(),
                Background::Solid(_) | Background::Gradient => {
                    procedural = hdri::procedural(&scene.ambient6);
                    &procedural
                }
            };
            let env_yaw = EnvKey::yaw_of(scene);
            let built = match &mut self.prefilter {
                Some((_, Ok(p))) => {
                    composite::EnvMaps::new_gpu(&self.gpu, p, img, self.env_size, env_yaw)
                }
                _ => composite::EnvMaps::new(&self.gpu, img, self.env_size, env_yaw),
            };
            match built {
                Ok(e) => {
                    self.env = Some((env_key, e));
                    #[cfg(feature = "test-hooks")]
                    {
                        self.env_builds += 1;
                    }
                }
                Err(e) => {
                    // Review M4: remembered for this yaw (the 2×2 black default: no reflection), so the next frames
                    // draw without rebuilding; a new yaw tries again. This frame reports the error.
                    let black = self.default_srv(SrvKind::Cube, [0, 0, 0, 255])?;
                    self.env = Some((
                        env_key,
                        composite::EnvMaps {
                            env: black.clone(),
                            reflection: black,
                        },
                    ));
                    // gpu_error with the device query: prefixed even when the inner error was not (Note GA4)
                    return Err(self.gpu.fail("environment cube", e));
                }
            }
        }
        let skin = deferred_frame
            && self.debug == DebugOutput::Lit
            && self.features.iter().any(|f| f == "SSS")
            && self.draw_order.iter().any(|id| {
                self.shapes
                    .get(id)
                    .and_then(|s| s.draw.as_ref())
                    .is_some_and(|d| d.deferred && matches!(d.built.shader_type, 4 | 5))
            });
        if skin {
            let defines = self.composite_defines();
            if self.sss.as_ref().is_none_or(|s| s.0 != defines) {
                let s = match sss::Sss::new(&self.gpu, &self.sources, &defines, &self.cache_dir) {
                    Ok(s) => Some(s),
                    Err(e) if e.starts_with(device::DEVICE_REMOVED) => return Err(e),
                    Err(e) => {
                        eprintln!("render3d: skin without subsurface scattering: {e}");
                        None
                    }
                };
                self.sss = Some((defines, s));
            }
        }
        let mut view = View::new(&scene.camera, self.bounds, w, h);
        if let Some((b, _)) = self.scene_bounds.filter(|_| self.moved) {
            view = view.around(b);
        }
        let effects: Vec<usize> = match scene.effects && self.debug == DebugOutput::Lit {
            true => (0..self.effects.len())
                .filter(|i| self.effects[*i].draw.is_some() && !self.effects[*i].stand.hidden)
                .collect(),
            false => vec![],
        };
        for i in &effects {
            let e = &mut self.effects[*i];
            let (Some(d), Some(m)) = (e.draw.as_mut(), e.moving.as_mut()) else {
                continue;
            };
            let [right, up, forward] =
                [0, 1, 2].map(|r| [view.view[r][0], view.view[r][1], view.view[r][2]]);
            let facing = particles::Facing::new(&e.parsed.world, right, up, forward.map(|v| -v));
            let now = (m.system.moment(scene.particles), facing);
            if m.drawn != Some(now) {
                let quads = m.system.quads(&mut m.sim, now.0, &facing);
                m.drawn = None;
                mesh::refill(&self.gpu, &mut d.mesh, &quads, &m.inputs)?;
                m.drawn = Some(now);
                // They wander: the camera's range and the draw order follow.
                if let Some(s) = effect::sphere(&quads, &e.parsed.world, None) {
                    e.sphere = s;
                    self.centres.insert(e.parsed.id, s.0);
                }
            }
        }
        if !effects.is_empty() {
            view = view.holding(effects.iter().map(|i| self.effects[*i].sphere));
            if self.effect_states.is_none() {
                self.effect_states = Some(EffectStates::new(&self.gpu)?);
            }
        } else {
            // Not updated while they are off: the next frame that draws them writes everything.
            let draws = self.effects.iter_mut().filter_map(|e| e.draw.as_mut());
            draws.for_each(|d| d.stale = true);
        }
        if scene.collision && !self.solids.is_empty() {
            view = view.holding(self.solids.iter().map(|s| s.sphere));
            if self.collision.is_none() {
                self.collision = Some(collision::Pass::new(&self.gpu)?);
            }
        }
        let shapes: Vec<Item> = self.draw_order.iter().map(|id| Item::Shape(*id)).collect();
        // With effects, everything see-through is drawn far to near, as in game; without, in the file's order as ever.
        let mut blended: Vec<Item> = vec![];
        if !effects.is_empty() {
            blended.extend_from_slice(&shapes);
            blended.extend(effects.iter().map(|i| Item::Effect(*i)));
            blended.sort_by_cached_key(|item| {
                let (floats, at) = match item {
                    Item::Shape(id) => (true, self.centres.get(id).copied()),
                    Item::Effect(i) => {
                        let e = &self.effects[*i];
                        // Decals lie on a surface: before what floats in front of it.
                        let floats = !effect::is_decal(&e.parsed) && e.parsed.state.blend();
                        (floats, self.centres.get(&e.parsed.id).copied())
                    }
                };
                let far = at.map_or(0.0, |c| effect::distance(&view, c));
                // Distances are not negative, so their bits sort as they do.
                (floats, std::cmp::Reverse(far.to_bits()))
            });
        }
        let soft = effects
            .iter()
            .any(|i| effect::is_soft(&self.effects[*i].parsed));
        // Taken, so a failed frame leaves "unknown" and the next one writes everything.
        let (lights_changed, view_changed) = match self.last_frame.take() {
            Some((s, v)) => (s != *scene, v != view),
            None => (true, true),
        };
        // Once per frame, not per cbuffer (03 §7): the three inverses (the projection one is shared), the light rows
        // and the SH.
        let view_values = ViewValues::new(&view);
        let light_values = LightValues::new(scene);
        let point_values = PointValues::new(scene, &view);
        let inputs = FrameInputs {
            view: &view,
            view_values: &view_values,
            lights: &light_values,
            point: &point_values,
            lights_changed,
            view_changed,
        };
        // Note IH3: whether this frame draws shadows. Off: the maps and the mask are dropped (the mask is never bound
        // past a frame); the depth copy a shadow frame made stays with the target, as after a hair frame (Note GX1).
        // On: false when the mask or the sun map could not be made, and the frame draws without them.
        let shadows = if scene.shadows {
            self.prepare_shadows(scene.point_light.brightness > 0.0)?
        } else {
            self.shadow = None;
            if let Some(t) = self.target.as_mut() {
                t.shadow_mask = None;
            }
            false
        };
        // The light passes (Note IH3) leave their views in the casters' cbuffers: the colour passes write the camera's
        // again.
        let colour_inputs = FrameInputs {
            view: &view,
            view_values: &view_values,
            lights: &light_values,
            point: &point_values,
            lights_changed,
            view_changed: view_changed || shadows,
        };
        let mut uploads = 0;
        self.background = match &scene.background {
            Background::Solid(_) | Background::Lit(..) => BgKind::Solid,
            Background::Gradient => BgKind::Gradient,
            Background::Hdri(_) => BgKind::Hdri,
        };
        if let Background::Hdri(e) = &scene.background {
            // A failure is kept, so it is neither recompiled nor reported on every frame: the model draws on black.
            // A new `Arc` (another file) builds it again.
            if self
                .backdrop
                .as_ref()
                .is_none_or(|(w, _)| w.as_ptr() != Arc::as_ptr(e))
            {
                let made = self
                    .fault(Fault::Backdrop)
                    .and_then(|()| Backdrop::new(&self.gpu, e.image()));
                self.backdrop = Some((Arc::downgrade(e), made));
            }
        }
        // Note IH4: the gradient pass and the floor, made once; a failure is kept and the frame goes without.
        let mut plane = None;
        if matches!(scene.background, Background::Gradient) {
            if self.gradient.is_none() {
                let made = self
                    .fault(Fault::Gradient)
                    .and_then(|()| Gradient::new(&self.gpu));
                self.gradient = Some(made);
            }
            if self.floor.is_none() {
                let made = self
                    .fault(Fault::Floor)
                    .and_then(|()| floor::Floor::new(&self.gpu));
                self.floor = Some(made);
            }
            plane = self
                .rest_bounds
                .map(|(b, min_z)| floor::Plane::under(b, min_z))
                .filter(|p| p.seen_from(view.eye));
        }
        #[cfg(feature = "test-hooks")]
        {
            self.last_floor = plane;
            self.last_sun_fit = None;
        }
        // Note GX1: a frame that draws a scene-depth reader (CS hair self-shadow, t17) first draws the opaque
        // z-writing shapes into the depth alone with their own programs (alpha test included), as the game's
        // pre-pass does, and binds a copy at t17. Other frames skip both and allocate no copy. A shadow frame
        // (Note IH3) always draws it: the mask is made from that copy, and its casters are the pre-pass's shapes.
        let prepass = shadows
            || self.draw_order.iter().any(|id| {
                self.shapes
                    .get(id)
                    .and_then(|s| s.draw.as_ref())
                    .is_some_and(|d| d.reads_depth && (!d.deferred || deferred_frame))
            });
        if prepass || soft {
            self.target
                .as_mut()
                .ok_or("no target")?
                .ensure_depth_copy(&self.gpu)?;
        }
        let gpu = &self.gpu;
        let target = self.target.as_ref().ok_or("no target")?;
        let clear = match &scene.background {
            // The target is read back as is when not sRGB-encoding: give it the display value then.
            Background::Solid(c) | Background::Lit(c, _) if self.encode_srgb => *c,
            Background::Solid(c) | Background::Lit(c, _) => c.map(scene::linear_to_srgb),
            Background::Hdri(_) | Background::Gradient => [0.0; 3],
        };
        target.clear(gpu, [clear[0], clear[1], clear[2], 1.0]);
        // SAFETY: every bound object belongs to `gpu.device`; slices outlive the calls.
        unsafe {
            let ctx = &gpu.ctx;
            ctx.OMSetRenderTargets(Some(&[Some(target.rtv.clone())]), &target.dsv);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w as f32,
                Height: h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.RSSetState(&self.raster);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            if let (Background::Hdri(_), Some((_, Ok(b)))) = (&scene.background, &self.backdrop) {
                b.draw(gpu, &view, !self.encode_srgb, scene.env_yaw);
            }
            if let (Background::Gradient, Some(Ok(g))) = (&scene.background, &self.gradient) {
                g.draw(gpu, h, !self.encode_srgb);
            }
            // RT0 alone until a DEFERRED draw: a forward program must never see RT1-7 (its PS_OUTPUT writes
            // MotionVectors and NormalGlossiness too, Lighting.hlsl:303-308).
            let mut bound_all = false;
            // The main pass then tests against the final opaque depth, not the depth so far, and still shows what it
            // showed before (Note GX3): the pre-pass writes depth in the same order with the same states, so the last
            // depth writer of a pixel passes again at equal depth and overwrites every earlier fragment, and the
            // shapes after it see the same depth as before. That holds for z-write-off and z-test-off shapes too.
            let in_prepass = |s: &ShapeDraw| {
                prepass && !s.blend && s.pipe.z_write && (!s.deferred || target.deferred())
            };
            #[cfg(feature = "test-hooks")]
            let mut prepass_draws = 0;
            // The pre-pass (None), opaque, then CS's composite into RT0 (deferred Lit frames only; debug views write
            // psout.Diffuse alone), then blended draws forward on top, as in game. draw_order is already
            // opaque-then-blended.
            // shortcut: the composite reads every pixel. The clear and the backdrop see RT4 = 0, bit-exact under Linear
            // Lighting but a GameGamma round trip without it. A non-DEFERRED opaque draw on this target (a shape
            // still pending forward after a toggle, or Failed keeping its forward draw) that wins the depth test
            // over a DEFERRED pixel keeps that pixel's RT4/RT5, so the composite adds the hidden shape's specular
            // and reflectance. Upgrade if either shows: draw non-DEFERRED opaque shapes (and the backdrop, with
            // depth_states[1]) after the composite, with the blended pass. On a pre-pass frame (Note GX3) the main
            // pass tests against the final opaque depth, so a hidden DEFERRED fragment never draws and the leak
            // does not happen there.
            for pass in [None, Some(false), Some(true)] {
                if pass.is_none() {
                    if !prepass {
                        continue;
                    }
                    ctx.OMSetRenderTargets(None, &target.dsv);
                }
                if pass == Some(true) && skin {
                    if let Some((_, Some(b))) = self.sss.as_mut() {
                        let settings = (&self.settings, self.settings_rev, self.features_on);
                        b.draw(gpu, target, &inputs, view.proj[0][0], settings)?;
                        ctx.OMSetRenderTargets(Some(&[Some(target.rtv.clone())]), &target.dsv);
                        bound_all = false;
                    }
                }
                if pass == Some(true) && target.deferred() && self.debug == DebugOutput::Lit {
                    if let Some(c) = self.composite.as_mut() {
                        let fv =
                            c.feature_values(&self.settings, self.settings_rev, self.features_on);
                        c.write_frame(gpu, &inputs, &fv);
                        let inputs = composite::Inputs {
                            depth: target.depth_srv.as_ref(),
                            env: self.env.as_ref().map(|e| &e.1),
                            sampler: None,
                        };
                        c.dispatch(gpu, target, &inputs)?;
                        ctx.OMSetRenderTargets(Some(&[Some(target.rtv.clone())]), &target.dsv);
                        bound_all = false;
                    }
                }
                // Note IH4: the Gradient floor is background. Drawn after the light passes it reads and before the
                // opaque shapes, RT0 alone (the blend state is shared by every bound target), testing the pre-pass's
                // depth and writing none: every model pixel is drawn over it, and the deferred composite passes its
                // pixels through as it does the gradient's.
                if let (Some(false), Some(plane), Some(Ok(f))) = (pass, &plane, &self.floor) {
                    ctx.OMSetRenderTargets(Some(&[Some(target.rtv.clone())]), &target.dsv);
                    bound_all = false;
                    let maps = self.shadow.as_ref().filter(|_| shadows).map(|s| &s.maps);
                    f.draw(gpu, plane, scene, &view, maps, !self.encode_srgb);
                }
                if let (Some(true), true, Some((copy, _))) = (pass, soft, &target.depth_copy) {
                    // An opaque shape that reads the depth may have left the copy bound.
                    ctx.PSSetShaderResources(draw::DEPTH_TEXTURE, Some(&[None]));
                    ctx.CopyResource(copy, &target.depth);
                }
                let items = match pass == Some(true) && !blended.is_empty() {
                    true => &blended,
                    false => &shapes,
                };
                for item in items {
                    let id = match item {
                        Item::Shape(id) => id,
                        Item::Effect(i) => {
                            let e = &mut self.effects[*i];
                            let (Some(s), Some(states)) = (e.draw.as_mut(), &self.effect_states)
                            else {
                                continue;
                            };
                            if bound_all {
                                ctx.OMSetRenderTargets(
                                    Some(&[Some(target.rtv.clone())]),
                                    &target.dsv,
                                );
                                bound_all = false;
                            }
                            if colour_inputs.view_changed || colour_inputs.lights_changed || s.stale
                            {
                                for cb in &mut s.ps_cbs {
                                    cb.dirty |= effect::write_depth(
                                        &mut cb.writer,
                                        &e.parsed,
                                        view.near,
                                        view.far,
                                    );
                                    cb.dirty |= effect::write_point(
                                        &mut cb.writer,
                                        &e.parsed,
                                        &scene.point_light,
                                        &s.model,
                                        view.eye,
                                    );
                                }
                            }
                            uploads += s.update(gpu, &colour_inputs);
                            bind_shape(ctx, s, &states.samplers[0]);
                            if s.samplers.contains(&effect::SOURCE_REGISTER) {
                                let clamp =
                                    usize::from(e.parsed.effect.params.texture_clamp_mode & 3);
                                let sampler = Some(states.samplers[clamp].clone());
                                ctx.PSSetSamplers(effect::SOURCE_REGISTER, Some(&[sampler]));
                            }
                            if let (true, Some((_, depth))) =
                                (effect::is_soft(&e.parsed), &target.depth_copy)
                            {
                                ctx.PSSetShaderResources(
                                    effect::DEPTH_REGISTER,
                                    Some(&[Some(depth.clone())]),
                                );
                            }
                            ctx.RSSetState(match (effect::is_decal(&e.parsed), s.pipe.cull_back) {
                                (true, back) => &self.decals[usize::from(back)],
                                (false, true) => &self.raster_back,
                                (false, false) => &self.raster,
                            });
                            ctx.OMSetDepthStencilState(
                                &self.depth_states
                                    [s.pipe.z_test as usize | (s.pipe.z_write as usize) << 1],
                                0,
                            );
                            match s.pipe.blend {
                                Some(pair) => ctx.OMSetBlendState(
                                    blend_state(gpu, &mut self.blend_states, pair)?,
                                    None,
                                    0xffff_ffff,
                                ),
                                None => ctx.OMSetBlendState(None, None, 0xffff_ffff),
                            }
                            ctx.DrawIndexed(s.mesh.index_count, 0, 0);
                            continue;
                        }
                    };
                    let Some(s) = self.shapes.get_mut(id).and_then(|st| st.draw.as_mut()) else {
                        continue;
                    };
                    // A DEFERRED program never draws into a forward target (its RT1-7 output would be lost; D-P12).
                    let drawn = match pass {
                        None => in_prepass(s),
                        Some(blend) => s.blend == blend && (!s.deferred || target.deferred()),
                    };
                    if !drawn {
                        continue;
                    }
                    let want = s.deferred && target.deferred();
                    if pass.is_some() && want != bound_all {
                        let rtvs = if want {
                            target.rtvs()
                        } else {
                            vec![Some(target.rtv.clone())]
                        };
                        ctx.OMSetRenderTargets(Some(&rtvs), &target.dsv);
                        bound_all = want;
                    }
                    // The pre-pass already wrote this frame's fields, unless light passes wrote theirs since.
                    let fresh = pass.is_none() || !in_prepass(s) || shadows;
                    let frame_inputs = if pass.is_none() {
                        &inputs
                    } else {
                        &colour_inputs
                    };
                    // Test hook only (P0's reference writer, recomputed every frame): the default build takes the
                    // shipped path with no check.
                    #[cfg(feature = "test-hooks")]
                    let n = if !fresh {
                        0
                    } else if self.reference_writer {
                        let fv = cs_settings::feature_data_with(
                            &self.settings,
                            &s.fields,
                            self.features_on,
                            is_head(&s.built, self.head_part),
                            skin_parameters(&self.skin_files, &s.built, &s.bound).as_ref(),
                        );
                        s.update_by_name(gpu, scene, &view, &fv)
                    } else {
                        s.update(gpu, frame_inputs)
                    };
                    #[cfg(not(feature = "test-hooks"))]
                    let n = if fresh {
                        s.update(gpu, frame_inputs)
                    } else {
                        0
                    };
                    uploads += n;
                    bind_lighting(ctx, s, &self.sampler, &self.clamped, &self.detail_sampler);
                    // In the pre-pass the default stays: nothing is written but depth.
                    if let (true, Some((_, srv))) =
                        (s.reads_depth && pass.is_some(), &target.depth_copy)
                    {
                        ctx.PSSetShaderResources(draw::DEPTH_TEXTURE, Some(&[Some(srv.clone())]));
                    }
                    // D5 R3: the env cube over the 2×2 default at the forward DC registers (t30/t31).
                    if let Some((_, e)) = &self.env {
                        for (reg, reflections) in &s.env_regs {
                            let v = if *reflections { &e.reflection } else { &e.env };
                            ctx.PSSetShaderResources(*reg, Some(&[Some(v.clone())]));
                        }
                    }
                    // Note IH3: the mask over the 1×1 white default at t14, for the colour passes.
                    if let (Some(_), true, Some((_, _, mask))) =
                        (pass, shadows, &target.shadow_mask)
                    {
                        if s.srvs.iter().any(|(r, _)| *r == shadow::MASK_REGISTER) {
                            ctx.PSSetShaderResources(
                                shadow::MASK_REGISTER,
                                Some(&[Some(mask.clone())]),
                            );
                        }
                    }
                    ctx.RSSetState(match (s.pipe.decal, s.pipe.cull_back) {
                        (true, back) => &self.decals[usize::from(back)],
                        (false, true) => &self.raster_back,
                        (false, false) => &self.raster,
                    });
                    ctx.OMSetDepthStencilState(
                        &self.depth_states[s.pipe.z_test as usize | (s.pipe.z_write as usize) << 1],
                        0,
                    );
                    // `blend` (alpha bit 0) gates the draw; a built-in's FIXED pair is 6/7 either way.
                    if s.blend {
                        let pair = s.pipe.blend.unwrap_or((6, 7));
                        ctx.OMSetBlendState(
                            blend_state(gpu, &mut self.blend_states, pair)?,
                            None,
                            0xffff_ffff,
                        );
                    } else {
                        ctx.OMSetBlendState(None, None, 0xffff_ffff);
                    }
                    ctx.DrawIndexed(s.mesh.index_count, 0, 0);
                    #[cfg(feature = "test-hooks")]
                    {
                        prepass_draws += usize::from(pass.is_none());
                    }
                }
                if pass.is_none() {
                    if let Some((copy, _)) = &target.depth_copy {
                        ctx.CopyResource(copy, &target.depth);
                    }
                    // Note IH3: the light passes, then the mask from the copy, before any colour pass reads it (the
                    // DEFERRED opaque draws light the sun themselves).
                    if let (true, Some(sh), Some((_, mask_rtv, _)), Some((_, depth))) = (
                        shadows,
                        self.shadow.as_mut(),
                        &target.shadow_mask,
                        &target.depth_copy,
                    ) {
                        let bounds = self.scene_bounds.map_or(([0.0; 3], 1.0), |b| b.0);
                        // Gradient: the floor's shadow may land past the model, so the map covers the quad too.
                        let bounds = plane.map_or(bounds, |p| p.sun_bounds(bounds));
                        #[cfg(feature = "test-hooks")]
                        {
                            self.last_sun_fit = Some(bounds);
                        }
                        let sun = shadow::sun_view(scene.dir_light.direction, bounds, view.eye);
                        sh.maps.sun_view_proj = sun.view_proj;
                        let p = scene.point_light;
                        sh.maps.point_pos = scene::sub(p.position, view.eye);
                        sh.maps.point_far = p.radius.max(1e-3);
                        // The sun, then the cube's six faces while the point light is on.
                        let faces = sh.maps.point.iter().flat_map(|c| {
                            shadow::point_views(p.position, p.radius, view.eye)
                                .into_iter()
                                .zip(&c.dsvs)
                                .map(|(v, d)| (v, d, c.size))
                        });
                        let light_views =
                            std::iter::once((sun, &sh.maps.sun_dsv, sh.maps.sun_size)).chain(faces);
                        ctx.RSSetState(&sh.raster);
                        ctx.OMSetDepthStencilState(&self.depth_states[3], 0);
                        ctx.OMSetBlendState(None, None, 0xffff_ffff);
                        for (mut lv, dsv, size) in light_views {
                            (lv.width, lv.height) = (size, size);
                            let lv_values = ViewValues::new(&lv);
                            let light_inputs = FrameInputs {
                                view: &lv,
                                view_values: &lv_values,
                                lights: &light_values,
                                point: &point_values,
                                lights_changed: false,
                                view_changed: true,
                            };
                            ctx.ClearDepthStencilView(dsv, D3D11_CLEAR_DEPTH.0, 1.0, 0);
                            ctx.OMSetRenderTargets(None, dsv);
                            ctx.RSSetViewports(Some(&[viewport(size, size)]));
                            for id in &self.draw_order {
                                let Some(s) =
                                    self.shapes.get_mut(id).and_then(|st| st.draw.as_mut())
                                else {
                                    continue;
                                };
                                if !in_prepass(s) {
                                    continue;
                                }
                                uploads += s.update(gpu, &light_inputs);
                                bind_lighting(
                                    ctx,
                                    s,
                                    &self.sampler,
                                    &self.clamped,
                                    &self.detail_sampler,
                                );
                                ctx.DrawIndexed(s.mesh.index_count, 0, 0);
                            }
                        }
                        ctx.OMSetRenderTargets(Some(&[Some(mask_rtv.clone())]), None);
                        ctx.RSSetViewports(Some(&[viewport(w, h)]));
                        ctx.RSSetState(&self.raster);
                        sh.draw_mask(gpu, depth, &view);
                    }
                    ctx.OMSetRenderTargets(Some(&[Some(target.rtv.clone())]), &target.dsv);
                }
            }
            if soft {
                // The depth copy, like the views below.
                ctx.PSSetShaderResources(effect::DEPTH_REGISTER, Some(&[None]));
            }
            if let (true, Some(p)) = (scene.collision, &self.collision) {
                ctx.OMSetRenderTargets(Some(&[Some(target.rtv.clone())]), &target.dsv);
                p.draw(gpu, &mut self.solids, &view, !self.encode_srgb)?;
            }
            ctx.OMSetBlendState(None, None, 0xffff_ffff);
            ctx.OMSetDepthStencilState(None, 0);
            ctx.RSSetState(&self.raster);
            // No view of the target stays bound between frames (`release_target`), and the next copy's destination
            // is never bound for reading.
            if prepass {
                ctx.PSSetShaderResources(draw::DEPTH_TEXTURE, Some(&[None]));
            }
            if shadows {
                ctx.PSSetShaderResources(shadow::MASK_REGISTER, Some(&[None]));
            }
            #[cfg(feature = "test-hooks")]
            {
                self.prepass_draws = prepass_draws;
            }
        }
        #[cfg(feature = "test-hooks")]
        {
            self.uploads = uploads;
        }
        #[cfg(not(feature = "test-hooks"))]
        let _ = uploads;
        #[cfg(feature = "test-hooks")]
        let (draw_ms, t1) = (
            t0.elapsed().as_secs_f64() * 1000.0,
            std::time::Instant::now(),
        );
        // Only the timing needs the GPU idle first: the readback's `Map` waits for the same work.
        #[cfg(feature = "test-hooks")]
        wait_idle(gpu, &self.query)?;
        #[cfg(feature = "test-hooks")]
        let (gpu_ms, t2) = (
            t1.elapsed().as_secs_f64() * 1000.0,
            std::time::Instant::now(),
        );
        #[cfg(feature = "test-hooks")]
        let (px, map_ms) = target.readback_display_timed(gpu, self.encode_srgb)?;
        #[cfg(not(feature = "test-hooks"))]
        let px = target.readback_display(gpu, self.encode_srgb)?;
        // Only a fully successful frame may suppress the next one's writes.
        self.last_frame = Some((scene.clone(), view));
        #[cfg(feature = "test-hooks")]
        {
            self.timing = FrameTiming {
                draw_ms,
                gpu_ms,
                readback_ms: t2.elapsed().as_secs_f64() * 1000.0,
                map_ms,
            };
        }
        Ok(px)
    }
}

/// The PS registers the env cube is bound at: reflected cubes named `…EnvReflectionsTexture` (true) or `…EnvTexture`
/// (CS's `DynamicCubemaps::` t30 / t31 under DYNAMIC_CUBEMAPS).
fn env_regs(r: &compile::Reflection) -> Vec<(u32, bool)> {
    r.srvs
        .iter()
        .filter(|s| s.2 == SrvKind::Cube)
        .filter_map(|(n, reg, _)| {
            if n.ends_with("EnvReflectionsTexture") {
                Some((*reg, true))
            } else if n.ends_with("EnvTexture") {
                Some((*reg, false))
            } else {
                None
            }
        })
        .collect()
}

/// Every path in the embedded CS tree, for the test that it holds only the include closure.
#[cfg(feature = "test-hooks")]
pub fn bundled_names() -> Vec<&'static str> {
    bundled::names().collect()
}

/// A define the CS settings manage (C8): `ENABLE_LL`, `CS_GAME_GAMMA=<value>` or a
/// [`cs_settings::PREVIEW_FEATURES`] define.
fn settings_define(d: &str) -> bool {
    d == "ENABLE_LL"
        || d.starts_with("CS_GAME_GAMMA=")
        || cs_settings::PREVIEW_FEATURES.iter().any(|(_, x)| *x == d)
}

/// Owner D3: the missing-texture fill goes to colour registers only, the base colour t0 and the env cube at t4.
/// PBR t4 (`m_p`) and FaceGen t4 (detail) reflect as 2D and stay neutral.
fn colour_register(reg: u32, kind: SrvKind) -> bool {
    reg == 0 || (reg == 4 && kind == SrvKind::Cube)
}

/// Not visual in the preview: tools, display, performance.
const NON_VISUAL: [&str; 14] = [
    "CSEditor",
    "Effects11",
    "NRD",
    "PerformanceOverlay",
    "RemoteControl",
    "RenderDoc",
    "SceneManager",
    "Screenshot",
    "Upscaling",
    "GrassCollision",
    "GrassOptimizations",
    "TerrainHelper",
    "SkySync",
    "HDRDisplay",
];

/// The define a loaded CS feature (Info.ini short name) compiles as, if any: Linear Lighting is setting-driven
/// (`ENABLE_LL`), the others come from [`cs_settings::PREVIEW_FEATURES`].
fn define_of(feature: &str) -> Option<&'static str> {
    if feature == "LinearLighting" {
        return Some("ENABLE_LL");
    }
    cs_settings::PREVIEW_FEATURES
        .iter()
        .find(|(n, _)| *n == feature)
        .map(|(_, d)| *d)
}

/// A `w × h` viewport at the origin, depth 0..1.
fn viewport(w: u32, h: u32) -> D3D11_VIEWPORT {
    D3D11_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: w as f32,
        Height: h as f32,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    }
}

/// [`bind_shape`] for a lighting shape: the slot textures it has are sampled by its clamp mode.
///
/// # Safety
/// As [`bind_shape`].
unsafe fn bind_lighting(
    ctx: &windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    s: &ShapeDraw,
    wrap: &ID3D11SamplerState,
    clamped: &[ID3D11SamplerState; 3],
    detail: &ID3D11SamplerState,
) {
    // SAFETY: the caller's contract.
    unsafe {
        bind_shape(ctx, s, wrap);
        if let Some(c) = clamped.get(usize::from(s.pipe.clamp)) {
            for slot in s.samplers.iter().filter(|r| s.bound.regs.contains(r)) {
                ctx.PSSetSamplers(*slot, Some(&[Some(c.clone())]));
            }
        }
        if s.bound.regs.contains(&72) && s.samplers.contains(&15) {
            ctx.PSSetSamplers(15, Some(&[Some(detail.clone())]));
        }
    }
}

/// Binds a shape's mesh, programs, cbuffers, textures (`srvs`: the per-frame overrides come after) and `sampler` at
/// every reflected slot.
///
/// # Safety
/// Every object belongs to the device of `ctx`.
unsafe fn bind_shape(
    ctx: &windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    s: &ShapeDraw,
    sampler: &ID3D11SamplerState,
) {
    // SAFETY: the caller's contract; slices outlive the calls.
    unsafe {
        ctx.IASetInputLayout(&s.mesh.layout);
        for (slot, (b, stride)) in s.mesh.streams.iter().enumerate() {
            ctx.IASetVertexBuffers(
                slot as u32,
                1,
                Some(&Some(b.clone())),
                Some(stride),
                Some(&0),
            );
        }
        ctx.IASetIndexBuffer(&s.mesh.index, DXGI_FORMAT_R16_UINT, 0);
        ctx.VSSetShader(&s.vs, None);
        ctx.PSSetShader(&s.ps, None);
        for cb in &s.vs_cbs {
            ctx.VSSetConstantBuffers(cb.slot, Some(&[Some(cb.buffer.clone())]));
        }
        for cb in &s.ps_cbs {
            ctx.PSSetConstantBuffers(cb.slot, Some(&[Some(cb.buffer.clone())]));
        }
        for (reg, v) in &s.srvs {
            ctx.PSSetShaderResources(*reg, Some(&[Some(v.clone())]));
        }
        for slot in &s.samplers {
            ctx.PSSetSamplers(*slot, Some(&[Some(sampler.clone())]));
        }
    }
}

#[cfg(feature = "test-hooks")]
fn event_query(gpu: &Gpu) -> Result<ID3D11Query, String> {
    let mut q: Option<ID3D11Query> = None;
    let qd = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_EVENT,
        MiscFlags: 0,
    };
    // SAFETY: descriptor and out-pointer are locals.
    unsafe { gpu.device.CreateQuery(&qd, Some(&mut q)) }
        .map_err(|e| format!("CreateQuery: {e}"))?;
    q.ok_or_else(|| "no event query".into())
}

/// Flushes and spins on the renderer's event query until the GPU has finished every submitted command, so the
/// readback that follows measures the copy alone. A failing query (removed device) is an error with the device
/// prefix.
#[cfg(feature = "test-hooks")]
fn wait_idle(gpu: &Gpu, q: &ID3D11Query) -> Result<(), String> {
    // SAFETY: `done` is a live BOOL-sized local, the size passed matches it; the query belongs to `gpu.device`.
    unsafe {
        gpu.ctx.End(q);
        gpu.ctx.Flush();
        let start = std::time::Instant::now();
        loop {
            let mut done = windows::core::BOOL(0);
            gpu.ctx
                .GetData(
                    q,
                    Some(&mut done as *mut _ as *mut core::ffi::c_void),
                    std::mem::size_of::<windows::core::BOOL>() as u32,
                    0,
                )
                .map_err(|e| gpu.fail("GetData", e))?;
            if done.as_bool() {
                return Ok(());
            }
            if start.elapsed().as_secs() > 10 {
                // The readback's Map waits anyway; the timing is then approximate.
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
    }
}

/// `NiAlphaProperty` AlphaFunction 0-10 as a D3D11 blend factor (codes above 10 never reach here: `engine_blend`
/// folds them to ONE).
fn blend_factor(f: u8) -> D3D11_BLEND {
    [
        D3D11_BLEND_ONE,
        D3D11_BLEND_ZERO,
        D3D11_BLEND_SRC_COLOR,
        D3D11_BLEND_INV_SRC_COLOR,
        D3D11_BLEND_DEST_COLOR,
        D3D11_BLEND_INV_DEST_COLOR,
        D3D11_BLEND_SRC_ALPHA,
        D3D11_BLEND_INV_SRC_ALPHA,
        D3D11_BLEND_DEST_ALPHA,
        D3D11_BLEND_INV_DEST_ALPHA,
        D3D11_BLEND_SRC_ALPHA_SAT,
    ]
    .get(f as usize)
    .copied()
    .unwrap_or(D3D11_BLEND_ONE)
}

/// The blend state for a pair, made on first use. The alpha channel keeps ONE / INV_SRC_ALPHA.
fn blend_state<'a>(
    gpu: &Gpu,
    cache: &'a mut HashMap<(u8, u8), ID3D11BlendState>,
    pair: (u8, u8),
) -> Result<&'a ID3D11BlendState, String> {
    blend_state_with(
        cache,
        pair,
        // SAFETY: descriptor and out-pointer are the caller's locals.
        |bd, b| unsafe { gpu.device.CreateBlendState(bd, Some(b)) },
        || gpu.removed(),
    )
}

/// [`blend_state`] with the device calls passed in, so a test can fake a removed device.
fn blend_state_with(
    cache: &mut HashMap<(u8, u8), ID3D11BlendState>,
    pair: (u8, u8),
    create: impl FnOnce(&D3D11_BLEND_DESC, &mut Option<ID3D11BlendState>) -> windows::core::Result<()>,
    removed: impl FnOnce() -> windows::core::Result<()>,
) -> Result<&ID3D11BlendState, String> {
    if let std::collections::hash_map::Entry::Vacant(v) = cache.entry(pair) {
        let mut bd = D3D11_BLEND_DESC::default();
        bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: blend_factor(pair.0),
            DestBlend: blend_factor(pair.1),
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let mut b = None;
        // gpu_error keeps the DEVICE_REMOVED prefix the GUI rebuilds on (trace 2026-10-28 #37)
        create(&bd, &mut b).map_err(|e| device::gpu_error(removed(), "CreateBlendState", e))?;
        v.insert(b.ok_or("no blend state")?);
    }
    Ok(&cache[&pair])
}

/// `what: e` for an error a swap or override returns. An error from a lost device keeps [`device::DEVICE_REMOVED`]
/// in front, since the GUI tests that prefix to replay the swap after the rebuild (Note BS1, trace 2026-10-22 #2).
fn with_context(what: &str, e: String) -> String {
    device::gpu_error(Ok(()), what, e)
}

/// The glint noise map, or `None` when its upload failed: the shape then keeps the 1x1 default at t20 as before
/// Note GG, and the failure is logged once. A lost device is still an error, for the GUI to rebuild on.
fn glint_noise_or_fallback<T>(
    r: Result<T, String>,
    logged: &mut bool,
) -> Result<Option<T>, String> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.starts_with(device::DEVICE_REMOVED) => Err(e),
        Err(e) => {
            if !std::mem::replace(logged, true) {
                eprintln!("render3d: {e}; glint shapes keep the default noise map");
            }
            Ok(None)
        }
    }
}

#[cfg(test)]
mod context_tests {
    use super::*;

    /// Item 53: a pick reloads a path cached as an absent Auto guess; every other hit stays a hit.
    #[test]
    fn a_pick_reloads_an_absent_auto_guess() {
        let guess = TexEntry {
            absent: true,
            ..TexEntry::default()
        };
        // A file that was found but did not decode is empty too; reloading it would repeat its error line.
        let failed_decode = TexEntry::default();
        assert!(reuse(&failed_decode, true), "a failed decode stays cached");
        assert!(reuse(&guess, false), "an Auto guess re-asking stays cached");
        assert!(!reuse(&guess, true), "a pick reloads the absent guess");
        let listed = TexEntry {
            absent: true,
            missing: true,
            ..TexEntry::default()
        };
        assert!(
            reuse(&listed, true),
            "an already-listed missing path stays cached"
        );
        assert!(reuse(&listed, false));
    }

    /// Final review M4: a glint-noise upload that fails leaves the shape on the old 1x1 default and is logged once;
    /// a lost device still fails so the GUI rebuilds. (Tested on the decision itself: no seam makes the real upload fail.)
    #[test]
    fn a_failed_glint_noise_falls_back_and_logs_once() {
        let mut logged = false;
        assert_eq!(glint_noise_or_fallback(Ok(7), &mut logged), Ok(Some(7)));
        assert!(!logged);
        assert_eq!(
            glint_noise_or_fallback::<u8>(Err("oom".into()), &mut logged),
            Ok(None)
        );
        assert!(logged);
        // The second failure is still a fallback; `logged` stays set (the line was printed once).
        assert_eq!(
            glint_noise_or_fallback::<u8>(Err("oom".into()), &mut logged),
            Ok(None)
        );
        let lost = format!("{}: hung", device::DEVICE_REMOVED);
        assert_eq!(
            glint_noise_or_fallback::<u8>(Err(lost.clone()), &mut false),
            Err(lost)
        );
    }
    #[test]
    fn a_device_removed_error_keeps_its_prefix() {
        let lost = format!("{}: hung (CreateTexture2D: x)", device::DEVICE_REMOVED);
        assert!(with_context("a.dds", lost).starts_with(device::DEVICE_REMOVED));
        assert_eq!(with_context("a.dds", "bad dds".into()), "a.dds: bad dds");
    }

    /// trace 2026-10-28 #37 (fix round 1): the blend-state call site maps a removed device's error through
    /// `device::gpu_error`, so it keeps the prefix the GUI rebuilds on. The device is faked by the two closures.
    #[test]
    fn a_blend_state_on_a_removed_device_keeps_the_prefix() {
        use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED};
        let mut cache = HashMap::new();
        let e = blend_state_with(
            &mut cache,
            (1, 2),
            |_, _| Err(windows::core::Error::from(DXGI_ERROR_DEVICE_REMOVED)),
            || Err(windows::core::Error::from(DXGI_ERROR_DEVICE_HUNG)),
        )
        .unwrap_err();
        assert!(e.starts_with(device::DEVICE_REMOVED), "{e}");
        assert!(e.contains("CreateBlendState"), "{e}");
        assert!(cache.is_empty());
    }
}

#[cfg(test)]
mod head_tests {
    use super::*;

    /// Note BA: a type-5 head part (the capture-11178 mouth) is head only when its NIF is flagged a head part;
    /// FaceGen (4) is head either way.
    #[test]
    fn head_parts_and_facegen_are_head() {
        let mut m = MaterialState::builtin_default();
        m.shader_type = 5;
        assert!(is_head(&m, true));
        assert!(!is_head(&m, false));
        m.shader_type = 4;
        assert!(is_head(&m, false));
    }
}
