//! Community Shaders' TruePBR load remap and the material cbuffer fields, from an owned `MaterialState`
//! (03 §1.2-1.3; 01 §3.1-3.4). `write_material`, `pack_specular` and `pbr_params` moved here from `draw.rs`
//! (P0 borrowed `nif::props::Lighting`).
use crate::cbuffer::CbWriter;
use crate::permutation::{defines, runtime_bits, Material, Stage};
use crate::scene::{srgb_to_linear, Mat3x4};
use nif::material::MaterialState;
use nif::props::{LightingParams, LightingTrailer};
use std::collections::HashSet;

/// Registers bound to a real (non-default) texture in one draw. `pbr_flags` reads t4, t6, t9 and t12;
/// `EnvmapData.y` reads t5.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bound {
    pub regs: HashSet<u32>,
    /// The skin detail map bound at t72 (the material file's, else CS's installed one) is BC5 (normal only).
    pub detail_bc5: bool,
}

// CS 2.1.3 `PBRShaderFlags` (BSLightingShaderMaterialPBR.h:18-36).
pub const PBR_HAS_EMISSIVE: u32 = 1;
pub const PBR_HAS_DISPLACEMENT: u32 = 2;
pub const PBR_HAS_FEATURES0: u32 = 4;
pub const PBR_HAS_FEATURES1: u32 = 8;
pub const PBR_SUBSURFACE: u32 = 16;
pub const PBR_TWO_LAYER: u32 = 32;
pub const PBR_COLORED_COAT: u32 = 64;
pub const PBR_INTERLAYER_PARALLAX: u32 = 128;
pub const PBR_COAT_NORMAL: u32 = 256;
pub const PBR_FUZZ: u32 = 512;
pub const PBR_HAIR_MARSCHNER: u32 = 1024;
pub const PBR_GLINT: u32 = 2048;
/// CS `PBR::Flags::ProjectedGlint` (PBRMath.hlsli:35): the MATO layer's glint, set by [`write_projected`].
pub const PBR_PROJECTED_GLINT: u32 = 4096;
pub const PBR_FOLIAGE: u32 = 8192;
pub const PBR_THIN_SURFACE: u32 = 16384;

/// The MATO layer's glint (CS PBR material-object JSON `glint*` keys, Note GG).
#[derive(Debug, Clone, PartialEq)]
pub struct Glint {
    pub screen_space_scale: f32,
    pub log_microfacet_density: f32,
    pub microfacet_roughness: f32,
    pub density_randomization: f32,
}

/// The CS PBR material-object (MATO) snow/ash layer the game projects onto statics (Note GG): the MATO record's
/// DATA (falloff, noise scale, colour) and the CS JSON values (PBR shapes only). Renderer-wide, like the features.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedLayer {
    pub falloff_scale: f32,
    pub falloff_bias: f32,
    pub noise_uv_scale: f32,
    /// XPMF's `materialUVScale` and `detailUVScale`: world units per tile of the projected diffuse and normal map and
    /// of the detail normal. `None`: the game's ratio to the noise (the captured `ProjectedUVParams3`).
    pub material_uv_scale: Option<f32>,
    pub detail_uv_scale: Option<f32>,
    pub colour: [f32; 3],
    pub base_color_scale: [f32; 3],
    pub roughness: f32,
    pub specular_level: f32,
    pub glint: Option<Glint>,
}

/// The layer applies to `m`: not skinned (CS's VS has no projection under SKINNED), not FaceGen (4, 5) or sparkle
/// snow (14), and on a vanilla shape not parallax (3), MLP (11) or SLSF2.24 (MLP), whose `PROJECTED_UV` branches
/// differ (Lighting.hlsl:1740-1748). TruePBR drops the parallax and MLP techniques, so a PBR shape of type 3 or 11
/// gets the layer, and a PBR SLSF2.24 is the coat (TwoLayer), which CS projects onto (Note GZ1, GZ3).
/// Also not eye (16) or model-space normals (SLSF1.12): those permutations do not compile with `PROJECTED_UV` (EYE
/// takes the `VS_OUTPUT` arm that holds `TexProj`, Lighting.hlsl:77-84 vs 255; MSN has no PS `tbnTr`, 950-967 vs 1728).
pub fn projected_eligible(m: &MaterialState) -> bool {
    let pbr = m.is_pbr();
    !m.skinned
        && !matches!(m.shader_type, 4 | 5 | 14 | 16)
        && (pbr || (!matches!(m.shader_type, 3 | 11) && !bit(m.slsf2, 24)))
        && !bit(m.slsf1, 12)
}

/// CS compiles the layer's PBR material (`PBR_MATO`) for a non-PBR shape of this type: default, env map, glow, tree and
/// LOD objects. The others use its texture slots themselves or are left out by CS (TruePBR.cpp, GetRenderPasses).
pub fn projected_pbr_type(shader_type: u32) -> bool {
    matches!(shader_type, 0..=2 | 12 | 13 | 15)
}

/// `ProjectedUVParams.z`: the noise UV scale's inverse, 0 when the scale is not positive.
fn inv_noise(l: &ProjectedLayer) -> f32 {
    if l.noise_uv_scale > 0.0 {
        1.0 / l.noise_uv_scale
    } else {
        0.0
    }
}

/// `ProjectedUVParams3`: diffuse/normal tiling 0.2 and detail tiling 0.8 as captured, projected normals on. XPMF's tile
/// sizes replace the first two as `ProjectedTextures::tilesPerNoiseTile` does, in this f32 operation order:
/// `1 / (size * noise frequency)`, kept only when finite and above 0.
pub fn projected_uv_params_3(l: &ProjectedLayer) -> [f32; 4] {
    let inv_noise = inv_noise(l);
    let tiles = |size: Option<f32>, captured: f32| {
        size.map(|s| 1.0f32 / (s * inv_noise))
            .filter(|t| t.is_finite() && *t > 0.0)
            .unwrap_or(captured)
    };
    [
        tiles(l.material_uv_scale, 0.2),
        tiles(l.detail_uv_scale, 0.8),
        0.0,
        1.0,
    ]
}

/// The layer's constants as the capture shows them (mato-capture-results.md). `ProjectedUVParams.z` is the noise
/// UV scale's inverse, 0 when the scale is not positive. An ordinary shape gets the PBR values in `MaterialObject`
/// (CS 2, `PBR_MATO`). PBR only: `MaterialObjectRGBScale`, `ParallaxOccData`
/// (roughness, specular level) and, with glint, `SparkleParams` and `PBRFlags` |= ProjectedGlint (ORed into what
/// `write_pbr` wrote). Fields a layout lacks are skipped (`CbWriter::set`). `model`: the shape's NIF transform, for
/// `TextureProj` row 2.
pub fn write_projected(w: &mut CbWriter, l: &ProjectedLayer, pbr: bool, model: &Mat3x4) {
    let inv_noise = inv_noise(l);
    w.set(
        "ProjectedUVParams",
        &[l.falloff_scale, 0.0, inv_noise, l.falloff_bias],
    );
    w.set(
        "ProjectedUVParams2",
        &[l.colour[0], l.colour[1], l.colour[2], 1.0],
    );
    w.set("ProjectedUVParams3", &projected_uv_params_3(l));
    write_up(w, model);
    let glint = l.glint.as_ref().map(|g| {
        [
            g.screen_space_scale,
            40.0 - g.log_microfacet_density,
            g.microfacet_roughness,
            g.density_randomization,
        ]
    });
    if !pbr {
        // The `MaterialObject` cbuffer of PBR_MATO.
        w.set("ProjectedColorScale", &l.base_color_scale);
        w.set("ProjectedRoughness", &[l.roughness]);
        w.set("ProjectedSpecularLevel", &[l.specular_level]);
        w.set_u32("ProjectedGlintEnabled", &[glint.is_some() as u32]);
        w.set("ProjectedGlintParameters", &glint.unwrap_or_default());
        return;
    }
    w.set("MaterialObjectRGBScale", &l.base_color_scale);
    w.set(
        "ParallaxOccData",
        &[l.roughness, l.specular_level, 0.0, 0.0],
    );
    if let Some(g) = glint {
        w.set("SparkleParams", &g);
        w.or_u32("PBRFlags", PBR_PROJECTED_GLINT);
    }
}

const fn bit(v: u32, b: u32) -> bool {
    v & (1 << b) != 0
}

/// CS's Glint flag from the NIF flags (01 §3.1): TruePBR (SLSF2.23) and Fit_Slope (SLSF2.12), and none of the
/// branches CS tests first: MLP (24), Back (27), Soft (25). Drives both `PBRFlags` bit 2048 and the `GLINT`
/// define (P1 spec §2.2: not SLSF2.21, which CS clears at load).
pub fn remapped_glint(slsf2: u32) -> bool {
    bit(slsf2, 23) && bit(slsf2, 12) && !bit(slsf2, 24) && !bit(slsf2, 25) && !bit(slsf2, 27)
}

/// `PBRFlags` as CS packs it at load (01 §3.1 remap + §3.3 bound textures); 0 for non-PBR materials.
/// ```text
/// SLSF2.24 (MLP): TwoLayer; +InterlayerParallax if .25; +CoatNormal if .27; +ColoredCoat if .30
/// elif .27 (Back): HairMarschner
/// else: ThinSurface if .21; Foliage if .30; Subsurface if .26; Fuzz if .25, else Glint if .12
/// t6 → HasEmissive, t4 → HasDisplacement, t12 → HasFeatures0, t9 → HasFeatures1 (only when in `bound`)
/// ```
/// Capture oracle: Arch_Eye_Moisture ev6721 = 428 (answers.md Q1.3).
pub fn pbr_flags(m: &MaterialState, bound: &Bound) -> u32 {
    if !m.is_pbr() {
        return 0;
    }
    let f2 = m.slsf2;
    let mut f = 0;
    if bit(f2, 24) {
        f |= PBR_TWO_LAYER;
        if bit(f2, 25) {
            f |= PBR_INTERLAYER_PARALLAX;
        }
        if bit(f2, 27) {
            f |= PBR_COAT_NORMAL;
        }
        if bit(f2, 30) {
            f |= PBR_COLORED_COAT;
        }
    } else if bit(f2, 27) {
        f |= PBR_HAIR_MARSCHNER;
    } else {
        if bit(f2, 21) {
            f |= PBR_THIN_SURFACE;
        }
        if bit(f2, 30) {
            f |= PBR_FOLIAGE;
        }
        if bit(f2, 26) {
            f |= PBR_SUBSURFACE;
        }
        if bit(f2, 25) {
            f |= PBR_FUZZ;
        } else if bit(f2, 12) {
            f |= PBR_GLINT;
        }
    }
    for (reg, flag) in [
        (6, PBR_HAS_EMISSIVE),
        (4, PBR_HAS_DISPLACEMENT),
        (12, PBR_HAS_FEATURES0),
        (9, PBR_HAS_FEATURES1),
    ] {
        if bound.regs.contains(&reg) {
            f |= flag;
        }
    }
    f
}

/// What CS does with SLSF2 `bit` on a PBR material, by the same precedence as [`pbr_flags`]; `None` for a
/// non-PBR material or a bit CS's PBR remap does not read.
pub fn pbr_bit_meaning(slsf2: u32, bit_no: u32) -> Option<&'static str> {
    if !bit(slsf2, 23) {
        return None;
    }
    let (mlp, soft, back) = (bit(slsf2, 24), bit(slsf2, 25), bit(slsf2, 27));
    const NONE: &str = "No effect with PBR";
    Some(match bit_no {
        24 => "Two-layer coat",
        25 if mlp => "Inner-layer parallax",
        25 if !back => "Fuzz",
        27 if mlp => "Coat normal",
        27 => "Hair (Marschner)",
        30 if mlp => "Coloured coat",
        30 if !back => "Foliage",
        21 if !mlp && !back => "Thin surface",
        26 if !mlp && !back => "Subsurface",
        12 if !mlp && !soft && !back => "Glint",
        12 | 21 | 25 | 26 | 30 => NONE,
        _ => return None,
    })
}

/// The permutation-relevant subset of a material.
pub fn perm_material(m: &MaterialState) -> Material {
    Material {
        shader_type: m.shader_type,
        slsf1: m.slsf1,
        slsf2: m.slsf2,
        skinned: m.skinned,
        alpha_test: m.alpha.is_some(),
        has_vertex_colors: m.has_vertex_colors,
        specular_strength: m.params.specular_strength,
        projected: false,
        projected_glint: false,
        // Skin alone: a TruePBR head compiles without FACEGEN.
        wetness: (m.shader_type == 5 || m.shader_type == 4 && m.slsf2 & (1 << 23) == 0)
            && m.skin().wet_on(),
    }
}

/// `PerMaterial.SpecularColor` as the engine uploads it (answers.md Q5, frame11178 ev4217/5488/5536/6544):
/// `xyz = sRGB→linear(NIF specular colour) × NIF specular strength`, `w = NIF glossiness` (shininess,
/// iLH:973). The linearisation is the Linear Lighting effect (owner's CS has LL on); with LL off it is
/// `colour × strength` [Inference, Q5 open item]. Written only when SPECULAR is compiled; the PBR path
/// uses [`pbr_params`] instead.
pub fn pack_specular(p: &LightingParams, linear_lighting: bool) -> [f32; 4] {
    let c = p.specular_color.map(|c| {
        if linear_lighting {
            srgb_to_linear(c)
        } else {
            c
        }
    });
    let s = p.specular_strength;
    [c[0] * s, c[1] * s, c[2] * s, p.glossiness]
}

/// TruePBR `(PBRParams1, PBRParams2)` (answers.md Q5, Arch_Eye ev3891 = NIF exactly):
/// `PBRParams1 = (specStrength → roughness scale, lightingEffect2 → displacement scale, glossiness →
/// specular level)`, `PBRParams2 = (specular colour raw — not linearised —, lightingEffect1)`.
pub fn pbr_params(p: &LightingParams) -> ([f32; 3], [f32; 4]) {
    (
        [p.specular_strength, p.lighting_effect_2, p.glossiness],
        [
            p.specular_color[0],
            p.specular_color[1],
            p.specular_color[2],
            p.lighting_effect_1,
        ],
    )
}

/// The TruePBR block (01 §3.4): `PBRFlags` and `PBRParams1` always; `PBRParams2` only for TwoLayer or
/// Subsurface; `MultiLayerParallaxData` only for TwoLayer (coat roughness, coat specular level, 0, 0), Fuzz
/// (r, g, b, weight) or Glint (screen-space scale, 40 − log microfacet density, roughness, randomization).
/// The four MultiLayer floats are loaded only for shader type 11; CS zeroes them otherwise, so a leaked
/// Fit_Slope on type 0 packs (0, 40, 0, 0).
fn write_pbr(w: &mut CbWriter, m: &MaterialState, bound: &Bound) {
    let flags = pbr_flags(m, bound);
    let (p1, p2) = pbr_params(&m.params);
    w.set_u32("PBRFlags", &[flags]);
    w.set("PBRParams1", &p1);
    if flags & (PBR_TWO_LAYER | PBR_SUBSURFACE) != 0 {
        w.set("PBRParams2", &p2);
    }
    let f = match (m.shader_type, &m.params.trailer) {
        (
            11,
            LightingTrailer::MultiLayer {
                inner_thickness,
                refraction_scale,
                inner_texture_scale,
                ..
            },
        ) => [
            *inner_thickness,
            *refraction_scale,
            inner_texture_scale[0],
            inner_texture_scale[1],
        ],
        _ => [0.0; 4],
    };
    let mlpd = if flags & PBR_TWO_LAYER != 0 {
        Some([f[0], f[1], 0.0, 0.0])
    } else if flags & PBR_FUZZ != 0 {
        Some(f)
    } else if flags & PBR_GLINT != 0 {
        Some([f[0], 40.0 - f[1], f[2], f[3]])
    } else {
        None
    };
    if let Some(v) = mlpd {
        w.set("MultiLayerParallaxData", &v);
    }
}

/// P0's per-technique trailer fields, for non-PBR materials only (CS's PBR material has no envmap, tint,
/// parallax-occlusion or eye data; its MultiLayer floats go through [`write_pbr`]).
fn write_trailer(w: &mut CbWriter, p: &LightingParams, has_env_mask: bool) {
    let mask = if has_env_mask { 1.0 } else { 0.0 };
    // TintColor is not linearised (answers.md Q5: hair 6544 = NIF hairTint).
    match &p.trailer {
        LightingTrailer::SkinTint(c) | LightingTrailer::HairTint(c) => {
            w.set("TintColor", &[c[0], c[1], c[2], 1.0]);
        }
        LightingTrailer::EnvMap { scale } => {
            w.set("EnvmapData", &[*scale, mask, 0.0, 0.0]);
        }
        LightingTrailer::ParallaxOcc { max_passes, scale } => {
            w.set("ParallaxOccData", &[*max_passes, *scale, 0.0, 0.0]);
        }
        LightingTrailer::MultiLayer {
            inner_thickness,
            refraction_scale,
            inner_texture_scale,
            envmap_strength,
        } => {
            w.set(
                "MultiLayerParallaxData",
                &[
                    *inner_thickness,
                    *refraction_scale,
                    inner_texture_scale[0],
                    inner_texture_scale[1],
                ],
            );
            w.set("EnvmapData", &[*envmap_strength, mask, 0.0, 0.0]);
        }
        LightingTrailer::Eye {
            left_center,
            right_center,
            cubemap_scale,
        } => {
            w.set(
                "LeftEyeCenter",
                &[left_center[0], left_center[1], left_center[2], 0.0],
            );
            w.set(
                "RightEyeCenter",
                &[right_center[0], right_center[1], right_center[2], 0.0],
            );
            w.set("EnvmapData", &[*cubemap_scale, mask, 0.0, 0.0]);
        }
        LightingTrailer::SparkleSnow(s) => {
            w.set("SparkleParams", s);
        }
        LightingTrailer::None => {}
    }
}

/// CS `SkinPerGeometry.skinMaterialFlags` of one draw (02-skin-rfaos.md §0.5): x = an RFAOS map is bound at t71,
/// y = a wetness map is bound at t74 (Note GN), w = a skin shape (type 4/5) names a slot 2 `_sk` map (the installed
/// build's `entry.thickness`); z = the detail map at t72 is normal-only (BC5). `skinPerGeometry.x` = the skin card's wetness (CS's
/// per-geometry sweat; 0 unless the card set it). Called after `write_static`, whose FeatureData values hold a
/// global zero.
pub fn write_skin_flags(w: &mut CbWriter, m: &MaterialState, bound: &Bound) {
    let skin = matches!(m.shader_type, 4 | 5);
    let flag = |r: u32| f32::from(u8::from(bound.regs.contains(&r)));
    let sk = skin && m.slots.get(2).is_some_and(|p| !p.norm.is_empty());
    w.set(
        "skinMaterialFlags",
        &[
            flag(71),
            flag(74),
            f32::from(u8::from(bound.detail_bc5)),
            f32::from(u8::from(sk)),
        ],
    );
    let wet = if skin { m.skin().wet } else { 0.0 };
    w.set("skinPerGeometry", &[wet, 0.0, 0.0, 0.0]);
}

/// Writes the material fields into one cbuffer of any stage. The writer must be zero (fresh from
/// `CbWriter::new` or after `CbWriter::zero`): fields a branch does not write must read 0, never a previous
/// material's value. `bound` = registers bound to a real texture in this draw. `projected`: the renderer's MATO
/// layer, the shape's model and whether the layer's diffuse is an sRGB format, written when the layer applies to `m` ([`projected_eligible`]; the program then has
/// `PROJECTED_UV`). `shadows`: the scene's shadows are on and `m` is a [`shadow_receiver`] (Note IH3).
pub fn write_material(
    w: &mut CbWriter,
    m: &MaterialState,
    bound: &Bound,
    linear_lighting: bool,
    projected: Option<(&ProjectedLayer, &Mat3x4, bool)>,
    shadows: bool,
) {
    let p = &m.params;
    let pbr = m.is_pbr();
    w.set(
        "TexcoordOffset",
        &[p.uv_offset[0], p.uv_offset[1], p.uv_scale[0], p.uv_scale[1]],
    );
    // SPECULAR is compiled only for vanilla shapes with Specular set and a non-zero strength (permutation.rs).
    if !pbr && bit(m.slsf1, 0) && p.specular_strength > 0.0 {
        w.set("SpecularColor", &pack_specular(p, linear_lighting));
    }
    if pbr {
        write_pbr(w, m, bound);
    } else {
        write_trailer(w, p, bound.regs.contains(&5));
    }
    let effects = match pbr {
        // CS's defaults: the back's share of the subsurface light, then the thin surface's specular in front and behind
        // and its roughness scale behind.
        true => [0.75, 0.5, 0.5, 1.0],
        false => [p.lighting_effect_1, p.lighting_effect_2, 0.0, 0.0],
    };
    w.set("LightingEffectParams", &effects);
    // The last one is the fuzz's roughness: negative takes the surface's, 0 would be a mirror. A type 11 trailer names
    // it with its last float when that is below 1 (BSLightingShaderMaterialPBR::LoadBinary).
    let fuzz_roughness = match (m.shader_type, &p.trailer) {
        (
            11,
            LightingTrailer::MultiLayer {
                envmap_strength, ..
            },
        ) if (0.0..1.0).contains(envmap_strength) => *envmap_strength,
        _ => -1.0,
    };
    w.set("MaterialObjectRGBScale", &[1.0, 1.0, 1.0, fuzz_roughness]);
    // Extended Translucency (ExtendedTranslucency.cpp): 0 takes the settings' fabric model, 7 none. The bundled settings
    // have SkinnedOnly on.
    let fabric = m.skinned && (m.blend() || p.alpha < 0.999);
    w.set_u32("ExtraFeatureDescriptor", &[if fabric { 0 } else { 7 << 6 }]);
    // EmitColor: "sRGB by default, linear if LL on" (iLH ~2595).
    // - Vanilla (P0 rule): only Own_Emit (SLSF1.22) shapes get the NIF colour × multiple [Inference: every
    //   captured vanilla EmitColor was 0].
    // - PBR (spec D1, settled by captures C1/frame6171 with LL on): sRGB-to-linear(NIF colour) × multiple, exact
    //   to 7 digits on a controller-free mesh. Only Own_Emit PBR shapes were captured; the rest get the same rule.
    //   An animated mesh (BSLightingShaderPropertyColor/FloatController) differs per frame; the preview is static.
    let emit = if pbr || bit(m.slsf1, 22) {
        p.emissive_color.map(|c| {
            (if linear_lighting {
                srgb_to_linear(c)
            } else {
                c
            }) * p.emissive_multiple
        })
    } else {
        [0.0; 3]
    };
    w.set("EmitColor", &emit);
    // envmap LOD fade, specular LOD fade, alpha.
    w.set("MaterialData", &[1.0, 1.0, p.alpha, 0.0]);
    // b11 AlphaTestRefRS = threshold/255 only when the NiAlphaProperty test flag is set; b2 AlphaTestRef stays
    // 0 (frame11178: Hair ev6544 test 40 → 0.1569, Lashes ev5536 test 5 → 0.0196, blend-only Scalp ev5488
    // threshold 50 → 0; b2 AlphaTestRef = 0 on all of them). Blend-only shapes still compile DO_ALPHA_TEST.
    let tref = m
        .alpha
        .filter(|a| a.test())
        .map_or(0.0, |a| a.threshold as f32 / 255.0);
    w.set("AlphaTestRefRS", &[tref]);
    // cb4: engine PS desc & ~compile key = runtime bits only (answers.md Q4.1, B5 `runtime_bits`).
    w.set_u32(
        "PixelShaderDescriptor",
        &[runtime_bits(&perm_material(m), shadows)],
    );
    // InWorld (bit 0); SourceAlphaBlend (bit 8) only for blended passes (answers.md Q4.2).
    w.set_u32(
        "ExtraShaderDescriptor",
        &[1 | if m.blend() { 1 << 8 } else { 0 }],
    );
    // Last: it replaces MaterialObjectRGBScale and ORs into PBRFlags.
    if let Some((l, model, srgb)) = projected.filter(|_| projected_eligible(m)) {
        write_projected(w, l, pbr, model);
        if pbr_flags(m, bound) & (PBR_TWO_LAYER | PBR_HAIR_MARSCHNER | PBR_FUZZ) != 0 {
            w.set_bits_u32("PBRFlags", PBR_PROJECTED_GLINT, false);
        }
        if srgb {
            w.or_u32("ExtraShaderDescriptor", 1 << 12); // ProjectedTextureIsSRGB
        }
    }
}

/// `bones`, or the shape's place for every bone: a skin at rest (Note KU). The camera-relative shift is BonesPivot
/// (Scene). False when the program has no bones.
pub(crate) fn write_bones(w: &mut CbWriter, world: &Mat3x4, bones: Option<&[Mat3x4]>) -> bool {
    let all = bones.unwrap_or_default().iter().take(BONES);
    let rest = std::iter::repeat_n(world, BONES - all.len());
    let bones: Vec<f32> = all.chain(rest).flatten().flatten().copied().collect();
    let now = w.set("Bones", &bones);
    w.set("PreviousBones", &bones) || now
}

/// Which way is up for the projected layer.
pub(crate) fn write_up(w: &mut CbWriter, model: &Mat3x4) -> bool {
    // Rows 0-1: the captured matrix (they feed TexCoord0.zw, unused on the triplanar path). Row 2: the VS turns it
    // into World3x3 · row, and the model's row 2 makes that s²·world up for any rotation (Note GZ2).
    let up = &model[2];
    w.set(
        "TextureProj",
        &[
            0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, up[0], up[1], up[2], 0.0,
        ],
    )
}

/// How many bones the shaders have room for.
pub const BONES: usize = 80;

/// How a material change reaches the screen (03 §1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    /// Nothing changed.
    Same,
    /// Only cbuffer fields (and possibly blending / `hidden`): rewrite the cbuffers, no compile.
    Cbuffer,
    /// A slot path or the slot → register mapping changed: rebind textures, then rewrite the cbuffers.
    Textures,
    /// The VS or PS define set changed: a new program and a new draw.
    Permutation,
}

/// Which texture each slot feeds: `(register, canonical path)` per slot (`textures::register_for_slot`), then the
/// skin card's picks at t71 / t74 (Note GN), and two markers: wetness on (the `_wet` guess) and whether a
/// `.csskin.json` applies (Note ON).
fn bindings(m: &MaterialState) -> impl Iterator<Item = (Option<u32>, &str)> {
    let msn = bit(m.slsf1, 12);
    let p = m.skin();
    m.slots
        .iter()
        .enumerate()
        .map(move |(i, s)| {
            (
                crate::textures::register_for_slot(m.shader_type, m.is_pbr(), msn, i),
                s.norm.as_str(),
            )
        })
        .chain([
            (Some(71), p.rfaos.as_deref().unwrap_or("")),
            (Some(74), p.wet_map.as_deref().unwrap_or("")),
            // Wetness on asks for the `_wet` guess, also when no define changes (the CS features off).
            (None, if p.wet_on() { "wet" } else { "" }),
            // Whether a `.csskin.json` applies: a flag can change it with no slot change.
            (
                None,
                if crate::skin_file::compatible(m) {
                    "csskin"
                } else {
                    ""
                },
            ),
        ])
}

/// Sorts an edit by what it costs. The permutation oracle is `permutation::defines` (03 §1.2): `Permutation`
/// iff the VS or PS define set differs. Otherwise `Textures` iff [`bindings`] differs: a slot's register or canonical
/// path (e.g. a new path, or type 0 ↔ 2 moving slot 2 between t12 and t6), wetness on or off (with the CS features
/// off no define changes) or whether a `.csskin.json` applies; else `Cbuffer`. A change of `hidden` alone
/// is `Cbuffer`. `deferred` (deferred mode, not a built-in): an opaque material compiles DEFERRED, so opaque ↔ blended
/// is a `Permutation` there.
pub fn classify(
    old: &MaterialState,
    new: &MaterialState,
    features: &[&str],
    deferred: bool,
) -> EditKind {
    if old == new {
        return EditKind::Same;
    }
    let (a, b) = (perm_material(old), perm_material(new));
    let (da, db) = (
        deferred && pipe(old).blend.is_none(),
        deferred && pipe(new).blend.is_none(),
    );
    // `defines` is a function of exactly these inputs: equal inputs give equal define sets, so none are built. Unequal
    // ones (and a NaN strength, which is never equal to itself) go through `defines`, the oracle.
    if a != b || da != db {
        crate::counters::bump(crate::counters::Counter::MaterialClassifications);
        for stage in [Stage::Vertex, Stage::Pixel] {
            if defines(&a, stage, features, da) != defines(&b, stage, features, db) {
                return EditKind::Permutation;
            }
        }
    }
    if !bindings(old).eq(bindings(new)) {
        EditKind::Textures
    } else {
        EditKind::Cbuffer
    }
}

/// One shape's blend, cull and depth state (v2 A14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pipe {
    /// The `NiAlphaProperty` (source, destination) AlphaFunction after [`engine_blend`]; `None` = blending off.
    pub blend: Option<(u8, u8)>,
    /// The pair was remapped by the engine (G3), so it differs from what the NIF says.
    pub mapped: bool,
    pub cull_back: bool,
    pub z_test: bool,
    pub z_write: bool,
    /// The NIF's texture clamp mode for the slot textures: bit 0 = V wraps, bit 1 = U wraps.
    pub clamp: u8,
    /// A decal (SLSF1.26, .27), blended or not: drawn a little nearer, as the effect decals are.
    pub decal: bool,
}

impl Pipe {
    /// Built-in shapes keep the P0 look: alpha blend 6/7, no culling, depth test and write on.
    pub const FIXED: Pipe = Pipe {
        blend: Some((6, 7)),
        mapped: false,
        cull_back: false,
        z_test: true,
        z_write: true,
        clamp: 3,
        decal: false,
    };
}

/// What the game draws for a NIF blend pair (G3): codes 11-15 act as ONE first; (6,7) is kept, (0,0) draws as
/// (6,0) and (1,2) as (4,1); any other pair is unchanged. The bool is true when the pair was remapped.
pub fn engine_blend(src: u8, dst: u8) -> ((u8, u8), bool) {
    let fold = |c: u8| if c >= 11 { 0 } else { c };
    match (fold(src), fold(dst)) {
        (0, 0) => ((6, 0), true),
        (1, 2) => ((4, 1), true),
        p => (p, false),
    }
}

/// The three pairs G3 measured in game.
pub fn verified_blend(src: u8, dst: u8) -> bool {
    matches!((src, dst), (6, 7) | (0, 0) | (1, 2))
}

/// The shape reads the shadow mask when shadows are on (Note IH3): [`receives_shadows`] of its blend and depth state
/// (`fixed`: a built-in, [`Pipe::FIXED`]).
pub fn shadow_receiver(m: &MaterialState, fixed: bool) -> bool {
    let p = if fixed { Pipe::FIXED } else { pipe(m) };
    receives_shadows(m.blend(), &p)
}

/// Not blended, and its depth is in the camera pre-pass's: it tests and writes depth (a shape that writes but does not
/// test is drawn with the depth test off, which writes nothing). The mask holds that depth only, so any other shape
/// would take the shadow of the surface behind it. The casters are the pre-pass's shapes, a wider set (not blended,
/// writing depth).
pub fn receives_shadows(blend: bool, p: &Pipe) -> bool {
    !blend && p.z_write && p.z_test
}

/// The draw state a material asks for: alpha bits 1-4 / 5-8 when bit 0 is set; back-face culling unless
/// Double_Sided (SLSF2 bit 4); depth test SLSF1 bit 31; depth write SLSF2 bit 0.
pub fn pipe(m: &MaterialState) -> Pipe {
    let (blend, mapped) = match m.alpha.filter(|a| a.blend()) {
        Some(a) => {
            let (p, mapped) =
                engine_blend(((a.flags >> 1) & 0xF) as u8, ((a.flags >> 5) & 0xF) as u8);
            (Some(p), mapped)
        }
        None => (None, false),
    };
    Pipe {
        blend,
        mapped,
        cull_back: m.slsf2 & (1 << 4) == 0,
        z_test: m.slsf1 & (1 << 31) != 0,
        z_write: m.slsf2 & 1 != 0,
        clamp: (m.params.texture_clamp_mode & 3) as u8,
        // Captured on blended and on alpha-tested decals; one with no NiAlphaProperty is taken to be the same.
        decal: m.slsf1 & (3 << 26) != 0,
    }
}
