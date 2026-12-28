//! One NIF shape → one forward CS Lighting draw: permutation, VS/PS, zero-initialised cbuffers filled from
//! the material and the stub scene, SRVs for every reflected register, one sampler per reflected slot.
//! Forward by default. In deferred mode (v2 D3) an opaque shape's draw is the `DEFERRED` permutation and writes CS's
//! 8 render targets (`ShapeDraw::deferred`), as in game (answers.md, hint 15); blended shapes stay forward into RT0.
use crate::cbuffer::CbWriter;
use crate::compile::{CompiledPair, Reflection, SrvKind};
use crate::cs_settings::{reflected_fields, FeatureCache};
use crate::device::Gpu;
use crate::material::{
    pipe, receives_shadows, shadow_receiver, write_bones, write_material, write_skin_flags,
    write_up, Bound, Pipe, ProjectedLayer,
};
use crate::mesh::GpuMesh;
use crate::permutation;
#[cfg(feature = "test-hooks")]
use crate::scene::Scene;
use crate::scene::{
    world_rows, write_static, LightValues, Mat3x4, PointValues, SceneFields, View, ViewValues,
};
use nif::material::MaterialState;
use std::collections::BTreeSet;
use std::sync::Arc;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11PixelShader, ID3D11ShaderResourceView, ID3D11VertexShader,
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BUFFER_DESC, D3D11_USAGE_DEFAULT,
};

/// A cbuffer of one stage: its slot, the writer, where the scene fields live in it, the GPU buffer, and whether
/// the writer changed since the last upload.
pub struct Cb {
    pub slot: u32,
    pub writer: CbWriter,
    pub fields: SceneFields,
    pub buffer: ID3D11Buffer,
    pub dirty: bool,
}

/// A compute pass's cbuffers for this frame, uploaded: the static block, the feature values, the lights and the camera,
/// with the identity as its world ([`crate::Composite::write_frame`]).
pub(crate) fn write_cbs(
    gpu: &Gpu,
    cbs: &mut [Cb],
    f: &FrameInputs,
    feature_values: &[(String, Vec<f64>)],
) {
    const IDENT: Mat3x4 = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let world = world_rows(f.view, &IDENT);
    for cb in cbs {
        write_static(&mut cb.writer, feature_values);
        cb.fields.write_lights(&mut cb.writer, f.lights);
        cb.fields.write_point(&mut cb.writer, f.point);
        cb.fields.write_view(&mut cb.writer, f.view_values, &world);
        upload(gpu, cb);
    }
}

/// One zero-initialised [`Cb`] per reflected cbuffer, scene fields resolved, marked dirty.
pub fn cbuffers(gpu: &Gpu, r: &Reflection) -> Result<Vec<Cb>, String> {
    r.cbuffers
        .iter()
        .map(|l| {
            let writer = CbWriter::new(l);
            let d = D3D11_BUFFER_DESC {
                ByteWidth: writer.bytes().len().max(16) as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let mut b = None;
            // SAFETY: descriptor is a local; no initial data.
            unsafe { gpu.device.CreateBuffer(&d, None, Some(&mut b)) }
                .map_err(|e| gpu.fail(&format!("CreateBuffer({})", l.name), e))?;
            Ok(Cb {
                slot: l.slot,
                fields: SceneFields::resolve(&writer),
                writer,
                buffer: b.ok_or("CreateBuffer returned no buffer")?,
                dirty: true,
            })
        })
        .collect()
}

/// Everything needed to draw one shape.
pub struct ShapeDraw {
    pub name: std::sync::Arc<str>,
    pub vs: ID3D11VertexShader,
    pub ps: ID3D11PixelShader,
    pub mesh: GpuMesh,
    pub vs_cbs: Vec<Cb>,
    pub ps_cbs: Vec<Cb>,
    /// (register, view) for every SRV the PS reflects.
    pub srvs: Vec<(u32, ID3D11ShaderResourceView)>,
    /// The PS reflects `SharedData::DepthTexture` at [`DEPTH_TEXTURE`] (CS hair self-shadow): render binds the scene
    /// depth there over the `srvs` default (Note GX1).
    pub reads_depth: bool,
    pub samplers: Vec<u32>,
    pub model: Mat3x4,
    /// Where each bone of a skin holds its vertices; None at rest.
    pub bones: Option<std::sync::Arc<Vec<Mat3x4>>>,
    pub blend: bool,
    /// Blend pair, cull and depth state; built-ins keep [`Pipe::FIXED`].
    pub pipe: Pipe,
    /// Built from the DEFERRED permutation: draws with all 8 render targets bound.
    pub deferred: bool,
    /// PS registers render binds the env cube at, after `srvs` (true = EnvReflectionsTexture, false = EnvTexture).
    pub env_regs: Vec<(u32, bool)>,
    pub skinned: bool,
    /// Registers bound to a real texture (not a 1×1 default); the PBR flags and `EnvmapData.y` read it.
    pub bound: Bound,
    /// The material this draw was built (or last rebound) with: the slot -> register map its `srvs` follow. A
    /// pending edit's newer material lives on the shape, not here.
    pub built: MaterialState,
    /// New or rewritten since the last frame: the next [`ShapeDraw::update`] writes the light and view fields
    /// whatever changed.
    pub stale: bool,
    /// The program's reflected cbuffer names, namespace-stripped (VS + PS): what `cs_settings::feature_data` keys
    /// its CS-build exceptions on (P1-D).
    pub fields: Arc<BTreeSet<String>>,
    /// This draw's FeatureData values, kept between edits (key and clearing events: [`FeatureCache`]).
    pub fv: Option<FeatureCache>,
}

/// The VS/PS pair of a permutation, compiled and created once per renderer; its users share it.
pub struct Program {
    pub pair: Arc<CompiledPair>,
    pub vs_obj: ID3D11VertexShader,
    pub ps_obj: ID3D11PixelShader,
    /// The reflected names of both stages ([`reflected_fields`]).
    pub fields: Arc<BTreeSet<String>>,
}

pub fn create_program(gpu: &Gpu, pair: Arc<CompiledPair>) -> Result<Program, String> {
    let (vs, ps) = (&pair.vs, &pair.ps);
    let (mut v, mut p) = (None, None);
    // SAFETY: bytecode slices are valid for the calls; out-pointers are locals.
    unsafe {
        gpu.device
            .CreateVertexShader(&vs.bytecode, None, Some(&mut v))
            .map_err(|e| gpu.fail("CreateVertexShader", e))?;
        gpu.device
            .CreatePixelShader(&ps.bytecode, None, Some(&mut p))
            .map_err(|e| gpu.fail("CreatePixelShader", e))?;
    }
    Ok(Program {
        vs_obj: v.ok_or("no vertex shader")?,
        ps_obj: p.ok_or("no pixel shader")?,
        fields: Arc::new(reflected_fields(
            vs.reflection.cbuffers.iter().chain(&ps.reflection.cbuffers),
        )),
        pair,
    })
}

/// CS's `SharedData::DepthTexture` register (SharedData.hlsli:538).
pub const DEPTH_TEXTURE: u32 = 17;

/// The PS reads the scene depth: `SharedData::DepthTexture` at t17 (SharedData.hlsli:538), reflected with or without
/// its namespace. PhysicalSky's `TexVolLum` (PhysicalSky/Common.hlsli:516) is also t17 but holds volumetric
/// luminance, so binding the depth copy over it would be wrong: only these two names match.
pub fn reads_depth(r: &Reflection) -> bool {
    r.srvs.iter().any(|s| {
        s.1 == DEPTH_TEXTURE && matches!(s.0.as_str(), "SharedData::DepthTexture" | "DepthTexture")
    })
}

/// Which reflected SRV kind lives at `reg`, if the PS reads it.
pub fn srv_kind_at(r: &Reflection, reg: u32) -> Option<SrvKind> {
    r.srvs.iter().find(|s| s.1 == reg).map(|s| s.2)
}

/// What changed since the last frame, plus the values computed once per frame.
pub struct FrameInputs<'a> {
    pub view: &'a View,
    pub view_values: &'a ViewValues,
    pub lights: &'a LightValues,
    /// Point light, camera-relative: rewritten when the lights or the eye change.
    pub point: &'a PointValues,
    pub lights_changed: bool,
    pub view_changed: bool,
}

pub(crate) fn upload(gpu: &Gpu, cb: &Cb) {
    // SAFETY: the buffer was created with exactly `bytes().len()` bytes (≥ 16).
    unsafe {
        gpu.ctx
            .UpdateSubresource(&cb.buffer, 0, None, cb.writer.bytes().as_ptr() as _, 0, 0)
    };
}

impl ShapeDraw {
    /// Writes only what changed (03 §7) through the resolved fields and uploads only the cbuffers it touched.
    /// Returns the number of uploads.
    pub fn update(&mut self, gpu: &Gpu, f: &FrameInputs) -> usize {
        let full = std::mem::take(&mut self.stale);
        let (lights, view) = (full || f.lights_changed, full || f.view_changed);
        let world = if view {
            world_rows(f.view, &self.model)
        } else {
            [0.0; 12]
        };
        let mut uploads = 0;
        for cb in self.vs_cbs.iter_mut().chain(self.ps_cbs.iter_mut()) {
            if lights && cb.fields.write_lights(&mut cb.writer, f.lights) {
                cb.dirty = true;
            }
            if (lights || view) && cb.fields.write_point(&mut cb.writer, f.point) {
                cb.dirty = true;
            }
            if view && cb.fields.write_view(&mut cb.writer, f.view_values, &world) {
                cb.dirty = true;
            }
            if cb.dirty {
                upload(gpu, cb);
                cb.dirty = false;
                uploads += 1;
            }
        }
        uploads
    }

    /// P0's writer, kept as the reference for the pixel-identity test: the whole scene by name into every
    /// cbuffer, every frame, and every cbuffer uploaded. Returns the number of uploads.
    #[cfg(feature = "test-hooks")]
    pub fn update_by_name(
        &mut self,
        gpu: &Gpu,
        scene: &Scene,
        view: &View,
        feature_values: &[(String, Vec<f64>)],
    ) -> usize {
        let mut uploads = 0;
        for cb in self.vs_cbs.iter_mut().chain(self.ps_cbs.iter_mut()) {
            scene.write(&mut cb.writer, view, &self.model, feature_values);
            write_skin_flags(&mut cb.writer, &self.built, &self.bound);
            upload(gpu, cb);
            cb.dirty = false;
            uploads += 1;
        }
        self.stale = false;
        uploads
    }

    /// A cbuffer edit (03 §1.3): every writer back to zero, then the material and the static block, so no field
    /// of the previous material survives. The light and view fields come back with the next update (`stale`).
    /// `shadows`: the renderer's shadows are on (the shadow bits go to a [`shadow_receiver`] only, Note IH3).
    pub fn rewrite_material(
        &mut self,
        m: &MaterialState,
        linear_lighting: bool,
        feature_values: &[(String, Vec<f64>)],
        fixed: bool,
        projected: Option<(&ProjectedLayer, bool)>,
        shadows: bool,
    ) {
        let receives = shadows && shadow_receiver(m, fixed);
        for cb in self.vs_cbs.iter_mut().chain(self.ps_cbs.iter_mut()) {
            cb.writer.zero();
            write_material(
                &mut cb.writer,
                m,
                &self.bound,
                linear_lighting,
                projected.map(|(l, srgb)| (l, &self.model, srgb)),
                receives,
            );
            write_bones(
                &mut cb.writer,
                &self.model,
                self.bones.as_deref().map(|b| &b[..]),
            );
            write_static(&mut cb.writer, feature_values);
            write_skin_flags(&mut cb.writer, m, &self.bound);
            cb.dirty = true;
        }
        self.blend = m.blend();
        self.pipe = if fixed { Pipe::FIXED } else { pipe(m) };
        self.stale = true;
    }

    /// Another place, or other bones. `up`: a projected layer lies on the shape, which follows.
    pub fn place(&mut self, world: &Mat3x4, bones: Option<std::sync::Arc<Vec<Mat3x4>>>, up: bool) {
        (self.model, self.bones) = (*world, bones);
        self.stale = true;
        // The next frame writes the place itself. Hundreds of shapes can move at once: no name is looked up for nothing.
        let skinned = self.skinned;
        let cbs = self.vs_cbs.iter_mut().chain(self.ps_cbs.iter_mut());
        for cb in cbs.filter(|_| skinned || up) {
            let bones = self.bones.as_deref().map(|b| &b[..]);
            cb.dirty |= skinned && write_bones(&mut cb.writer, world, bones);
            cb.dirty |= up && write_up(&mut cb.writer, world);
        }
    }

    /// Only the shadow bits of `PixelShaderDescriptor` for `shadows` (Note IH3), by this draw's own blend and depth
    /// state ([`receives_shadows`]); every other field stays. A draw kept on screen while its shape's edit compiles,
    /// or after the edit failed, holds the constants of the material it last applied, which a rewrite from the
    /// shape's newer material would replace.
    pub fn set_shadow_bits(&mut self, shadows: bool) {
        let on = shadows && receives_shadows(self.blend, &self.pipe);
        for cb in self.vs_cbs.iter_mut().chain(self.ps_cbs.iter_mut()) {
            if cb.writer.set_bits_u32(
                "PixelShaderDescriptor",
                permutation::SHADOW_DIR | permutation::DEF_SHADOW,
                on,
            ) {
                cb.dirty = true;
            }
        }
    }
}

#[cfg(test)]
mod reads_depth_tests {
    use super::reads_depth;
    use crate::compile::{Reflection, SrvKind};

    fn at(name: &str, reg: u32) -> Reflection {
        Reflection {
            srvs: vec![(name.to_string(), reg, SrvKind::Tex2D)],
            ..Reflection::default()
        }
    }

    #[test]
    fn only_the_depth_texture_at_t17_reads_depth() {
        assert!(!reads_depth(&at("PhysicalSky::TexVolLum", 17)));
        assert!(!reads_depth(&at("TexVolLum", 17)));
        assert!(reads_depth(&at("SharedData::DepthTexture", 17)));
        assert!(reads_depth(&at("DepthTexture", 17)));
        assert!(!reads_depth(&at("DepthTexture", 16)));
        assert!(!reads_depth(&at("SSPLS::LinearDepthTexture", 17)));
    }
}
