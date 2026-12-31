use engine::analyse::analyse;
use engine::config::*;
use engine::discover::{InputFile, InputKind};
use engine::group::TextureSet;
use engine::image::{Rgba32F, SourceInfo};
use engine::overrides::{parse_set, NO_FILE_SCOPES};
use engine::policy::*;
use engine::presets::*;
use std::collections::BTreeSet;
use std::path::PathBuf;

pub fn input(game: &str) -> InputFile {
    let name = game.rsplit('/').next().unwrap();
    InputFile {
        path: PathBuf::from(name),
        rel: PathBuf::from(name),
        game_path: game.into(),
        output: PathBuf::from(name).with_extension("dds"),
        kind: InputKind::Image,
        real_rel: None,
    }
}

const RGBA8: SourceInfo = SourceInfo {
    bit_depth: 8,
    channels: 4,
    has_alpha: true,
    is_float: false,
    stored_half: false,
    reread: false,
};
const RGB8: SourceInfo = SourceInfo {
    bit_depth: 8,
    channels: 3,
    has_alpha: false,
    is_float: false,
    stored_half: false,
    reread: false,
};

#[test]
fn explicit_set_decides_subtype_and_beats_presets() {
    let reg = PresetRegistry::builtin().unwrap();
    let overrides = [
        parse_set("file:**/x_n.png.subtype=normal").unwrap(),
        parse_set("subtype:normal.format=bc1").unwrap(),
    ];
    let allow = BTreeSet::new();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: "cs-quality",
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
    let img = Rgba32F::new(4, 4, [0.5, 0.5, 1.0, 0.5]);
    let a = analyse(&img, &RGBA8);
    let f = input("textures/a/x_n.png");
    let set = TextureSet {
        key: "x".into(),
        members: vec![0],
        suffixes: ["n".to_string()].into(),
        shared_skin: false,
        shares: vec![],
    };
    let facts = FileFacts {
        input: &f,
        suffix: Some("n"),
        alias: None,
        set: &set,
        analysis: &a,
        info: &RGBA8,
    };
    let d = decide_subtype(&ctx, &facts);
    assert_eq!(
        (d.subtype, d.decided, d.provenance.clone()),
        (Subtype::Normal, true, Provenance::User)
    );
    let (p, prov) = layered_profile(&ctx, &facts, Subtype::Normal).unwrap();
    assert_eq!(p.format, Format::Bc1);
    assert_eq!(prov["format"], Provenance::User);
    assert_eq!(prov["alpha.policy"], Provenance::Builtin);
}

#[test]
fn suggestions_decide_only_when_high_and_accepted() {
    let reg = PresetRegistry::builtin().unwrap();
    let allow = BTreeSet::new();
    let img = Rgba32F::new(4, 4, [0.5, 0.5, 0.5, 1.0]);
    let a = analyse(&img, &RGB8);
    let f = input("textures/a/x_rmaos.png");
    let set = TextureSet {
        key: "x".into(),
        members: vec![0],
        suffixes: ["rmaos".to_string()].into(),
        shared_skin: false,
        shares: vec![],
    };
    let facts = FileFacts {
        input: &f,
        suffix: Some("rmaos"),
        alias: None,
        set: &set,
        analysis: &a,
        info: &RGB8,
    };
    for (accept, decided) in [
        (AcceptSuggestions::None, false),
        (AcceptSuggestions::High, true),
    ] {
        let ctx = ResolveCtx {
            rules: None,
            target: Target::Cs,
            registry: &reg,
            preset: "cs-quality",
            user_config: None,
            project_config: None,
            overrides: &[],
            accept,
            allow: &allow,
            files: &NO_FILE_SCOPES,
            shaders: &NO_SHADERS,
            mesh_alpha: &NO_MESH_ALPHA,
            edge_evidence: &NO_EDGE_EVIDENCE,
            export: std::path::Path::new(""),
        };
        let d = decide_subtype(&ctx, &facts);
        assert_eq!((d.subtype, d.decided), (Subtype::Rmaos, decided));
    }
    // RGB source: alpha fact -> remove, recorded as Analysis
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: "cs-quality",
        user_config: None,
        project_config: None,
        overrides: &[],
        accept: AcceptSuggestions::High,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let (p, prov) = layered_profile(&ctx, &facts, Subtype::Rmaos).unwrap();
    assert_eq!(
        (p.alpha.policy, prov["alpha.policy"].clone()),
        (AlphaPolicy::Remove, Provenance::Analysis)
    );
}

#[test]
fn rules_and_project_config_layer_in_order() {
    let reg = PresetRegistry::builtin().unwrap();
    let project: ConfigFile = toml::from_str(
        "[subtypes.diffuse]\nformat = \"bc1\"\n[[rules]]\nmatch = { glob = \"**/ui/**\" }\nsubtype = \"diffuse\"\noverrides = { mips = { levels = 1 } }\n",
    )
    .unwrap();
    let allow = BTreeSet::new();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Vanilla,
        registry: &reg,
        preset: "vanilla-quality",
        user_config: None,
        project_config: Some(&project),
        overrides: &[],
        accept: AcceptSuggestions::None,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let img = Rgba32F::new(4, 4, [0.5, 0.5, 0.5, 1.0]);
    let a = analyse(&img, &RGB8);
    let f = input("textures/ui/icon.png");
    let set = TextureSet {
        key: "i".into(),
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
        analysis: &a,
        info: &RGB8,
    };
    let d = decide_subtype(&ctx, &facts);
    assert_eq!(
        (d.subtype, d.decided, d.provenance.clone()),
        (Subtype::Diffuse, true, Provenance::Rule("project#0".into()))
    );
    let (p, prov) = layered_profile(&ctx, &facts, d.subtype).unwrap();
    assert_eq!(
        (p.format, p.mips.levels),
        (Format::Bc1, MipLevels::Count(1))
    );
    assert_eq!(prov["format"], Provenance::ProjectConfig);
    assert_eq!(prov["mips.levels"], Provenance::Rule("project#0".into()));
}

#[test]
fn set_scopes_rank_above_command_line_order() {
    let reg = PresetRegistry::builtin().unwrap();
    let allow = BTreeSet::new();
    let img = Rgba32F::new(4, 4, [0.5, 0.5, 1.0, 0.5]);
    let a = analyse(&img, &RGBA8);
    let f = input("textures/a/x_n.png");
    let set = TextureSet {
        key: "x".into(),
        members: vec![0],
        suffixes: ["n".to_string()].into(),
        shared_skin: false,
        shares: vec![],
    };
    let facts = FileFacts {
        input: &f,
        suffix: Some("n"),
        alias: None,
        set: &set,
        analysis: &a,
        info: &RGBA8,
    };
    // file-scoped beats sub-type-scoped beats unscoped, whatever the command-line order
    let overrides = [
        parse_set("file:**/x_n.png.format=bc3").unwrap(),
        parse_set("alpha.policy=blend").unwrap(),
        parse_set("subtype:normal.format=bc1").unwrap(),
        parse_set("subtype:normal.mips.levels=2").unwrap(),
        parse_set("format=bc7").unwrap(),
        parse_set("mips.levels=1").unwrap(),
        parse_set("subtype:msn.alpha.threshold=50").unwrap(),
        parse_set("file:**/x_n.png.subtype=normal").unwrap(),
        parse_set("subtype=msn").unwrap(),
    ];
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: "cs-quality",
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
    let d = decide_subtype(&ctx, &facts);
    assert_eq!((d.subtype, d.decided), (Subtype::Normal, true));
    let (p, prov) = layered_profile(&ctx, &facts, d.subtype).unwrap();
    assert_eq!(
        (p.format, p.mips.levels, p.alpha.threshold),
        (Format::Bc3, MipLevels::Count(2), 127)
    );
    assert_eq!(prov["mips.levels"], Provenance::User);
    // a later --set in the same scope wins
    let overrides = [
        parse_set("format=bc3").unwrap(),
        parse_set("format=bc1").unwrap(),
    ];
    let ctx = ResolveCtx {
        overrides: &overrides,
        ..ctx
    };
    assert_eq!(
        layered_profile(&ctx, &facts, Subtype::Normal)
            .unwrap()
            .0
            .format,
        Format::Bc1
    );
}

const RGB32F: SourceInfo = SourceInfo {
    bit_depth: 32,
    channels: 3,
    has_alpha: false,
    is_float: true,
    stored_half: false,
    reread: false,
};

/// Resolves `game` as `st` under cs / cs-quality and returns the profile's `color.content` with its provenance.
fn content_of(
    game: &str,
    suffix: &str,
    info: &SourceInfo,
    st: Subtype,
    sets: &[&str],
) -> (ColorContent, String) {
    let reg = PresetRegistry::builtin().unwrap();
    let allow = BTreeSet::new();
    let overrides: Vec<_> = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: "cs-quality",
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
    let img = Rgba32F::new(4, 4, [4.0, 2.0, 0.5, 1.0]);
    let a = analyse(&img, info);
    let f = input(game);
    let set = TextureSet {
        key: "x".into(),
        members: vec![0],
        suffixes: [suffix.to_string()].into(),
        shared_skin: false,
        shares: vec![],
    };
    let facts = FileFacts {
        input: &f,
        suffix: Some(suffix),
        alias: None,
        set: &set,
        analysis: &a,
        info,
    };
    let (p, prov) = layered_profile(&ctx, &facts, st).unwrap();
    (p.color.content, prov["color.content"].to_string())
}

/// Spec §4.1 `pbr_emissive` / `hdr_sky`: content is linear for a float source that goes to BC6H, an analysis
/// fact (above presets, config and rules; below `--set`) with provenance `analysis:float-source`.
#[test]
fn float_source_to_bc6h_resolves_linear_content_as_an_analysis_fact() {
    let g = "textures/pbr/lamp_g.tif";
    assert_eq!(
        content_of(g, "g", &RGB32F, Subtype::PbrEmissive, &[]),
        (ColorContent::Linear, "analysis:float-source".into())
    );
    assert_eq!(
        content_of(
            "textures/sky/dome.tif",
            "d",
            &RGB32F,
            Subtype::HdrSky,
            &["file:**/dome.tif.format=bc6h_uf16"]
        )
        .0,
        ColorContent::Linear
    );
    // 8-bit stays sRGB.
    assert_eq!(
        content_of(
            "textures/pbr/lamp_g.png",
            "g",
            &RGB8,
            Subtype::PbrEmissive,
            &[]
        )
        .0,
        ColorContent::Srgb
    );
    // An explicit --set wins, at any scope.
    for s in [
        "color.content=srgb",
        "file:**/lamp_g.tif.color.content=srgb",
    ] {
        assert_eq!(
            content_of(g, "g", &RGB32F, Subtype::PbrEmissive, &[s]),
            (ColorContent::Srgb, "user".into()),
            "{s}"
        );
    }
    // The fact needs BC6H: a float source forced to BC7 keeps the LDR rule (separate carry).
    assert_eq!(
        content_of(g, "g", &RGB32F, Subtype::PbrEmissive, &["format=bc7"]).0,
        ColorContent::Srgb
    );
    // Controller ruling (Task 6): every HDR format carries linear radiance, RGBA16F included.
    assert_eq!(
        content_of(g, "g", &RGB32F, Subtype::PbrEmissive, &["format=rgba16f"]),
        (ColorContent::Linear, "analysis:float-source".into())
    );
    // A float LDR sub-type is out of scope.
    assert_eq!(
        content_of("textures/a/rock_d.tif", "d", &RGB32F, Subtype::Diffuse, &[]).0,
        ColorContent::Srgb
    );
}

/// Owner ruling (Note AP10): every matching rule of a source layers in file order, field by field; a later rule
/// overrides only the fields it sets, and each field's provenance names the rule that last set it.
#[test]
fn every_matching_rule_of_a_source_layers_in_file_order() {
    let reg = PresetRegistry::builtin().unwrap();
    let project: ConfigFile = toml::from_str(
        "[[rules]]\nmatch = { glob = \"**/ui/**\" }\noverrides = { resize = \"half\", mips = { levels = 1 } }\n\
         [[rules]]\nmatch = { glob = \"**/nothere/**\" }\noverrides = { mips = { levels = 3 } }\n\
         [[rules]]\nmatch = { glob = \"**/icon.png\" }\noverrides = { mips = { levels = 2 } }\n",
    )
    .unwrap();
    let allow = BTreeSet::new();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Vanilla,
        registry: &reg,
        preset: "vanilla-quality",
        user_config: None,
        project_config: Some(&project),
        overrides: &[],
        accept: AcceptSuggestions::None,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let img = Rgba32F::new(4, 4, [0.5, 0.5, 0.5, 1.0]);
    let a = analyse(&img, &RGB8);
    let f = input("textures/ui/icon.png");
    let set = TextureSet {
        key: "i".into(),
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
        analysis: &a,
        info: &RGB8,
    };
    let (p, prov) = layered_profile(&ctx, &facts, Subtype::Diffuse).unwrap();
    assert_eq!(
        (p.resize, p.mips.levels),
        (ResizeMode::Half, MipLevels::Count(2))
    );
    assert_eq!(prov["resize"], Provenance::Rule("project#0".into()));
    assert_eq!(prov["mips.levels"], Provenance::Rule("project#2".into()));
}

/// Trace-debug 2026-10-16 #5: a two-channel DDS normal (BC5, RG8) decodes with B = 0, so Z is rebuilt from X and Y
/// unless the user set `channels.reconstruct_z`.
#[test]
fn two_channel_dds_normal_turns_on_reconstruct_z() {
    let reg = PresetRegistry::builtin().unwrap();
    let allow = BTreeSet::new();
    let rz = |dxgi: Option<u32>, sets: &[&str]| {
        let overrides: Vec<_> = sets.iter().map(|s| parse_set(s).unwrap()).collect();
        let ctx = ResolveCtx {
            rules: None,
            target: Target::Cs,
            registry: &reg,
            preset: "cs-quality",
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
        let mut a = analyse(&Rgba32F::new(4, 4, [0.5, 0.5, 0.0, 1.0]), &RGB8);
        a.dds_dxgi = dxgi;
        let mut f = input("textures/a/x_n.dds");
        f.kind = InputKind::Dds;
        let set = TextureSet {
            key: "x".into(),
            members: vec![0],
            suffixes: ["n".to_string()].into(),
            shared_skin: false,
            shares: vec![],
        };
        let facts = FileFacts {
            input: &f,
            suffix: Some("n"),
            alias: None,
            set: &set,
            analysis: &a,
            info: &RGB8,
        };
        layered_profile(&ctx, &facts, Subtype::Normal)
            .unwrap()
            .0
            .channels
            .reconstruct_z
    };
    assert!(rz(Some(49), &[]), "RG8");
    assert!(rz(Some(83), &[]), "BC5");
    assert!(!rz(Some(28), &[]), "RGBA8");
    assert!(!rz(None, &[]), "not a DDS");
    assert!(!rz(
        Some(83),
        &["file:**/x_n.dds.channels.reconstruct_z=false"]
    ));
}

/// Note DY: each `helper.*` selector takes its value from the highest-ranked override that reaches the file: the
/// later of two file globs that reach it wins.
#[test]
fn helper_selectors_read_the_highest_ranked_override_of_each_field() {
    use engine::helper::{FillTarget, HelperRead, HelperRole, HelperSel};
    let reg = PresetRegistry::builtin().unwrap();
    let allow = BTreeSet::new();
    let overrides = [
        "file:**/x.png.helper.read=r",
        "file:**/*.png.helper.read=b",
        "file:**/x.png.helper.read=luma",
        "file:**/*.png.helper.invert=true",
        "file:**/x.png.helper.invert=false",
        "file:**/*.png.helper.role=ao",
        "file:**/other.png.helper.role=metallic",
        "file:**/*.png.helper.fills=[\"diffuse.a\"]",
        "file:**/x.png.helper.fills=[\"rmaos.a\"]",
    ]
    .map(|s| parse_set(s).unwrap());
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: "cs-quality",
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
    let sel = |game: &str| helper_requested(&ctx, &input(game));
    let fills = |s| FillTarget::parse(s).unwrap();
    assert_eq!(
        sel("textures/a/x.png"),
        HelperSel {
            role: Some(HelperRole::parse("ao").unwrap()),
            fills: Some(vec![fills("rmaos.a")]),
            read: Some(HelperRead::Luma),
            invert: false,
        }
    );
    assert_eq!(
        sel("textures/a/y.png"),
        HelperSel {
            role: Some(HelperRole::parse("ao").unwrap()),
            fills: Some(vec![fills("diffuse.a")]),
            read: Some(HelperRead::B),
            invert: true,
        }
    );
    assert_eq!(
        sel("textures/a/other.png").role,
        Some(HelperRole::parse("metallic").unwrap())
    );
}

/// Each config layers its `defaults` and then its sub-type table, the user config before the project's, so a later
/// source beats an earlier one's sub-type table, and a layering reads the configs without changing them.
#[test]
fn config_layers_apply_defaults_then_subtype_table_per_source() {
    let reg = PresetRegistry::builtin().unwrap();
    let user: ConfigFile = toml::from_str(
        "[defaults.mips]\nlevels = 2\n[defaults]\nformat = \"bc3\"\n[subtypes.diffuse]\nformat = \"bc3\"\n",
    )
    .unwrap();
    let project: ConfigFile = toml::from_str(
        "[defaults]\nformat = \"bc1\"\n[subtypes.diffuse.mips]\nlevels = 1\n[subtypes.normal]\nformat = \"bc5\"\n",
    )
    .unwrap();
    let (user_before, project_before) = (user.clone(), project.clone());
    let allow = BTreeSet::new();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: "cs-quality",
        user_config: Some(&user),
        project_config: Some(&project),
        overrides: &[],
        accept: AcceptSuggestions::None,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let img = Rgba32F::new(4, 4, [0.5, 0.5, 0.5, 1.0]);
    let a = analyse(&img, &RGB8);
    let f = input("textures/a/x.png");
    let set = TextureSet {
        key: "x".into(),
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
        analysis: &a,
        info: &RGB8,
    };
    let first = layered_profile(&ctx, &facts, Subtype::Diffuse).unwrap();
    let (p, prov) = &first;
    assert_eq!(
        p.format,
        Format::Bc1,
        "the project's defaults come after the user's table"
    );
    assert_eq!(prov["format"], Provenance::ProjectConfig);
    assert_eq!(
        p.mips.levels,
        MipLevels::Count(1),
        "the project's table beats the user's defaults"
    );
    assert_eq!(prov["mips.levels"], Provenance::ProjectConfig);
    let normal = layered_profile(&ctx, &facts, Subtype::Normal).unwrap();
    assert_eq!(
        normal.0.format,
        Format::Bc5,
        "only the named sub-type's table applies"
    );
    assert_eq!(normal.0.mips.levels, MipLevels::Count(2));
    assert_eq!(normal.1["mips.levels"], Provenance::UserConfig);
    assert_eq!(
        layered_profile(&ctx, &facts, Subtype::Diffuse).unwrap(),
        first
    );
    assert_eq!((user, project), (user_before, project_before));
}

/// A `file:` glob is matched case-insensitively (Unicode) against the game path, the input-relative path with `/`
/// separators, and, when it has no `/`, the file name. Inputs that differ in only one of the two paths are told apart.
#[test]
fn a_file_glob_matches_the_game_path_the_relative_path_or_the_name() {
    let reg = PresetRegistry::builtin().unwrap();
    let allow = BTreeSet::new();
    let globs = [
        "**/ä.png",
        "ä.png",
        "dir/*.png",
        "textures/ünder/*.png",
        "DIR\\*.png",
        "**/ö.png",
        "ö.png",
    ];
    let overrides: Vec<_> = globs
        .iter()
        .map(|g| parse_set(&format!("file:{g}.subtype=diffuse")).unwrap())
        .collect();
    fn ctx_of<'a>(
        registry: &'a PresetRegistry,
        allow: &'a BTreeSet<engine::codes::Code>,
        overrides: &'a [engine::overrides::SetOverride],
    ) -> ResolveCtx<'a> {
        ResolveCtx {
            rules: None,
            target: Target::Cs,
            registry,
            preset: "cs-quality",
            user_config: None,
            project_config: None,
            overrides,
            accept: AcceptSuggestions::None,
            allow,
            files: &NO_FILE_SCOPES,
            shaders: &NO_SHADERS,
            mesh_alpha: &NO_MESH_ALPHA,
            edge_evidence: &NO_EDGE_EVIDENCE,
            export: std::path::Path::new(""),
        }
    }
    let file = |rel: &str, game: &str| InputFile {
        path: PathBuf::from(rel),
        rel: PathBuf::from(rel),
        game_path: game.into(),
        output: PathBuf::from("o.dds"),
        kind: InputKind::Image,
        real_rel: None,
    };
    // Which of the globs reach the file, one `--set` at a time.
    let reached = |f: &InputFile| -> Vec<&str> {
        globs
            .iter()
            .zip(&overrides)
            .filter(|(_, o)| {
                let ctx = ctx_of(&reg, &allow, std::slice::from_ref(*o));
                subtype_override(&ctx, f).is_some()
            })
            .map(|(g, _)| *g)
            .collect()
    };
    let a = file("Dir\\Ä.PNG", "textures/Ünder/Ä.png");
    let b = file("Dir\\Ä.PNG", "textures/other/Ö.png");
    let c = file("Elsewhere\\Ö.PNG", "textures/Ünder/Ä.png");
    let expect_a = [
        "**/ä.png",
        "ä.png",
        "dir/*.png",
        "textures/ünder/*.png",
        "DIR\\*.png",
    ];
    for _ in 0..2 {
        assert_eq!(reached(&a), expect_a.to_vec());
        assert_eq!(
            reached(&b),
            ["**/ä.png", "ä.png", "dir/*.png", "DIR\\*.png", "**/ö.png"].to_vec(),
            "the relative path decides **/ä.png, the game path **/ö.png"
        );
        assert_eq!(
            reached(&c),
            ["**/ä.png", "textures/ünder/*.png", "**/ö.png", "ö.png"].to_vec(),
            "one input's forms never answer for another"
        );
    }
}

/// A rule whose glob does not compile matches nothing (the check at parse time is what reports it), and the rules
/// after it still apply.
#[test]
fn a_rule_with_an_uncompilable_glob_matches_nothing() {
    let reg = PresetRegistry::builtin().unwrap();
    let project: ConfigFile = toml::from_str(
        "[[rules]]\nmatch = { glob = \"**/[a.png\" }\noverrides = { mips = { filter = \"tent\" } }\n[[rules]]\nmatch = { glob = \"**/x.png\" }\noverrides = { mips = { levels = 3 } }\n",
    )
    .unwrap();
    let allow = BTreeSet::new();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: "cs-quality",
        user_config: None,
        project_config: Some(&project),
        overrides: &[],
        accept: AcceptSuggestions::None,
        allow: &allow,
        files: &NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let img = Rgba32F::new(4, 4, [0.5, 0.5, 0.5, 1.0]);
    let a = analyse(&img, &RGB8);
    let f = input("textures/a/x.png");
    let set = TextureSet {
        key: "x".into(),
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
        analysis: &a,
        info: &RGB8,
    };
    let (p, prov) = layered_profile(&ctx, &facts, Subtype::Diffuse).unwrap();
    assert_eq!(p.mips.levels, MipLevels::Count(3));
    assert_eq!(prov["mips.levels"], Provenance::Rule("project#1".into()));
    assert_eq!(
        p.mips.filter,
        MipFilter::Box,
        "the invalid rule's field is untouched"
    );
    assert!(!prov
        .get("mips.filter")
        .is_some_and(|p| matches!(p, Provenance::Rule(_))));
}

/// A `[files]` entry sets a helper field and a command-line `--set` of the same field beats it; a field only the entry
/// sets still comes from it.
#[test]
fn helper_selectors_take_the_files_entry_below_the_command_line() {
    use engine::helper::{HelperRead, HelperRole, HelperSel};
    use engine::overrides::{FileScopes, Scope, SetOverride};
    let reg = PresetRegistry::builtin().unwrap();
    let allow = BTreeSet::new();
    let root = tempfile::tempdir().unwrap();
    let mut files = FileScopes::default();
    files.root = Some(root.path().to_path_buf());
    files.overrides = [
        ("x.png", "helper.read", serde_json::json!("r")),
        ("x.png", "helper.invert", serde_json::json!(true)),
        ("x.png", "helper.role", serde_json::json!("metallic")),
    ]
    .map(|(key, field, value)| SetOverride {
        scope: Scope::Path(key.into()),
        field: field.into(),
        value,
    })
    .into();
    let overrides = [parse_set("file:**/x.png.helper.read=g").unwrap()];
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: &reg,
        preset: "cs-quality",
        user_config: None,
        project_config: None,
        overrides: &overrides,
        accept: AcceptSuggestions::None,
        allow: &allow,
        files: &files,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    let at = |name: &str| {
        let mut f = input(&format!("textures/a/{name}"));
        f.path = root.path().join(name);
        f
    };
    assert_eq!(
        helper_requested(&ctx, &at("x.png")),
        HelperSel {
            role: Some(HelperRole::parse("metallic").unwrap()),
            fills: None,
            read: Some(HelperRead::G),
            invert: true,
        }
    );
    assert_eq!(helper_requested(&ctx, &at("y.png")), HelperSel::default());
}

/// Note NR8 guard: a per-file format or tag of the source that the derived job keeps. The format is the type's own
/// default, so only its provenance tells that it was inherited; the tag is one the kept format can't take, which stays
/// the user's error. Neither leaves a CFG-INHERIT-DROPPED note.
#[test]
fn an_inherited_default_and_the_tag_of_a_kept_format_are_not_dropped() {
    let reg = PresetRegistry::builtin().unwrap();
    let img = Rgba32F::new(4, 4, [0.5, 0.5, 1.0, 1.0]);
    let a = analyse(&img, &RGB8);
    let allow = BTreeSet::new();
    for (st, sets, tag) in [
        (Subtype::Normal, &["format=bc7"][..], ColorTag::Unorm),
        (
            Subtype::Diffuse,
            &["format=rgba8", "color.tag=srgb"],
            ColorTag::Srgb,
        ),
    ] {
        let overrides: Vec<_> = (sets.iter())
            .map(|s| parse_set(&format!("file:**/pbr/arm/steel.png.{s}")).unwrap())
            .collect();
        let ctx = ResolveCtx {
            rules: None,
            target: Target::Vanilla,
            registry: &reg,
            preset: default_preset_for(Target::Vanilla),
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
        let source = input("textures/pbr/arm/steel.png");
        let set = TextureSet {
            key: "steel".into(),
            members: vec![0],
            suffixes: BTreeSet::new(),
            shared_skin: false,
            shares: vec![],
        };
        let facts = FileFacts {
            input: &source,
            suffix: None,
            alias: None,
            set: &set,
            analysis: &a,
            info: &RGB8,
        };
        let d = SubtypeDecision {
            subtype: st,
            provenance: Provenance::User,
            decided: true,
            suggestions: vec![],
            waits: false,
        };
        let default = resolve_decided(
            &ResolveCtx {
                overrides: &[],
                ..ctx
            },
            &facts,
            d.clone(),
        );
        assert_eq!(default.profile.format, Format::Bc7, "premise: {st:?}");
        let j = resolve_decided_inheriting(&ctx, &facts, d, Some(&source));
        assert_eq!(j.provenance["format"], Provenance::User, "{st:?}");
        assert_eq!(j.profile.color.tag, tag, "{st:?}");
        let note = |w: &&engine::codes::Warning| w.code == engine::codes::Code::CfgInheritDropped;
        assert_eq!(j.warnings.iter().find(note), None, "{st:?}");
    }
}

#[test]
fn virtual_image_reads_the_same_helper_role_as_an_image() {
    let first = input("textures/a/steel_roughness.png");
    let packed = engine::pack::plan::virtual_input(&first, engine::pack::RecipeKind::Rmaos);
    let registry = PresetRegistry::builtin().unwrap();
    let set = TextureSet {
        key: "steel".into(),
        members: vec![0],
        suffixes: ["rmaos".to_string()].into(),
        shared_skin: false,
        shares: vec![],
    };
    let analysis = analyse(&Rgba32F::new(4, 4, [0.5; 4]), &RGBA8);
    for role in ["none", "roughness"] {
        let flag = parse_set(&format!("file:**/*_rmaos.png.helper.role={role}")).unwrap();
        let ctx = ResolveCtx {
            rules: None,
            target: Target::Cs,
            registry: &registry,
            preset: "cs-quality",
            user_config: None,
            project_config: None,
            overrides: &[flag],
            accept: AcceptSuggestions::High,
            allow: &BTreeSet::new(),
            files: &NO_FILE_SCOPES,
            shaders: &NO_SHADERS,
            mesh_alpha: &NO_MESH_ALPHA,
            edge_evidence: &NO_EDGE_EVIDENCE,
            export: std::path::Path::new(""),
        };
        let resolve = |input| {
            resolve_file(
                &ctx,
                &FileFacts {
                    input,
                    suffix: Some("rmaos"),
                    alias: None,
                    set: &set,
                    analysis: &analysis,
                    info: &RGBA8,
                },
            )
            .status
        };
        let mut image = packed.clone();
        image.kind = InputKind::Image;
        let expected = resolve(&image);
        assert_eq!(
            matches!(expected, JobStatus::PackingInput { .. }),
            role == "roughness"
        );
        assert_eq!(resolve(&packed), expected, "helper.role={role}");
    }
}
