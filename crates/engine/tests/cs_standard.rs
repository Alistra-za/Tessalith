//! Note NC8: the `source_alpha` rule key and the opt-in `cs-standard` preset (owner, 2026-11-30). Every test resolves
//! files through `Engine::plan`, which applies rules; `PresetRegistry::profile` skips them.
use engine::api::*;
use engine::config::{AlphaPolicy, Bc1Weights, ColorTag, Format, Target};
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, JobStatus, Provenance, ResolvedJob};
use engine::shader::MeshAlpha;
use image::{ImageBuffer, Rgb, Rgba};
use std::path::Path;
use std::sync::Arc;

const NO_ALPHA: MeshAlpha = MeshAlpha {
    blend: false,
    test: false,
    threshold: 0,
};

fn path(dir: &Path, rel: &str) -> std::path::PathBuf {
    let p = dir.join("in/textures/a").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    p
}

/// An RGB source (no alpha channel), `size` square, with a gradient so no block is flat.
fn rgb(dir: &Path, rel: &str, size: u32) {
    ImageBuffer::from_fn(size, size, |x, y| {
        Rgb([(x * 7 % 256) as u8, (y * 5 % 256) as u8, 90])
    })
    .save(path(dir, rel))
    .unwrap();
}

fn rgba(dir: &Path, rel: &str, size: u32, alpha: impl Fn(u32, u32) -> u8) {
    ImageBuffer::from_fn(size, size, |x, y| {
        Rgba([(x * 7 % 256) as u8, (y * 5 % 256) as u8, 90, alpha(x, y)])
    })
    .save(path(dir, rel))
    .unwrap();
}

/// Alpha 255 on every texel.
fn opaque(dir: &Path, rel: &str, size: u32) {
    rgba(dir, rel, size, |_, _| 255);
}

/// The three isolated alpha-0 texels of [`specks`] (64 x 64): under Note FM34's 0.1 % share, so analysis classes the
/// alpha `constant255`, and each in its own 4x4 block.
const SPECKS: [(u32, u32); 3] = [(5, 6), (33, 17), (50, 58)];

fn specks(dir: &Path, rel: &str) {
    rgba(
        dir,
        rel,
        64,
        |x, y| {
            if SPECKS.contains(&(x, y)) {
                0
            } else {
                255
            }
        },
    );
}

/// A ramp: alpha varies.
fn ramp(dir: &Path, rel: &str, size: u32) {
    rgba(dir, rel, size, |x, _| (x * 256 / size) as u8);
}

fn request(dir: &Path, preset: Option<&str>, sets: &[&str]) -> BatchRequest {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), Target::Cs);
    req.recursive = true;
    req.validate = true;
    req.accept = AcceptSuggestions::High;
    req.preset = preset.map(str::to_string);
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    req
}

fn plan_req(req: BatchRequest) -> Plan {
    let rep = Reporter::new(Arc::new(NullSink), "cs-standard");
    Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap()
}

fn plan(dir: &Path, preset: Option<&str>, sets: &[&str]) -> Plan {
    plan_req(request(dir, preset, sets))
}

fn plan_mesh(dir: &Path, preset: Option<&str>, mesh: &[(&str, Vec<MeshAlpha>)]) -> Plan {
    let mut req = request(dir, preset, &[]);
    req.mesh_alpha = mesh
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    plan_req(req)
}

/// Encodes every Ready job of `p`; none may fail.
fn run(p: Plan) {
    let rep = Reporter::new(Arc::new(NullSink), "cs-standard");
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

fn from_rule(j: &ResolvedJob, field: &str) -> bool {
    matches!(j.provenance.get(field), Some(Provenance::Rule(_)))
}

fn dds(dir: &Path, name: &str) -> engine::dds::DdsFile {
    let b = std::fs::read(dir.join("out/textures/a").join(name)).unwrap();
    engine::dds::read_dds(&b).unwrap()
}

/// The key reads the source alone: `absent` an RGB file, `opaque` an alpha of exactly 255 everywhere, `not_varying`
/// both of those and a `constant255` alpha with a few zero specks. A varying alpha matches none of them, also when mesh
/// evidence or a file-level `remove` makes `alpha = "none"` match it.
#[test]
fn source_alpha_reads_the_source_only() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "rgb.png", 64);
    opaque(d.path(), "opaque.png", 64);
    specks(d.path(), "specks.png");
    ramp(d.path(), "ramp.png", 64);
    ramp(d.path(), "wall.png", 64);
    ramp(d.path(), "rem.png", 64);
    let mut req = request(d.path(), None, &["file:**/rem.png.alpha.policy=remove"]);
    req.mesh_alpha = [("textures/a/wall".to_string(), vec![NO_ALPHA])]
        .into_iter()
        .collect();
    req.project_config_inline = Some(
        engine::presets::ConfigFile::parse(
            r#"
[[rules]]
match = { source_alpha = "absent" }
overrides = { resize_floor = 64 }

[[rules]]
match = { source_alpha = "opaque" }
overrides = { alpha = { threshold = 77 } }

[[rules]]
match = { source_alpha = "not_varying" }
overrides = { encoder = { effort = "fast" } }

[[rules]]
match = { alpha = "constant255" }
overrides = { mips = { levels = 3 } }

[[rules]]
match = { alpha = "none" }
overrides = { mips = { bake_clamp = 0.5 } }
"#,
            "sdc.toml",
        )
        .unwrap(),
    );
    let p = plan_req(req);
    // (file, absent, opaque, not_varying, alpha = "constant255", alpha = "none")
    for (name, absent, opaque, not_varying, constant, none) in [
        ("rgb.png", true, false, true, false, true),
        ("opaque.png", false, true, true, true, false),
        ("specks.png", false, false, true, true, false),
        ("ramp.png", false, false, false, false, false),
        ("wall.png", false, false, false, false, true),
        ("rem.png", false, false, false, false, true),
    ] {
        let j = job(&p, name);
        assert_eq!(
            (
                from_rule(j, "resize_floor"),
                from_rule(j, "alpha.threshold"),
                from_rule(j, "encoder.effort"),
                from_rule(j, "mips.levels"),
                from_rule(j, "mips.bake_clamp"),
            ),
            (absent, opaque, not_varying, constant, none),
            "{name}: {:?}",
            j.provenance
        );
    }
    // The two removals are the ones the rules saw: the mesh's own, and the file's.
    assert_eq!(
        job(&p, "wall.png").provenance["alpha.policy"].to_string(),
        "mesh:alpha"
    );
    assert_eq!(job(&p, "rem.png").profile.alpha.policy, AlphaPolicy::Remove);
}

/// An opaque 8-bit PBR albedo is BC1 sRGB with perceptual weights; one with varying alpha and no mesh evidence stays
/// BC7.
#[test]
fn standard_gives_an_opaque_pbr_albedo_bc1() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "rock.png", 64);
    rgb(d.path(), "rock_rmaos.png", 64);
    opaque(d.path(), "iron.png", 64);
    rgb(d.path(), "iron_rmaos.png", 64);
    ramp(d.path(), "wall.png", 64);
    rgb(d.path(), "wall_rmaos.png", 64);
    let p = plan(d.path(), Some("cs-standard"), &[]);
    for name in ["rock.png", "iron.png"] {
        assert_eq!(job(&p, name).status, JobStatus::Ready, "{name}");
        let pr = &job(&p, name).profile;
        assert_eq!(pr.subtype, engine::config::Subtype::PbrAlbedo, "{name}");
        assert_eq!(
            (pr.format, pr.color.tag, pr.encoder.perceptual),
            (Format::Bc1, ColorTag::Srgb, true),
            "{name}"
        );
    }
    let wall = &job(&p, "wall.png").profile;
    assert_eq!(wall.subtype, engine::config::Subtype::PbrAlbedo);
    assert_eq!(wall.format, Format::Bc7);
}

/// Ruling P11: only an absent or exactly-255 RMAOS alpha goes BC1 (channel weighted). Sparse zeros (`constant255`)
/// and a varying alpha stay BC7 with the data policy, and the zeros survive the encode.
#[test]
fn standard_rmaos_follows_its_source_alpha() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "a_rmaos.png", 64);
    opaque(d.path(), "b_rmaos.png", 64);
    specks(d.path(), "c_rmaos.png");
    ramp(d.path(), "e_rmaos.png", 64);
    let p = plan(d.path(), Some("cs-standard"), &[]);
    for name in ["a_rmaos.png", "b_rmaos.png"] {
        let j = job(&p, name);
        assert_eq!(
            (j.profile.format, j.profile.encoder.bc1_weights),
            (Format::Bc1, Some(Bc1Weights::Channel)),
            "{name}"
        );
        // The held `data` policy is no refusal on BC1: the alpha is absent or 255 everywhere (FM39).
        assert_eq!(j.profile.alpha.policy, AlphaPolicy::Data, "{name}");
        assert_eq!(j.status, JobStatus::Ready, "{name}: {:?}", j.warnings);
    }
    for name in ["c_rmaos.png", "e_rmaos.png"] {
        let j = job(&p, name);
        assert_eq!(
            (j.profile.format, j.profile.alpha.policy),
            (Format::Bc7, AlphaPolicy::Data),
            "{name}"
        );
        assert_eq!(j.status, JobStatus::Ready, "{name}: {:?}", j.warnings);
    }
    run(p);
    for name in ["a_rmaos.dds", "b_rmaos.dds"] {
        assert!(
            d.path().join("out/textures/a").join(name).is_file(),
            "{name}"
        );
    }
    let f = dds(d.path(), "c_rmaos.dds");
    let (w, h, r) = f.levels[0].clone();
    let engine::decode::Decoded::Ldr(px) =
        engine::decode::decode_level(f.format, w, h, &f.data[r]).unwrap()
    else {
        panic!("BC7 decodes to 8-bit")
    };
    for (x, y) in SPECKS {
        assert_eq!(px[(y * w + x) as usize][3], 0, "speck at {x},{y}");
    }
}

/// RMAOS, subsurface, fuzz and coat normal are written at half the albedo's size, never larger than they are, and
/// never below the 512 floor. Sizes come from the written files.
#[test]
fn standard_halves_the_data_maps_relative_to_the_albedo() {
    let d = tempfile::tempdir().unwrap();
    // BC1 RMAOS (no alpha), with a subsurface, fuzz and coat normal already at half size.
    rgb(d.path(), "big.png", 2048);
    rgb(d.path(), "big_rmaos.png", 2048);
    rgb(d.path(), "big_s.png", 1024);
    rgb(d.path(), "big_f.png", 1024);
    ImageBuffer::from_pixel(1024, 1024, Rgb([128u8, 128, 255]))
        .save(path(d.path(), "big_cnr.png"))
        .unwrap();
    // BC7 RMAOS (varying alpha).
    rgb(d.path(), "var.png", 2048);
    ramp(d.path(), "var_rmaos.png", 2048);
    // At the floor.
    rgb(d.path(), "small.png", 512);
    rgb(d.path(), "small_rmaos.png", 512);
    let p = plan(d.path(), Some("cs-standard"), &["encoder.effort=ultrafast"]);
    let formats = (
        job(&p, "big_rmaos.png").profile.format,
        job(&p, "var_rmaos.png").profile.format,
    );
    run(p);
    for (name, side) in [
        ("big.dds", 2048),
        ("big_rmaos.dds", 1024),
        ("big_s.dds", 1024),
        ("big_f.dds", 1024),
        ("big_cnr.dds", 1024),
        ("var.dds", 2048),
        ("var_rmaos.dds", 1024),
        ("small.dds", 512),
        ("small_rmaos.dds", 512),
    ] {
        let f = dds(d.path(), name);
        assert_eq!((f.width, f.height), (side, side), "{name}");
    }
    // Both RMAOS cases: BC1 (no alpha) and BC7 (varying alpha).
    assert_eq!(formats, (Format::Bc1, Format::Bc7));
}

/// Ruling P10: as in cs-compact, an albedo whose varying alpha the meshes drop, or a file-level `remove` drops, has no
/// alpha to the rules, so it is BC1 and Ready.
#[test]
fn standard_follows_compacts_reading_of_no_alpha_for_albedo() {
    let d = tempfile::tempdir().unwrap();
    ramp(d.path(), "wall.png", 64);
    rgb(d.path(), "wall_rmaos.png", 64);
    let by_mesh = plan_mesh(
        d.path(),
        Some("cs-standard"),
        &[("textures/a/wall", vec![NO_ALPHA])],
    );
    let by_file = plan(
        d.path(),
        Some("cs-standard"),
        &["file:**/wall.png.alpha.policy=remove"],
    );
    for (how, p) in [("mesh", &by_mesh), ("file", &by_file)] {
        let j = job(p, "wall.png");
        assert_eq!(
            (j.profile.format, j.profile.alpha.policy),
            (Format::Bc1, AlphaPolicy::Remove),
            "{how}"
        );
        assert_eq!(j.status, JobStatus::Ready, "{how}: {:?}", j.warnings);
    }
}

/// Owner: only PBR albedo is meant. A non-PBR opaque diffuse (which Compact makes BC1) resolves as under cs-quality.
#[test]
fn standard_leaves_non_pbr_colour_as_quality() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "plain.png", 64);
    opaque(d.path(), "glass.png", 64);
    let standard = plan(d.path(), Some("cs-standard"), &[]);
    let quality = plan(d.path(), Some("cs-quality"), &[]);
    for name in ["plain.png", "glass.png"] {
        let (s, q) = (job(&standard, name), job(&quality, name));
        assert_eq!(
            s.profile.subtype,
            engine::config::Subtype::Diffuse,
            "{name}"
        );
        assert_eq!(s.profile, q.profile, "{name}");
    }
}

/// Note NC8: like `alpha`, the key never matches a packed map's pass-one placeholder, whose facts are not the packed
/// image's; the real resolve of the same facts matches.
#[test]
fn source_alpha_never_matches_the_packed_placeholder() {
    use engine::config::Subtype;
    use engine::discover::{InputFile, InputKind};
    use engine::group::TextureSet;
    use engine::image::{Rgba32F, SourceInfo};
    use engine::policy::{layered_profile, layered_profile_placeholder, FileFacts, ResolveCtx};
    let reg = engine::presets::PresetRegistry::builtin().unwrap();
    let project = engine::presets::ConfigFile::parse(
        r#"
[[rules]]
match = { source_alpha = "absent" }
overrides = { resize_floor = 64 }

[[rules]]
match = { source_alpha = "not_varying" }
overrides = { encoder = { effort = "fast" } }
"#,
        "sdc.toml",
    )
    .unwrap();
    let allow = std::collections::BTreeSet::new();
    let ctx = ResolveCtx {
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
        output_root: std::path::Path::new(""),
    };
    let info = SourceInfo {
        bit_depth: 8,
        channels: 3,
        has_alpha: false,
        is_float: false,
        stored_half: false,
    };
    let analysis = engine::analyse::analyse(&Rgba32F::new(8, 8, [0.5, 0.4, 0.3, 1.0]), &info);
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
        ["resize_floor", "encoder.effort"].map(|k| matches!(prov.get(k), Some(Provenance::Rule(_))))
    };
    let (_, real) = layered_profile(&ctx, &facts, Subtype::Rmaos).unwrap();
    assert_eq!(fired(&real), [true, true]);
    let (_, placeholder) = layered_profile_placeholder(&ctx, &facts, Subtype::Rmaos).unwrap();
    assert_eq!(fired(&placeholder), [false, false]);
}

/// The preset loads and passes its own check, opt-in for `cs`: `cs-quality` stays the target default.
#[test]
fn standard_is_an_opt_in_cs_preset() {
    let r = engine::presets::PresetRegistry::builtin().unwrap();
    let p = r.get("cs-standard").unwrap();
    assert_eq!(
        (p.version.as_str(), p.base.as_deref(), p.target, p.hidden),
        ("3.3.0", Some("cs-quality"), Some(Target::Cs), false)
    );
    r.check_preset("cs-standard").unwrap();
    assert_eq!(
        engine::presets::default_preset_for(Target::Cs),
        "cs-quality"
    );
}
