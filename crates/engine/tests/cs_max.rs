//! Note NC9: the `min_bit_depth` rule key and the opt-in `cs-max` preset (owner, 2026-11-30). Every test resolves
//! files through `Engine::plan`, which applies rules; `PresetRegistry::profile` skips them.
use engine::api::*;
use engine::codes::Code;
use engine::config::{
    AlphaPolicy, Bc1Search, ColorTag, Effort, Format, MipFilter, PresetCategory, SearchRadius,
    Subtype, Target,
};
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, JobStatus, Provenance, ResolvedJob};
use engine::shader::MeshAlpha;
use image::{DynamicImage, ImageBuffer, Luma, Rgb, Rgba};
use std::path::Path;
use std::sync::Arc;

const BLEND: MeshAlpha = MeshAlpha {
    blend: true,
    test: false,
    threshold: 0,
};

const TESTED: MeshAlpha = MeshAlpha {
    blend: false,
    test: true,
    threshold: 128,
};

const NO_ALPHA: MeshAlpha = MeshAlpha {
    blend: false,
    test: false,
    threshold: 0,
};

fn put(dir: &Path, rel: &str, img: DynamicImage) {
    let p = dir.join("in/textures").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    img.save(p).unwrap();
}

/// A few bits of noise per texel, so no 4x4 block is a plane BC6H's modes fit alike.
fn noise(x: u32, y: u32) -> u32 {
    (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)).wrapping_mul(2_654_435_761) >> 21
}

/// 16-bit RGB in [0.05, 0.95] of the code range, ramps in R and G plus noise.
fn rgb16_px(x: u32, y: u32, size: u32) -> [u16; 3] {
    let ramp = |v: u32| 3000 + v * 56000 / size;
    [
        (ramp(x) + noise(x, y)) as u16,
        (ramp(y) + noise(y, x)) as u16,
        (20000 + noise(x + 7, y)) as u16,
    ]
}

fn rgb16(size: u32) -> DynamicImage {
    DynamicImage::ImageRgb16(ImageBuffer::from_fn(size, size, |x, y| {
        Rgb(rgb16_px(x, y, size))
    }))
}

fn rgba16(size: u32, alpha: impl Fn(u32, u32) -> u16) -> DynamicImage {
    DynamicImage::ImageRgba16(ImageBuffer::from_fn(size, size, |x, y| {
        let [r, g, b] = rgb16_px(x, y, size);
        Rgba([r, g, b, alpha(x, y)])
    }))
}

fn rgb8(size: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(ImageBuffer::from_fn(size, size, |x, y| {
        Rgb([(x * 7 % 256) as u8, (y * 5 % 256) as u8, 90])
    }))
}

fn rgba8(size: u32, alpha: u8) -> DynamicImage {
    DynamicImage::ImageRgba8(ImageBuffer::from_fn(size, size, |x, y| {
        Rgba([(x * 7 % 256) as u8, (y * 5 % 256) as u8, 90, alpha])
    }))
}

/// A linear float RGB at or below `peak`.
fn rgb32f(size: u32, peak: f32) -> DynamicImage {
    DynamicImage::ImageRgb32F(ImageBuffer::from_fn(size, size, |x, y| {
        let t = (x + y) as f32 / (2 * size - 2) as f32;
        Rgb([0.05 + (peak - 0.05) * t, 0.3, 0.2])
    }))
}

/// A 16-bit alpha ramp: alpha varies.
fn ramp16(size: u32) -> impl Fn(u32, u32) -> u16 {
    move |x, _| (x * 65535 / (size - 1)) as u16
}

/// The three isolated alpha-0 texels of a 64 x 64 mask: under Note FM34's 0.1 % share, so analysis classes the alpha
/// `constant255`, and each in its own 4x4 block.
const SPECKS: [(u32, u32); 3] = [(5, 6), (33, 17), (50, 58)];

fn request(dir: &Path, preset: Option<&str>, sets: &[&str]) -> BatchRequest {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), Target::Cs);
    req.recursive = true;
    req.validate = true;
    req.accept = AcceptSuggestions::High;
    req.preset = preset.map(str::to_string);
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    req
}

#[path = "common/plan_req.rs"]
mod plan_req;
use plan_req::plan_req;

fn plan(dir: &Path, preset: Option<&str>, sets: &[&str]) -> Plan {
    plan_req(request(dir, preset, sets))
}

fn plan_mesh(dir: &Path, preset: &str, mesh: &[(&str, MeshAlpha)]) -> Plan {
    let mut req = request(dir, Some(preset), &[]);
    req.mesh_alpha = mesh
        .iter()
        .map(|(k, v)| (k.to_string(), vec![*v]))
        .collect();
    plan_req(req)
}

/// A plan of `in/` with the project `sdc.toml` text `config`.
fn plan_config(dir: &Path, config: &str) -> Plan {
    let mut req = request(dir, None, &[]);
    req.project_config_inline =
        Some(engine::presets::ConfigFile::parse(config, "sdc.toml").unwrap());
    plan_req(req)
}

/// `plan_config` with the meshes of `plan_mesh`.
fn plan_config_mesh(dir: &Path, config: &str, mesh: &[(&str, MeshAlpha)]) -> Plan {
    let mut req = request(dir, None, &[]);
    req.project_config_inline =
        Some(engine::presets::ConfigFile::parse(config, "sdc.toml").unwrap());
    req.mesh_alpha = mesh
        .iter()
        .map(|(k, v)| (k.to_string(), vec![*v]))
        .collect();
    plan_req(req)
}

/// Encodes every Ready job of `p`; none may fail.
fn run(p: Plan) {
    let rep = Reporter::new(Arc::new(NullSink), "cs-max");
    let s = Engine::new()
        .unwrap()
        .run(p, &rep, &CancelToken::default())
        .unwrap();
    assert_eq!((s.failed, s.validation_failed), (0, 0));
}

fn job<'a>(p: &'a Plan, name: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.input.file_name().unwrap() == name)
        .unwrap_or_else(|| panic!("no job for {name}: {:#?}", p.jobs))
}

/// Where `cs-max`'s Kaiser comes from.
fn max_colour() -> Provenance {
    Provenance::PresetCategory(PresetCategory::Color, "cs-max".into())
}

fn from_rule(j: &ResolvedJob, field: &str) -> bool {
    matches!(j.provenance.get(field), Some(Provenance::Rule(_)))
}

fn codes(j: &ResolvedJob) -> Vec<Code> {
    j.warnings.iter().map(|w| w.code).collect()
}

fn dds(dir: &Path, rel: &str) -> engine::dds::DdsFile {
    let b = std::fs::read(dir.join("out/textures").join(rel)).unwrap();
    engine::dds::read_dds(&b).unwrap()
}

/// `min_bit_depth = 16` matches a 16-bit and a 32-bit float source, not an 8-bit one; `min_bit_depth = 32` matches the
/// float source alone, so a float counts as its own depth (32), not as "deep enough".
#[test]
fn min_bit_depth_matches_by_source_depth() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "a/deep.png", rgb16(16));
    put(d.path(), "a/float.tif", rgb32f(16, 0.9));
    put(d.path(), "a/plain.png", rgb8(16));
    let p = plan_config(
        d.path(),
        r#"
[[rules]]
match = { min_bit_depth = 16 }
overrides = { encoder = { bc1_search = "fast" } }

[[rules]]
match = { min_bit_depth = 32 }
overrides = { resize_floor = 64 }
"#,
    );
    // (file, min 16, min 32)
    for (name, sixteen, thirty_two) in [
        ("deep.png", true, false),
        ("float.tif", true, true),
        ("plain.png", false, false),
    ] {
        let j = job(&p, name);
        assert_eq!(
            (
                from_rule(j, "encoder.bc1_search"),
                from_rule(j, "resize_floor")
            ),
            (sixteen, thirty_two),
            "{name}: {:?}",
            j.provenance
        );
    }
}

/// Like `alpha` and `source_alpha`, the key never matches a packed map's pass-one placeholder (8-bit facts, which a
/// `min_bit_depth = 8` rule would match); pass two resolves the assembled image, whose deepest source is 8-bit, and
/// applies it.
#[test]
fn min_bit_depth_ignores_the_pack_placeholder() {
    use engine::discover::{InputFile, InputKind};
    use engine::group::TextureSet;
    use engine::image::{Rgba32F, SourceInfo};
    use engine::policy::{layered_profile, layered_profile_placeholder, FileFacts, ResolveCtx};
    const RULE: &str = r#"
[[rules]]
match = { min_bit_depth = 8 }
overrides = { encoder = { bc1_search = "fast" } }
"#;
    let reg = engine::presets::PresetRegistry::builtin().unwrap();
    let project = engine::presets::ConfigFile::parse(RULE, "sdc.toml").unwrap();
    let allow = std::collections::BTreeSet::new();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: "cs-quality",
        user_config: None,
        project_config: Some(&project),
        overrides: &[],
        accept: AcceptSuggestions::High,
        allow: &allow,
        files: &engine::overrides::NO_FILE_SCOPES,
        shaders: &engine::policy::NO_SHADERS,
        mesh_alpha: &engine::policy::NO_MESH_ALPHA,
        edge_evidence: &engine::policy::NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    // The placeholder's own facts (`pack::plan::placeholder`).
    let info = SourceInfo {
        bit_depth: 8,
        channels: 4,
        has_alpha: true,
        is_float: false,
        stored_half: false,
        reread: false,
    };
    let analysis = engine::analyse::analyse(&Rgba32F::new(4, 4, [0.5; 4]), &info);
    let input = InputFile {
        path: "x_rmaos.png".into(),
        rel: "x_rmaos.png".into(),
        game_path: "textures/a/x_rmaos.png".into(),
        output: "x_rmaos.dds".into(),
        kind: InputKind::Image,
        real_rel: None,
    };
    let set = TextureSet {
        key: "k".into(),
        members: vec![0],
        suffixes: ["rmaos".to_string()].into_iter().collect(),
        shared_skin: false,
        shares: vec![],
    };
    let facts = FileFacts {
        input: &input,
        suffix: Some("rmaos"),
        alias: None,
        set: &set,
        analysis: &analysis,
        info: &info,
    };
    let fired = |prov: &std::collections::BTreeMap<String, Provenance>| {
        matches!(prov.get("encoder.bc1_search"), Some(Provenance::Rule(_)))
    };
    let (_, real) = layered_profile(&ctx, &facts, Subtype::Rmaos).unwrap();
    assert!(fired(&real), "the same facts resolved for real match");
    let (_, placeholder) = layered_profile_placeholder(&ctx, &facts, Subtype::Rmaos).unwrap();
    assert!(!fired(&placeholder), "{placeholder:?}");
    // Pass two: a lone 8-bit roughness map packs into an RMAOS, and the rule applies to the assembled image.
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "a/iron_roughness.png",
        DynamicImage::ImageLuma8(ImageBuffer::from_fn(64, 64, |x, _| Luma([(x * 4) as u8]))),
    );
    let p = plan_config(d.path(), RULE);
    let packed = p
        .jobs
        .iter()
        .find(|j| j.output.ends_with("textures/a/iron_rmaos.dds"))
        .unwrap_or_else(|| panic!("no packed job: {:#?}", p.jobs));
    assert_eq!(packed.profile.subtype, Subtype::Rmaos);
    assert_eq!(packed.profile.encoder.bc1_search, Bc1Search::Fast);
    assert!(fired(&packed.provenance), "{:?}", packed.provenance);
}

/// 16-bit colour without alpha is BC6H, Ready: an opaque diffuse (no channel, and alpha 65535 throughout), a PBR
/// albedo and a PBR emissive (which `cs-quality` keeps on BC7), and the data-alpha maps (`_s`, `_f`, a landscape
/// diffuse) with no alpha channel or alpha exactly 65535. An 8-bit diffuse stays BC7, unblocked. Every job searches
/// at the top: effort Max, BC4/BC5 radius Max, BC1 search Default.
#[test]
fn max_gives_16_bit_colour_without_alpha_bc6h() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "a/wall.png", trial_image(false));
    put(
        d.path(),
        "a/glass.png",
        DynamicImage::ImageRgba16(trial_image(false).into_rgba16()),
    );
    put(d.path(), "a/plain.png", rgb8(16));
    put(d.path(), "pbr/rock.png", trial_image(false));
    put(d.path(), "pbr/rock_rmaos.png", rgb8(16));
    put(d.path(), "pbr/rock_g.png", trial_image(false));
    put(d.path(), "pbr/rock_s.png", trial_image(false));
    put(
        d.path(),
        "pbr/rock_f.png",
        DynamicImage::ImageRgba16(trial_image(false).into_rgba16()),
    );
    put(d.path(), "landscape/dirt.png", trial_image(false));
    let max = plan(d.path(), Some("cs-max"), &[]);
    for (name, st) in [
        ("wall.png", Subtype::Diffuse),
        ("glass.png", Subtype::Diffuse),
        ("rock.png", Subtype::PbrAlbedo),
        ("rock_g.png", Subtype::PbrEmissive),
        ("rock_s.png", Subtype::PbrSubsurface),
        ("rock_f.png", Subtype::PbrFuzz),
        ("dirt.png", Subtype::LandscapeDiffuse),
    ] {
        let j = job(&max, name);
        assert_eq!(j.profile.subtype, st, "{name}");
        assert_eq!(
            (j.profile.format, from_rule(j, "format")),
            (Format::Bc6hUf16, true),
            "{name}: {:?}",
            j.provenance
        );
        assert_eq!(j.status, JobStatus::Ready, "{name}: {:?}", j.warnings);
    }
    let plain = job(&max, "plain.png");
    assert_eq!(plain.profile.format, Format::Bc7);
    assert_eq!(plain.status, JobStatus::Ready, "{:?}", plain.warnings);
    assert!(!codes(plain).contains(&Code::FmtBc6hSource));
    for j in &max.jobs {
        let e = &j.profile.encoder;
        assert_eq!(
            (e.effort, e.bc45_search_radius, e.bc1_search),
            (Effort::Max, SearchRadius::Max, Bc1Search::Default),
            "{}",
            j.input.display()
        );
    }
    let quality = plan(d.path(), Some("cs-quality"), &[]);
    assert_eq!(job(&quality, "rock_g.png").profile.format, Format::Bc7);
}

/// Every sub-type's preset profile under `cs` searches at the top; `perceptual` and the weights stay as in Quality.
#[test]
fn max_sets_every_search_to_its_top() {
    let r = engine::presets::PresetRegistry::builtin().unwrap();
    for st in Subtype::ALL {
        let max = r.profile("cs-max", Target::Cs, st).unwrap();
        let quality = r.profile("cs-quality", Target::Cs, st).unwrap();
        let e = &max.encoder;
        assert_eq!(
            (e.effort, e.bc45_search_radius, e.bc1_search),
            (Effort::Max, SearchRadius::Max, Bc1Search::Default),
            "{st:?}"
        );
        assert_eq!(
            (e.perceptual, e.bc1_weights, e.bc7_flat_tolerance),
            (
                quality.encoder.perceptual,
                quality.encoder.bc1_weights,
                quality.encoder.bc7_flat_tolerance
            ),
            "{st:?}"
        );
    }
}

/// Where BC6H would lose alpha, the map stays BC7 and Ready: a 16-bit albedo with varying alpha, whether the meshes
/// or a file-level `remove` drop it; a 16-bit fuzz map with a varying weight (alpha kept as data); an opaque 8-bit
/// fuzz map.
#[test]
fn max_keeps_bc7_where_alpha_varies_or_the_source_is_8_bit() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "pbr/wall.png", rgba16(64, ramp16(64)));
    put(d.path(), "pbr/wall_rmaos.png", rgb8(64));
    put(d.path(), "pbr/wall_f.png", rgba16(64, ramp16(64)));
    put(d.path(), "pbr/iron.png", rgb8(64));
    put(d.path(), "pbr/iron_rmaos.png", rgb8(64));
    put(d.path(), "pbr/iron_f.png", rgba8(64, 255));
    let by_mesh = plan_mesh(d.path(), "cs-max", &[("textures/pbr/wall", NO_ALPHA)]);
    let by_file = plan(
        d.path(),
        Some("cs-max"),
        &["file:**/wall.png.alpha.policy=remove"],
    );
    for (how, p) in [("mesh", &by_mesh), ("file", &by_file)] {
        let j = job(p, "wall.png");
        assert_eq!(j.profile.subtype, Subtype::PbrAlbedo, "{how}");
        assert_eq!(
            (j.profile.format, j.profile.alpha.policy),
            (Format::Bc7, AlphaPolicy::Remove),
            "{how}"
        );
        assert_eq!(j.status, JobStatus::Ready, "{how}: {:?}", j.warnings);
    }
    for (name, policy) in [
        ("wall_f.png", AlphaPolicy::Data),
        ("iron_f.png", AlphaPolicy::Data),
    ] {
        let j = job(&by_file, name);
        assert_eq!(j.profile.subtype, Subtype::PbrFuzz, "{name}");
        assert_eq!(
            (j.profile.format, j.profile.alpha.policy),
            (Format::Bc7, policy),
            "{name}"
        );
        assert_eq!(j.status, JobStatus::Ready, "{name}: {:?}", j.warnings);
    }
}

/// A 16-bit landscape diffuse whose alpha mask has a few isolated zeros (`constant255`) is no `absent` or `opaque`
/// source, so it stays BC7, and at the preset's own effort (Max) the zeros decode as 0 while an opaque texel away from
/// them decodes as 255, so an alpha plane decoded all 0 fails too.
#[test]
fn max_keeps_a_landscape_mask_with_zero_specks_in_bc7() {
    const OPAQUE: (u32, u32) = (20, 40);
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "landscape/mud.png",
        rgba16(64, |x, y| if SPECKS.contains(&(x, y)) { 0 } else { 65535 }),
    );
    let p = plan(d.path(), Some("cs-max"), &[]);
    let j = job(&p, "mud.png");
    assert_eq!(j.profile.subtype, Subtype::LandscapeDiffuse);
    assert_eq!(
        (j.profile.format, j.profile.encoder.effort),
        (Format::Bc7, Effort::Max)
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    run(p);
    let f = dds(d.path(), "landscape/mud.dds");
    let (w, h, r) = f.levels[0].clone();
    let engine::decode::Decoded::Ldr(px) =
        engine::decode::decode_level(f.format, w, h, &f.data[r]).unwrap()
    else {
        panic!("BC7 decodes to 8-bit")
    };
    for (x, y) in SPECKS {
        assert_eq!(px[(y * w + x) as usize][3], 0, "speck at {x},{y}");
    }
    let (x, y) = OPAQUE;
    assert_eq!(px[(y * w + x) as usize][3], 255, "opaque texel at {x},{y}");
}

/// Kaiser on colour maps (Note RC): an opaque albedo (BC7 or BC6H) and a blended albedo keep it (Note NQ1), Ready and
/// with no CFG-FILTER-IGNORED; a normal map has box from `sdc-base` and says nothing; a float glow above 1 takes tent
/// with CFG-FILTER-RANGE (LZ2).
#[test]
fn max_uses_kaiser_where_it_is_allowed() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "pbr/rock.png", rgb8(64));
    put(d.path(), "pbr/rock_rmaos.png", rgb8(64));
    put(d.path(), "pbr/deep.png", trial_image(false));
    put(d.path(), "pbr/deep_rmaos.png", rgb8(64));
    put(d.path(), "pbr/veil.png", rgba8(64, 128));
    put(d.path(), "pbr/veil_rmaos.png", rgb8(64));
    put(d.path(), "a/wall_n.png", rgb8(64));
    put(d.path(), "a/lamp_g.tif", rgb32f(64, 4.0));
    let p = plan_mesh(d.path(), "cs-max", &[("textures/pbr/veil", BLEND)]);
    for (name, format) in [("rock.png", Format::Bc7), ("deep.png", Format::Bc6hUf16)] {
        let j = job(&p, name);
        assert_eq!(j.profile.subtype, Subtype::PbrAlbedo, "{name}");
        assert_eq!(
            (j.profile.format, j.profile.mips.filter),
            (format, MipFilter::Kaiser),
            "{name}"
        );
        assert_eq!(j.provenance["mips.filter"], max_colour(), "{name}");
        assert_eq!(j.status, JobStatus::Ready, "{name}: {:?}", j.warnings);
    }
    let veil = job(&p, "veil.png");
    assert_eq!(veil.profile.alpha.policy, AlphaPolicy::Blend);
    assert_eq!(veil.profile.subtype, Subtype::PbrAlbedo);
    assert_eq!(
        (veil.profile.mips.filter, &veil.provenance["mips.filter"]),
        (MipFilter::Kaiser, &max_colour())
    );
    assert!(
        !codes(veil).contains(&Code::CfgFilterIgnored),
        "{:?}",
        veil.warnings
    );
    assert_eq!(veil.status, JobStatus::Ready, "{:?}", veil.warnings);
    let wall = job(&p, "wall_n.png");
    assert_eq!(wall.profile.subtype, Subtype::Normal);
    assert_eq!(
        (wall.profile.mips.filter, &wall.provenance["mips.filter"]),
        (MipFilter::Box, &Provenance::Builtin)
    );
    assert!(
        !codes(wall).contains(&Code::CfgFilterIgnored),
        "{:?}",
        wall.warnings
    );
    assert_eq!(wall.status, JobStatus::Ready, "{:?}", wall.warnings);
    let lamp = job(&p, "lamp_g.tif");
    assert_eq!(lamp.profile.subtype, Subtype::Glow);
    assert_eq!(
        (lamp.profile.format, lamp.profile.mips.filter),
        (Format::Bc6hUf16, MipFilter::Tent)
    );
    assert!(
        codes(lamp).contains(&Code::CfgFilterRange),
        "{:?}",
        lamp.warnings
    );
    assert_eq!(lamp.status, JobStatus::Ready, "{:?}", lamp.warnings);
}

const ALPHA_MESHES: [(&str, MeshAlpha); 2] =
    [("textures/pbr/leaf", TESTED), ("textures/pbr/veil", BLEND)];

fn put_alpha_textures(dir: &Path) {
    put(dir, "pbr/leaf.png", rgba8(64, 128));
    put(dir, "pbr/veil.png", rgba8(64, 128));
    put(dir, "pbr/rock.png", rgb8(64));
}

const TENT_ON_CUTOUTS: &str = r#"
preset = "cs-max"

[defaults]
mips = { alpha_filter = { cutout = "tent" } }
"#;

/// Note NQ5: `mips.alpha_filter` picks the filter of the texture's alpha policy; a policy without an entry and an
/// opaque texture keep the preset's Kaiser, and the key never reaches a job's profile.
#[test]
fn alpha_filter_picks_the_filter_per_policy() {
    let d = tempfile::tempdir().unwrap();
    put_alpha_textures(d.path());
    let p = plan_config_mesh(d.path(), TENT_ON_CUTOUTS, &ALPHA_MESHES);
    let leaf = job(&p, "leaf.png");
    assert_eq!(leaf.profile.alpha.policy, AlphaPolicy::Cutout);
    assert_eq!(
        (leaf.profile.mips.filter, &leaf.provenance["mips.filter"]),
        (MipFilter::Tent, &Provenance::ProjectConfig)
    );
    assert!(
        !codes(leaf).contains(&Code::CfgFilterIgnored),
        "{:?}",
        leaf.warnings
    );
    let veil = job(&p, "veil.png");
    assert_eq!(veil.profile.alpha.policy, AlphaPolicy::Blend);
    assert_eq!(
        (veil.profile.mips.filter, &veil.provenance["mips.filter"]),
        (MipFilter::Kaiser, &max_colour())
    );
    assert_eq!(job(&p, "rock.png").profile.mips.filter, MipFilter::Kaiser);
    for j in &p.jobs {
        assert!(j.profile.mips.alpha_filter.is_empty(), "{:?}", j.input);
        assert!(
            !j.provenance
                .keys()
                .any(|k| k.starts_with("mips.alpha_filter.")),
            "{:?}",
            j.provenance
        );
    }
}

/// A `mips.filter` from a later layer wins; one set by the same table as the entry loses (a tie goes to the entry).
#[test]
fn a_later_mips_filter_beats_alpha_filter() {
    let d = tempfile::tempdir().unwrap();
    put_alpha_textures(d.path());
    let later =
        format!("{TENT_ON_CUTOUTS}\n[files.\"textures/pbr/leaf.png\"]\nmips.filter = \"box\"\n");
    let p = plan_config_mesh(d.path(), &later, &ALPHA_MESHES);
    let leaf = job(&p, "leaf.png");
    assert_eq!(leaf.profile.mips.filter, MipFilter::Box);
    assert_eq!(leaf.provenance["mips.filter"], Provenance::ProjectFile);
    let tie = r#"
preset = "cs-max"

[defaults]
mips = { filter = "kaiser", alpha_filter = { cutout = "tent" } }
"#;
    let p = plan_config_mesh(d.path(), tie, &ALPHA_MESHES);
    assert_eq!(job(&p, "leaf.png").profile.mips.filter, MipFilter::Tent);
}

/// An entry the texture cannot use follows S-mips-13 and names the entry, not `mips.filter`: unscoped it falls back
/// to box with CFG-FILTER-IGNORED, in a sub-type table it is CFG-INVALID.
#[test]
fn an_alpha_filter_the_texture_cannot_use_follows_s_mips_13() {
    let d = tempfile::tempdir().unwrap();
    put_alpha_textures(d.path());
    let unscoped = r#"
preset = "cs-max"

[defaults]
mips = { alpha_filter = { cutout = "mitchell" } }
"#;
    let p = plan_config_mesh(d.path(), unscoped, &ALPHA_MESHES);
    let leaf = job(&p, "leaf.png");
    assert_eq!(
        (leaf.profile.mips.filter, &leaf.provenance["mips.filter"]),
        (MipFilter::Box, &Provenance::Fallback)
    );
    let note = leaf
        .warnings
        .iter()
        .find(|w| w.code == Code::CfgFilterIgnored)
        .unwrap_or_else(|| panic!("{:?}", leaf.warnings));
    assert!(
        note.message
            .starts_with("mips.alpha_filter.cutout = mitchell"),
        "{}",
        note.message
    );
    let scoped = r#"
preset = "cs-max"

[subtypes.pbr_albedo]
mips = { alpha_filter = { cutout = "mitchell" } }
"#;
    let p = plan_config_mesh(d.path(), scoped, &ALPHA_MESHES);
    let leaf = job(&p, "leaf.png");
    assert_eq!(leaf.profile.subtype, Subtype::PbrAlbedo);
    let bad = leaf
        .warnings
        .iter()
        .find(|w| w.code == Code::CfgInvalid)
        .unwrap_or_else(|| panic!("{:?}", leaf.warnings));
    assert!(
        bad.message
            .starts_with("mips.alpha_filter.cutout = mitchell"),
        "{}",
        bad.message
    );
}

/// Guard: the key is cleared from every resolved profile, so a job's profile hash is the one of a project without it
/// (mutation: skip the clear).
#[test]
fn alpha_filter_leaves_profile_hashes_alone() {
    let d = tempfile::tempdir().unwrap();
    put_alpha_textures(d.path());
    let with = plan_config_mesh(d.path(), TENT_ON_CUTOUTS, &ALPHA_MESHES);
    let without = plan_config_mesh(d.path(), "preset = \"cs-max\"\n", &ALPHA_MESHES);
    let hash = |p: &Plan| engine::manifest::profile_sha256(&job(p, "rock.png").profile).unwrap();
    assert_eq!(hash(&with), hash(&without));
}

fn generated_hdr(seed: u32) -> DynamicImage {
    DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, y| {
        let bits = noise(x + 17 * seed, y + 31 * seed);
        let v = (1 + bits % 31) as f32 / 128.0;
        let spike = if (x + 2 * y + seed).is_multiple_of(13) {
            (8 + bits % 25) as f32
        } else {
            0.0
        };
        Rgb([v + spike, v * 0.7 + spike * 0.83, v * 0.4 + spike * 0.37])
    }))
}

/// `rrefine`'s production Max refine (Note NN6) of `base`, a mip's ISPC blocks, with block `i`'s source `src(i)`: each
/// block's natural on its base, the mip's skip threshold over them in raster order, then `refine` with the re-pick item
/// unless the block skips it.
fn max_refine<S>(
    base: &[u8],
    src: impl Fn(usize) -> S,
    natural: impl Fn(&S, &[u8; 16]) -> Option<f64>,
    refine: impl Fn(&S, &[u8; 16], u32) -> [u8; 16],
) -> Vec<u8> {
    use rrefine::bc6h::{oracle::ITEM_REPICK, skip_threshold, skips_repick};
    let blocks = base.as_chunks::<16>().0;
    let naturals: Vec<_> = blocks
        .iter()
        .enumerate()
        .map(|(i, b)| natural(&src(i), b))
        .collect();
    let threshold = skip_threshold(naturals.iter().copied());
    blocks
        .iter()
        .enumerate()
        .flat_map(|(i, b)| {
            let pick = if skips_repick(naturals[i], threshold) {
                0
            } else {
                ITEM_REPICK
            };
            refine(&src(i), b, pick)
        })
        .collect()
}

/// The generated HDR source's written mip 0 is `rrefine`'s Max with the re-pick (guard re-index off) on its L5 base,
/// and that payload's hash on the AMD paths is pinned.
#[test]
fn max_hdr_written_payload_matches_the_l5_guard_off_replay() {
    use engine::ops::{domain_for, preprocess_with, Domain, SourceTransfer};
    use engine::quantize::{to_encoder_input, EncoderInput};
    use rrefine::bc6h::oracle::{refine_hdr_block_items, ITEM_JOINT, ITEM_NEIGH};
    use sha2::{Digest, Sha256};

    let d = tempfile::tempdir().unwrap();
    put(d.path(), "pbr/lamp_g.tif", generated_hdr(4));
    put(d.path(), "pbr/lamp_rmaos.png", rgb8(16));
    let p = plan(d.path(), Some("cs-max"), &[]);
    let j = job(&p, "lamp_g.tif");
    assert_eq!(
        (j.profile.format, j.profile.encoder.effort),
        (Format::Bc6hUf16, Effort::Max)
    );
    assert_eq!(domain_for(&j.profile), Domain::Hdr);
    let j = j.clone();
    run(p);
    let f = dds(d.path(), "pbr/lamp_g.dds");
    let (w, h, range) = f.levels[0].clone();
    assert_eq!((w, h, range.len()), (16, 16, 256));
    assert_eq!(
        f.levels.iter().map(|&(w, h, _)| (w, h)).collect::<Vec<_>>(),
        [(16, 16), (8, 8), (4, 4), (2, 2), (1, 1)]
    );
    let (img, info) = engine::load::load_image(&j.input).unwrap();
    let work = preprocess_with(
        img,
        &j.profile,
        SourceTransfer::for_profile(&info, &j.profile),
    );
    let chain = engine::mips::build_chain(&work, &j.profile);
    let EncoderInput::Hdr(px) = to_encoder_input(&chain[0], &work, &j.profile) else {
        panic!("not half-float input")
    };
    let mut base = vec![0; 256];
    encoders_sys::bc6h_compress_rows(
        &px,
        16,
        16,
        &mut base,
        encoders_sys::Bc6hLevel::VeryslowPeak,
    );
    let peak = rrefine::bc6h::mip_peak(&px, 16, || false).unwrap();
    let src = |i: usize| -> [[u16; 3]; 16] {
        let (x, y) = (i % 4 * 4, i / 4 * 4);
        std::array::from_fn(|t| {
            let [r, g, b, _] = px[(y + t / 4) * 16 + x + t % 4];
            [r, g, b]
        })
    };
    let want = max_refine(&base, src, rrefine::bc6h::hdr_natural, |s, b, pick| {
        refine_hdr_block_items(s, b, peak, ITEM_NEIGH | ITEM_JOINT | pick)
    });
    assert!(f.data[range.clone()] == want, "mip 0 is not rrefine's");
    // `want`'s hash, recorded on an AMD CPU's AVX2 path; its AVX-512 path writes the same mip.
    if !encoders_sys::skip_byte_pins() {
        assert_eq!(
            hex::encode(Sha256::digest(&f.data[range])),
            "2fa426137b107e98a25dc4fad67fc283e74340c21e8df1dfa0c29d0e1ebe9353"
        );
    }
}

/// The written value route scores the post-transfer floats before half rounding.
#[test]
fn an_in_range_encoded_colour_bc6h_takes_the_value_level() {
    use encoders_sys::Bc6hLevel as L;
    use engine::ops::{domain_for, preprocess_with, Domain, SourceTransfer};
    use engine::quantize::{stored_rgb, to_encoder_input, EncoderInput};

    const SIZE: u32 = 64;
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "a/wall.png", rgb16(SIZE));
    let p = plan(
        d.path(),
        Some("cs-max"),
        &["format=bc6h_uf16", "color.tag=n/a"],
    );
    let j = job(&p, "wall.png").clone();
    assert_eq!(
        (j.profile.format, j.profile.encoder.effort),
        (Format::Bc6hUf16, Effort::Max)
    );
    assert_eq!(domain_for(&j.profile), Domain::HdrSrgb);
    run(p);
    let (img, info) = engine::load::load_image(&j.input).unwrap();
    let work = preprocess_with(
        img,
        &j.profile,
        SourceTransfer::for_profile(&info, &j.profile),
    );
    let chain = engine::mips::build_chain(&work, &j.profile);
    let EncoderInput::Hdr(px) = to_encoder_input(&chain[0], &work, &j.profile) else {
        panic!("not half-float input")
    };
    assert!(px.iter().all(|q| q[..3].iter().all(|&c| c <= 0x3C00)));
    let mut base = vec![0; (SIZE * SIZE) as usize];
    encoders_sys::bc6h_compress_rows(&px, SIZE, SIZE, &mut base, L::MaxValue);
    let refine = |from_halves: bool| {
        let src = |i: usize| -> [[f32; 3]; 16] {
            let (x, y) = (i % (SIZE / 4) as usize * 4, i / (SIZE / 4) as usize * 4);
            std::array::from_fn(|t| {
                let k = (y + t / 4) * SIZE as usize + x + t % 4;
                if from_halves {
                    std::array::from_fn(|c| half::f16::from_bits(px[k][c]).to_f32())
                } else {
                    stored_rgb(&chain[0].px[k], work.domain)
                }
            })
        };
        max_refine(&base, src, rrefine::bc6h::value_natural, |s, b, pick| {
            rrefine::bc6h::oracle::refine_value_block_items(
                s,
                b,
                rrefine::bc6h::oracle::ITEM_JOINT | pick,
            )
        })
    };
    let want = refine(false);
    assert!(
        want != base,
        "the fixture must change at least one base block"
    );
    assert!(
        want != refine(true),
        "the fixture must distinguish pre-half from half-only scoring"
    );
    let f = dds(d.path(), "a/wall.dds");
    let (w, h, r) = f.levels[0].clone();
    assert_eq!((w, h), (SIZE, SIZE));
    assert!(
        f.data[r] == want,
        "the written payload must use the pre-half scores"
    );
}

/// The BC6H rules cover every colour type but the cubemap, the data-alpha three (`_s`, `_f`, landscape diffuse) only
/// under `absent` and `opaque` and the rest only under `not_varying`, and each type they name allows BC6H under `cs`,
/// so the rules never write a format the type refuses.
#[test]
fn max_bc6h_rules_cover_the_colour_types_that_allow_it() {
    use engine::config::{Category, ColorTag};
    use engine::presets::SourceAlpha;
    use std::collections::BTreeSet;
    let r = engine::presets::PresetRegistry::builtin().unwrap();
    let data: BTreeSet<Subtype> = [
        Subtype::PbrSubsurface,
        Subtype::PbrFuzz,
        Subtype::LandscapeDiffuse,
    ]
    .into();
    let rules = &r.get("cs-max").unwrap().rules;
    for rule in rules {
        assert_eq!(rule.matcher.min_bit_depth, Some(16), "{rule:?}");
        assert_eq!(rule.overrides["format"], "bc6h_uf16", "{rule:?}");
        assert_eq!(rule.overrides["color"]["tag"], "n/a", "{rule:?}");
    }
    let under = |a: SourceAlpha| -> BTreeSet<Subtype> {
        rules
            .iter()
            .filter(|r| r.matcher.source_alpha == Some(a))
            .flat_map(|r| r.matcher.subtypes.iter().copied())
            .collect()
    };
    let colour: BTreeSet<Subtype> = Subtype::ALL
        .into_iter()
        .filter(|s| s.category() == Category::Color && *s != Subtype::Cubemap)
        .collect();
    let plain: BTreeSet<Subtype> = colour.difference(&data).copied().collect();
    assert_eq!(under(SourceAlpha::NotVarying), plain);
    assert_eq!(under(SourceAlpha::Absent), data);
    assert_eq!(under(SourceAlpha::Opaque), data);
    for st in colour {
        assert!(
            engine::policy::allowed_encodings(st, Target::Cs)
                .contains(&(Format::Bc6hUf16, ColorTag::NotApplicable)),
            "{st:?}"
        );
    }
}

/// The preset loads and passes its own check, opt-in for `cs`: `cs-quality` stays the target default.
#[test]
fn max_is_an_opt_in_cs_preset() {
    let r = engine::presets::PresetRegistry::builtin().unwrap();
    let p = r.get("cs-max").unwrap();
    assert_eq!(
        (p.version.as_str(), p.base.as_deref(), p.target, p.hidden),
        ("3.3.0", Some("cs-quality"), Some(Target::Cs), false)
    );
    assert_eq!(
        p.description,
        "CS – Max: compare BC7 and BC6H for 16-bit colour, Kaiser mips where allowed, every encoder search at its maximum."
    );
    r.check_preset("cs-max").unwrap();
    assert_eq!(
        engine::presets::default_preset_for(Target::Cs),
        "cs-quality"
    );
}

/// The rule's `color.tag = "n/a"` belongs to its BC6H: a format the user sets in its place gets the tag it has without
/// the rule. A tag of the user's own, and a format that has no other tag, keep what is set.
#[test]
fn a_users_format_replaces_the_rules_tag_too() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "pbr/x.png", trial_image(false));
    put(d.path(), "pbr/x_g.png", trial_image(false));
    put(d.path(), "a/wall.png", trial_image(false));
    let set = |preset, sets: &[&str], name| {
        let p = plan(d.path(), Some(preset), sets);
        let j = job(&p, name);
        let tag = j.provenance.get("color.tag").cloned();
        (j.profile.format, j.profile.color.tag, tag, j.status.clone())
    };
    for (name, scoped) in [
        ("x_g.png", "subtype:pbr_emissive.format=bc7"),
        ("x.png", "subtype:pbr_albedo.format=bc7"),
        ("wall.png", "file:**/wall.png.format=bc7"),
    ] {
        for sets in [&["format=bc7"][..], &[scoped]] {
            let max = set("cs-max", sets, name);
            assert_eq!(max, set("cs-quality", sets, name), "{name} {sets:?}");
            assert_eq!((max.0, max.3), (Format::Bc7, JobStatus::Ready), "{name}");
        }
        let (format, tag, _, status) = set("cs-max", &[], name);
        assert_eq!((format, status), (Format::Bc6hUf16, JobStatus::Ready));
        assert_eq!(tag, ColorTag::NotApplicable, "{name}");
        let (_, tag, _, status) = set("cs-max", &["format=bc7", "color.tag=n/a"], name);
        assert_eq!(tag, ColorTag::NotApplicable, "{name}");
        assert!(matches!(status, JobStatus::Error { .. }), "{name}");
    }
    let (format, tag, _, status) = set("cs-max", &["format=rgba16f"], "x_g.png");
    assert_eq!((format, tag), (Format::Rgba16f, ColorTag::NotApplicable));
    assert_eq!(status, JobStatus::Ready);
}

/// Only the rule's own pair of an HDR format and `n/a` goes, and only where another kind of format wins in the end: a
/// format in between doesn't take the tag from a later HDR one, and another tag of a rule stays.
#[test]
fn the_rules_tag_goes_only_with_its_hdr_format() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "a/wall.png", trial_image(false));
    let set = |preset, sets: &[&str]| {
        let p = plan(d.path(), Some(preset), sets);
        let j = job(&p, "wall.png");
        let tag = j.provenance.get("color.tag").cloned();
        (j.profile.format, j.profile.color.tag, tag, j.status.clone())
    };
    let hdr = "subtype:diffuse.format=bc6h_uf16";
    let (format, tag, from, status) = set("cs-max", &["format=bc7", hdr]);
    assert_eq!((format, status), (Format::Bc6hUf16, JobStatus::Ready));
    assert_eq!(tag, ColorTag::NotApplicable);
    assert_eq!(from, set("cs-max", &[]).2, "the rule's");

    let rule = "[[rules]]\nmatch = { min_bit_depth = 16 }\n\
                overrides = { format = \"bc6h_uf16\", color = { tag = \"srgb\" } }\n";
    std::fs::write(d.path().join("in/sdc.toml"), rule).unwrap();
    let (format, tag, from, _) = set("cs-quality", &["format=bc7"]);
    assert_eq!((format, tag), (Format::Bc7, ColorTag::Srgb), "{from:?}");
}

/// The first rule of a preset that is named `project` and the project's own first rule are both `project#0`. The tag that
/// the project's rule sets is still a later layer's, and stays.
#[test]
fn a_tag_of_a_rule_with_the_same_name_stays() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "pbr/x.png", rgb16(16));
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    let preset = r#"
schema_version = 1
id = "project"
version = "1.0.0"
base = "cs-quality"
[subtypes.pbr_albedo]
color = { tag = "unorm" }
[[rules]]
match = { min_bit_depth = 16 }
overrides = { format = "bc6h_uf16", color = { tag = "n/a" } }
"#;
    std::fs::write(presets.join("project.toml"), preset).unwrap();
    let config = r#"
[[rules]]
match = { min_bit_depth = 16 }
overrides = { format = "bc7", color = { tag = "srgb" } }
"#;
    let mut req = request(d.path(), Some("project"), &[]);
    req.user_presets = Some(presets);
    req.project_config_inline =
        Some(engine::presets::ConfigFile::parse(config, "sdc.toml").unwrap());
    let p = plan_req(req);
    let j = job(&p, "x.png");
    let from = j.provenance.get("color.tag").map(ToString::to_string);
    assert_eq!(from.as_deref(), Some("rule:project#0"), "premise");
    let out = j.output.clone();
    assert_eq!(j.status, JobStatus::Ready);
    run(p);
    let f = engine::dds::read_dds(&std::fs::read(out).unwrap()).unwrap();
    assert_eq!(f.format, engine::dds::DdsPixelFormat::Bc7 { srgb: true });
}

#[path = "common/closer.rs"]
mod closer;
use closer::trial_image;

#[test]
fn closer_colour_survives_the_cache_and_changes_with_the_file() {
    use engine::session::Session;
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let disk = root.join("cache");
    let rep = Reporter::new(Arc::new(NullSink), "closer");
    let c = CancelToken::default();
    let session = || {
        Session::new()
            .unwrap()
            .with_disk_cache(disk.clone(), 10_000_000)
    };
    let plan = |s: &Session| {
        s.plan(request(root, Some("cs-max"), &[]), &rep, &c)
            .unwrap()
    };
    put(root, "pbr/rock.png", trial_image(true));
    put(root, "a/skin.png", trial_image(false));
    let s = session();
    let p = plan(&s);
    assert_eq!(job(&p, "rock.png").profile.format, Format::Bc7);
    assert_eq!(trials(&s), 2);
    assert_eq!(job(&p, "skin.png").profile.format, Format::Bc6hUf16);
    assert_eq!(s.run(p, &rep, &c).unwrap().converted, 2);
    let s = session();
    let unchanged = s.run(plan(&s), &rep, &c).unwrap();
    assert_eq!(unchanged.up_to_date, 2);
    assert_eq!(s.cache().loads(), 0);
    assert_eq!(trials(&s), 0);
    put(root, "pbr/rock.png", trial_image(false));
    let p = plan(&s);
    assert_eq!(job(&p, "rock.png").profile.format, Format::Bc6hUf16);
    let edited = s.run(p, &rep, &c).unwrap();
    assert_eq!((edited.converted, edited.up_to_date), (1, 1));
}

fn trials(s: &engine::session::Session) -> u64 {
    s.cache()
        .colour_trials
        .load(std::sync::atomic::Ordering::Relaxed)
}

#[test]
fn closer_rejects_a_changed_cached_file() {
    changed_reload("a/rock.png", None);
}

#[test]
fn closer_rejects_a_changed_straight_exr() {
    changed_reload("pbr/rock.exr", None);
}

#[test]
fn closer_rejects_a_changed_shader_retype() {
    changed_reload("pbr/rock.png", None);
}

#[test]
fn closer_rejects_a_changed_fill_target() {
    changed_reload("a/rock.png", Some("a/rock.png"));
}

#[test]
fn closer_rejects_a_changed_fill_helper() {
    changed_reload("a/rock.png", Some("a/rock_opacity.png"));
}

fn changed_reload(target: &str, fill_edit: Option<&str>) {
    use engine::session::Session;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let rep = Reporter::new(Arc::new(NullSink), "reload");
    let cancel = CancelToken::default();
    let session = || {
        Session::new()
            .unwrap()
            .with_disk_cache(root.join("cache"), 10_000_000)
    };
    let s = session();
    let exr = target.ends_with(".exr");
    let retype = target == "pbr/rock.png";
    let fill = fill_edit.is_some();
    let colour = move |detail| {
        let img = trial_image(detail);
        if exr {
            DynamicImage::ImageRgba32F(img.to_rgba32f())
        } else {
            img
        }
    };
    put(root, target, colour(false));
    let mut req = request(root, Some("cs-max"), &[]);
    if fill {
        put(
            root,
            "a/rock_opacity.png",
            DynamicImage::ImageLuma8(ImageBuffer::from_pixel(64, 64, Luma([255]))),
        );
    }
    if exr {
        req.overrides
            .push(parse_set("alpha.exr_straight=true").unwrap());
    } else if retype {
        put(root, "pbr/rock_rmaos.png", rgb8(64));
        s.plan(req.clone(), &rep, &cancel).unwrap();
        req.overrides
            .push(parse_set("set:rock.shader=landscape").unwrap());
    } else {
        let warm = s
            .plan(request(root, Some("cs-quality"), &[]), &rep, &cancel)
            .unwrap();
        assert_eq!(job(&warm, "rock.png").fill.is_some(), fill);
    }
    let changed = root.join("in/textures").join(fill_edit.unwrap_or(target));
    let original = root.join("original");
    let edit = changed.clone();
    let saved = original.clone();
    let calls = AtomicUsize::new(0);
    // With a fill, pass one first compares the plain colour file.
    s.cache()
        .before_colour_reload
        .set(Box::new(move || {
            if calls.fetch_add(1, Relaxed) == usize::from(fill) {
                std::fs::rename(&edit, &saved).unwrap();
                colour(true).save(&edit).unwrap();
            }
        }))
        .ok()
        .unwrap();
    let before = trials(&s);
    let p = s.plan(req.clone(), &rep, &cancel).unwrap();
    assert!(original.exists(), "the trial must reload");
    assert_eq!(p.failed.len(), 1);
    assert_eq!(p.failed[0].stage, Stage::Load);
    assert!(p.failed[0].error.contains("source changed since planning"));
    assert!(p.failed[0]
        .error
        .contains(changed.file_name().unwrap().to_str().unwrap()));
    assert!(!p.jobs.iter().any(|j| j.input.ends_with(target)));
    assert_eq!(trials(&s), before + u64::from(fill));

    // Restoring the exact stamp must still need the verdict, both on disk
    // and in the session (fills have only the latter).
    std::fs::rename(original, changed).unwrap();
    let check = |s: &Session| {
        let before = trials(s);
        let p = s.plan(req.clone(), &rep, &cancel).unwrap();
        let j = job(&p, if exr { "rock.exr" } else { "rock.png" });
        assert_eq!(j.profile.format, Format::Bc6hUf16);
        assert_eq!(trials(s), before + 1);
    };
    if !fill && !exr {
        check(&session());
    }
    check(&s);
}

#[test]
fn closer_cancel_during_shader_reloads_stops_the_remaining_reads() {
    let d = tempfile::tempdir().unwrap();
    for name in ["rock", "wall", "floor"] {
        put(d.path(), &format!("pbr/{name}.png"), trial_image(false));
        put(d.path(), &format!("pbr/{name}_rmaos.png"), rgb8(64));
    }
    let s = engine::session::Session::new().unwrap();
    let rep = Reporter::new(Arc::new(NullSink), "cancel");
    let cancel = CancelToken::default();
    let mut req = request(d.path(), Some("cs-max"), &[]);
    s.plan(req.clone(), &rep, &cancel).unwrap();
    let before = s.cache().loads();
    let stop = cancel.clone();
    s.cache()
        .before_colour_reload
        .set(Box::new(move || stop.cancel()))
        .ok()
        .unwrap();
    for name in ["rock", "wall", "floor"] {
        req.overrides
            .push(parse_set(&format!("set:{name}.shader=landscape")).unwrap());
    }
    let p = s.plan(req, &rep, &cancel).unwrap();
    assert!(cancel.is_cancelled());
    assert_eq!(s.cache().loads() - before, 1);
    let colours = ["rock.png", "wall.png", "floor.png"];
    let cancelled = colours
        .iter()
        .filter(|name| p.cancelled.iter().any(|f| f.ends_with(name)));
    assert_eq!(cancelled.count(), 2);
    assert!(p.failed.is_empty());
    assert!(p.jobs.iter().all(|j| !p.cancelled.contains(&j.input)));
}

#[test]
fn closer_only_for_an_eligible_preset_rule() {
    use engine::session::Session;
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    put(root, "a/skin.png", trial_image(false));
    put(root, "a/small.png", rgb8(32));
    put(root, "a/glass.png", rgba16(32, ramp16(32)));
    put(root, "pbr/bright_g.exr", rgb32f(16, 2.0));
    let rep = Reporter::new(Arc::new(NullSink), "closer");
    let c = CancelToken::default();
    let s = Session::new().unwrap();
    for preset in engine::presets::PresetRegistry::builtin()
        .unwrap()
        .selectable()
    {
        if preset.id == "cs-max" {
            continue;
        }
        let mut req = request(root, Some(&preset.id), &[]);
        req.target = Some(preset.target.unwrap_or(Target::Cs).into());
        let _ = s.plan(req, &rep, &c).unwrap();
        assert_eq!(trials(&s), 0, "{}", preset.id);
    }
    for fmt in ["bc7", "bc6h_uf16"] {
        let p = s
            .plan(
                request(
                    root,
                    Some("cs-max"),
                    &[&format!("file:**/skin.png.format={fmt}")],
                ),
                &rep,
                &c,
            )
            .unwrap();
        assert_eq!(job(&p, "skin.png").profile.format.id(), fmt);
        assert_eq!(job(&p, "bright_g.exr").profile.format, Format::Bc6hUf16);
        assert_eq!(trials(&s), 0);
    }
    let req = || request(root, Some("cs-max"), &[]);
    let p = s.plan(req(), &rep, &c).unwrap();
    assert_eq!(job(&p, "small.png").profile.format, Format::Bc7);
    assert_eq!(job(&p, "glass.png").profile.format, Format::Bc7);
    assert_eq!(trials(&s), 1);
    let _ = s.plan(req(), &rep, &c).unwrap();
    assert_eq!(trials(&s), 1);
}

#[test]
fn closer_is_opt_in_and_only_a_changed_profile_is_rewritten() {
    use engine::session::Session;
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    put(root, "a/detail.png", trial_image(true));
    put(root, "a/smooth.png", trial_image(false));
    let old = include_str!("../../../presets/cs-max.toml")
        .replace("bc6h_closer = true, ", "")
        .replace("id = \"cs-max\"", "id = \"earlier\"");
    let path = root.join("earlier.toml");
    std::fs::write(&path, old).unwrap();
    let s = Session::new().unwrap();
    let rep = Reporter::new(Arc::new(NullSink), "closer");
    let c = CancelToken::default();
    let run = |id| {
        let mut req = request(root, Some(id), &[]);
        req.preset_files.push(path.clone());
        let p = s.plan(req, &rep, &c).unwrap();
        let result = s.run(p, &rep, &c).unwrap();
        (result.converted, result.up_to_date)
    };
    assert_eq!(run("earlier"), (2, 0));
    assert_eq!(trials(&s), 0);
    assert_eq!(run("cs-max"), (1, 1));
    assert_eq!(trials(&s), 2);
    assert_eq!(run("cs-max"), (0, 2));
    assert_eq!(trials(&s), 2);
    assert_eq!(run("earlier"), (1, 1));
    assert_eq!(trials(&s), 2);
}

#[test]
fn closer_respects_a_path_condition_a_tie_and_a_storage_change() {
    use engine::session::Session;
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    put(
        root,
        "a/black.png",
        DynamicImage::ImageRgb16(ImageBuffer::from_pixel(7, 5, Rgb([0; 3]))),
    );
    put(root, "a/other.png", trial_image(false));
    let path = root.join("probe.toml");
    std::fs::write(
        &path,
        r#"
schema_version=1
id="probe"
version="1"
base="cs-quality"
[[rules]]
match={glob="**/black.png",bc6h_closer=false}
overrides={encoder={effort="fast"}}
"#,
    )
    .unwrap();
    let s = Session::new().unwrap();
    let rep = Reporter::new(Arc::new(NullSink), "closer");
    let c = CancelToken::default();
    let run = |sets: &[&str]| {
        let mut req = request(root, Some("probe"), sets);
        req.preset_files.push(path.clone());
        s.plan(req, &rep, &c).unwrap()
    };
    let p = run(&[]);
    assert_eq!(job(&p, "black.png").profile.encoder.effort, Effort::Fast);
    assert_eq!(job(&p, "other.png").profile.encoder.effort, Effort::Default);
    assert!(!job(&p, "black.png")
        .provenance
        .contains_key("format.choice"));
    assert_eq!(trials(&s), 1);
    let _ = run(&["subtype=pbr_albedo"]);
    assert_eq!(trials(&s), 2);
}

#[test]
fn closer_rechecks_shader_picks_and_fills_on_full_and_partial_plans() {
    use engine::session::Session;
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    for stem in ["landscape/clover", "pbr/rock", "pbr/face"] {
        put(root, &format!("{stem}.png"), trial_image(false));
        put(root, &format!("{stem}_rmaos.png"), rgb8(64));
    }
    put(root, "a/wall.png", trial_image(false));
    put(
        root,
        "a/wall_opacity.png",
        DynamicImage::ImageLuma8(ImageBuffer::from_pixel(64, 64, Luma([255]))),
    );
    let grass = ImageBuffer::from_fn(32, 64, |x, y| {
        let v = (x + 3 * y) as u16;
        Rgb(if y < 32 {
            [31500 + v, 39900 + v, 43400 - v]
        } else {
            [32768, 32768, 65535]
        })
    });
    for name in ["grass", "fern"] {
        put(
            root,
            &format!("plants/{name}.png"),
            DynamicImage::ImageRgb16(grass.clone()),
        );
    }
    let mut r = request(
        root,
        Some("cs-max"),
        &[
            "set:rock.shader=landscape",
            "set:face.shader=advanced_skin",
            "set:grass.shader=default",
            "set:fern.shader=pbr",
        ],
    );
    r.gras_diffuses = [
        "textures/plants/grass".into(),
        "textures/plants/fern".into(),
    ]
    .into();
    r.gras_all_diffuses = r.gras_diffuses.clone();
    r.gras_all_diffuses
        .insert("textures/landscape/clover".into());
    r.project_config_inline = Some(engine::presets::ConfigFile::parse("", "test").unwrap());
    let s = Session::new().unwrap();
    let rep = Reporter::new(Arc::new(NullSink), "closer");
    let cancel = CancelToken::default();
    let check = |p: &Plan| {
        let got = [
            "clover.png",
            "rock.png",
            "face.png",
            "wall.png",
            "grass.png",
            "fern.png",
        ]
        .map(|name| {
            let j = job(p, name);
            (j.profile.subtype, j.profile.format)
        });
        assert!(job(p, "wall.png").fill.is_some());
        assert_eq!(
            got,
            [
                Subtype::PbrAlbedo,
                Subtype::LandscapeDiffuse,
                Subtype::SkinAlbedo,
                Subtype::Diffuse,
                Subtype::Diffuse,
                Subtype::Diffuse
            ]
            .map(|st| (st, Format::Bc6hUf16))
        );
    };
    let first = s.plan_and_keep(r.clone(), &rep, &cancel).unwrap();
    check(&first);
    let n = trials(&s);
    let warm = s.plan_and_keep(r.clone(), &rep, &cancel).unwrap();
    check(&warm);
    assert_eq!(trials(&s), n);
    assert_eq!(warm.peak_admitted_bytes, 0);
    let mut changes = vec![];
    for key in [
        "landscape/clover",
        "pbr/rock",
        "pbr/face",
        "a/wall",
        "plants/grass",
        "plants/fern",
    ] {
        let file = format!("textures/{key}.png");
        let edit: toml::Table = toml::from_str("mips.levels=2").unwrap();
        r.project_config_inline
            .as_mut()
            .unwrap()
            .files
            .insert(file.clone(), serde_json::to_value(&edit).unwrap());
        changes.push((file, Some(edit)));
    }
    let fast = s.replan_sets(&r, &changes, &rep, &cancel).unwrap();
    check(&fast.plan);
    check(&s.plan(r, &rep, &cancel).unwrap());
}

#[test]
fn closer_warm_hits_use_no_budget_until_storage_changes() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    for i in 0..8 {
        put(root, &format!("a/m{i}.png"), trial_image(false));
    }
    put(root, "a/wall_n.png", trial_image(false));
    let s = engine::session::Session::new().unwrap();
    let run = |args: &[&str]| {
        let mut r = request(root, Some("cs-max"), args);
        r.mem_budget = 1;
        r.jobs = 2;
        s.plan(
            r,
            &Reporter::new(Arc::new(NullSink), "closer"),
            &CancelToken::default(),
        )
        .unwrap()
        .peak_admitted_bytes
    };
    let cold = run(&[]);
    assert!(cold > 0);
    assert_eq!(run(&[]), 0);
    assert_eq!(run(&["subtype=pbr_albedo"]), cold);
    assert_eq!(run(&["subtype=pbr_albedo"]), 0);
}

#[test]
fn closer_manual_hdr_keeps_the_rule_tag_above_a_user_table() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "a/wall.png", trial_image(true));
    let path = d.path().join("mine.toml");
    std::fs::write(&path,"schema_version=1\nid='mine'\nversion='1'\nbase='cs-max'\n[subtypes.diffuse]\ncolor.tag='unorm'").unwrap();
    for fmt in ["bc6h_uf16", "rgba16f"] {
        let mut r = request(
            d.path(),
            Some("mine"),
            &[&format!("file:**/wall.png.format={fmt}")],
        );
        r.preset_files.push(path.clone());
        let p = plan_req(r);
        let j = job(&p, "wall.png");
        assert_eq!(j.profile.color.tag, ColorTag::NotApplicable);
        assert_eq!(j.status, JobStatus::Ready);
    }
}

#[test]
fn closer_is_a_preset_condition_only() {
    use engine::{config_clean::Origin, presets::ConfigFile};
    for (file, o) in [("sdc.toml", Origin::Project), ("config.toml", Origin::User)] {
        let text = "[[rules]]\nmatch={bc6h_closer=false}\noverrides={format='bc7'}\n";
        let (cfg, skips) = ConfigFile::read(text, file, o).unwrap();
        assert!(cfg.rules.is_empty());
        assert_eq!(skips.len(), 1);
        let refused = ConfigFile::parse(text, file).unwrap_err().to_string();
        for msg in [&refused, &skips[0].reason] {
            assert!(
                msg.contains("bc6h_closer") && msg.contains("preset"),
                "{msg}"
            );
        }
    }
}

#[test]
fn closer_typo_only_suggests_the_key_in_a_preset() {
    use engine::config_clean::{clean, Origin};
    for origin in [Origin::Project, Origin::User, Origin::Preset] {
        let mut table = "[[rules]]\nmatch={bc6h_close=false}\noverrides={format='bc7'}"
            .parse()
            .unwrap();
        let skipped = clean(&mut table, origin, "rules.toml");
        assert_eq!(skipped.len(), 1);
        assert_eq!(
            skipped[0].reason.contains("bc6h_closer"),
            origin == Origin::Preset,
            "{skipped:?}"
        );
    }
}

#[test]
fn closer_keeps_data_alpha_with_specks_or_near_opaque_samples() {
    let d = tempfile::tempdir().unwrap();
    for (name, value) in [("mask", 0), ("window", 252 * 257)] {
        let mut img = trial_image(false).into_rgba16();
        img.get_pixel_mut(1, 1).0[3] = value;
        put(
            d.path(),
            &format!("a/{name}.png"),
            DynamicImage::ImageRgba16(img),
        );
    }
    put(d.path(), "a/window_i.png", rgb8(64));
    // A near-opaque alpha is removed by analysis before the shader
    // default. Only a resolved Data policy changes the comparison.
    let automatic = plan(d.path(), Some("cs-max"), &[]);
    let window = job(&automatic, "window.png");
    assert_eq!(window.profile.alpha.policy, AlphaPolicy::Remove);
    assert_eq!(window.provenance["alpha.policy"], Provenance::Analysis);
    let sets = [
        "file:**/mask.png.alpha.policy=data",
        "file:**/window.png.alpha.policy=data",
    ];
    let p = plan(d.path(), Some("cs-max"), &sets);
    for name in ["mask.png", "window.png"] {
        let j = job(&p, name);
        assert_eq!(j.profile.alpha.policy, AlphaPolicy::Data);
        assert_eq!(j.profile.format, Format::Bc7, "{name}");
    }
    let manual = plan(
        d.path(),
        Some("cs-max"),
        &[sets[0], "file:**/mask.png.format=bc6h_uf16"],
    );
    assert_eq!(job(&manual, "mask.png").profile.format, Format::Bc6hUf16);
}

#[test]
fn closer_positive_infinity_is_a_highlight() {
    let d = tempfile::tempdir().unwrap();
    let mut img = ImageBuffer::from_pixel(32, 32, Rgb([0.; 3]));
    img.get_pixel_mut(0, 0).0[0] = f32::INFINITY;
    put(d.path(), "pbr/fire.exr", DynamicImage::ImageRgb32F(img));
    let p = plan(d.path(), Some("cs-max"), &[]);
    assert_eq!(job(&p, "fire.exr").profile.format, Format::Bc6hUf16);
}

#[test]
fn closer_straight_exr_uses_stored_rgb_even_when_dividing_overflows() {
    let d = tempfile::tempdir().unwrap();
    let mut img = ImageBuffer::from_pixel(64, 64, Rgba([0., 0., 0., 1.]));
    img.put_pixel(0, 0, Rgba([0.5, 0.5, 0.5, f32::from_bits(1)]));
    put(d.path(), "pbr/lamp.exr", DynamicImage::ImageRgba32F(img));
    let p = plan(d.path(), Some("cs-max"), &["alpha.exr_straight=true"]);
    let j = job(&p, "lamp.exr");
    assert_eq!(j.profile.format, Format::Bc6hUf16, "{:?}", j.provenance);
}

#[test]
fn closer_linear_content_and_float_source_use_their_own_storage() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("probe.toml");
    std::fs::write(
        &path,
        r#"
schema_version=1
id="probe"
base="cs-quality"
version="1"
[subtypes.pbr_albedo]
format="bc6h_uf16"
color.tag="n/a"
[[rules]]
match={bc6h_closer=false}
overrides={format="bc7",color={tag="srgb"}}
"#,
    )
    .unwrap();
    let cases = [9, 13, 21, 160];
    for i in cases {
        let img = ImageBuffer::from_fn(4, 4, |x, y| {
            Rgb([0, 1, 2].map(|c| {
                let h = noise(x + i * 9 + c * 51, y + 9 * c);
                0.01 + ((i * 2917 + c * 307) % 411) as f32 / 512.
                    + ((h % 1024) as f32 / 1024.) * (i % 24 + 1) as f32 / 1500.
            }))
        });
        put(
            d.path(),
            &format!("a/x{i}.exr"),
            DynamicImage::ImageRgb32F(img),
        );
    }
    let formats = |preset: &str, sets: &[&str]| {
        let mut r = request(d.path(), Some(preset), sets);
        r.preset_files.push(path.clone());
        let p = plan_req(r);
        cases.map(|i| job(&p, &format!("x{i}.exr")).profile.format)
    };
    let diffuse = formats("cs-max", &["subtype=diffuse", "color.content=linear"]);
    let linear = formats("cs-max", &["subtype=pbr_albedo", "color.content=linear"]);
    let pbr = formats("cs-max", &["subtype=pbr_albedo"]);
    let reverse = formats("probe", &["subtype=pbr_albedo"]);
    assert_eq!(diffuse, linear);
    assert_eq!(pbr, reverse);
}
