//! CS's Subsurface Scattering on skin (SubsurfaceScattering.cpp `DrawSSS`, its default Burley mode): two compute passes
//! between the opaque deferred draws and the composite. The first takes the albedo out of RT0, the second blurs that
//! over the skin pixels and writes them back. The Lighting shader marks skin in Masks.x (Lighting.hlsl, `SSS`).
use crate::compile::{compile, to_defines, Reflection};
use crate::cs_settings::{self, FeatureCache};
use crate::device::{Gpu, Target};
use crate::draw::{cbuffers, write_cbs, Cb, FrameInputs};
use crate::source::SourceSet;
use std::collections::BTreeSet;
use std::path::Path;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11ComputeShader, ID3D11ShaderResourceView, ID3D11UnorderedAccessView,
};

const EXTRACT: &str = "SubsurfaceScattering/DiffuseExtractionCS.hlsl";
const BLUR: &str = "SubsurfaceScattering/SeparableSSSCS.hlsl";
/// Reflected SRV name → MRT index. `ColorTexture` is RT0 in the first pass and the first pass's output in the second.
const INPUTS: [(&str, usize); 3] = [
    ("MaskTexture", 6),
    ("AlbedoTexture", 3),
    ("NormalTexture", 2),
];
/// Samples per pixel. The game takes 16 and lets TAA average the noise over frames; a still has only these. Noise beside
/// a hard light edge, in 8-bit steps: 2.2 at 16, 0.6 at 64, 0.4 at 256.
const SAMPLES: u32 = 64;

struct Pass {
    cs: ID3D11ComputeShader,
    reflection: Reflection,
    cbs: Vec<Cb>,
    /// The one UAV's register.
    out: u32,
}

impl Pass {
    fn new(
        gpu: &Gpu,
        src: &SourceSet,
        name: &str,
        defines: &[String],
        cache_dir: &Path,
    ) -> Result<Pass, String> {
        let s = src.get(Path::new(name))?;
        let c = compile(&s, &to_defines(defines), "cs_5_0", cache_dir)?;
        let r = c.reflection;
        let known =
            |n: &str| n == "ColorTexture" || n == "DepthTexture" || INPUTS.iter().any(|i| i.0 == n);
        if let Some(s) = r.srvs.iter().find(|s| !known(&s.0)) {
            return Err(format!("{name}: t{} {} has no input", s.1, s.0));
        }
        if r.uavs.len() != 1 || !r.samplers.is_empty() || r.threads.contains(&0) {
            return Err(format!("{name}: unknown interface"));
        }
        let mut cs = None;
        // SAFETY: the bytecode slice is valid for the call; the out-pointer is a local.
        unsafe {
            gpu.device
                .CreateComputeShader(&c.bytecode, None, Some(&mut cs))
        }
        .map_err(|e| gpu.fail("CreateComputeShader", e))?;
        Ok(Pass {
            cs: cs.ok_or("no compute shader")?,
            cbs: cbuffers(gpu, &r)?,
            out: r.uavs[0].1,
            reflection: r,
        })
    }

    /// Dispatches over the whole of `t` and unbinds again. Nothing it reads or writes may be bound to the OM.
    fn run(
        &self,
        gpu: &Gpu,
        t: &Target,
        colour: &ID3D11ShaderResourceView,
        out: &ID3D11UnorderedAccessView,
    ) -> Result<(), String> {
        let mut srvs = vec![];
        for (name, reg, _) in &self.reflection.srvs {
            let v = match INPUTS.iter().find(|i| i.0 == name) {
                Some((_, rt)) => t.mrt[*rt].2.clone(),
                None if name == "ColorTexture" => colour.clone(),
                None => t.depth_srv.clone().ok_or("skin blur without a depth")?,
            };
            srvs.push((*reg, v));
        }
        let [x, y, _] = self.reflection.threads;
        // SAFETY: every bound object belongs to `gpu.device`; slices outlive the calls.
        unsafe {
            let ctx = &gpu.ctx;
            ctx.CSSetShader(&self.cs, None);
            for cb in &self.cbs {
                ctx.CSSetConstantBuffers(cb.slot, Some(&[Some(cb.buffer.clone())]));
            }
            for (reg, v) in &srvs {
                ctx.CSSetShaderResources(*reg, Some(&[Some(v.clone())]));
            }
            ctx.CSSetUnorderedAccessViews(self.out, 1, Some(&Some(out.clone())), None);
            ctx.Dispatch(t.width.div_ceil(x), t.height.div_ceil(y), 1);
            ctx.CSSetUnorderedAccessViews(self.out, 1, Some(&None), None);
            for (reg, _) in &srvs {
                ctx.CSSetShaderResources(*reg, Some(&[None]));
            }
            ctx.CSSetShader(None, None);
        }
        Ok(())
    }
}

pub struct Sss {
    extract: Pass,
    blur: Pass,
    fields: BTreeSet<String>,
    fv: Option<FeatureCache>,
    /// RT0 without its albedo, at the size of the target it was made for.
    temp: Option<(
        (u32, u32),
        ID3D11ShaderResourceView,
        ID3D11UnorderedAccessView,
    )>,
}

impl Sss {
    /// `defines`: the composite's.
    pub fn new(
        gpu: &Gpu,
        src: &SourceSet,
        defines: &[String],
        cache_dir: &Path,
    ) -> Result<Sss, String> {
        let mut defines = defines.to_vec();
        defines.push("BURLEY".into());
        let extract = Pass::new(gpu, src, EXTRACT, &defines, cache_dir)?;
        let blur = Pass::new(gpu, src, BLUR, &defines, cache_dir)?;
        let mut fields = cs_settings::reflected_fields(&extract.reflection.cbuffers);
        fields.extend(cs_settings::reflected_fields(&blur.reflection.cbuffers));
        Ok(Sss {
            extract,
            blur,
            fields,
            fv: None,
            temp: None,
        })
    }

    /// Blurs the skin of `t` (deferred, its opaque shapes drawn). `proj_x`: the projection's first diagonal element.
    /// The caller binds its render targets again.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        t: &Target,
        f: &FrameInputs,
        proj_x: f32,
        settings: (&cs_settings::CsSettings, u64, bool),
    ) -> Result<(), String> {
        let main = t.main_uav.as_ref().ok_or("skin blur without RT0's UAV")?;
        let size = (t.width, t.height);
        if self.temp.as_ref().is_none_or(|x| x.0 != size) {
            let (srv, uav) = crate::textures::rgba16f_rw(gpu, size.0, size.1)?;
            self.temp = Some((size, srv, uav));
        }
        let Some((_, srv, uav)) = &self.temp else {
            return Err("no texture for the skin blur".into());
        };
        let (s, revision, on) = settings;
        let fv = FeatureCache::get(&mut self.fv, s, revision, &self.fields, on, false, None);
        for pass in [&mut self.extract, &mut self.blur] {
            for cb in &mut pass.cbs {
                // CS's defaults (SubsurfaceScattering.h): human skin, then everything else, in mm.
                cb.writer.set("MeanFreePathHuman", &[1.0, 0.37, 0.3, 2.67]);
                cb.writer.set("MeanFreePathBase", &[0.56, 0.56, 0.56, 2.67]);
                cb.writer.set_u32("BurleySamples", &[SAMPLES]);
                cb.writer.set_u32("ScatterMode", &[1]);
                cb.writer
                    .set("SSSS_FOVY", &[2.0 * (1.0 / proj_x).atan().to_degrees()]);
            }
            write_cbs(gpu, &mut pass.cbs, f, &fv);
        }
        // SAFETY: no pointer is passed. RT0, the MRTs and the depth must not stay bound for writing.
        unsafe { gpu.ctx.OMSetRenderTargets(None, None) };
        self.extract.run(gpu, t, &t.mrt[0].2, uav)?;
        self.blur.run(gpu, t, srv, main)
    }
}
