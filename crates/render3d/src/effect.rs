//! Shapes with a `BSEffectShaderProperty`, drawn by CS's `Effect.hlsl` (Note KM). Which switches a mesh asks for and
//! what the constants hold was read from draws the game made (`plan/effects`, RenderDoc captures of CS 1.9.0).
use crate::cbuffer::CbWriter;
use crate::compile::to_defines;
use crate::material::pipe;
use crate::parse::ParsedEffect;
use crate::permutation::{Defines, Stage};
use crate::scene::{srgb_to_linear, PointLight, View};
use nif::geom::Mesh;
use nif::graph::Mat3x4;

pub const SOURCE: &str = "Effect.hlsl";
/// `TexDepthSamplerEffect`: the scene depth behind a soft effect.
pub const DEPTH_REGISTER: u32 = 3;
/// The texture registers of an effect: the source and the greyscale palette.
pub const SOURCE_REGISTER: u32 = 0;
pub const PALETTE_REGISTER: u32 = 4;

// `ShaderCache::EffectShaderFlags`, the engine's technique bits.
const VC: u32 = 1 << 0;
const TEXCOORD: u32 = 1 << 1;
const ATLAS_INDEX: u32 = 1 << 2;
const SKINNED: u32 = 1 << 3;
const NORMALS: u32 = 1 << 4;
const TEXTURE: u32 = 1 << 6;
const ATLAS: u32 = 1 << 7;
const FALLOFF: u32 = 1 << 8;
const ADD_BLEND: u32 = 1 << 10;
const MULT_BLEND: u32 = 1 << 11;
const PARTICLES: u32 = 1 << 12;
const BLOOD: u32 = 1 << 14;
const LIGHTING: u32 = 1 << 16;
const SOFT: u32 = 1 << 18;
const GREY_TO_COLOUR: u32 = 1 << 19;
const GREY_TO_ALPHA: u32 = 1 << 20;

const NAMES: [(u32, &str); 16] = [
    (VC, "VC"),
    (TEXCOORD, "TEXCOORD"),
    (ATLAS_INDEX, "TEXCOORD_INDEX"),
    (SKINNED, "SKINNED"),
    (NORMALS, "NORMALS"),
    (TEXTURE, "TEXTURE"),
    (ATLAS, "INDEXED_TEXTURE"),
    (FALLOFF, "FALLOFF"),
    (ADD_BLEND, "ADDBLEND"),
    (MULT_BLEND, "MULTBLEND"),
    (PARTICLES, "PARTICLES"),
    (BLOOD, "BLOOD"),
    (LIGHTING, "LIGHTING"),
    (SOFT, "SOFT"),
    (GREY_TO_COLOUR, "GRAYSCALE_TO_COLOR"),
    (GREY_TO_ALPHA, "GRAYSCALE_TO_ALPHA"),
];

const fn bit(v: u32, b: u32) -> bool {
    v & (1 << b) != 0
}

/// The engine's technique bits for `e`.
pub fn descriptor(e: &ParsedEffect) -> u32 {
    let (f1, f2) = (e.effect.slsf1, e.effect.slsf2);
    let falloff = bit(f1, 6) && !e.mesh.normals.is_empty();
    let blend = pipe(&e.state).blend;
    let atlas = e.particles.as_ref().is_some_and(|p| !p.atlas.is_empty());
    [
        // From the mesh, not SLSF2.5, which the engine sets itself (owner; seen on an effect draw, Note OG).
        (e.state.has_vertex_colors, VC),
        (true, TEXCOORD),
        (e.state.skinned, SKINNED),
        (falloff, NORMALS | FALLOFF),
        (!e.effect.source.norm.is_empty(), TEXTURE),
        (blend == Some((6, 0)), ADD_BLEND),
        (blend == Some((4, 1)), MULT_BLEND),
        (bit(f2, 17), BLOOD),
        // The game leaves it off for particles, whatever their flag says.
        (bit(f2, 30) && e.particles.is_none(), LIGHTING),
        (e.particles.is_some(), PARTICLES),
        (atlas, ATLAS_INDEX | ATLAS),
        (bit(f1, 30), SOFT),
        (bit(f1, 4), GREY_TO_COLOUR),
        (bit(f1, 5), GREY_TO_ALPHA),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .fold(0, |d, (_, b)| d | b)
}

/// The texture path register `reg` reads; empty for one the mesh doesn't name.
pub fn texture(e: &ParsedEffect, reg: u32) -> &str {
    match reg {
        SOURCE_REGISTER => &e.effect.source.norm,
        PALETTE_REGISTER => &e.effect.greyscale.norm,
        _ => "",
    }
}

pub fn is_soft(e: &ParsedEffect) -> bool {
    descriptor(e) & SOFT != 0
}

/// The game draws a decal (SLSF1.26, .27) a little nearer, so it does not fight with the surface it lies on.
pub fn is_decal(e: &ParsedEffect) -> bool {
    bit(e.effect.slsf1, 26) || bit(e.effect.slsf1, 27)
}

/// CS gives both stages the same list.
pub fn defines(e: &ParsedEffect, stage: Stage, features: &[&str]) -> Defines {
    let d = descriptor(e);
    let stage = match stage {
        Stage::Vertex => "VSHADER",
        Stage::Pixel => "PSHADER",
    };
    let own = NAMES.iter().filter(|(b, _)| d & b != 0).map(|(_, n)| *n);
    to_defines(
        std::iter::once(stage)
            .chain(own)
            .chain(features.iter().copied()),
    )
}

/// The constants that come from the mesh alone. Call after the static block: it writes some of the same names.
pub fn write(w: &mut CbWriter, e: &ParsedEffect, linear_lighting: bool) {
    let (d, p) = (descriptor(e), &e.effect.params);
    let [r, g, b, a] = p.base_color;
    // The palette is looked up by the raw colour, and its colour scaled in the shader.
    let base = match d & GREY_TO_COLOUR != 0 {
        true => [r, g, b],
        false if linear_lighting && d & BLOOD == 0 => {
            [r, g, b].map(|c| srgb_to_linear(c) * p.base_color_scale)
        }
        false => [r, g, b].map(|c| c * p.base_color_scale),
    };
    w.set("BaseColor", &[base[0], base[1], base[2], a]);
    w.set("BaseColorScale", &[p.base_color_scale, 0.0, 0.0, 0.0]);
    w.set("PropertyColor", &[1.0; 4]);
    let [u, v] = p.uv_offset;
    w.set("TexcoordOffset", &[u, v, p.uv_scale[0], p.uv_scale[1]]);
    w.set("FalloffData", &p.falloff);
    if let Some(s) = &e.particles {
        w.set("IndexedTexCoord", s.atlas.as_flattened());
    }
    w.set("SoftMateralVSParams", &[soft_depth(e), 0.0, 0.0, 0.0]);
    // The game has 1 / 1.2 here, for effects and surfaces alike; the preview scales neither.
    w.set("FogNearColor", &[0.0, 0.0, 0.0, 1.0]);
    let tested = e.state.alpha.filter(|a| a.test());
    let threshold = tested.map_or(0.0, |a| f32::from(a.threshold) / 255.0);
    w.set("AlphaTestRefRS", &[threshold]);
    let pixel = GREY_TO_COLOUR | GREY_TO_ALPHA;
    w.set_u32("PixelShaderDescriptor", &[d & pixel]);
    w.set_u32("VertexShaderDescriptor", &[d & !pixel]);
    // CS's SourceAlphaBlend. Its InWorld stays off: that reads shadow maps the preview does not make.
    let over = matches!(pipe(&e.state).blend, Some((6, 0 | 7))) && !bit(e.effect.slsf2, 19);
    w.set_u32("ExtraShaderDescriptor", &[u32::from(over) << 8]);
}

/// Both stages divide by it.
fn soft_depth(e: &ParsedEffect) -> f32 {
    e.effect.params.soft_falloff_depth.max(1e-3)
}

/// The constants a soft effect compares depths with, which follow the camera.
pub fn write_depth(w: &mut CbWriter, e: &ParsedEffect, near: f32, far: f32) -> bool {
    let p = &e.effect.params;
    let influence = f32::from(p.lighting_influence) / 255.0;
    let a = w.set(
        "LightingInfluence",
        &[influence, near * far / soft_depth(e), 0.0, 0.0],
    );
    let b = w.set("CameraDataEffect", &[0.0, near, far - near, 0.0]);
    a || b
}

/// Light 0 of a lit effect (SLSF2.30) is the preview's point light, in the space the vertex shader hands
/// `GetLightingColor` as `MSPosition`: the mesh's own, or camera-relative for a skin. The shader scales the colour.
pub fn write_point(
    w: &mut CbWriter,
    e: &ParsedEffect,
    light: &PointLight,
    model: &Mat3x4,
    eye: [f32; 3],
) -> bool {
    if descriptor(e) & LIGHTING == 0 {
        return false;
    }
    // (position, how much larger the world is than that space, squared)
    let place = match e.state.skinned {
        true => Some((crate::scene::sub(light.position, eye), 1.0)),
        false => inverse(model).map(|i| {
            let scale2 = model.iter().map(|row| row[0] * row[0]).sum();
            (placed(&light.position, &i), scale2)
        }),
    };
    let brightness = place.map_or(0.0, |_| light.brightness.max(0.0));
    let (at, scale2) = place.unwrap_or_default();
    let radius = light.radius.max(1e-3);
    // The shader adds up four lights' fades for light 0's colour: the other three stand far past their radius.
    let lanes = |ours: f32, rest: f32| [ours, rest, rest, rest];
    let mut any = false;
    for (name, v) in [
        ("PLightPositionX", lanes(at[0], 1e6)),
        ("PLightPositionY", lanes(at[1], 1e6)),
        ("PLightPositionZ", lanes(at[2], 1e6)),
        (
            "PLightingRadiusInverseSquared",
            lanes(scale2 / (radius * radius), 1.0),
        ),
        ("PLightColorR", lanes(brightness, 0.0)),
        ("PLightColorG", lanes(brightness, 0.0)),
        ("PLightColorB", lanes(brightness, 0.0)),
    ] {
        any |= w.set(name, &v);
    }
    any
}

/// The inverse of an affine transform; `None` for one that flattens.
pub(crate) fn inverse(m: &Mat3x4) -> Option<Mat3x4> {
    let c = |r: usize, k: usize| {
        let (a, b, d, e) = ((r + 1) % 3, (r + 2) % 3, (k + 1) % 3, (k + 2) % 3);
        m[a][d] * m[b][e] - m[a][e] * m[b][d]
    };
    let det: f32 = (0..3).map(|k| m[0][k] * c(0, k)).sum();
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let mut out = [[0.0; 4]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (k, v) in row.iter_mut().take(3).enumerate() {
            *v = c(k, r) / det;
        }
        row[3] = -(0..3).map(|k| row[k] * m[k][3]).sum::<f32>();
    }
    Some(out)
}

/// Where a shape is for the draw order: the middle the file gives it, else that of its vertices.
/// shortcut: in game a skinned shape's middle comes from its bones' spheres; read those if a mesh shows another order.
pub fn sort_centre(mesh: &Mesh, world: &Mat3x4, bones: Option<&[Mat3x4]>) -> Option<[f32; 3]> {
    match mesh.centre.filter(|_| bones.is_none()) {
        Some(c) => Some(placed(&c, world)).filter(|c| c.iter().all(|v| v.is_finite())),
        None => sphere(mesh, world, bones).map(|s| s.0),
    }
}

pub(crate) fn placed(p: &[f32; 3], world: &Mat3x4) -> [f32; 3] {
    world.map(|t| t[0] * p[0] + t[1] * p[1] + t[2] * p[2] + t[3])
}

/// Where the vertices of a shape are, by its place or by its bones.
pub fn points<'a>(
    mesh: &'a Mesh,
    world: &'a Mat3x4,
    bones: Option<&'a [Mat3x4]>,
) -> impl Iterator<Item = [f32; 3]> + Clone + 'a {
    let at = move |(i, p): (usize, &[f32; 3])| match bones {
        Some(b) => nif::geom::bend(mesh, i, b),
        None => placed(p, world),
    };
    mesh.positions.iter().enumerate().map(at)
}

/// The sphere around `points`, its middle that of their box, and the lowest of them.
pub fn around(points: impl Iterator<Item = [f32; 3]> + Clone) -> Option<(([f32; 3], f32), f32)> {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let mut any = false;
    for q in points.clone() {
        any = true;
        for k in 0..3 {
            (lo[k], hi[k]) = (lo[k].min(q[k]), hi[k].max(q[k]));
        }
    }
    let c = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let far = |p: [f32; 3]| (0..3).map(|k| (p[k] - c[k]).powi(2)).sum::<f32>().sqrt();
    any.then(|| ((c, points.map(far).fold(0.0, f32::max)), lo[2]))
}

/// [`around`] for bent points, asking for each once: a skinned vertex costs its bones each time. `buf` is scratch, kept
/// by the caller, so that a pose allocates only when it needs more room than any before it.
pub fn around_once(
    points: impl Iterator<Item = [f32; 3]>,
    buf: &mut Vec<[f32; 3]>,
) -> Option<(([f32; 3], f32), f32)> {
    buf.clear();
    buf.extend(points);
    around(buf.iter().copied())
}

/// The bounding sphere of a shape; `None` when it has no vertex, or its place is no finite number.
pub fn sphere(mesh: &Mesh, world: &Mat3x4, bones: Option<&[Mat3x4]>) -> Option<([f32; 3], f32)> {
    if mesh.positions.is_empty() {
        return None;
    }
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for q in points(mesh, world, bones) {
        // Room for the camera, which squares distances.
        if q.iter().any(|v| v.is_nan() || v.abs() >= 1e15) {
            return None;
        }
        for k in 0..3 {
            (lo[k], hi[k]) = (lo[k].min(q[k]), hi[k].max(q[k]));
        }
    }
    let c = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let half = [0, 1, 2].map(|k| (hi[k] - lo[k]) / 2.0);
    Some((c, crate::scene::dot(half, half).sqrt()))
}

/// How far `at` is from the eye, squared.
pub(crate) fn distance(view: &View, at: [f32; 3]) -> f32 {
    let d = crate::scene::sub(at, view.eye);
    crate::scene::dot(d, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strip of `n` vertices, each between two bones.
    fn skinned(n: usize) -> (Mesh, [Mat3x4; 2]) {
        let mesh = Mesh {
            positions: (0..n)
                .map(|i| {
                    [
                        i as f32 * 0.013,
                        (i % 7) as f32 * 0.31,
                        (i % 11) as f32 * -0.17,
                    ]
                })
                .collect(),
            bone_weights: (0..n)
                .map(|i| {
                    [
                        0.1 + (i % 9) as f32 * 0.1,
                        0.9 - (i % 9) as f32 * 0.1,
                        0.0,
                        0.0,
                    ]
                })
                .collect(),
            bone_indices: vec![[0, 1, 0, 0]; n],
            ..Mesh::default()
        };
        let turned = [
            [0.8, -0.6, 0.0, 0.3],
            [0.6, 0.8, 0.0, 0.2],
            [0.0, 0.0, 1.0, -0.4],
        ];
        let off = [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, -2.0],
            [0.0, 0.0, 1.0, 1.0],
        ];
        (mesh, [turned, off])
    }

    #[test]
    fn around_once_bends_each_vertex_once_and_gives_the_same_bits() {
        let (mesh, bones) = skinned(101);
        let world = bones[0];
        let asked = std::cell::Cell::new(0);
        let all = || points(&mesh, &world, Some(&bones));
        let bits = |b: Option<(([f32; 3], f32), f32)>| {
            let ((c, r), low) = b.unwrap();
            [c[0], c[1], c[2], r, low].map(f32::to_bits)
        };
        // What an earlier pose left there is no point of this one.
        let mut buf = Vec::with_capacity(200);
        buf.push([1e6; 3]);
        let room = (buf.as_ptr(), buf.capacity());
        let once = around_once(all().inspect(|_| asked.set(asked.get() + 1)), &mut buf);
        assert_eq!(bits(once), bits(around(all())));
        assert_eq!(asked.get(), 101);
        assert_eq!((buf.as_ptr(), buf.capacity()), room, "not reused");
    }

    #[test]
    #[ignore = "a timing: cargo test -p render3d --release time_bounds -- --ignored --nocapture"]
    fn time_bounds() {
        for n in [5_000, 100_000] {
            let (mesh, bones) = skinned(n);
            let world = bones[0];
            let all = || points(&mesh, &world, Some(std::hint::black_box(&bones[..])));
            let mut twice = vec![];
            let mut once = vec![];
            let mut buf = vec![];
            for _ in 0..201 {
                let t = std::time::Instant::now();
                std::hint::black_box(around(all()));
                twice.push(t.elapsed().as_secs_f64() * 1000.0);
                let t = std::time::Instant::now();
                std::hint::black_box(around_once(all(), &mut buf));
                once.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            twice.sort_by(f64::total_cmp);
            once.sort_by(f64::total_cmp);
            println!(
                "{n} vertices: around {:.3} ms, around_once {:.3} ms",
                twice[100], once[100]
            );
        }
    }
}
