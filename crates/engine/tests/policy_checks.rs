use engine::analyse::analyse;
use engine::codes::Code;
use engine::config::*;
use engine::discover::{InputFile, InputKind};
use engine::group::TextureSet;
use engine::image::{Rgba32F, SourceInfo};
use engine::overrides::{parse_set, NO_FILE_SCOPES};
use engine::policy::*;
use engine::presets::*;
use std::collections::BTreeSet;
use std::path::PathBuf;

const RGBA8: SourceInfo = SourceInfo {
    bit_depth: 8,
    channels: 4,
    has_alpha: true,
    is_float: false,
    stored_half: false,
    reread: false,
};

fn run(
    target: Target,
    game: &str,
    suffix: Option<&str>,
    sets: &[&str],
    img: Rgba32F,
    sets_cli: &[&str],
    allow: &[Code],
) -> ResolvedJob {
    run_info(target, game, suffix, sets, img, &RGBA8, sets_cli, allow)
}

#[allow(
    clippy::too_many_arguments,
    reason = "the test fixture's independent knobs (target, game path, suffix, sets, image, source info, --set strings, allow list); `run` fills the source info, so a struct would be spelled out at every call"
)]
fn run_info(
    target: Target,
    game: &str,
    suffix: Option<&str>,
    sets: &[&str],
    img: Rgba32F,
    info: &SourceInfo,
    sets_cli: &[&str],
    allow: &[Code],
) -> ResolvedJob {
    let reg = PresetRegistry::builtin().unwrap();
    let overrides: Vec<_> = sets_cli.iter().map(|s| parse_set(s).unwrap()).collect();
    let allow: BTreeSet<Code> = allow.iter().copied().collect();
    let ctx = ResolveCtx {
        rules: None,
        target,
        registry: &reg,
        preset: default_preset_for(target),
        user_config: None,
        project_config: None,
        overrides: &overrides,
        accept: AcceptSuggestions::High,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let name = game.rsplit('/').next().unwrap();
    let f = InputFile {
        path: name.into(),
        rel: name.into(),
        game_path: game.into(),
        output: PathBuf::from(name).with_extension("dds"),
        kind: InputKind::Image,
        real_rel: None,
    };
    let set = TextureSet {
        key: "k".into(),
        members: vec![0],
        suffixes: sets.iter().map(|s| s.to_string()).collect(),
        shared_skin: false,
        shares: vec![],
    };
    let a = analyse(&img, info);
    resolve_file(
        &ctx,
        &FileFacts {
            input: &f,
            suffix,
            alias: None,
            set: &set,
            analysis: &a,
            info,
        },
    )
}

/// `run` for a file of a set whose shader pick is `shader` (what pass 2 gives `ResolveCtx::shaders`).
fn run_picked(
    shader: engine::shader::Shader,
    game: &str,
    img: Rgba32F,
    sets_cli: &[&str],
    allow: &[Code],
) -> ResolvedJob {
    let reg = PresetRegistry::builtin().unwrap();
    let overrides: Vec<_> = sets_cli.iter().map(|s| parse_set(s).unwrap()).collect();
    let allow: BTreeSet<Code> = allow.iter().copied().collect();
    let shaders = std::collections::BTreeMap::from([(
        "k".to_string(),
        engine::shader::ShaderPick {
            shader: shader.into(),
            provenance: engine::shader::ShaderOrigin::Set,
            wanted: None,
        },
    )]);
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: default_preset_for(Target::Cs),
        user_config: None,
        project_config: None,
        overrides: &overrides,
        accept: AcceptSuggestions::High,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &shaders,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let name = game.rsplit('/').next().unwrap();
    let f = InputFile {
        path: name.into(),
        rel: name.into(),
        game_path: game.into(),
        output: PathBuf::from(name).with_extension("dds"),
        kind: InputKind::Image,
        real_rel: None,
    };
    let set = TextureSet {
        key: "k".into(),
        members: vec![0],
        suffixes: ["n".to_string()].into_iter().collect(),
        shared_skin: false,
        shares: vec![],
    };
    let a = analyse(&img, &RGBA8);
    resolve_file(
        &ctx,
        &FileFacts {
            input: &f,
            suffix: Some("n"),
            alias: None,
            set: &set,
            analysis: &a,
            info: &RGBA8,
        },
    )
}

fn codes(j: &ResolvedJob) -> Vec<Code> {
    j.warnings.iter().map(|w| w.code).collect()
}

fn opaque() -> Rgba32F {
    Rgba32F::new(64, 64, [0.5, 0.5, 1.0, 1.0])
}

#[test]
fn ready_normal_under_cs() {
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &[],
        &[],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(j.profile.subtype, Subtype::Normal);
}

#[test]
fn bc5_on_normal_blocks_unless_allowed() {
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &["subtype:normal.format=bc5"],
        &[],
    );
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::FmtBc5Normal]
        }
    );
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &["subtype:normal.format=bc5"],
        &[Code::FmtBc5Normal],
    );
    assert_eq!(j.status, JobStatus::Ready);
    assert!(codes(&j).contains(&Code::FmtBc5Normal));
}

/// Notes IP1, NZ: Community Shaders rebuilds a `pbr_normal`'s Z when it samples blue 0, so BC5 and RG8 pass there. A
/// one-channel pair on a `pbr_normal`, and BC5 or RG8 on any other normal type, still blocks.
#[test]
fn bc5_and_rg8_on_a_pbr_normal_pass_and_every_other_xy_only_pair_still_blocks() {
    use engine::shader::Shader::Pbr;
    let fmt = |st: &str, format: &str| {
        run_picked(
            Pbr,
            "textures/a/x_n.png",
            opaque(),
            &[
                &format!("subtype={st}"),
                &format!("format={format}"),
                "color.tag=unorm",
            ],
            &[],
        )
    };
    for format in [Format::Bc5, Format::Rg8] {
        let j = fmt("pbr_normal", format.id());
        assert_eq!(j.profile.format, format);
        assert!(!codes(&j).contains(&Code::FmtBc5Normal), "{:?}", j.warnings);
        assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    }
    for (st, format) in [
        ("pbr_normal", "bc4"),
        ("pbr_normal", "r8"),
        ("normal", "bc5"),
        ("normal", "rg8"),
        ("landscape_normal", "bc5"),
        ("landscape_normal", "rg8"),
        ("coat_normal", "bc5"),
        ("coat_normal", "rg8"),
    ] {
        let j = fmt(st, format);
        assert_eq!(j.profile.format.id(), format, "{st}");
        assert_eq!(
            j.status,
            JobStatus::Blocked {
                codes: vec![Code::FmtBc5Normal]
            },
            "{st} {format}: {:?}",
            j.warnings
        );
    }
}

/// Notes IP1, IR: CS rebuilds a two-channel normal's Z under TruePBR and, since PR 3404, Advanced Skin; every other
/// pick reads Z directly, so BC5 and RG8 (Note NZ) block there, named in the message. Without a shader pick (nothing
/// known) the type's own rule holds.
#[test]
fn bc5_and_rg8_on_a_pbr_normal_block_unless_the_shader_rebuilds_z() {
    use engine::shader::Shader;
    for (shader, blocked) in [
        (Shader::AdvancedSkin, false),
        (Shader::Default, true),
        (Shader::Pbr, false),
        (Shader::PbrGrass, false),
        (Shader::PbrLandscape, false),
    ] {
        for format in ["bc5", "rg8"] {
            let j = run_picked(
                shader,
                "textures/a/x_n.png",
                opaque(),
                &[
                    "subtype=pbr_normal",
                    &format!("format={format}"),
                    "color.tag=unorm",
                ],
                &[],
            );
            let said: Vec<_> = j
                .warnings
                .iter()
                .filter(|w| w.code == Code::FmtBc5Normal)
                .map(|w| w.message.as_str())
                .collect();
            assert_eq!(
                !said.is_empty(),
                blocked,
                "{shader:?} {format}: {:?}",
                j.warnings
            );
            let name = format!("{} on a pbr_normal", format.to_uppercase());
            assert!(
                said.iter().all(|m| m.starts_with(&name)),
                "{format}: {said:?}"
            );
        }
    }
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &["subtype=pbr_normal", "format=bc5", "color.tag=unorm"],
        &[],
    );
    assert!(!codes(&j).contains(&Code::FmtBc5Normal), "{:?}", j.warnings);
}

/// Notes IP4, NZ: BC5 and RG8 store no alpha. A `pbr_normal`'s dropped alpha is silent (P25), so an inferred or explicit
/// `remove` raises nothing; an explicit `data` the format cannot keep is LOSS-ALPHA-DATA.
#[test]
fn a_two_channel_pbr_normal_loses_an_explicit_data_alpha_with_a_code() {
    for format in ["format=bc5", "format=rg8"] {
        two_channel_alpha(format);
    }
}

fn two_channel_alpha(format: &str) {
    use engine::shader::Shader::Pbr;
    let alpha = |sets: &[&str]| {
        let mut all = vec!["subtype=pbr_normal", format, "color.tag=unorm"];
        all.extend_from_slice(sets);
        run_picked(
            Pbr,
            "textures/a/x_n.png",
            alpha_codes(&[10, 120, 250]),
            &all,
            &[],
        )
    };
    for sets in [&[][..], &["alpha.policy=remove"][..]] {
        let j = alpha(sets);
        assert!(
            !codes(&j).contains(&Code::LossAlphaData),
            "{:?}",
            j.warnings
        );
        assert_eq!(j.status, JobStatus::Ready, "{sets:?}: {:?}", j.warnings);
    }
    let j = alpha(&["alpha.policy=data"]);
    assert!(codes(&j).contains(&Code::LossAlphaData), "{:?}", j.warnings);
    let j = run_picked(
        engine::shader::Shader::Pbr,
        "textures/a/x_n.png",
        alpha_codes(&[10, 120, 250]),
        &["subtype=pbr_normal", "format=bc7", "alpha.policy=data"],
        &[],
    );
    assert!(
        !codes(&j).contains(&Code::LossAlphaData),
        "{:?}",
        j.warnings
    );
}

#[test]
fn xy_only_keep_is_an_error_even_when_the_format_is_allowed() {
    use Subtype::{LandscapeNormal, Normal, PbrNormal, SkinDetail};
    let resolve = |target, st: Subtype, format: Format, base, allow: &[Code]| {
        let j = run(
            target,
            "textures/a/x_n.png",
            Some("n"),
            &["n"],
            opaque(),
            &[
                &format!("subtype={}", st.id()),
                &format!("format={}", format.id()),
                &format!("mips.normal_base={base}"),
                "color.tag=unorm",
                "mips.levels=1",
            ],
            allow,
        );
        assert_eq!(j.profile.format, format);
        j
    };
    let ack = &[Code::FmtBc5Normal];
    for (target, st, resolved, allow) in [
        (Target::Cs, Normal, Normal, ack.as_slice()),
        (Target::Cs, LandscapeNormal, LandscapeNormal, ack),
        (Target::Cs, PbrNormal, PbrNormal, ack),
        (Target::Vanilla, Normal, Normal, ack),
        (Target::Vanilla, LandscapeNormal, LandscapeNormal, ack),
        (
            Target::Vanilla,
            PbrNormal,
            Normal,
            &[Code::FmtBc5Normal, Code::CfgUnavailable],
        ),
    ] {
        for format in [Format::Bc5, Format::Rg8, Format::Bc4, Format::R8] {
            let j = resolve(target, st, format, "keep", allow);
            assert_eq!(j.profile.subtype, resolved);
            assert_eq!(
                j.status,
                JobStatus::Error {
                    codes: vec![Code::CfgInvalid]
                },
                "{target:?} {st:?} {format:?}: {:?}",
                j.warnings
            );
            let error = j
                .warnings
                .iter()
                .find(|w| w.code == Code::CfgInvalid)
                .unwrap();
            assert!(
                error.message.contains("XYZ") && error.message.contains("renormalize"),
                "{}",
                error.message
            );
            assert_eq!(
                resolve(target, st, format, "renormalize", allow).status,
                JobStatus::Ready
            );
        }
        assert_eq!(
            resolve(target, st, Format::Bc7, "keep", allow).status,
            JobStatus::Ready
        );
    }
    let j = resolve(Target::Vanilla, PbrNormal, Format::Bc5, "keep", ack);
    assert_eq!(j.profile.subtype, PbrNormal);
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::CfgUnavailable]
        }
    );
    let skin = resolve(Target::Cs, SkinDetail, Format::Bc5, "keep", &[]);
    assert_eq!(skin.profile.subtype, SkinDetail);
    assert_eq!(skin.status, JobStatus::Ready);
}

#[test]
fn skin_detail_accepts_project_wide_keep_with_bc5() {
    let j = run(
        Target::Cs,
        "textures/a/x_detail_n.png",
        Some("detail_n"),
        &["detail_n"],
        opaque(),
        &["subtype=skin_detail", "mips.normal_base=keep"],
        &[],
    );
    assert_eq!(j.profile.subtype, Subtype::SkinDetail);
    assert_eq!(j.profile.mips.normal_base, NormalBase::Keep);
    assert_eq!(j.profile.format, Format::Bc5);
    assert!(!codes(&j).contains(&Code::CfgInvalid), "{:?}", j.warnings);
    assert_eq!(j.status, JobStatus::Ready);
}

#[test]
fn pbr_albedo_unavailable_under_vanilla_and_srgb_is_an_error_there() {
    let j = run(
        Target::Vanilla,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=pbr_albedo"],
        &[],
    );
    // Fix batch 39 item 2: the unavailable sub-type is the root cause; the inherited `_SRGB` tag of its profile is
    // a cascade, so TAG-SRGB-VANILLA does not fire and the file is blocked, not failed.
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::CfgUnavailable]
        },
        "{:?}",
        j.warnings
    );
    assert_eq!(codes(&j), vec![Code::CfgUnavailable]);
    let j = run(
        Target::Vanilla,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=diffuse", "color.tag=srgb"],
        &[],
    );
    assert_eq!(
        j.status,
        JobStatus::Error {
            codes: vec![Code::TagSrgbVanilla]
        }
    );
}

#[test]
fn diffuse_with_varying_alpha_is_unresolved_until_policy_is_set() {
    let mut img = opaque();
    img.px[..16].iter_mut().for_each(|p| p[3] = 0.0); // over the 0.1 % noise share (Note FM34)
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        img.clone(),
        &["subtype=diffuse"],
        &[],
    );
    assert!(
        matches!(j.status, JobStatus::Unresolved { .. }),
        "{:?}",
        j.status
    );
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        img,
        &["subtype=diffuse", "alpha.policy=cutout"],
        &[],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert!(j.profile.coverage_enabled());
}

#[test]
fn threshold_range_and_npot() {
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &["alpha.threshold=255"],
        &[],
    );
    assert!(codes(&j).contains(&Code::CfgInvalid));
    // Owner O2 (M6 Track E): 1..=254 is valid.
    for t in ["1", "254"] {
        let set = format!("alpha.threshold={t}");
        let j = run(
            Target::Cs,
            "textures/a/x_n.png",
            Some("n"),
            &["n"],
            opaque(),
            &[set.as_str()],
            &[],
        );
        assert!(!codes(&j).contains(&Code::CfgInvalid), "{t}");
    }
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        Rgba32F::new(64, 2, [0.5, 0.5, 1.0, 1.0]),
        &[],
        &[],
    );
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::DimSmall]
        }
    );
}

/// DECISIONS Note BZ: `encoder.effort = "max"` is bc7e patch 0002, which the vendored objects always carry (build.rs
/// refuses a tree without it), so it plans cleanly.
#[test]
fn effort_max_plans_cleanly() {
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=diffuse", "encoder.effort=max"],
        &[],
    );
    assert_eq!(j.profile.encoder.effort, Effort::Max);
    assert!(!codes(&j).contains(&Code::CfgInvalid), "{:?}", j.warnings);
    // The level maps to bc7e's level 7 and puts BC6H on the max peak level, one above Default's peak-preserving
    // mode (Note FF).
    assert_eq!(
        engine::encode::bc7_level(Effort::Max),
        encoders_sys::Bc7Level::Max
    );
    assert_eq!(
        engine::encode::bc6h_level(Effort::Max),
        engine::encode::Bc6hRoute::MaxPeak
    );
    assert_eq!(
        engine::encode::bc6h_level(Effort::Default),
        engine::encode::Bc6hRoute::Ispc(encoders_sys::Bc6hLevel::VeryslowPeak)
    );
}

#[test]
fn availability_table() {
    assert_eq!(
        availability(Target::Vanilla, Subtype::PbrNormal),
        Availability::Unavailable {
            fallback: Some(Subtype::Normal)
        }
    );
    assert_eq!(
        availability(Target::Vanilla, Subtype::ComplexMaterial),
        Availability::Available
    );
    assert_eq!(
        availability(Target::Vanilla, Subtype::Flow),
        Availability::Unavailable { fallback: None }
    );
}

// ---- Controller carries (task-26-carries.md) ----

fn warning(j: &ResolvedJob, c: Code) -> &engine::codes::Warning {
    j.warnings
        .iter()
        .find(|w| w.code == c)
        .unwrap_or_else(|| panic!("{c:?} missing: {:?}", j.warnings))
}

/// Resolve one file with a custom registry, project config and input (relative path with folders).
fn run_with(
    reg: &PresetRegistry,
    preset: &str,
    project: Option<&ConfigFile>,
    rel: &str,
    suffix: Option<&str>,
    sets_cli: &[&str],
) -> ResolvedJob {
    let overrides: Vec<_> = sets_cli.iter().map(|s| parse_set(s).unwrap()).collect();
    let allow = BTreeSet::new();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: reg,
        preset,
        user_config: None,
        project_config: project,
        overrides: &overrides,
        accept: AcceptSuggestions::High,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let f = InputFile {
        path: rel.into(),
        rel: rel.into(),
        game_path: format!("textures/{rel}"),
        output: PathBuf::from(rel).with_extension("dds"),
        kind: InputKind::Image,
        real_rel: None,
    };
    let set = TextureSet {
        key: "k".into(),
        members: vec![0],
        suffixes: suffix.iter().map(|s| s.to_string()).collect(),
        shared_skin: false,
        shares: vec![],
    };
    let a = analyse(&opaque(), &RGBA8);
    resolve_file(
        &ctx,
        &FileFacts {
            input: &f,
            suffix,
            alias: None,
            set: &set,
            analysis: &a,
            info: &RGBA8,
        },
    )
}

/// Carry 1 (I5): BC6H and tag `n/a` go together.
#[test]
fn bc6h_and_tag_na_must_agree() {
    let g = &["subtype=pbr_emissive", "subtype:pbr_emissive.format=bc7"];
    let j = run(
        Target::Cs,
        "textures/pbr/x_g.png",
        Some("g"),
        &["g"],
        opaque(),
        g,
        &[],
    );
    // DECISIONS S3: on pbr_emissive the tag follows the format unless a layer set it.
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(j.profile.color.tag, ColorTag::Srgb);
    let j = run(
        Target::Cs,
        "textures/pbr/x_g.png",
        Some("g"),
        &["g"],
        opaque(),
        &[g[0], g[1], "subtype:pbr_emissive.color.tag=srgb"],
        &[],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    // hdr_sky carries linear content: the fix is UNORM
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=hdr_sky", "format=bc7"],
        &[],
    );
    assert!(
        warning(&j, Code::CfgInvalid)
            .message
            .contains("set color.tag=unorm"),
        "{:?}",
        j.warnings
    );
    // the inverse: BC6H with a UNORM tag
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &["format=bc6h_uf16"],
        &[],
    );
    assert!(
        warning(&j, Code::CfgInvalid)
            .message
            .contains("set color.tag=n/a"),
        "{:?}",
        j.warnings
    );
}

/// Owner, 2026-10-11: a packed map cannot be BC6H, even with the matching tag.
#[test]
fn packed_maps_reject_bc6h() {
    for (game, suffix, subtype) in [
        ("textures/pbr/x_rmaos.png", "rmaos", "rmaos"),
        ("textures/a/x_m.png", "m", "complex_material"),
        ("textures/a/x_flow.png", "flow", "flow"),
    ] {
        let set = format!("subtype={subtype}");
        let j = run(
            Target::Cs,
            game,
            Some(suffix),
            &[suffix],
            opaque(),
            &[&set, "format=bc6h_uf16", "color.tag=n/a"],
            &[],
        );
        assert!(
            j.warnings
                .iter()
                .any(|w| w.code == Code::CfgInvalid && w.message.contains("packed map")),
            "{subtype}: {:?}",
            j.warnings
        );
    }
}

/// Carry 2: `_SRGB` and BC6H only under cs; PBR sub-types inherited by vanilla are caught.
#[test]
fn srgb_and_bc6h_are_gated_by_target() {
    let j = run(
        Target::Vanilla,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=diffuse", "color.tag=srgb"],
        &[],
    );
    assert_eq!(
        j.status,
        JobStatus::Error {
            codes: vec![Code::TagSrgbVanilla]
        }
    );
    // pbr_emissive under vanilla: the unavailable sub-type is the only report; its inherited BC6H is a cascade
    // (fix batch 39 item 2), so the file is blocked by one CFG-UNAVAILABLE, not failed.
    let j = run(
        Target::Vanilla,
        "textures/a/x_g.png",
        Some("g"),
        &["g"],
        opaque(),
        &["subtype=pbr_emissive"],
        &[],
    );
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::CfgUnavailable]
        },
        "{:?}",
        j.warnings
    );
    assert_eq!(codes(&j), vec![Code::CfgUnavailable]);
    // BC6H on an available sub-type outside cs
    let j = run(
        Target::Vanilla,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=glow", "format=bc6h_uf16", "color.tag=n/a"],
        &[],
    );
    assert_eq!(
        j.status,
        JobStatus::Error {
            codes: vec![Code::CfgUnavailable]
        },
        "{:?}",
        j.warnings
    );
    // pbr_subsurface under vanilla is blocked as unavailable, never a silent write; its inherited `_SRGB` tag is a
    // cascade and raises no TAG-SRGB-VANILLA (fix batch 39 item 2)
    let j = run(
        Target::Vanilla,
        "textures/a/x_s.png",
        Some("s"),
        &["s"],
        opaque(),
        &["subtype=pbr_subsurface"],
        &[],
    );
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::CfgUnavailable]
        },
        "{:?}",
        j.warnings
    );
    assert_eq!(codes(&j), vec![Code::CfgUnavailable]);
}

/// Fix batch 39 item 2: an unavailable sub-type reports CFG-UNAVAILABLE only. The checks of its profile (format,
/// tag, alpha, dimensions, alpha meaning) would be a cascade, so none of them fire and the job is blocked.
#[test]
fn unavailable_subtype_reports_cfg_unavailable_only() {
    // varying alpha, non-power-of-two: LOSS-ALPHA-DATA, DIM-RESIZED and the unconfirmed alpha meaning of
    // pbr_albedo would all fire on an available profile
    let mut img = Rgba32F::new(60, 64, [0.5, 0.4, 0.3, 1.0]);
    for (i, p) in img.px.iter_mut().enumerate() {
        p[3] = (i % 7) as f32 / 6.0;
    }
    for (target, st) in [
        (Target::Vanilla, "pbr_albedo"),
        (Target::Vanilla, "pbr_emissive"),
        (Target::Vanilla, "pbr_fuzz"),
        (Target::Vanilla, "rmaos"),
        (Target::Vanilla, "flow"),
        (Target::Vanilla, "hdr_sky"),
    ] {
        let set = format!("subtype={st}");
        let j = run(
            target,
            "textures/a/x.png",
            None,
            &[],
            img.clone(),
            &[set.as_str()],
            &[],
        );
        assert_eq!(
            (codes(&j), j.status.clone()),
            (
                vec![Code::CfgUnavailable],
                JobStatus::Blocked {
                    codes: vec![Code::CfgUnavailable]
                }
            ),
            "{st} under {target:?}: {:?}",
            j.warnings
        );
    }
    // a sub-type without a fallback stays blocked by CFG-UNAVAILABLE alone, even with --allow
    let j = run(
        Target::Vanilla,
        "textures/a/x_rmaos.png",
        Some("rmaos"),
        &["rmaos"],
        img.clone(),
        &[],
        &[Code::CfgUnavailable, Code::LossAlphaData, Code::DimNpot],
    );
    assert_eq!(codes(&j), vec![Code::CfgUnavailable], "{:?}", j.warnings);
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::CfgUnavailable]
        }
    );
    // with --allow the fallback re-resolves and its own checks run normally
    let j = run(
        Target::Vanilla,
        "textures/a/x.png",
        None,
        &[],
        img,
        &["subtype=pbr_albedo"],
        &[Code::CfgUnavailable],
    );
    assert_eq!(j.profile.subtype, Subtype::Diffuse);
    let c = codes(&j);
    assert!(
        c.contains(&Code::DimResized) && c.contains(&Code::SugLowConfidence),
        "{c:?}"
    );
    assert!(
        matches!(j.status, JobStatus::Unresolved { .. }),
        "{:?}",
        j.status
    );
}

/// FM42: perceptual BC1 is refused on a data map like perceptual BC7 (FMT-PERCEPTUAL-DATA, which names BC1), and
/// allowed on colour.
#[test]
fn perceptual_bc1_on_a_normal_is_refused() {
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &[
            "subtype:normal.format=bc1",
            "subtype:normal.encoder.perceptual=true",
        ],
        &[],
    );
    assert!(
        matches!(&j.status, JobStatus::Error { codes } if codes.contains(&Code::FmtPerceptualData)),
        "{:?}",
        j.status
    );
    let m = &warning(&j, Code::FmtPerceptualData).message;
    assert!(m.contains("BC1"), "{m}");
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &[
            "subtype=diffuse",
            "format=bc1",
            "alpha.policy=remove",
            "encoder.perceptual=true",
        ],
        &[],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert!(j.profile.encoder.perceptual);
}

/// Carry 3: without `encoder.bc1_alpha` BC1 is opaque only, whatever the alpha policy; `has_alpha()` is not relied on.
#[test]
fn bc1_blocks_every_alpha_policy_but_remove() {
    // `data` with an empty alpha is the one exception (Note FM39, tested below).
    for policy in ["cutout", "blend", "cutout_blend"] {
        let p = format!("alpha.policy={policy}");
        let j = run(
            Target::Cs,
            "textures/a/x.png",
            None,
            &[],
            opaque(),
            &["subtype=diffuse", "format=bc1", &p],
            &[],
        );
        assert!(
            matches!(&j.status, JobStatus::Blocked { codes } if codes.contains(&Code::FmtBc1Alpha)),
            "{policy}: {:?}",
            j.status
        );
    }
    // varying alpha on BC1 is also lost data
    let mut img = opaque();
    img.px[..16].iter_mut().for_each(|p| p[3] = 0.0); // over the 0.1 % noise share (Note FM34)
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        img,
        &["subtype=diffuse", "format=bc1", "alpha.policy=data"],
        &[],
    );
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::FmtBc1Alpha, Code::LossAlphaData]
        }
    );
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=diffuse", "format=bc1"],
        &[],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
}

/// Carry 6: the format alone picks the encoder (Note FM), so a format change needs no other setting.
#[test]
fn a_format_change_needs_no_encoder_setting() {
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &["subtype:normal.format=bc5"],
        &[],
    );
    assert_eq!(j.profile.format, Format::Bc5);
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::FmtBc5Normal]
        },
        "{:?}",
        j.warnings
    );
    // a preset that changes only `format`
    let mut reg = PresetRegistry::builtin().unwrap();
    reg.add_toml("schema_version = 1\nid = \"compact\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[subtypes.rmaos]\nformat = \"bc1\"\n").unwrap();
    let j = run_with(
        &reg,
        "compact",
        None,
        "a/x_rmaos.png",
        Some("rmaos"),
        &["alpha.policy=remove"],
    );
    assert_eq!(j.profile.format, Format::Bc1);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
}

/// Carry 7: content that contradicts the decided sub-type is a warning, never a block.
#[test]
fn contradictions_are_warnings() {
    // a grayscale "normal"
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        Rgba32F::new(64, 64, [0.5, 0.5, 0.5, 1.0]),
        &[],
        &[],
    );
    assert!(warning(&j, Code::SugContradiction)
        .message
        .contains("grayscale"));
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    // complex_material writing a solid 255 alpha (parallax on; off writes 0 and does not contradict, DECISIONS AH2)
    let j = run(
        Target::Cs,
        "textures/a/x_m.png",
        Some("m"),
        &["m"],
        Rgba32F::new(64, 64, [0.2, 0.6, 0.1, 1.0]),
        &["subtype=complex_material", "alpha.parallax=true"],
        &[],
    );
    assert!(warning(&j, Code::SugContradiction)
        .message
        .contains("complex_material"));
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    // a colour sub-type that looks like a tangent-space normal map
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=diffuse"],
        &[],
    );
    assert!(warning(&j, Code::SugContradiction)
        .message
        .contains("normal map"));
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    // ordinary colour raises nothing
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        Rgba32F::new(64, 64, [0.6, 0.4, 0.2, 1.0]),
        &["subtype=diffuse"],
        &[],
    );
    assert!(
        !codes(&j).contains(&Code::SugContradiction),
        "{:?}",
        j.warnings
    );
}

/// Carry 8: an explicit layer (here a user preset) decides diffuse alpha; the built-in default does not.
#[test]
fn preset_alpha_policy_counts_as_explicit() {
    let mut reg = PresetRegistry::builtin().unwrap();
    reg.add_toml("schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[subtypes.diffuse]\nalpha = { policy = \"blend\" }\n").unwrap();
    let mut img = opaque();
    img.px[..16].iter_mut().for_each(|p| p[3] = 0.5); // over the 0.1 % noise share (Note FM34)
    let overrides = [parse_set("subtype=diffuse").unwrap()];
    let allow = BTreeSet::new();
    let f = InputFile {
        path: "x.png".into(),
        rel: "x.png".into(),
        game_path: "textures/a/x.png".into(),
        output: "x.dds".into(),
        kind: InputKind::Image,
        real_rel: None,
    };
    let set = TextureSet {
        key: "k".into(),
        members: vec![0],
        suffixes: BTreeSet::new(),
        shared_skin: false,
        shares: vec![],
    };
    let a = analyse(&img, &RGBA8);
    let facts = FileFacts {
        input: &f,
        suffix: None,
        alias: None,
        set: &set,
        analysis: &a,
        info: &RGBA8,
    };
    let ctx = |preset| ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset,
        user_config: None,
        project_config: None,
        overrides: &overrides,
        accept: AcceptSuggestions::None,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let j = resolve_file(&ctx("mine"), &facts);
    assert_eq!(
        (j.profile.alpha.policy, j.status.clone()),
        (AlphaPolicy::Blend, JobStatus::Ready),
        "{:?}",
        j.warnings
    );
    let j = resolve_file(&ctx("cs-quality"), &facts);
    match &j.status {
        JobStatus::Unresolved { reasons, .. } => assert!(
            reasons[0].contains("alpha meaning is unconfirmed"),
            "{reasons:?}"
        ),
        s => panic!("{s:?}"),
    }
    assert!(codes(&j).contains(&Code::SugLowConfidence));
}

/// Carry 9: sub-type and category record where they came from; the target's origin is left to Engine::plan.
#[test]
fn identity_fields_have_provenance() {
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=diffuse"],
        &[],
    );
    assert_eq!(j.provenance["subtype"], Provenance::User);
    assert_eq!(j.provenance["category"], Provenance::User);
    assert!(!j.provenance.contains_key("target"));
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &[],
        &[],
    );
    assert_eq!(
        (
            j.provenance["subtype"].clone(),
            j.provenance["category"].clone()
        ),
        (Provenance::Suggestion, Provenance::Suggestion)
    );
}

/// Carry 10: a `file:` or rule glob without '/' also matches the file name.
#[test]
fn slashless_globs_match_the_file_name() {
    let reg = PresetRegistry::builtin().unwrap();
    let j = run_with(
        &reg,
        "cs-quality",
        None,
        "sub/x_n.png",
        Some("n"),
        &[
            "file:*.png.format=bc3",
            "file:X_N.png.mips.levels=1",
            "alpha.policy=remove",
        ],
    );
    assert_eq!(
        (j.profile.format, j.profile.mips.levels),
        (Format::Bc1, MipLevels::Count(1))
    );
    assert_eq!(j.profile.format_requested, Some(Format::Bc3));
    assert_eq!(j.provenance["format"], Provenance::User);
    let j = run_with(
        &reg,
        "cs-quality",
        None,
        "sub/x_n.png",
        Some("n"),
        &["file:other.png.format=bc3", "file:x_*.tga.mips.levels=1"],
    );
    assert_eq!(
        (j.profile.format, j.profile.mips.levels),
        (Format::Bc7, MipLevels::Keyword(MipKeyword::Full))
    );
    // a glob with '/' is still matched against the whole path only
    let j = run_with(
        &reg,
        "cs-quality",
        None,
        "sub/x_n.png",
        Some("n"),
        &["file:x/*.png.format=bc3"],
    );
    assert_eq!(j.profile.format, Format::Bc7);
    // rule globs too
    let project: ConfigFile = toml::from_str(
        "[[rules]]\nmatch = { glob = \"*_n.png\" }\noverrides = { mips = { levels = 2 } }\n",
    )
    .unwrap();
    let j = run_with(
        &reg,
        "cs-quality",
        Some(&project),
        "sub/x_n.png",
        Some("n"),
        &[],
    );
    assert_eq!(
        (j.profile.mips.levels, j.provenance["mips.levels"].clone()),
        (MipLevels::Count(2), Provenance::Rule("project#0".into()))
    );
}

/// The JSON keys Task 42's `inspect` reads.
#[test]
fn resolved_job_json_shape() {
    let mut img = opaque();
    img.px[..16].iter_mut().for_each(|p| p[3] = 0.0); // over the 0.1 % noise share (Note FM34)
    let j = run(Target::Cs, "textures/a/x.png", None, &[], img, &[], &[]);
    let v = serde_json::to_value(&j).unwrap();
    assert_eq!(v["input"], "x.png");
    assert_eq!(v["profile"]["subtype"], "diffuse");
    assert_eq!(v["profile"]["format"], "bc7");
    assert_eq!(v["profile"]["color"]["tag"], "unorm");
    assert_eq!(v["profile"]["alpha"]["policy"], "remove");
    assert_eq!(v["suggestions"][0]["confidence"], "high");
    assert!(v["suggestions"][0]["reason"].is_string());
    assert_eq!(v["status"]["state"], "unresolved");
    assert!(v["status"]["reasons"].is_array());
    let w = &v["warnings"][0];
    assert!(
        w["severity"].is_string() && w["code"].is_string() && w["message"].is_string(),
        "{w}"
    );
    let ready = serde_json::to_value(run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &[],
        &[],
    ))
    .unwrap();
    assert_eq!(ready["status"], serde_json::json!({ "state": "ready" }));
    let schema = serde_json::to_string(&schemars::schema_for!(ResolvedJob)).unwrap();
    assert!(schema.contains("\"state\""));
}

// ---- Fix round 1 ----

fn sets(cli: &[&str]) -> Vec<engine::overrides::SetOverride> {
    cli.iter().map(|s| parse_set(s).unwrap()).collect()
}

fn resolve_in(ctx: &ResolveCtx, rel: &str, suffix: Option<&str>, img: &Rgba32F) -> ResolvedJob {
    let f = InputFile {
        path: rel.into(),
        rel: rel.into(),
        game_path: format!("textures/{rel}"),
        output: PathBuf::from(rel).with_extension("dds"),
        kind: InputKind::Image,
        real_rel: None,
    };
    let set = TextureSet {
        key: "k".into(),
        members: vec![0],
        suffixes: suffix.iter().map(|s| s.to_string()).collect(),
        shared_skin: false,
        shares: vec![],
    };
    let a = analyse(img, &RGBA8);
    resolve_file(
        ctx,
        &FileFacts {
            input: &f,
            suffix,
            alias: None,
            set: &set,
            analysis: &a,
            info: &RGBA8,
        },
    )
}

/// IMPORTANT 1: `--allow CFG-UNAVAILABLE` accepts a §4.2 fallback; no-fallback sub-types and BC6H outside cs
/// stay out.
#[test]
fn allow_cfg_unavailable_accepts_fallbacks_only() {
    let allow = &[Code::CfgUnavailable];
    // BC6H outside cs: an error even with --allow
    let j = run(
        Target::Vanilla,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=glow", "format=bc6h_uf16", "color.tag=n/a"],
        allow,
    );
    assert_eq!(
        j.status,
        JobStatus::Error {
            codes: vec![Code::CfgUnavailable]
        },
        "{:?}",
        j.warnings
    );
    // pbr_albedo under vanilla resolves as diffuse
    let j = run(
        Target::Vanilla,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=pbr_albedo"],
        allow,
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(
        (j.profile.subtype, j.profile.color.tag),
        (Subtype::Diffuse, ColorTag::Unorm)
    );
    assert_eq!(j.provenance["subtype"], Provenance::Fallback);
    assert_eq!(j.provenance["subtype"].to_string(), "fallback");
    let w = warning(&j, Code::CfgUnavailable);
    assert_eq!(w.severity, engine::codes::Severity::Warning);
    assert!(w.message.contains("fallback diffuse"), "{}", w.message);
    // pbr_emissive under vanilla resolves as glow (BC7, not the inherited BC6H)
    let j = run(
        Target::Vanilla,
        "textures/a/x_g.png",
        Some("g"),
        &["g"],
        opaque(),
        &["subtype=pbr_emissive"],
        allow,
    );
    assert_eq!(
        (j.profile.subtype, j.profile.format, j.status.clone()),
        (Subtype::Glow, Format::Bc7, JobStatus::Ready),
        "{:?}",
        j.warnings
    );
    // complex_material is available under vanilla (Note AT, D16): no fallback, and its varying alpha is kept
    let mut m = Rgba32F::new(64, 64, [0.2, 0.6, 0.1, 1.0]);
    m.px[0][3] = 0.5;
    let reg = PresetRegistry::builtin().unwrap();
    let overrides = sets(&["subtype=complex_material"]);
    let allow_set: BTreeSet<Code> = [Code::CfgUnavailable].into();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Vanilla,
        registry: &reg,
        preset: "vanilla-quality",
        user_config: None,
        project_config: None,
        overrides: &overrides,
        accept: AcceptSuggestions::High,
        allow: &allow_set,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let j = resolve_in(&ctx, "a/x_m.png", Some("m"), &m);
    assert_eq!(
        (
            j.profile.subtype,
            j.profile.format,
            j.profile.alpha.policy,
            j.status.clone()
        ),
        (
            Subtype::ComplexMaterial,
            Format::Bc7,
            AlphaPolicy::Data,
            JobStatus::Ready
        ),
        "{:?}",
        j.warnings
    );
    assert!(
        !codes(&j).contains(&Code::CfgUnavailable),
        "{:?}",
        j.warnings
    );
    // no fallback: still blocked
    let j = run(
        Target::Vanilla,
        "textures/a/x_rmaos.png",
        Some("rmaos"),
        &["rmaos"],
        opaque(),
        &[],
        allow,
    );
    assert_eq!(j.profile.subtype, Subtype::Rmaos);
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::CfgUnavailable]
        },
        "{:?}",
        j.warnings
    );
    // without --allow the fallback is only offered
    let j = run(
        Target::Vanilla,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &["subtype=pbr_normal"],
        &[],
    );
    assert_eq!(j.profile.subtype, Subtype::PbrNormal);
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::CfgUnavailable]
        },
        "{:?}",
        j.warnings
    );
    assert!(warning(&j, Code::CfgUnavailable)
        .message
        .contains("--allow CFG-UNAVAILABLE"));
}

/// M1: a built-in preset's alpha policy is a default, not a choice.
#[test]
fn builtin_presets_never_confirm_mesh_alpha() {
    let reg = PresetRegistry::builtin().unwrap();
    let mut img = opaque();
    img.px[..16].iter_mut().for_each(|p| p[3] = 0.5); // over the 0.1 % noise share (Note FM34)
    let allow = BTreeSet::new();
    assert!(reg.is_builtin(BASE_ID));
    for target in [Target::Cs, Target::Vanilla] {
        let preset = default_preset_for(target);
        assert!(reg.is_builtin(preset));
        for st in ["diffuse", "pbr_albedo", "ui_sky"] {
            let overrides = sets(&[&format!("subtype={st}")]);
            // resolved under cs so pbr_albedo is available and the alpha gate alone decides the status
            let ctx = ResolveCtx {
                rules: None,
                target: Target::Cs,
                registry: &reg,
                preset,
                user_config: None,
                project_config: None,
                overrides: &overrides,
                accept: AcceptSuggestions::High,
                allow: &allow,
                files: &NO_FILE_SCOPES,
                shaders: &NO_SHADERS,
                mesh_alpha: &NO_MESH_ALPHA,
                edge_evidence: &NO_EDGE_EVIDENCE,
                export: std::path::Path::new(""),
            };
            let j = resolve_in(&ctx, "a/x.png", None, &img);
            match &j.status {
                JobStatus::Unresolved { reasons, .. } => assert!(
                    reasons
                        .iter()
                        .any(|r| r.contains("alpha meaning is unconfirmed")),
                    "{preset}/{st}: {reasons:?}"
                ),
                s => panic!("{preset}/{st}: {s:?}"),
            }
        }
    }
    // A user preset may not reuse a built-in id (M6 Track D, Note T7) …
    let mut reg = PresetRegistry::builtin().unwrap();
    assert!(reg
        .add_toml(
            "schema_version = 1\nid = \"cs-quality\"\nversion = \"9.0.0\"\nbase = \"sdc-base\"\n"
        )
        .is_err());
    assert!(reg.is_builtin("cs-quality"));
    // … and a user preset's alpha policy is a choice.
    reg.add_toml("schema_version = 1\nid = \"mine\"\nversion = \"9.0.0\"\nbase = \"sdc-base\"\n[subtypes.diffuse]\nalpha = { policy = \"blend\" }\n").unwrap();
    assert!(!reg.is_builtin("mine"));
    let overrides = sets(&["subtype=diffuse"]);
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: "mine",
        user_config: None,
        project_config: None,
        overrides: &overrides,
        accept: AcceptSuggestions::High,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let j = resolve_in(&ctx, "a/x.png", None, &img);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
}

/// M4: the tag to suggest for a non-BC6H format is srgb only for PBR colour under cs.
#[test]
fn na_tag_message_suggests_srgb_only_for_pbr_colour_under_cs() {
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=glow", "color.tag=n/a"],
        &[],
    );
    let m = &warning(&j, Code::CfgInvalid).message;
    assert!(
        m.contains("set color.tag=unorm") && !m.contains("srgb"),
        "{m}"
    );
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=pbr_albedo", "color.tag=n/a"],
        &[],
    );
    assert!(warning(&j, Code::CfgInvalid)
        .message
        .contains("set color.tag=srgb for a non-BC6H _g"));
}

/// Codex #2: replacing `sdc-base` is refused, so resolving never reaches an unusable base; a cycle through user
/// presets yields an error status, not a panic.
#[test]
fn reserved_base_and_preset_cycles_give_errors_not_panics() {
    let mut reg = PresetRegistry::builtin().unwrap();
    assert!(reg
        .add_toml(
            "schema_version = 1
id = \"sdc-base\"
version = \"1\"
"
        )
        .is_err());
    let j = run_with(&reg, "cs-quality", None, "a/x_n.png", Some("n"), &[]);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);

    reg.add_toml(
        "schema_version = 1
id = \"cyc-a\"
version = \"1\"
base = \"cyc-b\"
",
    )
    .unwrap();
    reg.add_toml(
        "schema_version = 1
id = \"cyc-b\"
version = \"1\"
base = \"cyc-a\"
",
    )
    .unwrap();
    let j = run_with(&reg, "cyc-a", None, "a/x_n.png", Some("n"), &[]);
    assert_eq!(
        j.status,
        JobStatus::Error {
            codes: vec![Code::CfgInvalid]
        }
    );
    assert!(warning(&j, Code::CfgInvalid).message.contains("cycle"));

    // A registry with no base at all (never built by the CLI) also errors instead of panicking.
    let empty = PresetRegistry::default();
    let j = run_with(&empty, "cs-quality", None, "a/x_n.png", Some("n"), &[]);
    assert!(
        matches!(j.status, JobStatus::Error { .. }),
        "{:?}",
        j.status
    );
}

/// Codex #5: file overrides match case-insensitively beyond ASCII.
#[test]
fn file_override_matches_non_ascii_case_differences() {
    let reg = PresetRegistry::builtin().unwrap();
    let j = run_with(
        &reg,
        "cs-quality",
        None,
        "Ärmör_n.png",
        Some("n"),
        &["file:ärmör_n.png.channels.flip_green=true"],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert!(j.profile.channels.flip_green);
    assert_eq!(j.provenance["channels.flip_green"], Provenance::User);
    // the same pattern in upper case, and a rule glob, behave alike
    let j = run_with(
        &reg,
        "cs-quality",
        None,
        "ärmör_n.png",
        Some("n"),
        &["file:ÄRMÖR_N.PNG.channels.flip_green=true"],
    );
    assert!(j.profile.channels.flip_green);
    let project = ConfigFile {
        rules: vec![Rule {
            matcher: RuleMatch {
                glob: Some("**/ÄRMÖR_*.png".into()),
                ..Default::default()
            },
            subtype: None,
            overrides: serde_json::json!({ "channels": { "flip_green": true } }),
            at: None,
        }],
        ..Default::default()
    };
    let j = run_with(
        &reg,
        "cs-quality",
        Some(&project),
        "x/Ärmör_n.png",
        Some("n"),
        &[],
    );
    assert!(j.profile.channels.flip_green);
    assert!(matches!(
        j.provenance["channels.flip_green"],
        Provenance::Rule(_)
    ));
}

/// Codex #6: ALPHA-EXACT-OFF-M follows the output format, not the alpha policy.
#[test]
fn alpha_exact_off_warns_for_bc7_envmask_even_when_alpha_is_removed() {
    let envmask = |extra: &[&str]| {
        let mut sets = vec!["subtype=envmask", "alpha.exact_opaque=false"];
        sets.extend_from_slice(extra);
        run(
            Target::Cs,
            "textures/a/x_m.png",
            Some("m"),
            &["m"],
            Rgba32F::new(64, 64, [0.5, 0.5, 0.5, 1.0]),
            &sets,
            &[],
        )
    };
    let j = envmask(&["format=bc7"]);
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Remove);
    assert!(
        codes(&j).contains(&Code::AlphaExactOffM),
        "{:?}",
        j.warnings
    );
    let j = envmask(&["format=bc3"]);
    assert_eq!(j.profile.format, Format::Bc1);
    assert_eq!(j.profile.format_requested, Some(Format::Bc3));
    assert_eq!(
        j.warnings
            .iter()
            .filter(|w| w.code == Code::FmtBc3AsBc1)
            .count(),
        1
    );
    assert!(
        !codes(&j).contains(&Code::AlphaExactOffM),
        "{:?}",
        j.warnings
    );
    // BC4 stores no alpha
    let j = envmask(&[]);
    assert_eq!(j.profile.format, Format::Bc4);
    assert!(
        !codes(&j).contains(&Code::AlphaExactOffM),
        "{:?}",
        j.warnings
    );
}

/// Note LR (LR8): A off on a BC7 `complex_material`, written as `encoder.channel_guard.a`, still raises
/// ALPHA-EXACT-OFF-M, and the message names the channel guard's A. (`golden::exact_opaque_m_decodes_alpha_255_at_every_mip`
/// covers the block with `alpha.exact_opaque = false`.)
#[test]
fn complex_material_without_a_still_blocks() {
    let j = run(
        Target::Cs,
        "textures/a/x_m.png",
        Some("m"),
        &["m"],
        Rgba32F::new(64, 64, [0.5, 0.5, 0.5, 0.5]),
        &[
            "subtype=complex_material",
            "alpha.parallax=true",
            "encoder.channel_guard.a=false",
        ],
        &[],
    );
    assert_eq!(j.profile.format, Format::Bc7);
    assert!(!j.profile.alpha.exact_opaque);
    assert_eq!(
        warning(&j, Code::AlphaExactOffM).message,
        "channel guard A is off on an _m written as BC7; alpha 0 and 255 may not stay exact for PGPatcher/ENB"
    );
}

/// A diffuse `rel` resolved under `cs-quality` with `project` and `--set` strings `sets`.
fn diffuse_with(reg: &PresetRegistry, project: Option<&ConfigFile>, sets: &[&str]) -> ResolvedJob {
    run_with(reg, "cs-quality", project, "a/x.png", None, sets)
}

/// Note LR (LR8): `encoder.channel_guard.a` is another name for `alpha.exact_opaque` in every settings layer: each
/// table is rewritten at load, so the profile, the provenance, the profile hash and the bytes are those of the old key.
/// One table with both keys is accepted when they agree and is CFG-INVALID, naming both and the table, when they do
/// not.
#[test]
fn channel_guard_a_is_exact_opaque() {
    let reg = PresetRegistry::builtin().unwrap();
    let cfg = |text: &str| ConfigFile::parse(text, "sdc.toml");
    let hash = |j: &ResolvedJob| engine::manifest::profile_sha256(&j.profile).unwrap();
    let bytes = |j: &ResolvedJob| {
        let px: Vec<[u8; 4]> = (0..64 * 64u32)
            .map(|i| [(i * 7) as u8, (i * 13) as u8, (i * 3) as u8, 255])
            .collect();
        engine::encode::encode_level(
            &engine::quantize::EncoderInput::Ldr(px),
            64,
            64,
            &j.profile,
            &engine::encode::EncodeCtx::default(),
        )
        .ok()
        .unwrap()
    };
    let same = |a: &ResolvedJob, b: &ResolvedJob, what: &str| {
        assert_eq!(a.profile, b.profile, "{what}");
        assert_eq!(
            a.provenance["alpha.exact_opaque"], b.provenance["alpha.exact_opaque"],
            "{what}"
        );
        assert_eq!(hash(a), hash(b), "{what}");
        assert!(bytes(a) == bytes(b), "{what}");
    };

    // sdc.toml: [defaults], [subtypes], [[rules]], and the inline-table form beside another guard channel.
    for (old, new, rule) in [
        (
            "[defaults]\nalpha.exact_opaque = true\n",
            "[defaults]\nencoder.channel_guard.a = true\n",
            false,
        ),
        (
            "[subtypes.diffuse]\nalpha.exact_opaque = true\n",
            "[subtypes.diffuse]\nencoder.channel_guard.a = true\n",
            false,
        ),
        (
            "[[rules]]\nmatch = { glob = \"**/x.png\" }\noverrides = { alpha = { exact_opaque = true } }\n",
            "[[rules]]\nmatch = { glob = \"**/x.png\" }\noverrides = { encoder = { channel_guard = { a = true } } }\n",
            true,
        ),
    ] {
        let (a, b) = (
            diffuse_with(&reg, Some(&cfg(old).unwrap()), &[]),
            diffuse_with(&reg, Some(&cfg(new).unwrap()), &[]),
        );
        assert!(a.profile.alpha.exact_opaque, "{new}");
        let src = &a.provenance["alpha.exact_opaque"];
        assert!(
            if rule {
                matches!(src, Provenance::Rule(_))
            } else {
                *src == Provenance::ProjectConfig
            },
            "{new}: {src:?}"
        );
        same(&a, &b, new);
    }
    let both = diffuse_with(
        &reg,
        Some(
            &cfg("[subtypes.diffuse]\nencoder = { channel_guard = { a = true, g = true } }\n")
                .unwrap(),
        ),
        &[],
    );
    let v = serde_json::to_value(&both.profile).unwrap();
    assert_eq!(v["alpha"]["exact_opaque"], true, "{v}");
    assert_eq!(
        v["encoder"]["channel_guard"],
        serde_json::json!({ "g": true }),
        "the A key leaves the guard table: {v}"
    );

    // A user preset: [defaults], [subtypes] and a rule.
    for body in [
        "[defaults]\nencoder.channel_guard.a = true\n",
        "[subtypes.diffuse]\nencoder.channel_guard.a = true\n",
        "[[rules]]\nmatch = { glob = \"**/x.png\" }\noverrides = { encoder = { channel_guard = { a = true } } }\n",
    ] {
        let preset = |b: &str| {
            let mut r = PresetRegistry::builtin().unwrap();
            r.add_toml(&format!(
                "schema_version = 1\nid = \"mine\"\nversion = \"1\"\nbase = \"cs-quality\"\n{b}"
            ))
            .unwrap();
            r
        };
        let old = body
            .replace("encoder.channel_guard.a", "alpha.exact_opaque")
            .replace(
                "encoder = { channel_guard = { a = true } }",
                "alpha = { exact_opaque = true }",
            );
        let (ra, rb) = (preset(&old), preset(body));
        let (a, b) = (
            run_with(&ra, "mine", None, "a/x.png", None, &[]),
            run_with(&rb, "mine", None, "a/x.png", None, &[]),
        );
        assert!(a.profile.alpha.exact_opaque, "{body}");
        same(&a, &b, body);
    }

    // --set: unscoped, `subtype:` and `file:` scopes, both values.
    for (old, new) in [
        ("alpha.exact_opaque=true", "encoder.channel_guard.a=true"),
        (
            "subtype:diffuse.alpha.exact_opaque=true",
            "subtype:diffuse.encoder.channel_guard.a=true",
        ),
        (
            "file:**/x.png.alpha.exact_opaque=true",
            "file:**/x.png.encoder.channel_guard.a=true",
        ),
    ] {
        let o = parse_set(new).unwrap();
        assert_eq!(o.field, "alpha.exact_opaque", "{new}");
        let (a, b) = (
            diffuse_with(&reg, None, &[old]),
            diffuse_with(&reg, None, &[new]),
        );
        assert!(a.profile.alpha.exact_opaque, "{new}");
        same(&a, &b, new);
    }
    let complex = |key: &str| {
        run_with(
            &reg,
            "cs-quality",
            None,
            "a/x_m.png",
            Some("m"),
            &["subtype=complex_material", key],
        )
    };
    let (a, b) = (
        complex("alpha.exact_opaque=false"),
        complex("encoder.channel_guard.a=false"),
    );
    assert!(!a.profile.alpha.exact_opaque);
    same(&a, &b, "--set encoder.channel_guard.a=false");

    // [files]: the entry's overrides name the old key.
    let files = |text: &str| cfg(text).unwrap().file_entries().map(|(o, _)| o);
    let (a, b) = (
        files("[files.\"a/x.png\"]\nalpha.exact_opaque = true\n").unwrap(),
        files("[files.\"a/x.png\"]\nencoder.channel_guard.a = true\n").unwrap(),
    );
    assert_eq!(a, b);
    assert_eq!(b[0].field, "alpha.exact_opaque");

    // One table, both keys: the same value is accepted, different values are CFG-INVALID naming both keys and the table.
    let ok = cfg("[subtypes.diffuse]\nencoder.channel_guard.a = true\nalpha.exact_opaque = true\n")
        .unwrap();
    assert!(
        diffuse_with(&reg, Some(&ok), &[])
            .profile
            .alpha
            .exact_opaque
    );
    let refused = |e: String, table: &str| {
        assert!(
            e.contains("CFG-INVALID")
                && e.contains("encoder.channel_guard.a")
                && e.contains("alpha.exact_opaque")
                && e.contains(table),
            "{e}"
        );
    };
    for (text, table) in [
        ("[defaults]\nencoder.channel_guard.a = true\nalpha.exact_opaque = false\n", "[defaults]"),
        (
            "[subtypes.diffuse]\nencoder.channel_guard.a = false\nalpha.exact_opaque = true\n",
            "[subtypes.diffuse]",
        ),
        (
            "[[rules]]\nmatch = { glob = \"**\" }\noverrides = { encoder.channel_guard.a = true, alpha.exact_opaque = false }\n",
            "rules[0]",
        ),
    ] {
        refused(cfg(text).unwrap_err().to_string(), table);
    }
    refused(
        files("[files.\"a/x.png\"]\nencoder.channel_guard.a = true\nalpha.exact_opaque = false\n")
            .unwrap_err()
            .to_string(),
        "[files.\"a/x.png\"]",
    );
    let mut r = PresetRegistry::builtin().unwrap();
    refused(
        r.add_toml(
            "schema_version = 1\nid = \"mine\"\nversion = \"1\"\nbase = \"cs-quality\"\n[subtypes.diffuse]\nencoder.channel_guard.a = true\nalpha.exact_opaque = false\n",
        )
        .unwrap_err()
        .to_string(),
        "[subtypes.diffuse]",
    );
}

// ---- Fix batch 33: explicit legacy header ----

/// The "no legacy FourCC" CFG-INVALID messages for a diffuse resolved with `sets_cli`.
fn legacy_header_errors(sets_cli: &[&str]) -> Vec<String> {
    let mut sets = vec!["subtype=diffuse"];
    sets.extend_from_slice(sets_cli);
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &sets,
        &[],
    );
    j.warnings
        .iter()
        .filter(|w| w.code == Code::CfgInvalid && w.message.contains("no legacy FourCC"))
        .map(|w| w.message.clone())
        .collect()
}

#[test]
fn r8_legacy_accepts_unorm_and_refuses_srgb() {
    for (tag, errors) in [("unorm", 0), ("srgb", 1)] {
        let m = legacy_header_errors(&["format=r8", &format!("color.tag={tag}"), "header=legacy"]);
        assert_eq!(m.len(), errors, "{tag} {m:?}");
    }
}

#[test]
fn explicit_legacy_header_without_a_legacy_form_is_cfg_invalid() {
    for (case, sets) in [
        ("bc7", vec!["format=bc7", "color.tag=unorm"]),
        ("bc7 srgb", vec!["format=bc7", "color.tag=srgb"]),
        ("bc6h", vec!["format=bc6h_uf16", "color.tag=n/a"]),
        (
            "bc1 srgb",
            vec!["format=bc1", "color.tag=srgb", "alpha.policy=remove"],
        ),
        ("bc3 srgb", vec!["format=bc3", "color.tag=srgb"]),
    ] {
        let mut s = sets.clone();
        s.push("header=legacy");
        let m = legacy_header_errors(&s);
        assert_eq!(m.len(), 1, "{case}: {m:?}");
        assert!(m[0].contains("use dx10"), "{case}: {m:?}");
    }
    let m = legacy_header_errors(&["format=bc7", "color.tag=srgb", "header=legacy"]);
    assert!(m[0].contains("_SRGB Bc7"), "{m:?}");
    // The job as a whole is an error, not just warned.
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=diffuse", "format=bc7", "header=legacy"],
        &[],
    );
    assert!(
        matches!(j.status, JobStatus::Error { ref codes } if codes.contains(&Code::CfgInvalid)),
        "{:?}",
        j.status
    );
}

#[test]
fn legacy_header_is_accepted_where_a_legacy_form_exists_and_auto_never_errors() {
    for fmt in ["bc1", "bc3", "bc4", "bc5"] {
        let m = legacy_header_errors(&[
            &format!("format={fmt}"),
            "color.tag=unorm",
            "alpha.policy=remove",
            "header=legacy",
        ]);
        assert!(m.is_empty(), "{fmt} legacy: {m:?}");
    }
    for (fmt, tag) in [
        ("bc7", "unorm"),
        ("bc7", "srgb"),
        ("bc6h_uf16", "n/a"),
        ("bc1", "srgb"),
    ] {
        for header in ["auto", "dx10"] {
            let m = legacy_header_errors(&[
                &format!("format={fmt}"),
                &format!("color.tag={tag}"),
                "alpha.policy=remove",
                &format!("header={header}"),
            ]);
            assert!(m.is_empty(), "{fmt} {tag} {header}: {m:?}");
        }
    }
}

/// Note FM: BC1 keeps alpha only with `encoder.bc1_alpha` and an alpha-tested or blended policy; `data` always blocks.
#[test]
fn bc1_with_alpha_still_blocks_without_the_setting() {
    let blocked = |sets: &[&str]| {
        let mut all = vec!["subtype=diffuse", "format=bc1"];
        all.extend(sets);
        // Over the 0.1 % noise share (Note FM34), so the alpha is varying and `data` cannot be kept.
        let mut img = opaque();
        img.px[..16].iter_mut().for_each(|p| p[3] = 0.0);
        let j = run(Target::Cs, "textures/a/x.png", None, &[], img, &all, &[]);
        matches!(&j.status, JobStatus::Blocked { codes } if codes.contains(&Code::FmtBc1Alpha))
    };
    for policy in ["cutout", "blend", "cutout_blend", "data"] {
        let p = format!("alpha.policy={policy}");
        assert!(blocked(&[&p]), "{policy} without bc1_alpha");
        assert_eq!(
            blocked(&[&p, "encoder.bc1_alpha=true"]),
            policy == "data",
            "{policy} with bc1_alpha"
        );
    }
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &[
            "subtype=diffuse",
            "format=bc1",
            "alpha.policy=cutout",
            "encoder.bc1_alpha=true",
        ],
        &[],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    // The setting is inert for every other format.
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=diffuse", "format=bc7", "encoder.bc1_alpha=true"],
        &[],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
}

/// Note FM: ALPHA-BC1-ONE-BIT warns when more than 1 % of the source texels have alpha 1..=254.
#[test]
fn bc1_alpha_warns_on_soft_alpha() {
    let sets = [
        "subtype=diffuse",
        "format=bc1",
        "alpha.policy=cutout",
        "encoder.bc1_alpha=true",
    ];
    let with = |img: Rgba32F| {
        let j = run(Target::Cs, "textures/a/x.png", None, &[], img, &sets, &[]);
        codes(&j).contains(&Code::AlphaBc1OneBit)
    };
    // 10 % of the texels at 128, the rest 0 or 255.
    let mut img = opaque();
    let n = img.px.len();
    for (i, p) in img.px.iter_mut().enumerate() {
        p[3] = if i < n / 10 {
            128.0 / 255.0
        } else if i % 2 == 0 {
            0.0
        } else {
            1.0
        };
    }
    assert!(with(img.clone()), "10 % soft alpha");
    // At most 1 % soft: no warning.
    for (i, p) in img.px.iter_mut().enumerate() {
        if i >= n / 100 && p[3] > 0.0 && p[3] < 1.0 {
            p[3] = 1.0;
        }
    }
    assert!(!with(img), "1 % soft alpha");
}

/// A 64 x 64 image whose alpha runs through `codes` (8-bit values) across its first texels, 8 texels per code, 255
/// elsewhere. Eight texels per code keeps a code at or below 250 above Note FM34's 0.1 % noise share (4 texels).
fn alpha_codes(codes: &[u8]) -> Rgba32F {
    let mut img = opaque();
    for (p, &c) in img.px.iter_mut().zip(codes.iter().flat_map(|c| [c; 8])) {
        p[3] = f32::from(c) / 255.0;
    }
    img
}

/// An opaque 64 x 64 image with `n` texels, spread out, at alpha code `code`.
fn alpha_specks(n: usize, code: u8) -> Rgba32F {
    let mut img = opaque();
    for i in 0..n {
        img.px[i * 130][3] = f32::from(code) / 255.0;
    }
    img
}

/// Note FM34 (the survey's false positive): an opaque albedo with one low texel asks nothing and removes alpha; a
/// real cutout, a soft gradient and a small cluster that is more than noise still ask.
#[test]
fn alpha_noise_near_255_asks_nothing_but_real_alpha_still_asks() {
    let diffuse = |img| {
        run(
            Target::Cs,
            "textures/a/x.png",
            None,
            &[],
            img,
            &["subtype=diffuse"],
            &[],
        )
    };
    let j = diffuse(alpha_specks(1, 200));
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Remove);
    assert!(
        !codes(&j).contains(&Code::LossAlphaData),
        "{:?}",
        j.warnings
    );
    // 10 % at 0: a real cutout.
    let mut cut = opaque();
    let n = cut.px.len();
    cut.px[..n / 10].iter_mut().for_each(|p| p[3] = 0.0);
    assert!(matches!(diffuse(cut).status, JobStatus::Unresolved { .. }));
    // A gradient.
    let mut ramp = opaque();
    ramp.px
        .iter_mut()
        .enumerate()
        .for_each(|(i, p)| p[3] = (i % 64) as f32 / 63.0);
    assert!(matches!(diffuse(ramp).status, JobStatus::Unresolved { .. }));
    // Five texels is over 0.1 % of 4096.
    assert!(matches!(
        diffuse(alpha_specks(5, 0)).status,
        JobStatus::Unresolved { .. }
    ));
}

/// Note FM34: a glow map with a few texels at 250 (birthsignthief01_g, skeletonkey_g in the survey) took a blocking
/// LOSS-ALPHA-DATA under the default `remove`; it is now opaque, so nothing is lost and nothing asks.
#[test]
fn a_glow_map_with_a_few_texels_at_250_has_no_loss_alpha_data() {
    let j = run(
        Target::Cs,
        "textures/a/x_g.png",
        None,
        &[],
        alpha_specks(3, 250),
        &["subtype=glow", "color.tag=unorm"],
        &[],
    );
    assert!(
        !codes(&j).contains(&Code::LossAlphaData),
        "{:?}",
        j.warnings
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
}

/// DECISIONS Note L: a PBR normal re-exported from BC7 with alpha 251..=255 removes the alpha silently, with no
/// question and no code.
#[test]
fn near_opaque_alpha_still_resolves_opaque() {
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        alpha_codes(&[251, 252, 253, 254]),
        &["subtype=pbr_normal"],
        &[],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Remove);
    assert!(
        !codes(&j).contains(&Code::LossAlphaData),
        "{:?}",
        j.warnings
    );
    assert!(j.warnings.is_empty(), "{:?}", j.warnings);
    // One texel below the cutoff: genuinely varying alpha is no longer "near opaque"; a PBR normal drops it silently
    // (owner 2026-10-11, DECISIONS P25: no LOSS-ALPHA-DATA block on a PBR normal).
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        alpha_codes(&[250, 252, 254]),
        &["subtype=pbr_normal"],
        &[],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert!(!codes(&j).contains(&Code::LossAlphaData));
    // Constant 255 raises nothing.
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &["subtype=pbr_normal"],
        &[],
    );
    assert!(
        !codes(&j).contains(&Code::LossAlphaData),
        "{:?}",
        j.warnings
    );
}

/// An explicit `alpha.policy=data` still wins: the alpha is kept and nothing claims it was removed.
#[test]
fn explicit_data_policy_keeps_near_opaque_alpha() {
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        alpha_codes(&[252, 253]),
        &["subtype=pbr_normal", "alpha.policy=data"],
        &[],
    );
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Data);
    assert!(j.warnings.is_empty(), "{:?}", j.warnings);
}

/// A diffuse whose alpha is 252..=255 is not blocked on the alpha meaning under `--accept-suggestions high`;
/// at 250 it still is.
#[test]
fn near_opaque_diffuse_alpha_is_not_an_unconfirmed_meaning() {
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        alpha_codes(&[252, 253, 254]),
        &["subtype=diffuse"],
        &[],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Remove);
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        alpha_codes(&[250, 253]),
        &["subtype=diffuse"],
        &[],
    );
    assert!(
        matches!(j.status, JobStatus::Unresolved { .. }),
        "{:?}",
        j.status
    );
}

/// M2.5: `packing.roughness_default` must lie in 0..=1 on the sub-types whose recipe reads it.
#[test]
fn roughness_default_outside_0_1_is_cfg_invalid() {
    let img = Rgba32F::new(64, 64, [0.5, 0.5, 0.5, 1.0]);
    let rmaos = |v: &str| {
        let set = format!("packing.roughness_default={v}");
        run(
            Target::Cs,
            "textures/a/x_rmaos.png",
            Some("rmaos"),
            &["rmaos"],
            img.clone(),
            &[set.as_str()],
            &[],
        )
    };
    assert!(codes(&rmaos("1.5")).contains(&Code::CfgInvalid));
    assert!(codes(&rmaos("-0.1")).contains(&Code::CfgInvalid));
    assert!(!codes(&rmaos("1.0")).contains(&Code::CfgInvalid));
    // A diffuse never reads it.
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        img,
        &["packing.roughness_default=1.5", "subtype=diffuse"],
        &[],
    );
    assert!(!codes(&j).contains(&Code::CfgInvalid), "{:?}", j.warnings);
}

// Owner 2026-10-11 (DECISIONS P25): LOSS-ALPHA-DATA was too broad. A PBR normal's vanilla specular in alpha is
// dropped silently, and an alpha the user explicitly removed is not reported as a loss.

/// A varying `pbr_normal` alpha (inferred remove) is dropped silently, not blocked.
#[test]
fn pbr_normal_alpha_drop_is_silent_not_a_block() {
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        alpha_codes(&[10, 120, 250]),
        &["subtype=pbr_normal"],
        &[],
    );
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Remove);
    assert!(
        !codes(&j).contains(&Code::LossAlphaData),
        "{:?}",
        j.warnings
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
}

/// An explicit `alpha.policy = "remove"` (here a `[files]`-style scope and a `--set`) is the user's decision.
#[test]
fn explicit_remove_raises_no_alpha_loss() {
    for sets in [
        &["subtype=diffuse", "file:x_d.png.alpha.policy=remove"][..],
        &["subtype=diffuse", "alpha.policy=remove"][..],
    ] {
        let j = run(
            Target::Cs,
            "textures/a/x_d.png",
            Some("d"),
            &["d"],
            alpha_codes(&[10, 120, 250]),
            sets,
            &[],
        );
        assert_eq!(j.profile.alpha.policy, AlphaPolicy::Remove, "{sets:?}");
        assert!(
            !codes(&j).contains(&Code::LossAlphaData),
            "{sets:?}: {:?}",
            j.warnings
        );
    }
}

/// An inferred remove on a diffuse (or albedo) with varying alpha still blocks, and so does a vanilla normal.
#[test]
fn inferred_remove_on_diffuse_and_vanilla_normal_still_block() {
    // The diffuse default keeps alpha, so force an inferred remove through a format that cannot store it.
    let j = run(
        Target::Cs,
        "textures/a/x_d.png",
        Some("d"),
        &["d"],
        alpha_codes(&[10, 120, 250]),
        &["subtype=diffuse", "format=bc1"],
        &[],
    );
    assert!(codes(&j).contains(&Code::LossAlphaData), "{:?}", j.warnings);
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        alpha_codes(&[10, 120, 250]),
        &["subtype=normal", "alpha.policy=data", "format=bc1"],
        &[],
    );
    assert!(codes(&j).contains(&Code::LossAlphaData), "{:?}", j.warnings);
}

fn run_normal(suffix: &str, img: Rgba32F, sets_cli: &[&str]) -> ResolvedJob {
    let sets: &[&str] = if suffix == "wet" {
        &["wet", "rfaos"] // an Advanced skin set
    } else {
        &[suffix]
    };
    run(
        Target::Cs,
        &format!("textures/a/x_{suffix}.png"),
        Some(suffix),
        sets,
        img,
        sets_cli,
        &[],
    )
}

fn count(j: &ResolvedJob, c: Code) -> usize {
    codes(j).iter().filter(|x| **x == c).count()
}

/// Note DP4: a short normal keeps CHAN-NORMAL-LENGTH only; the "unit normals" contradiction is gone.
#[test]
fn a_short_normal_gets_one_warning_not_two() {
    let j = run_normal("n", Rgba32F::new(64, 64, [0.6, 0.55, 0.6, 1.0]), &[]);
    assert_eq!(count(&j, Code::ChanNormalLength), 1, "{:?}", j.warnings);
    assert!(
        !j.warnings
            .iter()
            .any(|w| w.code == Code::SugContradiction && w.message.contains("unit normals")),
        "{:?}",
        j.warnings
    );
}

#[test]
fn a_grey_skin_wet_is_a_normal_and_reports_skin_wet_grey() {
    use engine::ops::{domain_for, Domain};
    let grey = Rgba32F::new(64, 64, [0.4, 0.4, 0.4, 1.0]);
    let j = run_normal("wet", grey, &[]);
    assert_eq!(j.profile.subtype, Subtype::SkinWet, "{:?}", j.warnings);
    assert_eq!(j.profile.category, Category::Normal);
    assert_eq!(count(&j, Code::SkinWetGrey), 1, "{:?}", j.warnings);
    let j = run_normal("wet", opaque(), &[]);
    assert_eq!(count(&j, Code::SkinWetGrey), 0, "{:?}", j.warnings);
    assert_eq!(j.profile.category, Category::Normal);
    assert_eq!(domain_for(&j.profile), Domain::Normal);
}

/// DECISIONS S4: r8/rg8 have no _SRGB form; on a normal map they block like BC4/BC5.
#[test]
fn r8_and_rg8_are_unorm_only_and_block_on_normals() {
    let j = run(
        Target::Cs,
        "textures/pbr/x.png",
        None,
        &[],
        opaque(),
        &["subtype=pbr_albedo", "format=r8"],
        &[],
    );
    assert!(
        warning(&j, Code::CfgInvalid)
            .message
            .contains("has no _SRGB form"),
        "{:?}",
        j.warnings
    );
    let j = run(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &[
            "subtype=normal",
            "format=rg8",
            "channels.green_convention=directx",
        ],
        &[],
    );
    assert!(
        j.warnings.iter().any(|w| w.code == Code::FmtBc5Normal),
        "{:?}",
        j.warnings
    );
}

/// Controller ruling (Task 6): every HDR format (BC6H, RGBA16F) pairs with tag n/a, both ways, and the message
/// names the format.
#[test]
fn rgba16f_and_tag_na_must_agree() {
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=hdr_sky", "format=rgba16f", "color.tag=unorm"],
        &[],
    );
    assert!(
        warning(&j, Code::CfgInvalid)
            .message
            .contains("RGBA16F has no _SRGB or UNORM form; set color.tag=n/a"),
        "{:?}",
        j.warnings
    );
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=hdr_sky", "format=rgba16f", "color.tag=n/a"],
        &[],
    );
    assert!(
        !j.warnings.iter().any(|w| w.code == Code::CfgInvalid),
        "{:?}",
        j.warnings
    );
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=diffuse", "format=rgba8", "color.tag=n/a"],
        &[],
    );
    assert!(
        warning(&j, Code::CfgInvalid).message.contains("(RGBA8)"),
        "{:?}",
        j.warnings
    );
}

/// Controller ruling (Task 6): RGBA16F is cs-only, an error even with --allow CFG-UNAVAILABLE.
#[test]
fn rgba16f_outside_cs_is_an_error() {
    let j = run(
        Target::Vanilla,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=glow", "format=rgba16f", "color.tag=n/a"],
        &[Code::CfgUnavailable],
    );
    assert_eq!(
        j.status,
        JobStatus::Error {
            codes: vec![Code::CfgUnavailable]
        },
        "{:?}",
        j.warnings
    );
    assert!(warning(&j, Code::CfgUnavailable)
        .message
        .starts_with("RGBA16F is usable only under Community Shaders"));
}

/// Controller ruling (Task 6): a packed map cannot be RGBA16F either (packed channels are 8-bit data).
#[test]
fn packed_maps_reject_rgba16f() {
    let j = run(
        Target::Cs,
        "textures/pbr/x_rmaos.png",
        Some("rmaos"),
        &["rmaos"],
        opaque(),
        &["subtype=rmaos", "format=rgba16f", "color.tag=n/a"],
        &[],
    );
    assert!(
        j.warnings.iter().any(|w| w.code == Code::CfgInvalid
            && w.message == "rmaos is a packed map; RGBA16F cannot store it, use bc7"),
        "{:?}",
        j.warnings
    );
}

/// Resolve `textures/a/x.png` (opaque RGBA8) under cs with the given `--set`s.
fn m6_job(sets_cli: &[&str]) -> ResolvedJob {
    run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        sets_cli,
        &[],
    )
}

fn cfg_invalid(j: &ResolvedJob) -> Vec<&str> {
    j.warnings
        .iter()
        .filter(|w| w.code == Code::CfgInvalid)
        .map(|w| w.message.as_str())
        .collect()
}

/// S-mips-2: tent, Mitchell and Kaiser on sRGB colour without alpha weighting.
#[test]
fn kaiser_on_srgb_diffuse_without_alpha_is_allowed() {
    for alpha in ["remove", "data"] {
        for f in ["tent", "mitchell", "kaiser"] {
            let (a, m) = (format!("alpha.policy={alpha}"), format!("mips.filter={f}"));
            let j = m6_job(&["subtype=diffuse", &a, &m]);
            assert!(cfg_invalid(&j).is_empty(), "{alpha} {f}: {:?}", j.warnings);
        }
    }
}

#[test]
fn filter_reasons_cite_no_spec() {
    let j = m6_job(&["subtype=normal", "file:**/x.png.mips.filter=tent"]);
    let msgs = cfg_invalid(&j);
    let reason = msgs
        .iter()
        .find(|m| m.starts_with("mips.filter = tent: ") && m.contains("sRGB colour only"))
        .expect("file-scoped Tent on a normal emits the detailed CFG-INVALID");
    assert!(!reason.contains('§'), "{reason}");
}

/// The two HDR filter reasons, read through the public `filter_allowed`, cite no spec either.
#[test]
fn hdr_filter_reasons_cite_no_spec() {
    let mut p = PresetRegistry::builtin()
        .unwrap()
        .base_profile(Target::Cs, Subtype::Glow);
    p.format = Format::Rgba16f;
    p.mips.filter = MipFilter::Mitchell;
    let non_tent = engine::filter::filter_allowed(&p).unwrap_err();
    assert!(
        non_tent.contains("HDR mips use box, tent or Kaiser"),
        "{non_tent}"
    );
    p.mips.filter = MipFilter::Tent;
    p.category = Category::Normal;
    let not_colour = engine::filter::filter_allowed(&p).unwrap_err();
    assert!(not_colour.contains("alpha weighting"), "{not_colour}");
    for r in [non_tent, not_colour] {
        assert!(!r.contains('§') && !r.contains("spec"), "{r}");
    }
}

/// No user-visible engine message names a DECISIONS note or a spec cite: the RGBA16F and BC6H outside-cs errors and the
/// two suffix-alias refusals.
#[test]
fn messages_cite_no_decision() {
    // Each case's own phrase first, so a case that never reaches its message fails rather than passing on another text;
    // the phrases span where the old cites sat ("[D#3]", "(DECISIONS S4)", "since Note AL").
    let mut texts = vec![];
    for (format, kept) in [
        (
            "rgba16f",
            "RGBA16F is usable only under Community Shaders; choose another format",
        ),
        (
            "bc6h_uf16",
            "BC6H is usable only under Community Shaders; choose another format",
        ),
    ] {
        let j = run(
            Target::Vanilla,
            "textures/a/x.png",
            None,
            &[],
            opaque(),
            &["subtype=glow", &format!("format={format}"), "color.tag=n/a"],
            &[Code::CfgUnavailable],
        );
        let m = warning(&j, Code::CfgUnavailable).message.clone();
        assert!(m.contains(kept), "{format}: {m}");
        texts.push(m);
    }
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    for (alias, kept) in [
        (
            "orm",
            "orm is a built-in packing input (AO, roughness, metallic)",
        ),
        ("detail", "is a detail map name"),
    ] {
        let e = PresetRegistry::builtin()
            .unwrap()
            .add_toml(&format!("{head}[suffix_aliases]\n{alias} = \"n\"\n"))
            .unwrap_err()
            .to_string();
        assert!(e.contains(kept), "{alias}: {e}");
        texts.push(e);
    }
    for t in &texts {
        assert!(
            !t.contains("DECISIONS") && !t.contains("Note ") && !t.contains("[D#"),
            "{t}"
        );
    }
}

#[test]
fn non_box_filters_are_cfg_invalid_outside_srgb_colour() {
    for st in [
        "normal",
        "pbr_normal",
        "msn",
        "flow",
        "rmaos",
        "generic_data",
        "height",
        "envmask",
    ] {
        for f in ["tent", "mitchell", "kaiser"] {
            let (s, m) = (
                format!("subtype={st}"),
                format!("file:**/x.png.mips.filter={f}"),
            );
            let j = m6_job(&[&s, &m]);
            let id = format!("mips.filter = {f}: ");
            assert!(
                cfg_invalid(&j)
                    .iter()
                    .any(|m| m.starts_with(&id) && m.contains("sRGB colour only")),
                "{st} {f}: {:?}",
                j.warnings
            );
        }
    }
}

/// Note NQ1: on alpha-weighted sRGB colour a file-scoped Mitchell is CFG-INVALID and Kaiser is allowed, like tent. The
/// Ready status of Kaiser is asserted only where its tent twin is Ready (a status the fixture cannot reach is not a
/// Kaiser verdict); else both must agree.
#[test]
fn alpha_weighted_colour_bars_mitchell_only() {
    for alpha in ["cutout", "blend", "cutout_blend"] {
        let a = format!("alpha.policy={alpha}");
        let job = |f: &str| {
            m6_job(&[
                "subtype=diffuse",
                &a,
                &format!("file:**/x.png.mips.filter={f}"),
            ])
        };
        let j = job("mitchell");
        assert!(
            cfg_invalid(&j)
                .iter()
                .any(|m| m.contains("Mitchell rings at cutout edges")),
            "{alpha} mitchell: {:?}",
            j.warnings
        );
        let tent = job("tent");

        let j = job("kaiser");
        assert!(
            cfg_invalid(&j).is_empty(),
            "{alpha} kaiser: {:?}",
            j.warnings
        );
        assert_eq!(j.profile.mips.filter, MipFilter::Kaiser, "{alpha}");
        if matches!(tent.status, JobStatus::Ready) {
            assert!(
                matches!(j.status, JobStatus::Ready),
                "{alpha}: {:?}",
                j.status
            );
        } else {
            assert_eq!(
                format!("{:?}", j.status),
                format!("{:?}", tent.status),
                "{alpha}"
            );
        }
    }
}

/// Note NQ1: HDR alpha-weighted colour stays box only; Kaiser and tent are both refused there.
#[test]
fn hdr_alpha_weighted_colour_stays_box_only() {
    for f in ["kaiser", "tent"] {
        let m = format!("file:**/x.png.mips.filter={f}");
        let j = m6_job(&[
            "subtype=diffuse",
            "format=rgba16f",
            "alpha.policy=cutout",
            &m,
        ]);
        assert!(
            cfg_invalid(&j)
                .iter()
                .any(|m| m.contains("without alpha weighting")),
            "{f}: {:?}",
            j.warnings
        );
    }
}

/// Note FM28: tent is allowed on alpha-weighted sRGB colour.
#[test]
fn tent_is_allowed_for_cutout_colour() {
    for alpha in ["cutout", "blend", "cutout_blend"] {
        let a = format!("alpha.policy={alpha}");
        let j = m6_job(&["subtype=diffuse", &a, "file:**/x.png.mips.filter=tent"]);
        assert!(cfg_invalid(&j).is_empty(), "{alpha}: {:?}", j.warnings);
        assert_eq!(j.profile.mips.filter, MipFilter::Tent, "{alpha}");
    }
}

/// S-mips-2 with F2/M9 and Note LZ2 (owner, 2026-11-28): an HDR format (`is_hdr()`, set explicitly so the source rule
/// does not pick BC7) on a colour or HDR sub-type without alpha weighting takes tent or Kaiser; every other non-box
/// case is CFG-INVALID. Catches Kaiser left barred on HDR, Mitchell let through, and alpha weighting, a non-colour
/// map or the cubemap let through.
#[test]
fn hdr_allows_tent_and_kaiser() {
    for fmt in ["bc6h_uf16", "rgba16f"] {
        for st in ["diffuse", "glow", "pbr_emissive", "hdr_sky"] {
            for alpha in ["remove", "data"] {
                for f in ["tent", "mitchell", "kaiser"] {
                    let (s, ff, a, m) = (
                        format!("subtype={st}"),
                        format!("format={fmt}"),
                        format!("alpha.policy={alpha}"),
                        format!("file:**/x.png.mips.filter={f}"),
                    );
                    let j = m6_job(&[&s, &ff, "color.tag=n/a", &a, &m]);
                    let bad = cfg_invalid(&j);
                    if f == "mitchell" {
                        assert!(
                            bad.iter().any(|m| m.starts_with("mips.filter = mitchell: ")
                                && m.contains("HDR mips use box, tent or Kaiser")),
                            "{fmt} {st} {alpha} {f}: {:?}",
                            j.warnings
                        );
                    } else {
                        assert!(bad.is_empty(), "{fmt} {st} {alpha} {f}: {:?}", j.warnings);
                    }
                }
            }
        }
    }
    // F2: alpha-weighted HDR colour keeps box (the weighted tent is for LDR colour, Note FM28).
    for alpha in ["cutout", "blend", "cutout_blend"] {
        for f in ["tent", "kaiser"] {
            let (a, m) = (
                format!("alpha.policy={alpha}"),
                format!("file:**/x.png.mips.filter={f}"),
            );
            let j = m6_job(&[
                "subtype=pbr_emissive",
                "format=rgba16f",
                "color.tag=n/a",
                &a,
                &m,
            ]);
            assert!(
                cfg_invalid(&j)
                    .iter()
                    .any(|m| m.contains("without alpha weighting")),
                "{alpha} {f}: {:?}",
                j.warnings
            );
        }
    }
    // F2: HDR-format normals and grayscale keep box (spec §5.5).
    for st in ["normal", "height", "envmask"] {
        for fmt in ["bc6h_uf16", "rgba16f"] {
            for f in ["tent", "kaiser"] {
                let (s, ff, m) = (
                    format!("subtype={st}"),
                    format!("format={fmt}"),
                    format!("file:**/x.png.mips.filter={f}"),
                );
                let j = m6_job(&[&s, &ff, "color.tag=n/a", &m]);
                let id = format!("mips.filter = {f}: ");
                assert!(
                    cfg_invalid(&j).iter().any(|m| m.starts_with(&id)
                        && m.contains("tent or Kaiser only on colour or HDR maps")),
                    "{st} {fmt} {f}: {:?}",
                    j.warnings
                );
            }
        }
    }
    // A cubemap builds its mips in direction space, with no tap tables: Kaiser is refused there. Checked on the
    // filter rule itself, since a cubemap job already gets a CFG-INVALID for its HDR output format.
    let mut cube = PresetRegistry::builtin()
        .unwrap()
        .base_profile(Target::Cs, Subtype::Cubemap);
    cube.format = Format::Bc6hUf16;
    cube.alpha.policy = AlphaPolicy::Remove;
    cube.mips.filter = MipFilter::Kaiser;
    let why = engine::filter::filter_allowed(&cube).unwrap_err();
    assert!(why.contains("cubemap"), "{why}");
    cube.mips.filter = MipFilter::Tent;
    assert_eq!(engine::filter::filter_allowed(&cube), Ok(()));
}

const FLOAT_RGBA: SourceInfo = SourceInfo {
    bit_depth: 32,
    channels: 4,
    has_alpha: true,
    is_float: true,
    stored_half: false,
    reread: false,
};

/// A float source's facts with R, G, B maxima `rgb` and alpha maximum `a` (every minimum 0); no image exists, so the
/// range rule can only read `Analysis`.
fn peaks(rgb: [f32; 3], a: f32) -> engine::analyse::Analysis {
    let mut an = analyse(&Rgba32F::new(8, 8, [0.5, 0.5, 0.5, 1.0]), &FLOAT_RGBA);
    for (c, m) in rgb.into_iter().chain([a]).enumerate() {
        an.channels[c].min = 0.0;
        an.channels[c].max = m;
    }
    an
}

/// A profile with the source of every field, as `layered_profile` returns it.
type Layered = (Profile, std::collections::BTreeMap<String, Provenance>);

/// `textures/a/x.png` under cs with the given `--set`s and facts: `resolve_file`'s job, and what the public
/// `layered_profile` and `layered_profile_placeholder` give for the job's sub-type.
fn range_job(a: &engine::analyse::Analysis, sets_cli: &[&str]) -> (ResolvedJob, Layered, Layered) {
    let reg = PresetRegistry::builtin().unwrap();
    let overrides: Vec<_> = sets_cli.iter().map(|s| parse_set(s).unwrap()).collect();
    let allow = BTreeSet::new();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: default_preset_for(Target::Cs),
        user_config: None,
        project_config: None,
        overrides: &overrides,
        accept: AcceptSuggestions::High,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let f = InputFile {
        path: "x.png".into(),
        rel: "x.png".into(),
        game_path: "textures/a/x.png".into(),
        output: PathBuf::from("x.dds"),
        kind: InputKind::Image,
        real_rel: None,
    };
    let set = TextureSet {
        key: "k".into(),
        members: vec![0],
        suffixes: BTreeSet::new(),
        shared_skin: false,
        shares: vec![],
    };
    let facts = FileFacts {
        input: &f,
        suffix: None,
        alias: None,
        set: &set,
        analysis: a,
        info: &FLOAT_RGBA,
    };
    let j = resolve_file(&ctx, &facts);
    let layered = layered_profile(&ctx, &facts, j.profile.subtype).unwrap();
    let placeholder = layered_profile_placeholder(&ctx, &facts, j.profile.subtype).unwrap();
    (j, layered, placeholder)
}

const GLOW_BC6H: [&str; 4] = [
    "subtype=glow",
    "format=bc6h_uf16",
    "color.tag=n/a",
    "file:**/x.png.mips.filter=kaiser",
];

fn range_notes(j: &ResolvedJob) -> Vec<&engine::codes::Warning> {
    j.warnings
        .iter()
        .filter(|w| w.code == Code::CfgFilterRange)
        .collect()
}

/// Owner request (2026-11-28, Note LZ2): Kaiser on an HDR format when every RGB value of the source is within [0, 1],
/// 1 itself included. Catches a strict `< 1` bound (peak exactly 1.0 would fall back) and Kaiser left barred on HDR.
#[test]
fn kaiser_range_keeps_kaiser_within_0_to_1() {
    for peak in [0.9f32, 1.0] {
        let sets = [&GLOW_BC6H[..], &["alpha.policy=remove"]].concat();
        let (j, _, _) = range_job(&peaks([peak, 0.5, 0.25], 1.0), &sets);
        assert_eq!(j.profile.mips.filter, MipFilter::Kaiser, "{peak}");
        assert!(range_notes(&j).is_empty(), "{peak}: {:?}", j.warnings);
        assert!(cfg_invalid(&j).is_empty(), "{peak}: {:?}", j.warnings);
    }
}

/// Above 1 the job falls back to tent with one CFG-FILTER-RANGE Info (hand values: 1.5 to 3 significant digits is
/// "1.5"). Catches a rule that keeps Kaiser and clamps or scans instead, and a missing or doubled note.
#[test]
fn kaiser_range_falls_back_to_tent_above_1() {
    let sets = [&GLOW_BC6H[..], &["alpha.policy=remove"]].concat();
    let (j, _, _) = range_job(&peaks([0.5, 1.5, 0.25], 1.0), &sets);
    assert_eq!(j.profile.mips.filter, MipFilter::Tent);
    assert_eq!(j.provenance["mips.filter"], Provenance::Fallback);
    let notes = range_notes(&j);
    assert_eq!(notes.len(), 1, "{:?}", j.warnings);
    assert_eq!(notes[0].severity, engine::codes::Severity::Info);
    assert_eq!(
        notes[0].message,
        "Kaiser needs values within 0-1; this image peaks at 1.5; used tent"
    );
    assert_eq!(
        notes[0].data,
        serde_json::json!({"filter": "kaiser", "used": "tent", "peak": 1.5})
    );
    assert!(cfg_invalid(&j).is_empty(), "{:?}", j.warnings);
    assert!(matches!(j.status, JobStatus::Ready), "{:?}", j.status);
}

/// The rule is in the shared profile path: the public `layered_profile` agrees with `resolve_file` (which resolves
/// through `resolve_decided`) at both peaks, and the packed placeholder (no image yet) keeps Kaiser. Catches the rule
/// placed in `resolve_decided` only, and one run on a placeholder analysis.
#[test]
fn kaiser_range_agrees_across_the_public_entry_points() {
    let sets = [&GLOW_BC6H[..], &["alpha.policy=remove"]].concat();
    for (peak, want) in [(1.5f32, MipFilter::Tent), (0.9, MipFilter::Kaiser)] {
        let (j, (lp, lprov), (pp, _)) = range_job(&peaks([peak, 0.5, 0.25], 1.0), &sets);
        assert_eq!(lp.mips.filter, want, "{peak}");
        assert_eq!(lp, j.profile, "{peak}");
        if want == MipFilter::Tent {
            assert_eq!(lprov["mips.filter"], Provenance::Fallback);
            assert_eq!(
                pp.mips.filter,
                MipFilter::Kaiser,
                "the placeholder keeps Kaiser"
            );
        }
    }
}

/// A non-finite R sample puts the image out of range whatever the finite maxima. Catches non-finite samples missed
/// (the finite maxima alone are 0.5).
#[test]
fn kaiser_range_counts_a_non_finite_sample_as_out_of_range() {
    let mut a = peaks([0.5, 0.5, 0.5], 1.0);
    a.nonfinite[0] = 1;
    let sets = [&GLOW_BC6H[..], &["alpha.policy=remove"]].concat();
    let (j, _, _) = range_job(&a, &sets);
    assert_eq!(j.profile.mips.filter, MipFilter::Tent);
    let notes = range_notes(&j);
    assert_eq!(notes.len(), 1, "{:?}", j.warnings);
    assert_eq!(
        notes[0].message,
        "Kaiser needs values within 0-1; this image peaks at a non-finite value; used tent"
    );
    assert_eq!(notes[0].data["peak"], "non-finite");
}

/// The peak per output lane of `channels.swizzle` (RGB maxima 0.8, alpha 1.2): a fourth lane never feeds RGB, a kept
/// alpha does, a removed one is 1 before the swizzle, and a channel no lane reads does not count. Catches an alpha
/// lane counted when it feeds no RGB lane or was replaced by 1, and the plain R, G, B maximum used under a swizzle.
#[test]
fn kaiser_range_follows_the_swizzle_lanes() {
    for (swizzle, alpha, rgb, want, peak) in [
        ("rgba", "data", [0.8f32, 0.8, 0.8], MipFilter::Kaiser, None),
        ("argb", "data", [0.8, 0.8, 0.8], MipFilter::Tent, Some(1.2)),
        ("argb", "remove", [0.8, 0.8, 0.8], MipFilter::Kaiser, None),
        ("rrr1", "remove", [0.8, 3.0, 0.8], MipFilter::Kaiser, None),
    ] {
        let (s, a) = (
            format!("channels.swizzle={swizzle}"),
            format!("alpha.policy={alpha}"),
        );
        let sets = [&GLOW_BC6H[..], &[&s, &a]].concat();
        let (j, _, _) = range_job(&peaks(rgb, 1.2), &sets);
        assert_eq!(
            j.profile.mips.filter, want,
            "{swizzle} {alpha}: {:?}",
            j.warnings
        );
        assert!(
            cfg_invalid(&j).is_empty(),
            "{swizzle} {alpha}: {:?}",
            j.warnings
        );
        let notes = range_notes(&j);
        match peak {
            Some(p) => {
                assert_eq!(notes.len(), 1, "{swizzle} {alpha}: {:?}", j.warnings);
                assert_eq!(notes[0].data["peak"], p, "{swizzle} {alpha}");
            }
            None => assert!(notes.is_empty(), "{swizzle} {alpha}: {:?}", j.warnings),
        }
    }
}

/// An EXR with alpha read straight is judged by its stored maxima, not the un-premultiplied ones Analyse saw.
/// Catches the un-premultiplied maxima used for a straight-alpha conversion.
#[test]
fn kaiser_range_reads_the_exr_straight_maxima_when_set() {
    let mut a = peaks([1.5, 0.4, 0.2], 1.0);
    a.exr_stored = Some(engine::analyse::ExrStoredStats {
        min: [0.0; 3],
        max: [0.75, 0.2, 0.1],
        differing_pairs: 0,
        nonfinite: [0; 3],
    });
    for (straight, want) in [("true", MipFilter::Kaiser), ("false", MipFilter::Tent)] {
        let s = format!("alpha.exr_straight={straight}");
        let sets = [&GLOW_BC6H[..], &["alpha.policy=remove", &s]].concat();
        let (j, _, _) = range_job(&a, &sets);
        assert_eq!(j.profile.mips.filter, want, "{straight}: {:?}", j.warnings);
        let notes = range_notes(&j);
        if want == MipFilter::Tent {
            assert_eq!(notes.len(), 1, "{:?}", j.warnings);
            assert_eq!(notes[0].data["peak"], 1.5);
        } else {
            assert!(notes.is_empty(), "{:?}", j.warnings);
        }
    }
}

/// The rule is for HDR formats only: a float source peaking at 1.5 keeps Kaiser on sRGB BC7. Catches the rule leaking
/// onto sRGB outputs.
#[test]
fn kaiser_range_leaves_srgb_outputs_alone() {
    let (j, _, _) = range_job(
        &peaks([1.5, 0.5, 0.5], 1.0),
        &[
            "subtype=diffuse",
            "format=bc7",
            "alpha.policy=remove",
            "file:**/x.png.mips.filter=kaiser",
        ],
    );
    assert_eq!(j.profile.mips.filter, MipFilter::Kaiser);
    assert!(range_notes(&j).is_empty(), "{:?}", j.warnings);
}

/// Note LZ2 amends S-mips-13 for HDR colour: an unscoped Kaiser on `hdr_sky` BC6H is no longer barred, so it is not
/// dropped to box with CFG-FILTER-IGNORED; above 1 the range rule gives tent with CFG-FILTER-RANGE. Catches the old
/// box fallback and the range rule skipped for an unscoped filter.
#[test]
fn kaiser_range_applies_to_an_unscoped_kaiser_on_hdr() {
    let (j, _, _) = range_job(
        &peaks([4.0, 2.0, 0.25], 1.0),
        &[
            "subtype=hdr_sky",
            "format=bc6h_uf16",
            "color.tag=n/a",
            "alpha.policy=remove",
            "mips.filter=kaiser",
        ],
    );
    assert_eq!(j.profile.mips.filter, MipFilter::Tent, "{:?}", j.warnings);
    assert_eq!(range_notes(&j).len(), 1, "{:?}", j.warnings);
    assert!(
        !codes(&j).contains(&Code::CfgFilterIgnored),
        "{:?}",
        j.warnings
    );
    assert_eq!(range_notes(&j)[0].data["peak"], 4.0);
}

#[test]
fn linear_content_colour_keeps_box() {
    let j = m6_job(&[
        "subtype=diffuse",
        "color.content=linear",
        "file:**/x.png.mips.filter=kaiser",
    ]);
    assert!(
        cfg_invalid(&j)
            .iter()
            .any(|m| m.starts_with("mips.filter = kaiser: ")),
        "{:?}",
        j.warnings
    );
}

/// S-mips-13 (owner, 2026-10-11): an unscoped non-box filter the texture cannot use resolves box, with a
/// CFG-FILTER-IGNORED Info naming the file; set at sub-type or file scope it stays CFG-INVALID.
#[test]
fn unscoped_filter_falls_back_to_box() {
    let j = m6_job(&["subtype=normal", "mips.filter=kaiser"]);
    assert!(cfg_invalid(&j).is_empty(), "{:?}", j.warnings);
    assert_eq!(j.profile.mips.filter, MipFilter::Box);
    assert_eq!(j.provenance["mips.filter"], Provenance::Fallback);
    let w = warning(&j, Code::CfgFilterIgnored);
    assert_eq!(w.severity, engine::codes::Severity::Info);
    assert_eq!(
        w.message,
        "mips.filter = kaiser only affects colour maps; x.png uses box"
    );
    assert!(matches!(j.status, JobStatus::Ready), "{:?}", j.status);
    // A colour map that cannot take it says why.
    let j = m6_job(&[
        "subtype=diffuse",
        "alpha.policy=cutout",
        "mips.filter=mitchell",
    ]);
    assert_eq!(j.profile.mips.filter, MipFilter::Box);
    assert!(
        warning(&j, Code::CfgFilterIgnored).message.ends_with(
            "uses box: alpha-tested and blended colour takes box, tent or Kaiser; Mitchell rings at cutout edges"
        ),
        "{:?}",
        j.warnings
    );
    // An allowed filter is kept, with no notice.
    let j = m6_job(&[
        "subtype=diffuse",
        "alpha.policy=remove",
        "mips.filter=kaiser",
    ]);
    assert_eq!(j.profile.mips.filter, MipFilter::Kaiser);
    assert!(
        !codes(&j).contains(&Code::CfgFilterIgnored),
        "{:?}",
        j.warnings
    );
    // Scoped: sub-type `--set`, and a file-scoped one over an unscoped one.
    for sets in [
        &["subtype=normal", "subtype:normal.mips.filter=kaiser"][..],
        &[
            "subtype=normal",
            "mips.filter=tent",
            "file:**/x.png.mips.filter=kaiser",
        ][..],
    ] {
        let j = m6_job(sets);
        assert_eq!(j.profile.mips.filter, MipFilter::Kaiser, "{sets:?}");
        assert!(!cfg_invalid(&j).is_empty(), "{sets:?}: {:?}", j.warnings);
        assert!(!codes(&j).contains(&Code::CfgFilterIgnored), "{sets:?}");
    }
}

/// Notes FM28, NQ1: an unscoped Kaiser on alpha-weighted colour is kept, not a fallback and with no notice; an unscoped
/// Mitchell falls back to box with the notice; an unscoped tent is kept silently.
#[test]
fn an_unscoped_kaiser_on_alpha_weighted_colour_is_kept() {
    for alpha in ["cutout", "blend", "cutout_blend"] {
        let a = format!("alpha.policy={alpha}");
        let k = m6_job(&["subtype=diffuse", &a, "mips.filter=kaiser"]);
        assert_eq!(k.profile.mips.filter, MipFilter::Kaiser, "{alpha}");
        assert_ne!(k.provenance["mips.filter"], Provenance::Fallback, "{alpha}");
        assert!(
            !codes(&k).contains(&Code::CfgFilterIgnored),
            "{alpha}: {:?}",
            k.warnings
        );
    }
    let m = m6_job(&[
        "subtype=diffuse",
        "alpha.policy=cutout",
        "mips.filter=mitchell",
    ]);
    assert_eq!(m.profile.mips.filter, MipFilter::Box);
    assert!(
        codes(&m).contains(&Code::CfgFilterIgnored),
        "{:?}",
        m.warnings
    );
    let t = m6_job(&["subtype=diffuse", "alpha.policy=cutout", "mips.filter=tent"]);
    assert_eq!(t.profile.mips.filter, MipFilter::Tent);
    assert!(
        !codes(&t).contains(&Code::CfgFilterIgnored),
        "{:?}",
        t.warnings
    );
}

/// Scope is per field: an unrelated sub-type-scoped `--set` does not scope the unscoped filter, and an unrelated
/// unscoped `--set` does not unscope a scoped one; a later scoped `box` overrides the unscoped filter silently.
#[test]
fn filter_scope_is_per_field() {
    let j = m6_job(&[
        "subtype=normal",
        "mips.filter=kaiser",
        "subtype:normal.mips.normal_base=keep",
    ]);
    assert!(cfg_invalid(&j).is_empty(), "{:?}", j.warnings);
    assert_eq!(j.profile.mips.filter, MipFilter::Box);
    assert!(
        codes(&j).contains(&Code::CfgFilterIgnored),
        "{:?}",
        j.warnings
    );
    let j = m6_job(&[
        "subtype=normal",
        "subtype:normal.mips.filter=kaiser",
        "mips.normal_base=keep",
    ]);
    assert!(!cfg_invalid(&j).is_empty(), "{:?}", j.warnings);
    let j = m6_job(&[
        "subtype=normal",
        "mips.filter=kaiser",
        "subtype:normal.mips.filter=box",
    ]);
    assert_eq!(j.profile.mips.filter, MipFilter::Box);
    assert!(cfg_invalid(&j).is_empty(), "{:?}", j.warnings);
    assert!(
        !codes(&j).contains(&Code::CfgFilterIgnored),
        "{:?}",
        j.warnings
    );
}

/// Note FM29: an NPOT texture with mips is written at its power-of-two size: DIM-RESIZED (Info) with the sizes in its
/// data, no DIM-NPOT. With `mips.levels = "none"` it keeps its size and DIM-NPOT is a warning.
#[test]
fn npot_with_mips_is_resized_and_without_mips_is_a_dim_npot_warning() {
    let img = || Rgba32F::new(48, 40, [0.5, 0.5, 0.5, 1.0]);
    let diffuse = |sets: &[&str]| run(Target::Cs, "textures/a/x.png", None, &[], img(), sets, &[]);
    let j = diffuse(&["subtype=diffuse"]);
    assert!(!codes(&j).contains(&Code::DimNpot), "{:?}", j.warnings);
    let w = warning(&j, Code::DimResized);
    assert_eq!(w.severity, engine::codes::Severity::Info);
    assert_eq!(w.data["from"], serde_json::json!([48, 40]));
    assert_eq!(w.data["to"], serde_json::json!([32, 16]));
    assert_eq!(w.message, "48x40 → 32x16");
    let j = diffuse(&["subtype=diffuse", "mips.levels=none"]);
    assert_eq!(
        warning(&j, Code::DimNpot).severity,
        engine::codes::Severity::Warning
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert!(!codes(&j).contains(&Code::DimResized), "{:?}", j.warnings);
}

/// Note FM29: a `resize_floor` of 0 or above 16384 is CFG-INVALID, naming the key; 1 and 300 are accepted.
#[test]
fn a_resize_floor_out_of_range_is_cfg_invalid() {
    let job = |floor: &str| {
        let set = format!("resize_floor={floor}");
        run(
            Target::Cs,
            "textures/a/x.png",
            None,
            &[],
            Rgba32F::new(64, 64, [0.5, 0.5, 0.5, 1.0]),
            &["subtype=diffuse", "resize=half", &set],
            &[],
        )
    };
    for bad in ["0", "16385"] {
        let j = job(bad);
        assert_eq!(
            warning(&j, Code::CfgInvalid).message,
            format!("resize_floor {bad} outside 1..=16384")
        );
    }
    for ok in ["1", "300"] {
        assert!(!codes(&job(ok)).contains(&Code::CfgInvalid), "{ok}");
    }
}

/// S-mips-7: a power-of-two input is not resized, so it reports nothing.
#[test]
fn a_power_of_two_input_reports_no_resize() {
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        Rgba32F::new(64, 32, [0.5, 0.5, 0.5, 1.0]),
        &["subtype=diffuse", "resize=half"],
        &[],
    );
    assert!(!codes(&j).contains(&Code::DimResized), "{:?}", j.warnings);
    assert!(!codes(&j).contains(&Code::DimNpot), "{:?}", j.warnings);
}

#[test]
fn flow_small_tests_the_resized_size() {
    let j = run(
        Target::Cs,
        "textures/a/x_flow.png",
        Some("flow"),
        &["flow"],
        Rgba32F::new(40, 40, [0.5, 0.5, 0.5, 1.0]),
        &[],
        &[],
    );
    assert!(codes(&j).contains(&Code::DimFlowSmall), "{:?}", j.warnings);
    assert!(codes(&j).contains(&Code::DimResized), "{:?}", j.warnings);
}

fn project_rules(rules: &str) -> ConfigFile {
    ConfigFile::parse(rules, "sdc.toml").unwrap()
}

/// Carried fix 3 (Note T10): a rule's sub-type then a `--set` sub-type — the rule's overrides no longer apply.
#[test]
fn a_set_subtype_drops_the_overrides_of_a_rule_that_named_another_subtype() {
    let reg = PresetRegistry::builtin().unwrap();
    let project = project_rules(
        "[[rules]]\nmatch = { glob = \"**/r/*.png\" }\nsubtype = \"height\"\noverrides = { alpha = { threshold = 31 } }\n",
    );
    let j = run_with(&reg, "cs-quality", Some(&project), "r/x.png", None, &[]);
    assert_eq!(j.profile.subtype, Subtype::Height);
    assert_eq!(j.profile.alpha.threshold, 31);
    let j = run_with(
        &reg,
        "cs-quality",
        Some(&project),
        "r/x.png",
        None,
        &["subtype=diffuse"],
    );
    assert_eq!(j.profile.subtype, Subtype::Diffuse);
    assert_eq!(j.profile.alpha.threshold, 127);
    assert!(!matches!(
        j.provenance.get("alpha.threshold"),
        Some(Provenance::Rule(_))
    ));
}

/// Carried fix 3: a `--set` sub-type then a rule for the new sub-type — that rule applies, by `subtype` or by
/// `match.subtypes`; the first rule of a source that names another sub-type is skipped for the next one.
#[test]
fn a_rule_for_the_new_subtype_applies_after_a_set_subtype() {
    let reg = PresetRegistry::builtin().unwrap();
    let project = project_rules(concat!(
        "[[rules]]\nmatch = { glob = \"**/r/*.png\" }\nsubtype = \"height\"\noverrides = { alpha = { threshold = 31 } }\n",
        "[[rules]]\nmatch = { glob = \"**/r/*.png\", subtypes = [\"diffuse\"] }\noverrides = { alpha = { threshold = 32 } }\n",
    ));
    let j = run_with(
        &reg,
        "cs-quality",
        Some(&project),
        "r/x.png",
        None,
        &["subtype=diffuse"],
    );
    assert_eq!(j.profile.alpha.threshold, 32);
    assert_eq!(
        j.provenance["alpha.threshold"].to_string(),
        "rule:project#1"
    );
    // A rule that names sub-types in `match` never decides one.
    let only = project_rules("[[rules]]\nmatch = { glob = \"**/r/*.png\", subtypes = [\"diffuse\"] }\nsubtype = \"height\"\n");
    let j = run_with(&reg, "cs-quality", Some(&only), "r/x.png", None, &[]);
    assert_ne!(j.provenance["subtype"].to_string(), "rule:project#0");
}

/// Carried fix 4 (Note T10): an explicit flip_green that contradicts green_convention is kept and warned.
#[test]
fn an_explicit_flip_green_against_the_convention_warns_and_wins() {
    let n = |sets: &[&str]| {
        run(
            Target::Cs,
            "textures/a/x_n.png",
            Some("n"),
            &["n"],
            opaque(),
            sets,
            &[],
        )
    };
    let j = n(&[
        "channels.green_convention=opengl",
        "channels.flip_green=false",
    ]);
    assert!(!j.profile.channels.flip_green);
    assert!(
        codes(&j).contains(&Code::CfgGreenConflict),
        "{:?}",
        j.warnings
    );
    let w = j
        .warnings
        .iter()
        .find(|w| w.code == Code::CfgGreenConflict)
        .unwrap();
    assert_eq!(
        w.data,
        serde_json::json!({"flip_green": false, "convention": "opengl"})
    );
    let j = n(&[
        "channels.green_convention=directx",
        "channels.flip_green=true",
    ]);
    assert!(j.profile.channels.flip_green);
    assert!(codes(&j).contains(&Code::CfgGreenConflict));
    // Agreeing values and the convention alone raise nothing.
    for sets in [
        &["channels.green_convention=opengl"][..],
        &[
            "channels.green_convention=opengl",
            "channels.flip_green=true",
        ],
        &["channels.green_convention=directx"],
    ] {
        let j = n(sets);
        assert!(!codes(&j).contains(&Code::CfgGreenConflict), "{sets:?}");
        // Note RJ18: a flip that agrees is still told from one the convention brought.
        assert_eq!(j.flip_green_forced, sets.len() == 2, "{sets:?}");
    }
    assert!(
        n(&["channels.green_convention=opengl"])
            .profile
            .channels
            .flip_green
    );
}

/// An `_e` cubemap source (cubemap support v1), resolved with `sets_cli`.
fn cube(sets_cli: &[&str]) -> ResolvedJob {
    run(
        Target::Cs,
        "textures/a/x_e.png",
        Some("e"),
        &["e"],
        Rgba32F::new(64, 64, [0.5, 0.4, 0.3, 1.0]),
        sets_cli,
        &[],
    )
}

#[test]
fn non_cube_subtypes_ignore_cubemap_keys() {
    let diffuse = |sets: &[&str]| {
        run(
            Target::Cs,
            "textures/a/x.png",
            None,
            &[],
            Rgba32F::new(64, 64, [0.5, 0.4, 0.3, 1.0]),
            sets,
            &[],
        )
    };
    let plain = diffuse(&[]);
    let set = diffuse(&["cubemap.blur=0.5"]);
    assert_eq!(set.profile.subtype, Subtype::Diffuse);
    assert!(set.profile.cubemap.is_default());
    assert!(!set.provenance.keys().any(|k| k.starts_with("cubemap.")));
    assert_eq!(
        engine::manifest::profile_sha256(&set.profile).unwrap(),
        engine::manifest::profile_sha256(&plain.profile).unwrap()
    );
}

#[test]
fn styles_fill_unset_keys_only() {
    let j = cube(&["cubemap.style=room"]);
    assert_eq!(j.profile.subtype, Subtype::Cubemap);
    assert_eq!(j.profile.cubemap.face_size, Some(128));
    assert_eq!(j.profile.format, Format::Bc1);
    assert_eq!(j.profile.cubemap.blur, Some(0.35));
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);

    let j = cube(&["cubemap.style=room", "format=bc7"]);
    assert_eq!(j.profile.format, Format::Bc7);
    assert_eq!(j.profile.cubemap.face_size, Some(128));

    let j = cube(&["cubemap.style=vanilla_metal", "cubemap.face_size=64"]);
    assert_eq!(j.profile.cubemap.face_size, Some(64));
    assert_eq!(j.profile.cubemap.saturation, 0.8);
}

#[test]
fn cubemap_srgb_tag_is_invalid() {
    assert_eq!(cube(&[]).profile.color.tag, ColorTag::Unorm);
    let j = cube(&["color.tag=srgb"]);
    assert!(codes(&j).contains(&Code::CfgInvalid), "{:?}", j.warnings);
}

#[test]
fn mips_none_on_a_cube_warns() {
    assert!(!codes(&cube(&[])).contains(&Code::CubeNoMips));
    let j = cube(&["mips.levels=none"]);
    assert!(codes(&j).contains(&Code::CubeNoMips), "{:?}", j.warnings);
}

#[test]
fn out_of_range_cube_keys_are_invalid() {
    assert!(!codes(&cube(&[])).contains(&Code::CfgInvalid));
    for set in [
        "cubemap.face_size=100",
        "cubemap.face_rotate=[45, 0, 0, 0, 0, 0]",
        "cubemap.blur=1.5",
        "cubemap.midtones=0",
        "cubemap.exposure=11",
        "cubemap.saturation=2.5",
        "cubemap.highlight_clamp=0.5",
        "cubemap.yaw=400",
    ] {
        let j = cube(&[set]);
        assert!(
            codes(&j).contains(&Code::CfgInvalid),
            "{set}: {:?}",
            j.warnings
        );
    }
    // A NaN never gets that far: --set refuses it (and the range check would too).
    assert!(parse_set("cubemap.yaw=nan").is_err());
}

/// An `_e` source of `w` x `h` with the given source facts, resolved as a cubemap; `tweak` edits the analysis.
fn cube_src(
    size: (u32, u32),
    info: SourceInfo,
    tweak: impl FnOnce(&mut engine::analyse::Analysis),
    sets_cli: &[&str],
) -> ResolvedJob {
    cube_src_named("x_e.png", size, info, tweak, sets_cli)
}

fn cube_src_named(
    name: &str,
    (w, h): (u32, u32),
    info: SourceInfo,
    tweak: impl FnOnce(&mut engine::analyse::Analysis),
    sets_cli: &[&str],
) -> ResolvedJob {
    let reg = PresetRegistry::builtin().unwrap();
    let overrides: Vec<_> = sets_cli.iter().map(|s| parse_set(s).unwrap()).collect();
    let allow = BTreeSet::new();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: default_preset_for(Target::Cs),
        user_config: None,
        project_config: None,
        overrides: &overrides,
        accept: AcceptSuggestions::High,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let f = InputFile {
        path: name.into(),
        rel: name.into(),
        game_path: format!("textures/a/{name}"),
        output: PathBuf::from(name).with_extension("dds"),
        kind: InputKind::Image,
        real_rel: None,
    };
    let set = TextureSet {
        key: "k".into(),
        members: vec![0],
        suffixes: BTreeSet::from(["e".to_string()]),
        shared_skin: false,
        shares: vec![],
    };
    let mut a = analyse(&Rgba32F::new(w, h, [0.5, 0.4, 0.3, 1.0]), &info);
    tweak(&mut a);
    resolve_file(
        &ctx,
        &FileFacts {
            input: &f,
            suffix: Some("e"),
            alias: None,
            set: &set,
            analysis: &a,
            info: &info,
        },
    )
}

fn cube_dims(size: (u32, u32), sets_cli: &[&str]) -> ResolvedJob {
    cube_src(size, RGBA8, |_| {}, sets_cli)
}

#[test]
fn tiny_cube_is_dim_small() {
    let j = cube_dims((48, 8), &["cubemap.face_size=2"]);
    assert!(codes(&j).contains(&Code::DimSmall), "{:?}", j.warnings);
    assert!(codes(&j).contains(&Code::CfgInvalid));
    let j = cube_dims((24, 4), &[]);
    assert!(!codes(&j).contains(&Code::DimSmall), "{:?}", j.warnings);
}

#[test]
fn cube_source_dims_are_not_npot() {
    let j = cube_dims((1024, 768), &[]);
    assert!(!codes(&j).contains(&Code::DimNpot), "{:?}", j.warnings);
    let j = cube_dims((600, 450), &[]);
    let w = warning(&j, Code::DimResized);
    assert!(w.message.contains("face 150 → 128"), "{}", w.message);
    assert!(!codes(&j).contains(&Code::DimNpot));
    let j = cube_dims((512, 512), &[]);
    assert!(
        !codes(&j)
            .iter()
            .any(|c| matches!(c, Code::DimNpot | Code::DimSmall | Code::DimResized)),
        "{:?}",
        j.warnings
    );
}

#[test]
fn hdr_cube_source_without_clamp_warns() {
    let float = SourceInfo {
        bit_depth: 32,
        channels: 4,
        has_alpha: true,
        is_float: true,
        stored_half: false,
        reread: false,
    };
    let hot = |a: &mut engine::analyse::Analysis| a.peak_luminance = 40.0;
    let j = cube_src((1024, 768), float, hot, &[]);
    let w = warning(&j, Code::LossClampHdr);
    assert!(
        w.message.contains("cubemap.highlight_clamp"),
        "{}",
        w.message
    );
    let j = cube_src((1024, 768), float, hot, &["cubemap.highlight_clamp=4"]);
    assert!(!codes(&j).contains(&Code::LossClampHdr), "{:?}", j.warnings);
    let j = cube_dims((1024, 768), &[]);
    assert!(!codes(&j).contains(&Code::LossClampHdr));
}

/// DECISIONS DS7: a cube DDS is a cubemap; an explicit other sub-type is CFG-INVALID.
#[test]
fn cube_dds_is_decided_as_a_cubemap() {
    let cube_dds = |a: &mut engine::analyse::Analysis| a.dds_cube = true;
    let j = cube_src((48, 8), RGBA8, cube_dds, &[]);
    assert_eq!(j.profile.subtype, Subtype::Cubemap);
    assert!(!codes(&j).contains(&Code::DimNpot), "{:?}", j.warnings);
    // A cube DDS is always its six faces side by side: a face tag in the name does not make it six files, and an
    // explicit other layout is refused.
    let j = cube_src_named("foo_px.dds", (48, 8), RGBA8, cube_dds, &["subtype=cubemap"]);
    assert!(!codes(&j).contains(&Code::CfgInvalid), "{:?}", j.warnings);
    assert!(!codes(&j).contains(&Code::DimSmall));
    let j = cube_src((48, 8), RGBA8, cube_dds, &["cubemap.layout=hcross"]);
    assert!(
        j.warnings
            .iter()
            .any(|w| w.code == Code::CfgInvalid && w.message.contains("remove cubemap.layout")),
        "{:?}",
        j.warnings
    );
    let j = cube_src((48, 8), RGBA8, cube_dds, &["cubemap.layout=hstrip"]);
    assert!(!codes(&j).contains(&Code::CfgInvalid), "{:?}", j.warnings);
    let j = cube_src((48, 8), RGBA8, cube_dds, &["subtype=diffuse"]);
    assert_eq!(j.profile.subtype, Subtype::Diffuse);
    assert!(
        j.warnings
            .iter()
            .any(|w| w.code == Code::CfgInvalid && w.message.contains("cube DDS")),
        "{:?}",
        j.warnings
    );
}

/// A pin (passes on the old code too): only a style sets `cubemap.blur`, and the vanilla_metal 0.6 stays.
#[test]
fn a_layout_sets_no_blur_default() {
    assert_eq!(cube(&[]).profile.cubemap.blur, None);
    assert_eq!(
        cube(&["cubemap.style=vanilla_metal"]).profile.cubemap.blur,
        Some(0.6)
    );
}

/// Note FM36: R and B flat, G and A not (alpha ramps too), so R is a bad pick and G is the first channel to suggest.
fn green_data() -> Rgba32F {
    let mut img = Rgba32F::new(64, 64, [0.5, 0.0, 0.5, 1.0]);
    for (i, px) in img.px.iter_mut().enumerate() {
        px[1] = (i % 64) as f32 / 63.0;
        px[3] = (i / 64) as f32 / 63.0;
    }
    img
}

fn height_with(pick: Option<&str>, img: Rgba32F, info: &SourceInfo) -> ResolvedJob {
    let pick = pick.map(|p| format!("channels.grayscale_source={p}"));
    let mut sets = vec!["subtype=height"];
    sets.extend(pick.as_deref());
    run_info(
        Target::Cs,
        "textures/a/x_p.png",
        Some("p"),
        &["p"],
        img,
        info,
        &sets,
        &[],
    )
}

#[test]
fn chan_not_gray_names_the_pick_and_suggests_a_channel() {
    let text = |pick| {
        let j = height_with(pick, green_data(), &RGBA8);
        warning(&j, Code::ChanNotGray).message.clone()
    };
    // The default pick R is flat while G varies.
    let m = text(None);
    assert!(
        m.contains("keeping R") && m.contains("R is flat and G varies"),
        "{m}"
    );
    assert!(m.contains(r#"channels.grayscale_source = "g""#), "{m}");
    // B is flat too, and the first varying channel is still G.
    let m = text(Some("b"));
    assert!(
        m.contains("B is flat; keeping it") && m.contains("G varies"),
        "{m}"
    );
    assert!(m.contains(r#"channels.grayscale_source = "g""#), "{m}");
    let m = text(Some("luma"));
    assert!(m.contains("keeping luma") && !m.contains("flat"), "{m}");
}

/// An explicit G, B or A pick whose channel varies is the user's data, so no `CHAN-NOT-GRAY` (Note FM36).
#[test]
fn an_explicit_pick_on_a_varying_channel_is_not_warned() {
    for pick in ["g", "a"] {
        let j = height_with(Some(pick), green_data(), &RGBA8);
        assert!(
            !codes(&j).contains(&Code::ChanNotGray),
            "{pick}: {:?}",
            j.warnings
        );
    }
    // The default R on a colour image still warns.
    let j = height_with(None, green_data(), &RGBA8);
    assert!(codes(&j).contains(&Code::ChanNotGray), "{:?}", j.warnings);
}

#[test]
fn an_alpha_pick_needs_an_alpha_channel_and_is_not_a_discarded_alpha() {
    // An RGBA source with varying alpha: the alpha is the data, so nothing blocks and nothing warns.
    let j = height_with(Some("a"), green_data(), &RGBA8);
    assert!(
        !codes(&j).contains(&Code::ChanNotGray) && !codes(&j).contains(&Code::LossAlphaData),
        "{:?}",
        j.warnings
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    // The same alpha under the default pick is discarded, which blocks (the unchanged rule).
    let j = height_with(None, green_data(), &RGBA8);
    assert!(codes(&j).contains(&Code::LossAlphaData), "{:?}", j.warnings);
    // A source with no alpha channel reads 255: CHAN-NOT-GRAY names the pick.
    let rgb = SourceInfo {
        channels: 3,
        has_alpha: false,
        ..RGBA8
    };
    let j = height_with(Some("a"), Rgba32F::new(64, 64, [0.5, 0.5, 0.5, 1.0]), &rgb);
    let m = &warning(&j, Code::ChanNotGray).message;
    assert!(
        m.contains("no alpha channel") && m.contains("keeping A"),
        "{m}"
    );
}

/// The channels a grayscale map is judged by are the ones `channels.swizzle` makes, which the pick reads.
#[test]
fn chan_not_gray_reads_the_channels_after_the_swizzle() {
    let text = |swizzle: &str, pick: &str, has_alpha: bool| {
        let info = SourceInfo { has_alpha, ..RGBA8 };
        let j = run_info(
            Target::Cs,
            "textures/a/x_p.png",
            Some("p"),
            &["p"],
            green_data(),
            &info,
            &[
                "subtype=height",
                &format!("channels.swizzle={swizzle}"),
                &format!("channels.grayscale_source={pick}"),
            ],
            &[],
        );
        let notes = j.warnings.iter().filter(|w| w.code == Code::ChanNotGray);
        notes.map(|w| w.message.clone()).collect::<Vec<_>>()
    };
    // The one varying colour channel, moved to all three.
    for pick in ["r", "luma", "b"] {
        assert_eq!(text("ggg1", pick, true), [""; 0], "{pick}");
    }
    // A flat one, moved to all three.
    let m = text("bbb1", "r", true);
    assert!(m.len() == 1 && m[0].contains("R is flat"), "{m:?}");
    // The pick reads what was put into its place.
    let m = text("rgb1", "a", true);
    assert!(
        m.len() == 1 && m[0].contains("A is flat; keeping it"),
        "{m:?}"
    );
    assert_eq!(text("rrrg", "a", false), [""; 0]);
    // The suggestion is a pick that varies after the swizzle.
    let m = text("brg1", "r", true);
    assert!(
        m.len() == 1 && m[0].contains(r#"channels.grayscale_source = "b""#),
        "{m:?}"
    );
    // An alpha the source hasn't got reads as 255.
    let m = text("aaa1", "g", false);
    assert!(m.len() == 1 && m[0].contains("G is flat"), "{m:?}");
}

/// A constant beside moved channels decides by their ranges, also for a source that is grey itself.
#[test]
fn chan_not_gray_judges_a_constant_beside_a_channel() {
    let mut ramp = Rgba32F::new(64, 64, [0.0, 0.0, 0.0, 1.0]);
    for (i, px) in ramp.px.iter_mut().enumerate() {
        px[..3].fill((i % 64) as f32 / 63.0);
    }
    let mut dark = ramp.clone();
    for px in &mut dark.px {
        *px = [px[0] * 3.0 / 255.0, px[0], 0.5, 1.0];
    }
    for (what, img, swizzle, grey) in [
        ("a grey ramp", &ramp, "rgb1", true),
        ("a grey ramp", &ramp, "grb1", true),
        ("a grey ramp", &ramp, "0gg1", false),
        ("a grey ramp", &ramp, "rr11", false),
        ("a grey ramp without alpha", &ramp, "rga1", false),
        ("a dark R", &dark, "0rr1", true),
        ("a dark R", &dark, "0r01", true),
        ("a dark R", &dark, "1rr1", false),
    ] {
        let j = run_info(
            Target::Cs,
            "textures/a/x_p.png",
            Some("p"),
            &["p"],
            img.clone(),
            &SourceInfo {
                has_alpha: false,
                ..RGBA8
            },
            &["subtype=height", &format!("channels.swizzle={swizzle}")],
            &[],
        );
        let notes = j.warnings.iter().filter(|w| w.code == Code::ChanNotGray);
        let notes: Vec<_> = notes.map(|w| w.message.as_str()).collect();
        assert_eq!(notes.is_empty(), grey, "{what} {swizzle}: {notes:?}");
    }
}

/// Note FM38: rgb8 stores no alpha, so a texture that keeps its alpha cannot be written as one.
#[test]
fn rgb8_is_refused_when_alpha_is_kept() {
    let mut varying = opaque();
    varying.px[..16].iter_mut().for_each(|p| p[3] = 0.0); // over the 0.1 % noise share (Note FM34)
    for policy in ["cutout", "blend", "cutout_blend", "data"] {
        let p = format!("alpha.policy={policy}");
        let j = run(
            Target::Cs,
            "textures/a/x.png",
            None,
            &[],
            varying.clone(),
            &["subtype=diffuse", "format=rgb8", &p],
            &[],
        );
        assert!(
            matches!(&j.status, JobStatus::Blocked { codes } if codes.contains(&Code::FmtRgb8Alpha)),
            "{policy}: {:?}",
            j.status
        );
    }
    // An opaque source, or an explicit remove, is written.
    for sets in [
        &["subtype=diffuse", "format=rgb8"][..],
        &["subtype=diffuse", "format=rgb8", "alpha.policy=remove"][..],
    ] {
        let j = run(
            Target::Cs,
            "textures/a/x.png",
            None,
            &[],
            opaque(),
            sets,
            &[],
        );
        assert_eq!(j.status, JobStatus::Ready, "{sets:?}: {:?}", j.warnings);
        assert_eq!(j.profile.format, Format::Rgb8);
    }
}

#[test]
fn l16_accepts_eight_bit_grey_but_refuses_dx10_and_srgb() {
    let resolve = |sets: &[&str]| {
        run(
            Target::Cs,
            "textures/a/x.png",
            None,
            &[],
            Rgba32F::new(16, 16, [0.4, 0.4, 0.4, 1.0]),
            sets,
            &[],
        )
    };
    let j = resolve(&["subtype=gray", "format=l16"]);
    assert_eq!(j.profile.format.id(), "l16");
    assert_eq!(j.status, JobStatus::Ready);
    assert!(j.warnings.is_empty(), "{:?}", j.warnings);
    for option in ["header=dx10", "color.tag=srgb"] {
        let j = resolve(&["subtype=gray", "format=l16", option]);
        assert!(
            codes(&j).contains(&Code::CfgInvalid),
            "{option}: {:?}",
            j.warnings
        );
    }
    let normal = resolve(&["subtype=normal", "format=l16"]);
    assert!(normal
        .warnings
        .iter()
        .any(|w| w.code == Code::FmtBc5Normal && w.message.starts_with("L16 on a normal")));
    for st in ["subtype=normal", "subtype=diffuse"] {
        let checks = |format| codes(&resolve(&[st, format]));
        assert_eq!(checks("format=l16"), checks("format=r8"));
    }
}

/// Note FM38: a legacy header cannot carry the `_SRGB` tag, so rgb8 is linear only.
#[test]
fn rgb8_is_refused_with_an_srgb_tag() {
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=pbr_albedo", "format=rgb8"],
        &[],
    );
    assert_eq!(j.profile.color.tag, ColorTag::Srgb);
    assert!(codes(&j).contains(&Code::CfgInvalid), "{:?}", j.warnings);
    assert!(
        !matches!(j.status, JobStatus::Ready),
        "an sRGB rgb8 must not be written: {:?}",
        j.status
    );
    // An explicit `header = dx10` has no 24-bit form to write.
    let j = run(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        opaque(),
        &["subtype=diffuse", "format=rgb8", "header=dx10"],
        &[],
    );
    assert!(codes(&j).contains(&Code::CfgInvalid), "{:?}", j.warnings);
}

/// Note FM39: an opaque BC1 decodes alpha as 255, so `data` alpha that is empty (none, or constant 255) is kept
/// exactly, and BC1 is accepted. The profile keeps the policy the user picked.
#[test]
fn bc1_accepts_an_rmaos_whose_alpha_is_constant_255() {
    for format in ["bc1", "rgb8"] {
        let f = format!("format={format}");
        let j = run(
            Target::Cs,
            "textures/a/x_rmaos.png",
            Some("rmaos"),
            &["rmaos"],
            opaque(),
            &["subtype=rmaos", &f, "alpha.policy=data"],
            &[],
        );
        assert_eq!(j.status, JobStatus::Ready, "{format}: {:?}", j.warnings);
        assert!(
            !codes(&j).contains(&Code::FmtBc1Alpha) && !codes(&j).contains(&Code::FmtRgb8Alpha),
            "{format}: {:?}",
            j.warnings
        );
        assert_eq!(j.profile.alpha.policy, AlphaPolicy::Data, "{format}");
    }
}

#[test]
fn bc1_accepts_a_normal_with_no_alpha() {
    let rgb = SourceInfo {
        channels: 3,
        has_alpha: false,
        ..RGBA8
    };
    let j = run_info(
        Target::Cs,
        "textures/a/x_n.png",
        Some("n"),
        &["n"],
        opaque(),
        &rgb,
        &["subtype=normal", "format=bc1", "alpha.policy=data"],
        &[],
    );
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Data);
}

/// Ruling T27C-b: under an explicit `data`, a stray texel is data. Only alpha that is 255 everywhere is empty, not
/// the near-opaque class that FM34 reads as opaque.
#[test]
fn bc1_refuses_a_data_alpha_with_one_stray_texel() {
    let mut img = Rgba32F::new(256, 256, [0.5, 0.5, 1.0, 1.0]);
    img.px[100][3] = 200.0 / 255.0;
    for format in ["bc1", "rgb8"] {
        let f = format!("format={format}");
        let j = run(
            Target::Cs,
            "textures/a/x_rmaos.png",
            Some("rmaos"),
            &["rmaos"],
            img.clone(),
            &["subtype=rmaos", &f, "alpha.policy=data"],
            &[],
        );
        let want = if format == "bc1" {
            Code::FmtBc1Alpha
        } else {
            Code::FmtRgb8Alpha
        };
        assert!(
            matches!(&j.status, JobStatus::Blocked { codes } if codes.contains(&want)),
            "{format}: {:?}",
            j.status
        );
    }
}

/// Ruling T27C-d: the complex-material sentence is for an empty alpha; a varying one gets the generic message.
#[test]
fn bc1_refuses_a_varying_complex_material_alpha_with_the_generic_message() {
    let mut img = opaque();
    img.px[..16].iter_mut().for_each(|p| p[3] = 0.0);
    let j = run(
        Target::Cs,
        "textures/a/x_m.png",
        Some("m"),
        &["m"],
        img,
        &[
            "subtype=complex_material",
            "format=bc1",
            "alpha.policy=data",
        ],
        &[],
    );
    let m = &warning(&j, Code::FmtBc1Alpha).message;
    assert!(
        m.starts_with("BC1 keeps no alpha.policy Data alpha;"),
        "{m}"
    );
}

#[test]
fn bc1_still_refuses_a_varying_data_alpha() {
    let mut img = opaque();
    img.px[..16].iter_mut().for_each(|p| p[3] = 0.0);
    for format in ["bc1", "rgb8"] {
        let f = format!("format={format}");
        let j = run(
            Target::Cs,
            "textures/a/x_rmaos.png",
            Some("rmaos"),
            &["rmaos"],
            img.clone(),
            &["subtype=rmaos", &f, "alpha.policy=data"],
            &[],
        );
        let want = if format == "bc1" {
            Code::FmtBc1Alpha
        } else {
            Code::FmtRgb8Alpha
        };
        assert!(
            matches!(&j.status, JobStatus::Blocked { codes } if codes.contains(&want)),
            "{format}: {:?}",
            j.status
        );
        assert_eq!(j.profile.alpha.policy, AlphaPolicy::Data, "{format}");
    }
}

/// Note FM39: a complex material's empty alpha is written as 0, which BC1 cannot hold with colour.
#[test]
fn bc1_refuses_a_complex_material_with_empty_alpha_and_says_why() {
    let rgb = SourceInfo {
        channels: 3,
        has_alpha: false,
        ..RGBA8
    };
    let j = run_info(
        Target::Cs,
        "textures/a/x_m.png",
        Some("m"),
        &["m"],
        opaque(),
        &rgb,
        &[
            "subtype=complex_material",
            "format=bc1",
            "alpha.policy=data",
        ],
        &[],
    );
    assert!(
        matches!(&j.status, JobStatus::Blocked { codes } if codes.contains(&Code::FmtBc1Alpha)),
        "{:?}",
        j.status
    );
    let m = &warning(&j, Code::FmtBc1Alpha).message;
    assert_eq!(
        m,
        "BC1 cannot keep a complex material's alpha 0; an opaque `_m` is read as an env mask. Use BC7/BC3, or the envmask type."
    );
}

/// Note NF2, NF5: `encoder.bc1_weights = channel` gives one ENC-BC1-WEIGHTS-IGNORED where it has no effect, naming
/// the first reason in the order format (not BC1 or BC3), `bc1_alpha` (BC1 only), perceptual, read on the resolved
/// profile (a preset's perceptual counts). Plain BC1 and BC3 are silent, and so are unset and `linear` everywhere.
#[test]
fn enc_bc1_weights_ignored_names_the_first_reason() {
    let ignored = |j: &ResolvedJob| -> Vec<String> {
        j.warnings
            .iter()
            .filter(|w| w.code == Code::EncBc1WeightsIgnored)
            .map(|w| w.message.clone())
            .collect()
    };
    let says = |why: &str| {
        vec![format!(
            "`encoder.bc1_weights = channel` has no effect: {why}"
        )]
    };
    let diffuse = |target: Target, sets: &[&str]| {
        let mut all = vec!["subtype=diffuse", "alpha.policy=remove"];
        all.extend_from_slice(sets);
        run(target, "textures/a/x.png", None, &[], opaque(), &all, &[])
    };
    let rmaos = |sets: &[&str]| {
        let mut all = vec!["subtype=rmaos", "alpha.policy=data"];
        all.extend_from_slice(sets);
        run(
            Target::Cs,
            "textures/a/x_rmaos.png",
            Some("rmaos"),
            &["rmaos"],
            opaque(),
            &all,
            &[],
        )
    };
    let channel = "encoder.bc1_weights=channel";
    let (alpha, perceptual) = ("encoder.bc1_alpha=true", "encoder.perceptual=true");
    for (sets, why) in [
        (
            vec!["format=bc7", alpha, perceptual],
            "the format is not BC1 or BC3",
        ),
        (vec!["format=bc7"], "the format is not BC1 or BC3"),
        // Note NF5: BC3 takes the weights; `bc1_alpha` is no reason there, since BC3 ignores it.
        (
            vec!["format=bc3", alpha, perceptual],
            "encoder.perceptual is on",
        ),
        (
            vec!["format=bc1", alpha, perceptual],
            "encoder.bc1_alpha is on",
        ),
        (vec!["format=bc1", perceptual], "encoder.perceptual is on"),
    ] {
        let mut sets = sets;
        sets.push(channel);
        assert_eq!(ignored(&rmaos(&sets)), says(why), "{sets:?}");
    }
    // Note NR4: a map that is not a packed one of three or more channels is the first reason, ahead of the rest.
    let packed = "the texture is not a packed map of three or more channels";
    for sets in [
        vec!["format=bc1"],
        vec!["format=bc3"],
        vec!["format=bc7", alpha, perceptual],
        vec!["format=bc1", alpha, perceptual],
    ] {
        let mut sets = sets;
        sets.push(channel);
        assert_eq!(
            ignored(&diffuse(Target::Cs, &sets)),
            says(packed),
            "{sets:?}"
        );
    }
    // The vanilla preset makes a diffuse perceptual (FM43); nothing here sets it.
    let j = diffuse(Target::Vanilla, &["format=bc1", channel]);
    assert!(j.profile.encoder.perceptual, "{:?}", j.profile.encoder);
    assert_eq!(ignored(&j), says(packed));
    // Plain BC1 and BC3 of a packed map: the setting applies.
    for format in ["format=bc1", "format=bc3"] {
        let j = rmaos(&[format, channel]);
        assert_eq!(j.status, JobStatus::Ready, "{format}: {:?}", j.warnings);
        assert!(ignored(&j).is_empty(), "{format}: {:?}", j.warnings);
    }
    for unset_or_linear in [None, Some("encoder.bc1_weights=linear")] {
        for sets in [
            vec!["format=bc7", alpha, perceptual],
            vec!["format=bc3", alpha, perceptual],
            vec!["format=bc1", alpha, perceptual],
            vec!["format=bc1", perceptual],
        ] {
            let mut sets = sets;
            sets.extend(unset_or_linear);
            assert!(ignored(&diffuse(Target::Cs, &sets)).is_empty(), "{sets:?}");
        }
        let mut sets = vec!["format=bc1"];
        sets.extend(unset_or_linear);
        assert!(ignored(&rmaos(&sets)).is_empty());
    }
}

const RGB8_SRC: SourceInfo = SourceInfo {
    channels: 3,
    has_alpha: false,
    ..RGBA8
};

/// 64 x 64 white, with channel `c` running from `lo` to 1 across.
fn channel_ramp(c: usize, lo: f32) -> Rgba32F {
    let mut img = Rgba32F::new(64, 64, [1.0; 4]);
    for (i, px) in img.px.iter_mut().enumerate() {
        px[c] = lo + (1.0 - lo) * (i % 64) as f32 / 63.0;
    }
    img
}

/// `textures/a/x.png` as `st` in `format` with `channels.swizzle` and, when given, an explicit `alpha.policy`.
fn swizzled(
    img: Rgba32F,
    info: &SourceInfo,
    st: &str,
    format: &str,
    swizzle: &str,
    policy: Option<&str>,
    more: &[&str],
) -> ResolvedJob {
    let mut sets = vec![
        format!("subtype={st}"),
        format!("format={format}"),
        format!("channels.swizzle={swizzle}"),
    ];
    sets.extend(policy.map(|p| format!("alpha.policy={p}")));
    sets.extend(more.iter().map(|s| s.to_string()));
    let sets: Vec<&str> = sets.iter().map(String::as_str).collect();
    let j = run_info(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        img,
        info,
        &sets,
        &[],
    );
    assert_eq!(j.profile.format.id(), format);
    assert!(!codes(&j).contains(&Code::CfgInvalid), "{:?}", j.warnings);
    j
}

/// The codes that say a format loses the alpha.
fn alpha_losses(j: &ResolvedJob) -> Vec<Code> {
    let mut v = codes(j);
    v.retain(|c| {
        matches!(
            c,
            Code::FmtRgb8Alpha | Code::FmtBc1Alpha | Code::FmtLandscapeBc1 | Code::LossAlphaData
        )
    });
    v
}

/// Note PB1: the alpha a swizzle makes is judged, not the source's. Every channel but the one read is white, so a check
/// that reads another lane finds an opaque alpha. Catches a check of the source alpha (there is none here).
#[test]
fn an_alpha_made_by_a_swizzle_is_not_dropped_silently() {
    use Code::{FmtBc1Alpha, FmtLandscapeBc1, FmtRgb8Alpha, LossAlphaData};
    let cases: [(&str, &str, &[Code]); 8] = [
        ("diffuse", "rgb8", &[FmtRgb8Alpha, LossAlphaData]),
        ("diffuse", "bc1", &[FmtBc1Alpha, LossAlphaData]),
        (
            "landscape_diffuse",
            "bc1",
            &[FmtLandscapeBc1, FmtBc1Alpha, LossAlphaData],
        ),
        ("generic_two_channel", "bc5", &[LossAlphaData]),
        ("generic_two_channel", "rg8", &[LossAlphaData]),
        ("gray", "bc4", &[LossAlphaData]),
        ("diffuse", "rgba8", &[]),
        ("diffuse", "bc7", &[]),
    ];
    for (st, format, want) in cases {
        for (channel, swizzle) in [(0, "rgbr"), (1, "rgbg"), (2, "bgrb")] {
            let j = swizzled(
                channel_ramp(channel, 0.0),
                &RGB8_SRC,
                st,
                format,
                swizzle,
                Some("data"),
                &[],
            );
            assert_eq!(alpha_losses(&j), want, "{st} {format} {swizzle}");
            assert_eq!(
                j.status == JobStatus::Ready,
                want.is_empty(),
                "{st} {format} {swizzle}: {:?}",
                j.status
            );
        }
        let one = |swizzle| {
            let img = channel_ramp(0, 0.0);
            swizzled(img, &RGB8_SRC, st, format, swizzle, Some("data"), &[])
        };
        assert_eq!(alpha_losses(&one("rgb1")), [], "{st} {format} rgb1");
        assert_eq!(alpha_losses(&one("rgb0")), want, "{st} {format} rgb0");
    }
}

/// Note PB1: a lane that is near-opaque everywhere is treated as a source alpha of that range is: it does not vary, so
/// BC5 raises nothing, and it is not 255 everywhere, so RGB8 still refuses it (Note FM39). Catches one flag for both.
#[test]
fn a_near_opaque_swizzled_alpha_is_neither_varying_nor_empty() {
    let of = |st, format, lo: f32| {
        let img = channel_ramp(0, lo / 255.0);
        alpha_losses(&swizzled(
            img,
            &RGB8_SRC,
            st,
            format,
            "rgbr",
            Some("data"),
            &[],
        ))
    };
    assert_eq!(of("generic_two_channel", "bc5", 251.0), []);
    assert_eq!(
        of("generic_two_channel", "bc5", 250.0),
        [Code::LossAlphaData]
    );
    assert_eq!(of("diffuse", "rgb8", 251.0), [Code::FmtRgb8Alpha]);
}

/// Note PB1: BC6H stores no alpha. FMT-BC6H-SOURCE speaks for the source's alpha only, so a swizzled one is named by
/// LOSS-ALPHA-DATA, on a source that is refused for its depth too. Catches the depth fault hiding the lost alpha.
#[test]
fn a_swizzled_alpha_on_bc6h_is_a_named_loss() {
    for (bit_depth, fault) in [(16, false), (8, true)] {
        let info = SourceInfo {
            bit_depth,
            ..RGB8_SRC
        };
        let j = swizzled(
            channel_ramp(0, 0.0),
            &info,
            "diffuse",
            "bc6h_uf16",
            "rgbr",
            Some("data"),
            &["color.tag=n/a"],
        );
        assert_eq!(alpha_losses(&j), [Code::LossAlphaData], "{bit_depth}");
        assert_eq!(codes(&j).contains(&Code::FmtBc6hSource), fault);
    }
    let j = run_info(
        Target::Cs,
        "textures/a/x.png",
        None,
        &[],
        channel_ramp(0, 0.0),
        &RGB8_SRC,
        &[
            "subtype=diffuse",
            "format=bc6h_uf16",
            "color.tag=n/a",
            "channels.swizzle=rgbr",
            "alpha.policy=data",
        ],
        &[Code::FmtBc6hSource],
    );
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::LossAlphaData]
        },
        "allowing the depth does not allow the loss"
    );
}

/// LOSS-ALPHA-DATA's text is true of an alpha that varies and of one that is 0 everywhere.
#[test]
fn the_alpha_loss_text_fits_a_constant_alpha_too() {
    for swizzle in ["rgbr", "rgb0"] {
        let j = swizzled(
            channel_ramp(0, 0.0),
            &RGB8_SRC,
            "diffuse",
            "rgb8",
            swizzle,
            Some("data"),
            &[],
        );
        assert_eq!(
            warning(&j, Code::LossAlphaData).message,
            "alpha that is not fully opaque would be discarded",
            "{swizzle}"
        );
    }
}

/// Note PB1: `1` in the fourth place writes an opaque alpha, so a varying source alpha is the user's to leave out.
/// Catches the source alpha judged after the swizzle dropped it.
#[test]
fn a_swizzle_to_an_opaque_alpha_is_no_loss() {
    for (st, format) in [
        ("diffuse", "rgb8"),
        ("diffuse", "bc1"),
        ("generic_two_channel", "bc5"),
    ] {
        let of = |swizzle| {
            let img = alpha_codes(&[10, 120, 250]);
            swizzled(img, &RGBA8, st, format, swizzle, Some("data"), &[])
        };
        assert_eq!(alpha_losses(&of("rgb1")), [], "{st} {format}");
        assert!(!alpha_losses(&of("rgba")).is_empty(), "{st} {format}");
    }
}

/// Note NZ1: `remove` writes 255 after the swizzle, so nothing is lost, whether the user set it or the missing source
/// alpha did. A type's default `remove` still asks about a varying source alpha, `rgb1` or not (DECISIONS P25). Catches the
/// swizzled lane judged under `remove`.
#[test]
fn remove_still_drops_a_swizzled_alpha() {
    for policy in [Some("remove"), None] {
        let j = swizzled(
            channel_ramp(0, 0.0),
            &RGB8_SRC,
            "diffuse",
            "rgb8",
            "rgbr",
            policy,
            &[],
        );
        assert_eq!(j.profile.alpha.policy, AlphaPolicy::Remove, "{policy:?}");
        assert_eq!(alpha_losses(&j), [], "{policy:?}");
        assert_eq!(j.status, JobStatus::Ready, "{policy:?}: {:?}", j.warnings);
    }
    let img = alpha_codes(&[10, 120, 250]);
    let j = swizzled(img, &RGBA8, "height", "bc4", "rgb1", None, &[]);
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Remove);
    assert_eq!(alpha_losses(&j), [Code::LossAlphaData]);
}

/// Note PB1: the analysis leaves non-finite samples out of the minimum, and the run writes NaN and -inf as alpha 0, so
/// a red that is otherwise white still makes a varying alpha. +inf is written opaque and blocks too (the `shortcut:` in
/// `policy::written_alpha`). Catches a check of the minimum alone.
#[test]
fn a_non_finite_red_makes_a_varying_alpha() {
    use engine::ops::{preprocess_with, SourceTransfer};
    let info = SourceInfo {
        channels: 3,
        has_alpha: false,
        ..FLOAT_RGBA
    };
    for (bad, written) in [
        (f32::NAN, 0.0f32),
        (f32::NEG_INFINITY, 0.0),
        (f32::INFINITY, 1.0),
    ] {
        let mut img = Rgba32F::new(64, 64, [1.0; 4]);
        img.px[70][0] = bad;
        let j = swizzled(
            img.clone(),
            &info,
            "diffuse",
            "rgb8",
            "rgbr",
            Some("data"),
            &[],
        );
        assert_eq!(
            alpha_losses(&j),
            [Code::FmtRgb8Alpha, Code::LossAlphaData],
            "{bad}"
        );
        let out = preprocess_with(img, &j.profile, SourceTransfer::of(&info)).img;
        assert_eq!((out.px[70][3], out.px[71][3]), (written, 1.0), "{bad}");
    }
}

/// Note PB1: an EXR read straight is judged by its stored red, as [`kaiser_range_reads_the_exr_straight_maxima_when_set`]
/// does for the peak. The other statistics say the opposite in each row. Catches one set of statistics used for both.
#[test]
fn a_swizzled_alpha_of_a_straight_exr_reads_the_stored_red() {
    let losses = |min: f32, bad: u64, stored_min: f32, stored_bad: u64, straight: bool| {
        let mut a = peaks([1.0; 3], 1.0);
        a.channels[0].min = min;
        a.nonfinite[0] = bad;
        a.exr_stored = Some(engine::analyse::ExrStoredStats {
            min: [stored_min, 0.0, 0.0],
            differing_pairs: 0,
            max: [1.0; 3],
            nonfinite: [stored_bad, 0, 0],
        });
        let s = format!("alpha.exr_straight={straight}");
        let (j, _, _) = range_job(
            &a,
            &[
                "subtype=diffuse",
                "format=rgb8",
                "channels.swizzle=rgbr",
                "alpha.policy=data",
                &s,
            ],
        );
        !alpha_losses(&j).is_empty()
    };
    for (stats, stored) in [((1.0, 0), (1.0, 1)), ((1.0, 0), (0.2, 0))] {
        assert!(losses(stats.0, stats.1, stored.0, stored.1, true));
        assert!(!losses(stats.0, stats.1, stored.0, stored.1, false));
        assert!(!losses(stored.0, stored.1, stats.0, stats.1, true));
        assert!(losses(stored.0, stored.1, stats.0, stats.1, false));
    }
}

/// Note PB1: a white red makes an alpha that is 255 everywhere, which RGB8 decodes as it was (Note FM39), although the
/// source's own alpha varies.
#[test]
fn a_red_that_is_white_makes_an_empty_alpha() {
    let mut img = channel_ramp(3, 0.0);
    img.px.iter_mut().for_each(|p| p[2] = 0.5);
    let of = |swizzle| {
        let d = Some("data");
        alpha_losses(&swizzled(
            img.clone(),
            &RGBA8,
            "diffuse",
            "rgb8",
            swizzle,
            d,
            &[],
        ))
    };
    assert_eq!(of("rgbr"), []);
    assert!(!of("rgbb").is_empty(), "blue is grey");
}

/// Note PB1: the soft share comes from the source alpha's histogram, so it is judged only where that alpha is written.
#[test]
fn the_one_bit_warning_reads_the_source_alpha_only_when_it_is_written() {
    for (swizzle, warns) in [("rgb1", false), ("rgb0", false), ("rgba", true)] {
        let j = swizzled(
            channel_ramp(3, 0.0),
            &RGBA8,
            "diffuse",
            "bc1",
            swizzle,
            Some("cutout"),
            &["encoder.bc1_alpha=true"],
        );
        assert_eq!(
            codes(&j).contains(&Code::AlphaBc1OneBit),
            warns,
            "{swizzle}"
        );
    }
}

#[test]
fn chan_not_gray_compares_the_selected_pairs_pixel_by_pixel() {
    let check = |swizzle: &str, blue: bool, alpha: bool| {
        let mut ramp = Rgba32F::new(16, 16, [0.0; 4]);
        for (i, px) in ramp.px.iter_mut().enumerate() {
            let r = i as f32 / 255.0;
            *px = [
                r,
                r,
                if blue { 1.0 - r } else { r },
                if alpha { 1.0 - r } else { r },
            ];
        }
        let j = run_info(
            Target::Cs,
            "textures/a/x_m.png",
            Some("m"),
            &["m"],
            ramp,
            &RGBA8,
            &[
                "subtype=envmask",
                "alpha.policy=data",
                &format!("channels.swizzle={swizzle}"),
            ],
            &[],
        );
        codes(&j).contains(&Code::ChanNotGray)
    };
    assert_eq!(
        [
            check("rgg1", true, true),
            check("rga1", false, true),
            check("rga1", true, false),
            check("brb1", true, false)
        ],
        [false, true, false, true]
    );
}
