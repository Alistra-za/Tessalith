//! NIF material → CS Lighting.hlsl permutation defines (plan 04 §1.2, corrected by real captures:
//! tools/rdc-out/p04/answers.md Q4, controller ruling RB7).

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    pub shader_type: u32,
    pub slsf1: u32,
    pub slsf2: u32,
    pub skinned: bool,
    /// The shape has an NiAlphaProperty (blend or test): CS sets DoAlphaTest for both (answers.md Q4.2).
    pub alpha_test: bool,
    pub has_vertex_colors: bool,
    /// NIF specular strength; SPECULAR is dropped when it is 0 (answers.md Q4.2, Arch_Mouth).
    pub specular_strength: f32,
    /// The MATO projected layer applies to this shape (Note GG): `PROJECTED_UV` on both stages. Set by the
    /// renderer from its layer and `material::projected_eligible`; [`crate::material::perm_material`] leaves it false.
    pub projected: bool,
    /// With `projected`: the layer has projected glint, so a PBR pixel shader compiles `GLINT` (capture 18019).
    pub projected_glint: bool,
    /// The skin card's wetness is on for a skin shape (Note GN, `SkinPreview::wet_on`): the pixel shader compiles
    /// `WETNESS_EFFECTS` when CS_SKIN is a feature. Only these shapes: on every other shape CS's rain and puddle
    /// code would change pixels the card never touched.
    pub wetness: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    Vertex,
    Pixel,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Defines(pub Vec<(String, String)>);

const fn bit(v: u32, b: u32) -> bool {
    v & (1 << b) != 0
}

fn technique(shader_type: u32) -> &'static [&'static str] {
    match shader_type {
        1 => &["ENVMAP"],
        3 => &["PARALLAX"],
        4 => &["FACEGEN"],
        5 => &["FACEGEN_RGB_TINT"],
        6 => &["HAIR"],
        11 => &["MULTI_LAYER_PARALLAX", "ENVMAP"],
        16 => &["EYE"],
        // 2 = Glowmap: runtime technique (cb4 PixelShaderDescriptor >> 24, Lighting.hlsl:2598).
        _ => &[],
    }
}

pub fn defines(m: &Material, stage: Stage, features: &[&str], deferred: bool) -> Defines {
    let ps = stage == Stage::Pixel;
    let pbr = ps && bit(m.slsf2, 23);
    // Lighting.hlsl makes no tangent frame for a static shape with model-space normals (Note OD1).
    let static_msn = bit(m.slsf1, 12) && !m.skinned;
    let mut out: Vec<&str> = vec![if ps { "PSHADER" } else { "VSHADER" }];
    let vs_cleared = matches!(m.shader_type, 2 | 3 | 4 | 5 | 6 | 13 | 14 | 15);
    if ps || !vs_cleared {
        // CS's PBR material says it is of the default type, so the technique is dropped on both stages (captured
        // Arch_Eye_Moisture: type 11 + SLSF2.23 → PS key 100009 and VS desc 2, technique 0). Keeping these collides
        // with the PBR samplers, and the fuzz code has no TexParallaxSampler under FACEGEN.
        // shortcut: 5 and 6 keep theirs, which compile; drop them too if a capture shows it.
        let pbr_material = bit(m.slsf2, 23);
        out.extend(technique(m.shader_type).iter().filter(|t| {
            // The eye's vertex shader reads the bone matrix.
            !(pbr_material
                && matches!(
                    **t,
                    "ENVMAP" | "PARALLAX" | "MULTI_LAYER_PARALLAX" | "FACEGEN" | "EYE"
                )
                || static_msn && **t == "MULTI_LAYER_PARALLAX"
                || !m.skinned && **t == "EYE")
        }));
    }
    // Note OB: Tree_Anim makes a default shape a tree (technique TreeAnim). Its vertex alpha is the wind's strength.
    if m.shader_type == 0 && bit(m.slsf2, 29) {
        out.push("TREE_ANIM");
    }
    if m.skinned {
        out.push("SKINNED");
    }
    if bit(m.slsf1, 12) {
        out.push("MODELSPACENORMALS");
    }
    // The NIF's own flag: the shader has no TexProj for a skin or an eye. No layer reaches a non-PBR type 11 here, and
    // with the projection its shader reads the inner layer from t7.
    let own = bit(m.slsf1, 23)
        && !m.skinned
        && m.shader_type != 16
        && (m.shader_type != 11 || bit(m.slsf2, 23));
    if own || m.projected {
        out.push("PROJECTED_UV");
    }
    // The game sets the Vertex_Colors flag itself from the mesh (owner, Notes GG21, KQ5), so SLSF2.5 decides nothing; a
    // colour-less mesh gets none (vertexAlpha = 1). CS pairs VC with PROJECTED_UV on the PS (captures 8019/18019).
    if m.has_vertex_colors && (!ps || m.projected) {
        out.push("VC");
    }
    if pbr {
        out.push("TRUE_PBR");
    }
    // PS only: the VS never reads it, and captured VS descriptors lack bit 20 (answers.md Q4.2).
    if ps && m.alpha_test {
        out.push("DO_ALPHA_TEST");
    }
    // HAIR + Decal/Dynamic_Decal (SLSF1.26/27) → DepthWriteDecals (answers.md Q4.2, Arch_Scalp/Lashes).
    // PS only: read at Lighting.hlsl:884, 892, 3036 (all in the PSHADER section).
    if ps && m.shader_type == 6 && (bit(m.slsf1, 26) || bit(m.slsf1, 27)) {
        out.push("DEPTH_WRITE_DECALS");
    }
    // TruePBR: CS enables glint from its remapped Glint flag (Fit_Slope without MLP/Soft/Back; 01 §3.1, P1 spec
    // §2.2); SLSF2.21 is cleared at load. Vanilla: Anisotropic_Lighting (SLSF2.21) → ANISO_LIGHTING.
    // Projected glint (CS PBR::Flags::ProjectedGlint) needs the same GLINT code (capture 18019).
    if pbr && (crate::material::remapped_glint(m.slsf2) || (m.projected && m.projected_glint)) {
        out.push("GLINT");
    } else if ps && !pbr && bit(m.slsf2, 21) {
        out.push("ANISO_LIGHTING");
    }
    // The layer's PBR material on an ordinary mesh, PS only and always with GLINT.
    if ps && !pbr && m.projected && crate::material::projected_pbr_type(m.shader_type) {
        out.extend(["PBR_MATO", "GLINT"]);
    }
    // Compile-time in installed CS 1.9, PS only, and not under TruePBR (answers.md Q4.1/Q4.2).
    if ps && !pbr {
        if bit(m.slsf1, 0) && m.specular_strength > 0.0 {
            out.push("SPECULAR");
        }
        if bit(m.slsf2, 25) {
            out.push("SOFT_LIGHTING");
        }
        if bit(m.slsf2, 26) {
            out.push("RIM_LIGHTING");
        }
        if bit(m.slsf2, 27) {
            out.push("BACK_LIGHTING");
        }
    }
    // Every CS skin wetness line is under it (Lighting.hlsl:1658, 1695, 2169), all in the PS.
    if ps && m.wetness && features.contains(&"CS_SKIN") {
        out.push("WETNESS_EFFECTS");
    }
    if deferred {
        out.push("DEFERRED");
    }
    let mut d: Vec<(String, String)> = vec![];
    let needs_tbn = |f: &str| {
        static_msn
            && match f {
                "EXTENDED_MATERIALS" => !bit(m.slsf2, 23) && matches!(m.shader_type, 1 | 11),
                "CS_HAIR" => m.shader_type == 6,
                _ => false,
            }
    };
    let features = features.iter().copied().filter(|f| !needs_tbn(f));
    for n in out.into_iter().chain(features) {
        let (name, value) = n.split_once('=').unwrap_or((n, "1"));
        if !d.iter().any(|(k, _)| k == name) {
            d.push((name.to_string(), value.to_string()));
        }
    }
    Defines(d)
}

/// `LightingFlags::ShadowDir` (Permutation.hlsli:35): the sun reads the shadow mask's R (Lighting.hlsl:2280).
pub const SHADOW_DIR: u32 = 1 << 13;
/// `LightingFlags::DefShadow` (Permutation.hlsli:36): the mask is read at all (Lighting.hlsl:1714, 2280, 2401).
pub const DEF_SHADOW: u32 = 1 << 14;

/// The bits cb4 `PixelShaderDescriptor` still carries for this material. In installed CS 1.9 cb4 is
/// `engine PS desc & ~CS compile key` (answers.md Q4.1): Specular/Soft/Rim/Back are compile-time defines and
/// CharacterLight stays 0 in the preview. The Glowmap technique is read at run time
/// (`(PixelShaderDescriptor >> 24) & 0x3F == Glowmap`, Lighting.hlsl:2598), so type 2 → `2 << 24`. `shadows` (the
/// scene's shadows are on and the shape receives them, Note IH3) adds [`SHADOW_DIR`] and [`DEF_SHADOW`].
pub fn runtime_bits(m: &Material, shadows: bool) -> u32 {
    let technique = if m.shader_type == 2 { 2 << 24 } else { 0 };
    if shadows {
        technique | SHADOW_DIR | DEF_SHADOW
    } else {
        technique
    }
}
