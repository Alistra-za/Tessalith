//! Note KK3: a constant the preview never writes stays 0 and can switch something off without an error. Every
//! constant Community Shaders' programs read and nothing writes stands here with its reason. After a CS update the
//! list is checked again. It does not see a wrong value, nor a member a program declares and never reads.
use render3d::compile::{compile, used_vars, Compiled};
use render3d::cs_settings::{defaults, feature_data, preview_defines, reflected_fields};
use render3d::permutation::{defines, Defines, Material, Stage};
use render3d::source::SourceSet;
use std::collections::BTreeSet;
use std::path::Path;

/// The sources that write constants by name; FeatureData comes from [`feature_data`].
const SHARED: [&str; 4] = [
    include_str!("../src/composite.rs"),
    include_str!("../src/draw.rs"),
    include_str!("../src/lib.rs"),
    include_str!("../src/sss.rs"),
];
const SCENE: &str = include_str!("../src/scene.rs");
const MATERIAL: &str = include_str!("../src/material.rs");
const EFFECT: &str = include_str!("../src/effect.rs");

const PAD: &str = "padding";
const AURORA: &str = "only for the sky's aurora meshes (ExtraFlags::IsAurora, never set); 0 is off";
const DRY: &str = "0 is dry weather: the preview has no rain";
/// An open finding (NB-6), not a reason: 0 takes the preview's point light away from effects that are lit by the
/// scene (SLSF2 bit 30), which the meshes beside them get.
const NO_POINT_LIGHT: &str = "open: lit effects get no point light";

/// Constant → why it may stay 0.
const UNWRITTEN: &[(&str, &str)] = &[
    (
        "AlphaTestRef",
        "0 in every capture; the mesh's threshold goes to AlphaTestRefRS",
    ),
    (
        "BaseTextureIsWorking",
        "0: the mesh's textures aren't in the working colour space yet",
    ),
    (
        "CharacterLightParams",
        "behind LightingFlags::CharacterLight, never set",
    ),
    (
        "DispatchOrigin",
        "0: the compute pass covers the target from its corner",
    ),
    (
        "EffectRadius",
        "shadows of effects in the world only (ExtraFlags::InWorld, never set)",
    ),
    (
        "FirstPersonView",
        "0: no first-person pass, so the eye is CameraPosAdjust (Note KK8)",
    ),
    (
        "FogColor",
        "its .w fades the fog only with FrameParams.y and .z, both written 0",
    ),
    ("FogFarColor", "fog is off (FogParam.w = 0): never mixed in"),
    (
        "FogNearColor",
        "surfaces: fog is off (FogParam.w = 0); effects write it for its alpha",
    ),
    (
        "FrameCount",
        "a still picture: the noise of the first frame",
    ),
    (
        "HasDirectionalShadows",
        "for CS's cascade maps; the preview's shadow comes through its own mask",
    ),
    (
        "HeightPyramidSlices",
        "0 is the one slice textures::height_pyramids makes (Note KK3)",
    ),
    (
        "MipBias",
        "0: no temporal anti-aliasing to sharpen the textures for",
    ),
    ("PLightColorB", NO_POINT_LIGHT),
    ("PLightColorG", NO_POINT_LIGHT),
    ("PLightColorR", NO_POINT_LIGHT),
    ("PLightPositionX", NO_POINT_LIGHT),
    ("PLightPositionY", NO_POINT_LIGHT),
    ("PLightPositionZ", NO_POINT_LIGHT),
    ("PLightingRadiusInverseSquared", NO_POINT_LIGHT),
    ("RenderToUI", "0: the frame is not a UI render"),
    ("TreeParams", "a still picture has no wind"),
    (
        "VertexShaderDescriptor",
        "surfaces: read only to place raindrops; effects write it",
    ),
    ("WindTimers", "a still picture has no wind"),
    ("WorldEyePosition", "read only with FirstPersonView"),
    ("extendedMaterialSettings.pad0", PAD),
    ("hairSpecularSettings.pad", PAD),
    ("linearLightingSettings.pad", PAD),
    ("proceduralAuroraSettings.Atmosphere", AURORA),
    ("proceduralAuroraSettings.BodyColor", AURORA),
    ("proceduralAuroraSettings.BodyDisplayColor", AURORA),
    ("proceduralAuroraSettings.Brightness", AURORA),
    ("proceduralAuroraSettings.CoronaAmount", AURORA),
    ("proceduralAuroraSettings.CoronaMotion", AURORA),
    ("proceduralAuroraSettings.CrownColor", AURORA),
    ("proceduralAuroraSettings.CurtainCount", AURORA),
    ("proceduralAuroraSettings.CurtainSize", AURORA),
    ("proceduralAuroraSettings.Enabled", AURORA),
    ("proceduralAuroraSettings.FringeColor", AURORA),
    ("proceduralAuroraSettings.RayStrength", AURORA),
    ("proceduralAuroraSettings.RibbonMotion", AURORA),
    ("proceduralAuroraSettings.Seed", AURORA),
    ("proceduralAuroraSettings.SkyMotion", AURORA),
    ("proceduralAuroraSettings.Softness", AURORA),
    ("proceduralAuroraSettings.Time", AURORA),
    ("proceduralAuroraSettings.pad0", PAD),
    ("truePBRSettings.pad", PAD),
    ("wetnessEffectsSettings.EnableRaindropFx", DRY),
    ("wetnessEffectsSettings.EnableRipples", DRY),
    ("wetnessEffectsSettings.EnableSplashes", DRY),
    ("wetnessEffectsSettings.EnableVanillaRipples", DRY),
    ("wetnessEffectsSettings.EnableWallRain", DRY),
    ("wetnessEffectsSettings.EnableWetnessEffects", DRY),
    ("wetnessEffectsSettings.LoadedArea", DRY),
    ("wetnessEffectsSettings.MaxPuddleWetness", DRY),
    ("wetnessEffectsSettings.MaxRainWetness", DRY),
    ("wetnessEffectsSettings.MaxShoreWetness", DRY),
    ("wetnessEffectsSettings.MinRainWetness", DRY),
    ("wetnessEffectsSettings.OcclusionViewProj", DRY),
    ("wetnessEffectsSettings.PuddleMaxAngle", DRY),
    ("wetnessEffectsSettings.PuddleMinWetness", DRY),
    ("wetnessEffectsSettings.PuddleRadius", DRY),
    ("wetnessEffectsSettings.PuddleWetness", DRY),
    ("wetnessEffectsSettings.RaindropChance", DRY),
    ("wetnessEffectsSettings.RaindropFxRange", DRY),
    ("wetnessEffectsSettings.RaindropGridSizeRcp", DRY),
    ("wetnessEffectsSettings.RaindropIntervalRcp", DRY),
    ("wetnessEffectsSettings.Raining", DRY),
    ("wetnessEffectsSettings.RippleBreadth", DRY),
    ("wetnessEffectsSettings.RippleLifetimeRcp", DRY),
    ("wetnessEffectsSettings.RippleRadius", DRY),
    ("wetnessEffectsSettings.RippleStrength", DRY),
    ("wetnessEffectsSettings.ShoreRange", DRY),
    ("wetnessEffectsSettings.SkinWetness", DRY),
    ("wetnessEffectsSettings.SplashesLifetime", DRY),
    ("wetnessEffectsSettings.SplashesMaxRadius", DRY),
    ("wetnessEffectsSettings.SplashesMinRadius", DRY),
    ("wetnessEffectsSettings.SplashesStrength", DRY),
    ("wetnessEffectsSettings.Time", DRY),
    ("wetnessEffectsSettings.WallRainDarkening", DRY),
    ("wetnessEffectsSettings.WallRainDensity", DRY),
    ("wetnessEffectsSettings.WallRainDropSize", DRY),
    ("wetnessEffectsSettings.WallRainLayering", DRY),
    ("wetnessEffectsSettings.WallRainNormalStrength", DRY),
    ("wetnessEffectsSettings.WallRainSpeed", DRY),
    ("wetnessEffectsSettings.WallRainTrailLength", DRY),
    ("wetnessEffectsSettings.WallRainWetness", DRY),
    ("wetnessEffectsSettings.WeatherTransitionSpeed", DRY),
    ("wetnessEffectsSettings.Wetness", DRY),
];

fn programs() -> Vec<(&'static str, Compiled)> {
    let sources = SourceSet::new(render3d::ShaderSource::Bundled);
    let cache = tempfile::tempdir().unwrap();
    let mut out = vec![];
    let mut build = |file: &'static str, d: &Defines, target: &str| {
        let src = sources.get(Path::new(file)).unwrap();
        let c =
            compile(&src, d, target, cache.path()).unwrap_or_else(|e| panic!("{file} {d:?}: {e}"));
        out.push((file, c));
    };
    let features = preview_defines(defaults(), true);
    let features: Vec<&str> = features.iter().map(String::as_str).collect();

    // (shader type, SLSF1, SLSF2, skinned, projected): every technique, plain and PBR.
    const PBR: u32 = 1 << 23;
    const LIT: u32 = (1 << 25) | (1 << 26) | (1 << 27);
    let types = [0, 1, 2, 3, 4, 5, 6, 11, 14, 16].map(|t| (t, 1, LIT, t > 3, false));
    let others = [
        (0, 1, PBR, false, false),
        (0, 1, PBR | (1 << 12), false, false),
        (11, 0, PBR | LIT, true, false),
        (0, 1 << 26, 1 << 29, false, false),
        (0, 1, 0, false, true),
        (0, 1, PBR, false, true),
    ];
    for (shader_type, slsf1, slsf2, skinned, projected) in types.into_iter().chain(others) {
        let m = Material {
            shader_type,
            slsf1,
            slsf2,
            skinned,
            alpha_test: true,
            has_vertex_colors: true,
            specular_strength: 1.0,
            projected,
            projected_glint: projected,
            wetness: shader_type == 5,
        };
        for (stage, target) in [(Stage::Vertex, "vs_5_0"), (Stage::Pixel, "ps_5_0")] {
            for deferred in [false, true] {
                // The vertex shader is the same both ways.
                if !(deferred && stage == Stage::Vertex) {
                    build(
                        "Lighting.hlsl",
                        &defines(&m, stage, &features, deferred),
                        target,
                    );
                }
            }
        }
    }

    let with = |own: &[&str]| {
        Defines(
            own.iter()
                .chain(&features)
                .map(|d| match d.split_once('=') {
                    Some((k, v)) => (k.to_string(), v.to_string()),
                    None => (d.to_string(), "1".to_string()),
                })
                .collect(),
        )
    };
    let effects: [&[&str]; 3] = [
        &["VC", "TEXCOORD", "TEXTURE", "NORMALS", "FALLOFF", "SOFT"],
        &[
            "TEXCOORD",
            "TEXTURE",
            "PARTICLES",
            "INDEXED_TEXTURE",
            "TEXCOORD_INDEX",
            "GRAYSCALE_TO_COLOR",
            "GRAYSCALE_TO_ALPHA",
            "ADDBLEND",
        ],
        &["TEXCOORD", "SKINNED", "LIGHTING", "BLOOD", "MULTBLEND"],
    ];
    for own in effects {
        for (stage, target) in [("VSHADER", "vs_5_0"), ("PSHADER", "ps_5_0")] {
            build("Effect.hlsl", &with(&[&[stage], own].concat()), target);
        }
    }
    build("DeferredCompositeCS.hlsl", &with(&["CSHADER"]), "cs_5_0");
    build(
        "DynamicCubemaps/SpecularIrradianceCS.hlsl",
        &with(&["CSHADER"]),
        "cs_5_0",
    );
    for file in [
        "SubsurfaceScattering/DiffuseExtractionCS.hlsl",
        "SubsurfaceScattering/SeparableSSSCS.hlsl",
    ] {
        build(file, &with(&["CSHADER", "BURLEY"]), "cs_5_0");
    }
    out
}

/// `SharedData::a.b` → `a.b`.
fn unqualified(name: &str) -> &str {
    let head = name.split('.').next().unwrap();
    head.rfind("::").map_or(name, |i| &name[i + 2..])
}

/// The names of the leaves of every constant the programs read.
fn read_constants<'a>(programs: impl Iterator<Item = &'a Compiled>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for p in programs {
        let used = used_vars(&p.bytecode).unwrap();
        for cb in &p.reflection.cbuffers {
            let names: Vec<&str> = cb.vars.iter().map(|v| unqualified(&v.name)).collect();
            for v in &cb.vars {
                let top = v.name.split('.').next().unwrap();
                let name = unqualified(&v.name);
                let member = format!("{name}.");
                if used.iter().any(|(b, n)| *b == cb.name && n == top)
                    && !names.iter().any(|n| n.starts_with(&member))
                {
                    out.insert(name.to_string());
                }
            }
        }
    }
    out
}

/// The quoted strings of `sources`, without their test modules. By line, so that one stray quote cannot shift the
/// rest of a file.
fn quoted(sources: impl IntoIterator<Item = &'static str>) -> Vec<String> {
    sources
        .into_iter()
        .flat_map(|s| s.split("mod tests {").next().unwrap().lines())
        .flat_map(|l| l.split('"').skip(1).step_by(2))
        .map(str::to_string)
        .collect()
}

#[test]
fn every_constant_the_shaders_read_is_written_or_listed() {
    let programs = programs();
    let layouts = programs.iter().flat_map(|(_, p)| &p.reflection.cbuffers);
    let fields = reflected_fields(layouts);
    let mut features = BTreeSet::new();
    for head in [false, true] {
        features.extend(
            feature_data(defaults(), &fields, true, head)
                .into_iter()
                .map(|(n, _)| n),
        );
    }

    // `Scene::write` is the test-only reference writer: no frame calls it (Note KK3).
    let (before, rest) = SCENE.split_once("pub const REQUIRED").unwrap();
    let (_, after) = rest.split_once("pub const VIEW_NAMES").unwrap();
    let shared = || SHARED.into_iter().chain([before, after]);

    let mut unwritten: BTreeSet<String> = BTreeSet::new();
    for family in ["Lighting.hlsl", "Effect.hlsl", ""] {
        // A surface gets nothing from the effect writer, an effect only its bones from the material writer.
        let mut written = features.clone();
        written.extend(quoted(shared()));
        match family {
            "Lighting.hlsl" => written.extend(quoted([MATERIAL])),
            "Effect.hlsl" => {
                written.extend(quoted([EFFECT]));
                written.extend(["Bones", "PreviousBones"].map(str::to_string));
            }
            _ => written.extend(quoted([MATERIAL, EFFECT])),
        }
        // `a.b.c` is written with `a.b.c`, `a.b` or `a`.
        let is_written = |n: &str| {
            written.contains(n) || n.match_indices('.').any(|(i, _)| written.contains(&n[..i]))
        };
        let of_family = programs.iter().filter(|(file, _)| match family {
            "" => !matches!(*file, "Lighting.hlsl" | "Effect.hlsl"),
            f => *file == f,
        });
        let read = read_constants(of_family.map(|(_, p)| p));
        unwritten.extend(read.into_iter().filter(|n| !is_written(n)));
    }

    let unwritten: BTreeSet<&str> = unwritten.iter().map(String::as_str).collect();
    let listed: BTreeSet<&str> = UNWRITTEN.iter().map(|x| x.0).collect();
    let new: Vec<_> = unwritten.difference(&listed).collect();
    let gone: Vec<_> = listed.difference(&unwritten).collect();
    assert!(
        new.is_empty() && gone.is_empty(),
        "never written and not listed: {new:#?}\nlisted but written or not read: {gone:#?}"
    );
}
