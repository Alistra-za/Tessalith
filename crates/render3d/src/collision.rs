//! Collision over the picture (Note KW): each body see-through with its edges, in the colour of what moves it, and faint
//! where the model covers it. Repo-owned shader. Drawn last into the display target alone, so no pass of CS sees it.
use crate::background::compile_source;
use crate::device::Gpu;
use crate::mesh::buffer;
use crate::parse::{ParsedBody, ShapeId};
use crate::scene::{dot, sub, View};
use nif::collision::{Body, Kind};
use nif::graph::Mat3x4;
use std::sync::Arc;
use windows::core::s;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32G32B32_FLOAT;

type Sphere = ([f32; 3], f32);

/// Its name, and linear; readable on a light and a dark background.
pub fn colour(kind: Kind) -> (&'static str, [f32; 3]) {
    match kind {
        Kind::Fixed => ("blue", [0.05, 0.25, 1.0]),
        Kind::Animated => ("orange", [1.0, 0.3, 0.02]),
        Kind::Physics => ("green", [0.03, 0.6, 0.12]),
        Kind::Trigger => ("purple", [0.75, 0.08, 0.9]),
    }
}

/// How much of a face and of an edge is seen: in front of the model, and behind it.
const SEEN: [f32; 2] = [0.35, 0.9];
const COVERED: [f32; 2] = [0.08, 0.25];

pub const SOURCE: &str = r#"
cbuffer Body : register(b0)
{
    row_major float4x4 ViewProj;
    row_major float4x4 World;   // to camera-relative
    float4 Colour;              // rgb: linear; w: how much of it is seen
    float4 Params;              // x: 1 when the readback does not sRGB-encode; y: 1 for edges
};

struct VsOut { float4 pos : SV_Position; float3 p : TEXCOORD0; };

VsOut vs(float3 p : POSITION)
{
    VsOut o;
    o.p = mul(World, float4(p, 1.0)).xyz;
    o.pos = mul(ViewProj, float4(o.p, 1.0));
    return o;
}

float4 ps(VsOut i) : SV_Target
{
    float3 n = cross(ddx(i.p), ddy(i.p));
    float l = length(n) * length(i.p);
    float facing = l > 0.0 && Params.y < 0.5 ? abs(dot(n, i.p)) / l : 1.0;
    float3 c = Colour.rgb * (0.4 + 0.6 * facing);
    if (Params.x > 0.5)
        c = c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1.0 / 2.4) - 0.055;
    return float4(c, Colour.w);
}
"#;

/// The smallest sphere around two.
pub fn both(a: Sphere, b: Sphere) -> Sphere {
    let d = sub(b.0, a.0);
    let apart = dot(d, d).sqrt();
    if apart + b.1 <= a.1 {
        return a;
    }
    if apart + a.1 <= b.1 {
        return b;
    }
    let r = (apart + a.1 + b.1) / 2.0;
    let t = (r - a.1) / apart;
    ([0, 1, 2].map(|k| a.0[k] + d[k] * t), r)
}

/// A loaded body and where it is now.
pub(crate) struct Solid {
    pub id: ShapeId,
    body: Arc<Body>,
    rest: Mat3x4,
    world: Mat3x4,
    /// In the world.
    pub sphere: Sphere,
    vertices: Option<(ID3D11Buffer, u32)>,
}

impl Solid {
    /// `None` when there is nothing to draw, or nowhere a camera can look.
    pub fn new(p: &ParsedBody) -> Option<Solid> {
        Some(Solid {
            id: p.id,
            sphere: sphere(&p.body, &p.world)?,
            body: p.body.clone(),
            rest: p.world,
            world: p.world,
            vertices: None,
        })
    }

    /// Puts it at `to`, or back to where it was loaded.
    pub fn place(&mut self, to: Option<&Mat3x4>) {
        let to = to.unwrap_or(&self.rest);
        if let Some(s) = sphere(&self.body, to).filter(|_| *to != self.world) {
            (self.world, self.sphere) = (*to, s);
        }
    }
}

/// Every corner of a body in the world.
pub fn points<'a>(b: &'a Body, world: &'a Mat3x4) -> impl Iterator<Item = [f32; 3]> + Clone + 'a {
    let corners = b.solids.iter().flat_map(|s| s.triangles.as_flattened());
    corners.map(|p| crate::effect::placed(p, world))
}

fn sphere(b: &Body, world: &Mat3x4) -> Option<Sphere> {
    let reach = |p: [f32; 3]| p.iter().all(|v| v.abs() < 1e15);
    let all = points(b, world);
    let near = all.clone().all(reach);
    crate::effect::around(all).filter(|_| near).map(|s| s.0)
}

/// The compiled pass and its states.
pub(crate) struct Pass {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    cb: ID3D11Buffer,
    /// In front of what is drawn, and behind it.
    depth: [ID3D11DepthStencilState; 2],
    blend: ID3D11BlendState,
    /// Faces and edges.
    raster: [ID3D11RasterizerState; 2],
}

/// Two matrices and two float4.
const FLOATS: usize = 16 + 16 + 4 + 4;

impl Pass {
    pub fn new(gpu: &Gpu) -> Result<Pass, String> {
        let vs_code = compile_source(SOURCE, c"collision.hlsl", "vs", "vs_5_0")?;
        let ps_code = compile_source(SOURCE, c"collision.hlsl", "ps", "ps_5_0")?;
        let fail = |e| gpu.fail("collision pass", e);
        let position = D3D11_INPUT_ELEMENT_DESC {
            SemanticName: s!("POSITION"),
            Format: DXGI_FORMAT_R32G32B32_FLOAT,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            ..Default::default()
        };
        let bd = D3D11_BUFFER_DESC {
            ByteWidth: (FLOATS * 4) as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut blend = D3D11_BLEND_DESC::default();
        blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let depth = |func| {
            let d = D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
                DepthFunc: func,
                ..Default::default()
            };
            let mut out = None;
            // SAFETY: descriptor and out-pointer are locals.
            unsafe { gpu.device.CreateDepthStencilState(&d, Some(&mut out)) }.map_err(fail)?;
            out.ok_or_else(|| "no collision depth state".to_string())
        };
        let raster = |fill| {
            let d = D3D11_RASTERIZER_DESC {
                FillMode: fill,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: true.into(),
                // Towards the camera: a box often lies in the very surface it stands for.
                DepthBias: -200,
                SlopeScaledDepthBias: -1.0,
                ..Default::default()
            };
            let mut out = None;
            // SAFETY: descriptor and out-pointer are locals.
            unsafe { gpu.device.CreateRasterizerState(&d, Some(&mut out)) }.map_err(fail)?;
            out.ok_or_else(|| "no collision rasteriser state".to_string())
        };
        let (mut vs, mut ps, mut layout, mut cb, mut bs) = (None, None, None, None, None);
        // SAFETY: descriptors and bytecode outlive the calls; out-pointers are locals.
        unsafe {
            let d = &gpu.device;
            d.CreateVertexShader(&vs_code, None, Some(&mut vs))
                .map_err(fail)?;
            d.CreatePixelShader(&ps_code, None, Some(&mut ps))
                .map_err(fail)?;
            d.CreateInputLayout(&[position], &vs_code, Some(&mut layout))
                .map_err(fail)?;
            d.CreateBuffer(&bd, None, Some(&mut cb)).map_err(fail)?;
            d.CreateBlendState(&blend, Some(&mut bs)).map_err(fail)?;
        }
        Ok(Pass {
            vs: vs.ok_or("no collision vertex shader")?,
            ps: ps.ok_or("no collision pixel shader")?,
            layout: layout.ok_or("no collision input layout")?,
            cb: cb.ok_or("no collision buffer")?,
            depth: [
                depth(D3D11_COMPARISON_LESS_EQUAL)?,
                depth(D3D11_COMPARISON_GREATER)?,
            ],
            blend: bs.ok_or("no collision blend state")?,
            raster: [raster(D3D11_FILL_SOLID)?, raster(D3D11_FILL_WIREFRAME)?],
        })
    }

    /// Draws into the bound target (viewport, display target alone and depth already set). The rasteriser, blend and
    /// depth states stay bound: the frame puts its own back. `encode`: the readback does not sRGB-encode.
    pub fn draw(
        &self,
        gpu: &Gpu,
        solids: &mut [Solid],
        view: &View,
        encode: bool,
    ) -> Result<(), String> {
        for solid in solids {
            let (vertices, n) = match &solid.vertices {
                Some(v) => v,
                None => {
                    let all = solid.body.solids.iter().flat_map(|s| &s.triangles);
                    let bytes: Vec<u8> = all
                        .flat_map(|t| t.as_flattened())
                        .flat_map(|v| v.to_le_bytes())
                        .collect();
                    let n = (bytes.len() / 12) as u32;
                    let made = buffer(gpu, &bytes, D3D11_BIND_VERTEX_BUFFER)?;
                    solid.vertices.insert((made, n))
                }
            };
            let mut floats = [0.0f32; FLOATS];
            floats[..16].copy_from_slice(view.view_proj.as_flattened());
            floats[16..28].copy_from_slice(view.world(&solid.world).as_flattened());
            floats[31] = 1.0;
            floats[32..35].copy_from_slice(&colour(solid.body.kind).1);
            floats[36] = f32::from(u8::from(encode));
            for (depth, seen) in self.depth.iter().zip([SEEN, COVERED]).rev() {
                for (edges, raster) in self.raster.iter().enumerate() {
                    (floats[35], floats[37]) = (seen[edges], edges as f32);
                    // SAFETY: every object belongs to `gpu.device`; `floats` holds the buffer's `FLOATS` × 4 bytes,
                    // and the vertex buffer `n` positions of 12 bytes.
                    unsafe {
                        let ctx = &gpu.ctx;
                        ctx.UpdateSubresource(&self.cb, 0, None, floats.as_ptr() as _, 0, 0);
                        ctx.OMSetDepthStencilState(depth, 0);
                        ctx.OMSetBlendState(&self.blend, None, 0xffff_ffff);
                        ctx.RSSetState(raster);
                        ctx.IASetInputLayout(&self.layout);
                        ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        ctx.IASetVertexBuffers(
                            0,
                            1,
                            Some(&Some(vertices.clone())),
                            Some(&12),
                            Some(&0),
                        );
                        ctx.VSSetShader(&self.vs, None);
                        ctx.PSSetShader(&self.ps, None);
                        ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
                        ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
                        ctx.Draw(*n, 0);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sphere_around_two_holds_both() {
        let (a, b) = (([0.0; 3], 2.0), ([10.0, 0.0, 0.0], 1.0));
        assert_eq!(both(a, b), ([4.5, 0.0, 0.0], 6.5));
        assert_eq!(both(b, a), both(a, b));
        let inside = ([1.0, 0.0, 0.0], 0.5);
        assert_eq!((both(a, inside), both(inside, a)), (a, a));
        assert_eq!(both(a, a), a);
    }
}
