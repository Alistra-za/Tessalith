use crate::support;
use engine::config::*;
use engine::presets::PresetRegistry;
use sdc_gui::model::fields::*;
use sdc_gui::model::panel_groups::{panel_group, PanelGroup};
use std::sync::LazyLock;
use support::*;

static REG: LazyLock<PresetRegistry> = LazyLock::new(|| PresetRegistry::builtin().unwrap());

#[test]
fn format_labels_state_bc_format_and_colour_space() {
    assert_eq!(format_label(Format::Bc7, ColorTag::Srgb), "BC7 · sRGB");
    assert_eq!(format_label(Format::Bc7, ColorTag::Unorm), "BC7 · linear");
    assert_eq!(
        format_label(Format::Bc5, ColorTag::Unorm),
        "BC5 · linear (two channels)"
    );
    assert_eq!(
        format_label(Format::Bc6hUf16, ColorTag::NotApplicable),
        "BC6H · half float"
    );
}

#[test]
fn locks_say_why() {
    let mut p = REG.base_profile(Target::Vanilla, Subtype::Diffuse);
    assert_eq!(
        field_lock(Target::Vanilla, &p, "color.tag"),
        Some("_SRGB is only written under cs")
    );
    p.alpha.policy = AlphaPolicy::Blend;
    assert_eq!(
        field_lock(Target::Vanilla, &p, "alpha.threshold"),
        Some("used only by cutout and cutout + blend")
    );
    // Note FM20: blend stored as BC1 1-bit alpha is alpha-tested, so its threshold and coverage apply.
    let mut b = p.clone();
    (b.format, b.encoder.bc1_alpha) = (Format::Bc1, true);
    assert_eq!(field_lock(Target::Vanilla, &b, "alpha.threshold"), None);
    assert!(!field_hidden(&b, "mips.coverage"));
    let keep = "alpha.keep_hidden_color";
    assert!(!field_hidden(&b, keep));
    assert!(no_effect_reason(&b, keep).unwrap().contains("BC1"));
    assert!(no_effect_reason(&p, keep).is_none());
    let mut cube = b.clone();
    cube.subtype = Subtype::Cubemap;
    assert!(hidden_reason(&cube, keep).unwrap().contains("cubemap"));
    b.encoder.bc1_alpha = false;
    assert!(field_hidden(&b, "mips.coverage"));
    b.alpha.policy = AlphaPolicy::Data;
    assert!(field_hidden(&b, keep));
    p.alpha.policy = AlphaPolicy::Cutout;
    assert_eq!(field_lock(Target::Vanilla, &p, "alpha.threshold"), None);
    let n = REG.base_profile(Target::Cs, Subtype::Normal);
    assert_eq!(field_lock(Target::Cs, &n, "mips.normal_base"), None);
    assert_eq!(
        field_lock(Target::Cs, &p, "mips.normal_base"),
        Some("normal maps only")
    );
    // It is a normal map, with one way to handle it.
    let flow = REG.base_profile(Target::Cs, Subtype::HairNormalFlow);
    assert_eq!(
        field_lock(Target::Cs, &flow, "mips.normal_base"),
        Some("fixed for this type")
    );
    // BC6H wins over the target for the tag; perceptual needs colour, no data alpha and BC7.
    let mut h = REG.base_profile(Target::Cs, Subtype::HdrSky);
    h.format = Format::Bc6hUf16;
    assert_eq!(
        field_lock(Target::Cs, &h, "color.tag"),
        Some("BC6H has no _SRGB form")
    );
    assert!(field_lock(Target::Cs, &h, "encoder.perceptual").is_some());
}

#[test]
fn field_views_mark_edited_fields() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(
        "landscape/leaf.png",
        "alpha.threshold",
        serde_json::json!(90),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let job = m.item("landscape/leaf.png").unwrap().job.clone().unwrap();
    let views = field_views(m.target, &job);
    let t = views.iter().find(|v| v.field == "alpha.threshold").unwrap();
    assert!(t.edited);
    assert_eq!(t.value, serde_json::json!(90));
    assert!(!views.iter().find(|v| v.field == "format").unwrap().edited);
    let mut groups: Vec<&str> = views
        .iter()
        .filter_map(|v| panel_group(v.field))
        .map(PanelGroup::title)
        .collect();
    groups.dedup();
    // A pin of `FIELDS` order, not of the order the panel draws (that is `PanelGroup::ALL`, pinned in
    // `texture_groups.rs`): the Size rows follow DDS header (Note JI3), and the first-screen rows are in no group.
    assert_eq!(
        groups,
        vec!["Normal map", "Alpha", "Normal map", "Compression", "Size"]
    );
    assert_eq!(panel_group("color.content").unwrap().title(), "Compression");
    assert_eq!(panel_group("color.tag").unwrap().title(), "Compression");
}

/// Note NZ7: the bits per pixel beside each format are those of the DDS that is written: the numbers by hand, and the
/// bytes of a texture with no mips in the size estimate (`level_size`, which the DDS writer checks each level
/// against). BC3 with its alpha removed is written as BC1.
#[test]
fn bits_per_pixel_are_the_written_ones() {
    use engine::policy::resolve_bc3_storage;
    let base = REG.base_profile(Target::Cs, Subtype::Diffuse);
    let table = [
        (Format::Bc1, 4),
        (Format::Bc3, 8),
        (Format::Bc4, 4),
        (Format::Bc5, 8),
        (Format::Bc6hUf16, 8),
        (Format::Bc7, 8),
        (Format::R8, 8),
        (Format::L16, 16),
        (Format::Rg8, 16),
        (Format::Rgb8, 24),
        (Format::Rgba8, 32),
        (Format::Rgba16f, 64),
    ];
    for (f, bits) in table {
        assert_eq!(bpp(f, None), bits, "{f:?}");
        for (policy, removed) in [(AlphaPolicy::Blend, false), (AlphaPolicy::Remove, true)] {
            let mut p = base.clone();
            p.alpha.policy = policy;
            let bits = if removed && f == Format::Bc3 { 4 } else { bits };
            assert_eq!(bpp(f, Some(&p)), bits, "{f:?} {policy:?}");
            p.format = f;
            resolve_bc3_storage(&mut p);
            p.mips.levels = MipLevels::Count(1);
            p.resize = ResizeMode::None;
            let e = sdc_gui::model::out_size::estimate((64, 32), &p);
            assert_eq!((e.width, e.height, e.mips), (64, 32, 1));
            assert_eq!(e.chain_bytes * 8, 64 * 32 * bits as u64, "{f:?} {policy:?}");
        }
    }
}

#[test]
fn format_choices_show_no_tag() {
    let p = REG.base_profile(Target::Cs, Subtype::Diffuse);
    let c = format_choices(Target::Cs, &p);
    assert!(!c.is_empty());
    for (_, label) in &c {
        assert!(!label.contains('·'), "{label}");
    }
    let mut formats: Vec<Format> = c.iter().map(|((f, _), _)| *f).collect();
    let n = formats.len();
    formats.dedup();
    assert_eq!(formats.len(), n, "each format once: {c:?}");
}

/// A CS sub-type whose list has two formats with an sRGB form and one without (most lists have one tag throughout).
fn mixed_tags() -> (Subtype, Vec<(Format, ColorTag)>) {
    Subtype::ALL
        .into_iter()
        .map(|st| (st, engine::policy::allowed_encodings(st, Target::Cs)))
        .find(|(_, a)| {
            a.iter().filter(|(_, t)| *t == ColorTag::Srgb).count() >= 2
                && a.iter().any(|(f, _)| !a.contains(&(*f, ColorTag::Srgb)))
        })
        .expect("a type with and without sRGB forms")
}

#[test]
fn format_choices_keep_the_current_tag() {
    let (st, allowed) = mixed_tags();
    let srgb: Vec<Format> = allowed
        .iter()
        .filter(|(_, t)| *t == ColorTag::Srgb)
        .map(|(f, _)| *f)
        .collect();
    let mut p = REG.base_profile(Target::Cs, st);
    (p.format, p.color.tag) = (srgb[0], ColorTag::Srgb);
    let c = format_choices(Target::Cs, &p);
    let value = |f: Format| c.iter().find(|((x, _), _)| *x == f).unwrap().0;
    assert_eq!(value(srgb[1]), (srgb[1], ColorTag::Srgb), "{st:?}: {c:?}");
    // A format without the sRGB form gets its first allowed pair.
    let (f, first) = allowed
        .iter()
        .copied()
        .find(|(f, _)| !srgb.contains(f))
        .unwrap();
    assert_eq!(value(f), (f, first), "{st:?}: {c:?}");
}

#[test]
fn format_choices_keep_a_stray_pair_marked() {
    let mut p = REG.base_profile(Target::Cs, Subtype::Diffuse);
    // A CS diffuse is linear only, so BC7 _SRGB is a stray pair beside the allowed BC7 UNORM.
    (p.format, p.color.tag) = (Format::Bc7, ColorTag::Srgb);
    let allowed = engine::policy::allowed_encodings(p.subtype, Target::Cs);
    assert!(
        !allowed.contains(&(Format::Bc7, ColorTag::Srgb)),
        "a stray pair"
    );
    assert!(allowed.contains(&(Format::Bc7, ColorTag::Unorm)));
    let c = format_choices(Target::Cs, &p);
    let bc7: Vec<_> = c.iter().filter(|((f, _), _)| *f == Format::Bc7).collect();
    assert_eq!(bc7.len(), 1, "{c:?}");
    assert_eq!(
        bc7[0].0,
        (Format::Bc7, ColorTag::Srgb),
        "the combo still shows it"
    );
    assert_eq!(bc7[0].1, format!("BC7{NOT_VALID}"));
}

#[test]
fn every_field_is_a_real_engine_path() {
    // The Channel guard row is no field of its own: its four fields are the paths (Task 6g).
    for (f, _) in FIELDS
        .into_iter()
        .filter(|(f, _)| *f != CHANNEL_GUARD)
        .chain(GUARD_FIELDS)
    {
        assert!(engine::overrides::FIELD_PATHS.contains(&f), "{f}");
    }
    let d = tempfile::tempdir().unwrap();
    let m = opened(d.path());
    let job = m.item("landscape/leaf.png").unwrap().job.clone().unwrap();
    // A hidden row (`alpha.parallax` outside complex_material, DECISIONS AH2) may be unset.
    for v in field_views(m.target, &job)
        .into_iter()
        .filter(|v| !field_hidden(&job.profile, v.field))
    {
        assert!(
            !v.value.is_null(),
            "{} has no value in the profile JSON",
            v.field
        );
    }
}

#[test]
fn provenance_reads_as_prose() {
    assert_eq!(
        provenance_text("project_file"),
        "from this texture's settings"
    );
    assert_eq!(
        provenance_text("preset:cs-quality"),
        "from preset cs-quality"
    );
    assert_eq!(
        provenance_text("category:color:cs-max"),
        "from preset cs-max [categories.color]"
    );
    assert_eq!(channel_text("default:0.5"), "default value 0.5");
    assert_eq!(channel_text("fill:255"), "fill value 255");
    assert_eq!(
        provenance_text("mesh:alpha"),
        "from the meshes that use this texture"
    );
}

/// Note JI3: Resize, Relative to and Size floor are the Size group; DDS header stays in Compression; Levels is the
/// Mipmaps group's (drawn by `mipmaps_rows`, so not a `FIELDS` row). `all_fields` lists each field once.
#[test]
fn size_is_a_group_and_header_stays_in_compression() {
    for f in ["resize", "resize_relative_to", "resize_floor"] {
        assert_eq!(panel_group(f), Some(PanelGroup::Size), "{f}");
    }
    assert_eq!(panel_group("header"), Some(PanelGroup::Compression));
    let help = field_help("header").unwrap();
    assert!(help.contains("RGB8") && help.contains("L16"), "{help}");
    assert_eq!(panel_group("mips.levels"), Some(PanelGroup::Mipmaps));
    assert_eq!(panel_group("mips.coverage"), Some(PanelGroup::Alpha));
    assert_eq!(
        panel_group("mips.variance_bake"),
        Some(PanelGroup::NormalMap)
    );
    let all = all_fields();
    for f in [
        "header",
        "resize",
        "resize_relative_to",
        "resize_floor",
        "encoder.bc45_search_radius",
        "encoder.bc1_search",
        "mips.levels",
    ] {
        assert_eq!(
            all.iter().filter(|(g, _)| *g == f).count(),
            1,
            "{f} once in all_fields"
        );
    }
    assert_eq!(all.iter().filter(|(g, _)| *g == WEIGHTING).count(), 1);
    assert!(FIELDS
        .iter()
        .any(|(f, l)| *f == "header" && *l == "DDS header"));
    assert!(!FIELDS.iter().any(|(f, _)| *f == "mips.levels"));
    assert!(mips_on(&serde_json::json!("full")) && mips_on(&serde_json::json!(4)));
    assert!(!mips_on(&serde_json::json!("none")));
}

#[test]
fn keep_help_covers_coat_and_lower_mips() {
    let help = field_help("mips.normal_base").unwrap();
    for detail in [
        "lower mips",
        "XYZ tangent-space base normals",
        "coat normals",
        "up to what XYZ can hold",
        "full-size level only",
        "Advanced Skin detail normals always start from unit length",
        "Community Shaders renormalises tangent-space normals before lighting, so their authored length does not affect lighting.",
        "See Normal length by output in the wiki for exceptions.",
    ] {
        assert!(help.contains(detail), "missing {detail:?} in {help}");
    }
}

#[test]
fn normal_base_level_is_a_normal_map_field() {
    let n = REG.base_profile(Target::Cs, Subtype::PbrNormal);
    let d = REG.base_profile(Target::Cs, Subtype::Diffuse);
    assert!(FIELDS.iter().any(|(f, _)| *f == "mips.normal_base"));
    assert_eq!(field_lock(Target::Cs, &n, "mips.normal_base"), None);
    assert_eq!(
        field_lock(Target::Cs, &d, "mips.normal_base"),
        Some("normal maps only")
    );
    assert_eq!(provenance_text("set"), "decided by the texture set");
}

#[test]
fn skin_detail_locks_the_normal_base_level() {
    let mut p = REG.base_profile(Target::Cs, Subtype::SkinDetail);
    for format in [Format::Bc5, Format::Bc7] {
        p.format = format;
        assert_eq!(
            field_lock(Target::Cs, &p, "mips.normal_base"),
            Some("Advanced Skin detail always starts from unit length")
        );
    }
}

#[test]
fn xy_normal_formats_lock_the_normal_base_level() {
    let mut p = REG.base_profile(Target::Cs, Subtype::CoatNormal);
    for format in [Format::Bc5, Format::Bc4, Format::Rg8, Format::R8] {
        p.format = format;
        assert_eq!(
            field_lock(Target::Cs, &p, "mips.normal_base"),
            Some("This format drops Z and needs a unit normal")
        );
    }
    p.format = Format::Bc7;
    assert_eq!(field_lock(Target::Cs, &p, "mips.normal_base"), None);
}

#[test]
fn uncompressed_format_labels_say_so() {
    assert_eq!(
        format_label(Format::Rgba8, ColorTag::Srgb),
        "RGBA8 · sRGB (uncompressed)"
    );
    assert_eq!(
        format_label(Format::R8, ColorTag::Unorm),
        "R8 · linear (one channel, uncompressed)"
    );
    assert_eq!(
        format_label(Format::Rg8, ColorTag::Unorm),
        "RG8 · linear (two channels, uncompressed)"
    );
    assert_eq!(
        format_label(Format::Rgba16f, ColorTag::NotApplicable),
        "RGBA16F · half float (uncompressed)"
    );
}

#[test]
fn uncompressed_formats_are_offered_and_rgba16f_only_under_cs() {
    let formats = |t: Target, st: Subtype| -> Vec<Format> {
        encoding_options(t, &REG.base_profile(t, st))
            .into_iter()
            .map(|((f, _), _)| f)
            .collect()
    };
    for f in [Format::Rgba8, Format::R8, Format::Rg8] {
        assert!(
            formats(Target::Vanilla, Subtype::Diffuse).contains(&f),
            "{f:?}"
        );
    }
    assert!(formats(Target::Cs, Subtype::HdrSky).contains(&Format::Rgba16f));
    assert!(!formats(Target::Vanilla, Subtype::Diffuse).contains(&Format::Rgba16f));
}

/// Presets always offer L16 alongside R8 and BC4 (VW).
#[test]
fn the_gray_format_dropdown_has_three_entries() {
    for t in [Target::Cs, Target::Vanilla] {
        let o = encoding_options(t, &REG.base_profile(t, Subtype::Gray));
        let formats: Vec<_> = o.iter().map(|((f, tag), _)| (*f, *tag)).collect();
        assert_eq!(
            formats,
            [
                (Format::Bc4, ColorTag::Unorm),
                (Format::R8, ColorTag::Unorm),
                (Format::L16, ColorTag::Unorm)
            ],
            "{t:?}: {o:?}"
        );
    }
}

#[test]
fn uncompressed_locks_explain_themselves() {
    let mut p = REG.base_profile(Target::Cs, Subtype::Height);
    p.format = Format::R8;
    assert_eq!(
        field_lock(Target::Cs, &p, "color.tag"),
        Some("R8 and RG8 have no _SRGB form")
    );
    // Note JI4: the Effort row's lock where no encoder search runs.
    assert_eq!(
        field_lock(Target::Cs, &p, "encoder.effort"),
        Some("this format has no search setting")
    );
    p.format = Format::Rgba16f;
    assert_eq!(
        field_lock(Target::Cs, &p, "color.tag"),
        Some("float formats have no _SRGB form")
    );
}

#[test]
fn filter_and_edge_stay_in_the_basic_mipmaps_group() {
    assert_eq!(panel_group(FILTER_FIELD.0), Some(PanelGroup::Mipmaps));
    assert_eq!(panel_group(EDGE_FIELD.0), Some(PanelGroup::Mipmaps));
    assert_eq!(panel_group("mips.filter"), Some(PanelGroup::Mipmaps));
    assert_eq!(panel_group("mips.edge"), Some(PanelGroup::Mipmaps));
    assert!(!FIELDS.iter().any(|f| f.0 == "mips.filter"));
    assert!(FIELDS.iter().any(|f| f.0 == "resize"));
    for f in ["mips.filter", "mips.edge", "resize"] {
        assert!(engine::overrides::FIELD_PATHS.contains(&f), "{f}");
    }
}

#[test]
fn filter_options_lock_per_s_mips_2() {
    use MipFilter::*;
    let mut p = REG.base_profile(Target::Cs, Subtype::Diffuse);
    p.alpha.policy = AlphaPolicy::Remove;
    for f in [Box, Tent, Mitchell, Kaiser] {
        assert_eq!(filter_option_lock(&p, f), None, "diffuse {f:?}");
    }
    let n = REG.base_profile(Target::Cs, Subtype::Normal);
    assert_eq!(filter_option_lock(&n, Box), None);
    for f in [Tent, Mitchell, Kaiser] {
        assert!(filter_option_lock(&n, f).is_some(), "normal {f:?}");
    }
    let mut c = p.clone();
    c.alpha.policy = AlphaPolicy::Cutout;
    assert_eq!(filter_option_lock(&c, Box), None);
    assert!(
        filter_option_lock(&c, Mitchell).is_some_and(|r| r.contains("Mitchell rings")),
        "cutout Mitchell"
    );
    assert_eq!(filter_option_lock(&c, Kaiser), None, "cutout Kaiser");
    // Note LZ2: an unweighted HDR colour output takes tent or Kaiser; Mitchell stays locked.
    let mut e = REG.base_profile(Target::Cs, Subtype::PbrEmissive);
    e.format = Format::Bc6hUf16;
    e.alpha.policy = AlphaPolicy::Remove;
    assert_eq!(filter_option_lock(&e, Tent), None);
    assert_eq!(filter_option_lock(&e, Kaiser), None);
    assert!(filter_option_lock(&e, Mitchell).is_some());
    // F2: rgba16f is HDR too; tent or Kaiser only without alpha weighting.
    let mut r = p.clone();
    r.format = Format::Rgba16f;
    assert_eq!(filter_option_lock(&r, Tent), None);
    assert_eq!(filter_option_lock(&r, Kaiser), None);
    assert!(filter_option_lock(&r, Mitchell).is_some());
    r.alpha.policy = AlphaPolicy::Cutout;
    assert!(filter_option_lock(&r, Tent).is_some_and(|m| m.contains("alpha weighting")));
    assert!(filter_option_lock(&r, Kaiser).is_some_and(|m| m.contains("alpha weighting")));
}

/// Notes FM28, NQ1: alpha-weighted colour (cutout, blend, cutout_blend) can pick tent or Kaiser; Mitchell stays barred
/// with the reason as the option's hover text.
#[test]
fn the_filter_menu_offers_tent_and_kaiser_for_a_cutout_texture() {
    use MipFilter::*;
    for policy in [
        AlphaPolicy::Cutout,
        AlphaPolicy::Blend,
        AlphaPolicy::CutoutBlend,
    ] {
        let mut p = REG.base_profile(Target::Cs, Subtype::Diffuse);
        p.alpha.policy = policy;
        assert_eq!(filter_option_lock(&p, Box), None, "{policy:?}");
        assert_eq!(filter_option_lock(&p, Tent), None, "{policy:?}");
        assert_eq!(filter_option_lock(&p, Kaiser), None, "{policy:?}");
        assert!(filter_option_lock(&p, Mitchell).is_some(), "{policy:?}");
    }
}

/// Note NQ6: Kaiser's option carries the trade-off note on every see-through policy and nowhere else. Catches a note
/// shown on Tent, on an opaque texture, or dropped from a policy.
#[test]
fn kaiser_carries_a_note_on_see_through_colour() {
    use MipFilter::*;
    for policy in [
        AlphaPolicy::Cutout,
        AlphaPolicy::Blend,
        AlphaPolicy::CutoutBlend,
    ] {
        let mut p = REG.base_profile(Target::Cs, Subtype::Diffuse);
        p.alpha.policy = policy;
        assert_eq!(filter_option_lock(&p, Kaiser), None, "{policy:?}");
        assert_eq!(
            filter_option_note(&p, Kaiser),
            Some(KAISER_ALPHA_NOTE),
            "{policy:?}"
        );
        assert_eq!(filter_option_note(&p, Tent), None, "{policy:?}");
    }
    let mut p = REG.base_profile(Target::Cs, Subtype::Diffuse);
    p.alpha.policy = AlphaPolicy::Remove;
    assert_eq!(filter_option_note(&p, Kaiser), None);
}

/// The owner's Filter tooltip (Note RB5) leaves the rules to the greyed entries, so each filter a texture can't use
/// has its reason: Tent stays open for see-through sRGB colour and is barred on RGBA16F.
#[test]
fn the_filter_help_agrees_with_the_locks_under_see_through_alpha() {
    use MipFilter::*;
    let mut p = REG.base_profile(Target::Cs, Subtype::Diffuse);
    p.alpha.policy = AlphaPolicy::Cutout;
    assert_eq!(filter_option_lock(&p, Tent), None);
    let mut r = p.clone();
    r.format = Format::Rgba16f;
    for f in [Tent, Mitchell, Kaiser] {
        assert!(
            filter_option_lock(&r, f).is_some_and(|why| !why.is_empty()),
            "{f:?}"
        );
    }
    assert_eq!(filter_option_lock(&r, Box), None);
    assert_eq!(
        field_help("mips.filter").unwrap(),
        "How each smaller mipmap is averaged. Box is the default. Kaiser keeps more detail. Hover over a greyed-out filter to see why."
    );
}

/// Note NS17: an enlarge reads the edge whatever the filter, so no filter locks the row.
#[test]
fn edge_is_open_under_every_filter() {
    for st in [Subtype::Diffuse, Subtype::Normal, Subtype::GenericData] {
        let mut p = REG.base_profile(Target::Cs, st);
        for filter in [MipFilter::Box, MipFilter::Kaiser] {
            p.mips.filter = filter;
            assert_eq!(
                field_lock(Target::Cs, &p, "mips.edge"),
                None,
                "{st:?} {filter:?}"
            );
        }
    }
}

/// Exports the project of `export_matrix` with every edge set to `edge`: the model after its plan, and each written
/// DDS by its stem.
fn export_matrix(
    dir: &std::path::Path,
    edge: &str,
) -> (
    sdc_gui::model::AppModel,
    std::collections::BTreeMap<String, Vec<u8>>,
) {
    use image::{ImageBuffer, Rgb};
    use std::fmt::Write as _;
    let root = dir.join("textures");
    std::fs::create_dir_all(&root).unwrap();
    let mut toml = String::new();
    // No edge of an image continues into the opposite one, so wrap and clamp read different texels.
    let mut file = |name: String, (w, h): (u32, u32), settings: &str| {
        ImageBuffer::from_fn(w, h, |x, y| {
            Rgb([(x * 7) as u8, (y * 7) as u8, ((x + 2 * y) * 3) as u8])
        })
        .save(root.join(format!("{name}.png")))
        .unwrap();
        writeln!(
            toml,
            "[files.\"{name}.png\"]\nformat = \"rgba8\"\nmips.edge = \"{edge}\"\n{settings}"
        )
        .unwrap();
    };
    // 31 grows to 32; 32 keeps its size.
    for side in [31u32, 32] {
        for resize in ["none", "half"] {
            let size = format!("resize = \"{resize}\"\nresize_floor = 4");
            for filter in ["box", "tent", "mitchell", "kaiser"] {
                file(
                    format!("d_{side}_{resize}_{filter}"),
                    (side, side),
                    &format!("subtype = \"diffuse\"\nmips.filter = \"{filter}\"\n{size}"),
                );
            }
            file(
                format!("n_{side}_{resize}"),
                (side, side),
                &format!("subtype = \"normal\"\n{size}"),
            );
        }
    }
    // The XYZ lengths are kept down the chain.
    file(
        "nk_32_none".into(),
        (32, 32),
        "subtype = \"normal\"\nmips.normal_base = \"keep\"",
    );
    // The faces, 16 px in the source, enlarged and shrunk.
    for face in [32, 8] {
        file(
            format!("cube_face_{face}"),
            (64, 48),
            &format!(
                "subtype = \"cubemap\"\ncubemap.layout = \"hcross\"\ncubemap.face_size = {face}\ncubemap.blur = 0.35"
            ),
        );
    }
    for filter in ["box", "tent", "mitchell", "kaiser"] {
        file(
            format!("cube_{filter}"),
            (64, 48),
            &format!(
                "subtype = \"cubemap\"\ncubemap.layout = \"hcross\"\nmips.filter = \"{filter}\""
            ),
        );
    }
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    let export = dir.join("export");
    let mut m = opened_as_the_app(root, export.clone());
    idle_long(&mut m);
    m.header_export_clicked();
    assert!(m.review_gate().is_ok(), "{:?}", m.review_gate());
    idle_long(&mut m);
    m.export_from_review();
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    let written = walkdir::WalkDir::new(export)
        .into_iter()
        .map(|e| e.unwrap().into_path())
        .filter(|p| p.extension().is_some_and(|x| x == "dds"))
        .map(|p| {
            let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
            (stem, std::fs::read(&p).unwrap())
        })
        .collect();
    (m, written)
}

/// Over filter, size, resize and cube: where the panel locks Edge or says it does nothing, both edges write the same
/// bytes. The reverse is not asked: the panel does not know whether a texture grows.
#[test]
fn an_edge_the_panel_calls_idle_changes_no_byte() {
    let (wrap_dir, clamp_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (m, wrap) = export_matrix(wrap_dir.path(), "wrap");
    let (_, clamp) = export_matrix(clamp_dir.path(), "clamp");
    assert_eq!(wrap.len(), 27, "{:?}", wrap.keys());
    assert!(wrap.keys().eq(clamp.keys()));
    let mut idle = 0;
    for (name, bytes) in &wrap {
        let job = m.item(&format!("{name}.png")).unwrap().job.clone().unwrap();
        let p = &job.profile;
        let locked = field_lock(m.target, p, "mips.edge");
        if let Some(why) = locked.or_else(|| no_effect_reason(p, "mips.edge")) {
            idle += 1;
            assert!(
                *bytes == clamp[name],
                "{name}: \"{why}\", but the edge changed the file"
            );
        }
    }
    assert_eq!(idle, 6, "the six cubes");
    // The edge is read where a side grows (31 to 32; at half size the target is below the source) and by a filter
    // other than Box.
    for (name, bytes) in &wrap {
        let filtered = name.starts_with("d_") && !name.ends_with("_box");
        let grown = name.contains("_31_none");
        assert_eq!(*bytes != clamp[name], filtered || grown, "{name}");
    }
    // Note LZ2: a cube's mips are built in direction space, so no filter reaches them.
    for filter in ["tent", "mitchell", "kaiser"] {
        assert!(
            wrap[&format!("cube_{filter}")] == wrap["cube_box"],
            "{filter}"
        );
    }
}

/// A cube's Filter and Edge rows are open and say they do nothing.
#[test]
fn a_cubes_filter_and_edge_rows_say_they_do_nothing() {
    use egui_kittest::kittest::Queryable;
    const IDLE: &str = "no effect on a cubemap";
    let mut p = REG.base_profile(Target::Cs, Subtype::Cubemap);
    for f in ["mips.filter", "mips.edge"] {
        assert_eq!(no_effect_reason(&p, f), Some(IDLE), "{f}");
        assert_eq!(field_lock(Target::Cs, &p, f), None, "{f}");
    }
    p.subtype = Subtype::Diffuse;
    for f in ["mips.filter", "mips.edge"] {
        assert_eq!(no_effect_reason(&p, f), None, "{f}");
    }
    const ROCK: &str = "landscape/rock01.png";
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(d.path().join("export")),
        ..sdc_gui::settings::GuiSettings::default()
    };
    std::fs::write(
        root.join("sdc.toml"),
        "[files.\"landscape/rock01.png\"]\nsubtype = \"cubemap\"\n",
    )
    .unwrap();
    let mut m = sdc_gui::model::AppModel::new(settings, None, session());
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.select_item(ROCK);
    open_texture_groups(&mut m);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 1600.0))
        .build_ui_state(
            |ui, model: &mut sdc_gui::model::AppModel| sdc_gui::ui::draw(ui, model),
            m,
        );
    h.run();
    assert_eq!(h.query_all_by_label(IDLE).count(), 2, "Filter and Edge");

    // The expanded preview's Settings has no hint column: the controls say it.
    use sdc_gui::ui::settings_panel::{draw, Surface};
    let m = std::mem::replace(
        h.state_mut(),
        sdc_gui::model::AppModel::placeholder(Default::default()),
    );
    let mut strip = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 1600.0))
        .build_ui_state(
            |ui, m: &mut sdc_gui::model::AppModel| draw(ui, m, ROCK, Surface::Strip),
            m,
        );
    instant_tips(&strip.ctx);
    strip.run();
    assert_eq!(
        strip.query_all_by_label_contains(IDLE).count(),
        0,
        "premise"
    );
    for name in ["Filter", "Edge"] {
        let at = |h: &egui_kittest::Harness<'_, sdc_gui::model::AppModel>| {
            h.get_by_role_and_label(eframe::egui::accesskit::Role::ComboBox, name)
                .rect()
        };
        assert!(hover_says(&mut strip, at, IDLE), "{name}");
        strip.hover_at(eframe::egui::pos2(1.0, 1590.0));
        strip.run();
        assert_eq!(strip.query_all_by_label_contains(IDLE).count(), 0);
    }
}

/// A cube never gets the sharper result Kaiser's note promises.
#[test]
fn a_cube_has_no_note_on_kaiser() {
    let mut p = REG.base_profile(Target::Cs, Subtype::Cubemap);
    p.alpha.policy = AlphaPolicy::Blend;
    assert!(p.alpha_weighted_mips(), "premise");
    assert_eq!(filter_option_note(&p, MipFilter::Kaiser), None);
}

/// F5: default `mips.edge` and `resize` are not serialised; the views fall back to their defaults.
#[test]
fn filter_edge_and_resize_views_show_their_defaults() {
    let d = tempfile::tempdir().unwrap();
    let m = opened(d.path());
    let job = m.item("landscape/leaf.png").unwrap().job.clone().unwrap();
    assert_eq!(filter_view(m.target, &job).value, serde_json::json!("box"));
    assert_eq!(edge_view(m.target, &job).value, serde_json::json!("wrap"));
    let resize = field_views(m.target, &job)
        .into_iter()
        .find(|v| v.field == "resize")
        .unwrap();
    assert_eq!(resize.value, serde_json::json!("none"));
    // Note FM29: the floor shows its default 512 and stays editable while nothing halves, so Copy settings can
    // carry it together with `resize`.
    let floor = field_views(m.target, &job)
        .into_iter()
        .find(|v| v.field == "resize_floor")
        .unwrap();
    assert_eq!((floor.value, floor.lock), (serde_json::json!(512), None));
}

/// Note LX5: the Edge combo lists only Wrap and Clamp (GUI rows for `auto` are phase 2), but a project's hand-set
/// `mips.edge = "auto"` shows as its text and is kept: drawing the open Mipmaps group writes nothing. Passes once the
/// engine knows the value (before it, the project fails to parse); an invariant, not a behaviour RED.
#[test]
fn a_hand_set_auto_edge_is_shown_and_kept() {
    use egui_kittest::kittest::{NodeT as _, Queryable};
    const ROCK: &str = "landscape/rock01.png";
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let toml = root.join("sdc.toml");
    std::fs::write(
        &toml,
        "[files.\"landscape/rock01.png\"]\nsubtype = \"diffuse\"\nmips.edge = \"auto\"\n",
    )
    .unwrap();
    let before = std::fs::read(&toml).unwrap();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(d.path().join("export")),
        ..sdc_gui::settings::GuiSettings::default()
    };
    let mut m = sdc_gui::model::AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let job = m.item(ROCK).unwrap().job.clone().expect("a job");
    assert_eq!(job.profile.mips.edge, MipEdge::Auto);
    m.select_item(ROCK);
    open_texture_groups(&mut m);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 1600.0))
        .build_ui_state(
            |ui, model: &mut sdc_gui::model::AppModel| sdc_gui::ui::draw(ui, model),
            m,
        );
    h.run();
    let edge = h.get_by_role_and_label(eframe::egui::accesskit::Role::ComboBox, "Edge");
    assert_eq!(edge.accesskit_node().value().as_deref(), Some("auto"));
    assert!(!edge.accesskit_node().is_disabled());
    h.run_steps(3);
    let m = h.state();
    assert_eq!(
        m.project.as_ref().unwrap().file_value(ROCK, "mips.edge"),
        Some(serde_json::json!("auto"))
    );
    assert!(!m.unsaved(), "drawing the row changed the project");
    assert_eq!(std::fs::read(&toml).unwrap(), before);
}

/// Note FM29: the Resize row offers None, Half, Quarter and Eighth (the power of two is automatic); the Size floor
/// row offers powers of two.
#[test]
fn the_resize_row_offers_the_halving_steps() {
    let p = REG.base_profile(Target::Cs, Subtype::Diffuse);
    let values = |f: &str| -> Vec<serde_json::Value> {
        sdc_gui::ui::presets::field_options(f, Target::Cs, &p)
            .into_iter()
            .map(|(v, _)| v)
            .collect()
    };
    assert_eq!(
        values("resize"),
        serde_json::json!(["none", "half", "quarter", "eighth"])
            .as_array()
            .unwrap()
            .clone()
    );
    assert!(values("resize_floor").contains(&serde_json::json!(256)));
    assert_eq!(field_lock(Target::Cs, &p, "resize_floor"), None);
    // A hand-written 300 is listed in order and reads "300 px".
    let mut q = p.clone();
    q.resize_floor = 300;
    let opts = sdc_gui::ui::presets::field_options("resize_floor", Target::Cs, &q);
    let at = opts.iter().position(|(v, _)| *v == serde_json::json!(300));
    assert_eq!(at, Some(3), "{opts:?}");
    assert_eq!(opts[3].1, "300 px");
}

/// Owner, 2026-10-13: the format pickers list only what the engine allows (`policy::allowed_encodings`).
#[test]
fn format_pickers_offer_only_compatible_encodings() {
    let pairs = |st: Subtype| -> Vec<(Format, ColorTag)> {
        let p = REG.base_profile(Target::Cs, st);
        encoding_options(Target::Cs, &p)
            .into_iter()
            .map(|(e, _)| e)
            .collect()
    };
    let grass = REG.base_profile(Target::Cs, Subtype::ComplexGrass);
    assert_eq!(
        encoding_options(Target::Cs, &grass),
        vec![((Format::Bc7, ColorTag::Unorm), "BC7 · linear".to_string())]
    );
    // Every non-HDR pair is sRGB; BC6H has no tag (Note NC2).
    assert!(pairs(Subtype::PbrAlbedo)
        .iter()
        .filter(|(f, _)| !f.is_hdr())
        .all(|(_, t)| *t == ColorTag::Srgb));
    let n = pairs(Subtype::Normal);
    assert!(n.contains(&(Format::Bc7, ColorTag::Unorm)));
    assert!(n
        .iter()
        .all(|(f, _)| !matches!(f, Format::Bc4 | Format::Bc6hUf16)));
    let mut emissive = REG.base_profile(Target::Cs, Subtype::PbrEmissive);
    assert!(encoding_options(Target::Cs, &emissive)
        .iter()
        .any(|(e, _)| *e == (Format::Bc6hUf16, ColorTag::NotApplicable)));
    // Vanilla has no HDR.
    let d = REG.base_profile(Target::Vanilla, Subtype::Diffuse);
    assert!(encoding_options(Target::Vanilla, &d)
        .iter()
        .all(|((f, t), _)| !f.is_hdr() && *t == ColorTag::Unorm));
    emissive.color.tag = ColorTag::Srgb;
    emissive.format = Format::Bc7;
    assert!(!encoding_options(Target::Cs, &emissive)
        .iter()
        .any(|(_, l)| l.ends_with(NOT_VALID)));
}

/// An incompatible current value (an old project, a hand edit) stays listed, marked, never rewritten.
#[test]
fn an_incompatible_current_encoding_is_kept_and_marked() {
    let mut n = REG.base_profile(Target::Cs, Subtype::Normal);
    n.format = Format::Bc4;
    let o = encoding_options(Target::Cs, &n);
    assert!(o.contains(&(
        (Format::Bc4, ColorTag::Unorm),
        format!("BC4 · linear (one channel){NOT_VALID}")
    )));
    assert_eq!(o.iter().filter(|(_, l)| l.ends_with(NOT_VALID)).count(), 1);
    let mut a = REG.base_profile(Target::Cs, Subtype::PbrAlbedo);
    a.color.tag = ColorTag::Unorm;
    assert!(encoding_options(Target::Cs, &a).contains(&(
        (Format::Bc7, ColorTag::Unorm),
        format!("BC7 · linear{NOT_VALID}")
    )));
}

#[test]
fn every_format_label_starts_with_its_one_name() {
    for f in [
        Format::Bc1,
        Format::Bc3,
        Format::Bc7,
        Format::Bc4,
        Format::Bc5,
        Format::Bc6hUf16,
        Format::Rgba8,
        Format::Rgb8,
        Format::R8,
        Format::L16,
        Format::Rg8,
        Format::Rgba16f,
    ] {
        let label = format_label(f, ColorTag::Srgb);
        assert!(
            label.starts_with(&format!("{} · ", format_name(f))),
            "{label}"
        );
    }
    assert_eq!(format_name(Format::Bc6hUf16), "BC6H");
}

/// A `skin_wet` picker never offers R8 as valid: CS's loader reads no one-channel skin map, grey source or not.
#[test]
fn a_skin_wet_picker_never_offers_r8() {
    let mut p = REG.base_profile(Target::Cs, Subtype::SkinWet);
    let r8 = |p: &Profile| {
        encoding_options(Target::Cs, p)
            .into_iter()
            .any(|((f, _), l)| f == Format::R8 && !l.ends_with(NOT_VALID))
    };
    assert!(!r8(&p), "a colour skin_wet has no R8");
    p.category = Category::Grayscale;
    assert!(!r8(&p));
}

/// Note FM: the "1-bit alpha" row sits in the Alpha group and is drawn only for BC1. Hidden, it leaves no gap: the
/// row after it moves up into its place.
#[test]
fn the_one_bit_alpha_box_shows_only_for_bc1() {
    use egui_kittest::kittest::Queryable;
    const F: &str = "encoder.bc1_alpha";
    assert!(FIELDS.contains(&(F, "1-bit alpha")));
    assert_eq!(panel_group(F), Some(PanelGroup::Alpha));
    let mut p = REG.base_profile(Target::Cs, Subtype::Diffuse);
    p.format = Format::Bc7;
    assert_eq!(hidden_reason(&p, F), Some("BC1 only"));
    p.format = Format::Bc1;
    assert_eq!(hidden_reason(&p, F), None);

    const LEAF: &str = "landscape/leaf.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    // Note JG2: a landscape diffuse allows no BC1, so the leaf is a plain diffuse here.
    m.set_field(LEAF, "subtype", serde_json::json!("diffuse"));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.decide(LEAF, sdc_gui::model::Answer::Alpha(AlphaPolicy::Cutout));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.select_item(LEAF);
    open_texture_groups(&mut m); // groups default to closed; this test reads rows inside them
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, model: &mut sdc_gui::model::AppModel| sdc_gui::ui::draw(ui, model),
            m,
        );
    h.run();
    let top = |h: &egui_kittest::Harness<'_, sdc_gui::model::AppModel>, label: &str| {
        h.query_all_by_label(label).next().map(|n| n.rect().top())
    };
    assert_ne!(
        h.state()
            .item(LEAF)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .format,
        Format::Bc1
    );
    assert_eq!(top(&h, "1-bit alpha"), None, "no row outside BC1");
    // Offsets from the Coverage row: what is drawn above the Alpha group may change with the format. Nothing follows
    // the 1-bit alpha row in the Alpha group (the Channel guard row sits in Compression, Task 6g), so the thing after
    // it is the Mipmaps tick.
    let mipmaps = |h: &egui_kittest::Harness<'_, sdc_gui::model::AppModel>| {
        h.get_by_role_and_label(eframe::egui::accesskit::Role::CheckBox, "Mipmaps")
            .rect()
            .top()
    };
    let next_row = mipmaps(&h) - top(&h, "Coverage").unwrap();

    h.state_mut()
        .set_field(LEAF, "format", serde_json::json!("bc1"));
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    let coverage = top(&h, "Coverage").unwrap();
    let row = top(&h, "1-bit alpha").expect("the row under BC1") - coverage;
    assert!(row > 0.0, "inside the Alpha group, after Coverage");
    // Shown, the row pushes the Mipmaps tick down by one row: hidden, it left no gap. `row` is the pitch of the
    // Coverage combo's row and the tick row is a pixel shorter (measured 21.5 and 20.5), so the margin is 2 px; a
    // gap or a missing row is a whole row.
    let after = mipmaps(&h) - coverage;
    assert!(
        (after - (next_row + row)).abs() < 2.0,
        "hidden, the row left a gap: {after} vs {next_row} + {row}"
    );
    assert!(after > row);
}

/// Note FM38: RGB8 is listed beside RGBA8 UNORM, linear only; a cubemap and a Gray map keep their own lists.
#[test]
fn the_dropdown_offers_rgb8_where_rgba8_unorm_is_offered() {
    assert_eq!(
        format_label(Format::Rgb8, ColorTag::Unorm),
        "RGB8 · linear (uncompressed)"
    );
    for t in [Target::Cs, Target::Vanilla] {
        for st in [
            Subtype::Diffuse,
            Subtype::Normal,
            Subtype::Envmask,
            Subtype::Height,
        ] {
            let o: Vec<_> = encoding_options(t, &REG.base_profile(t, st))
                .into_iter()
                .map(|(pair, _)| pair)
                .collect();
            assert_eq!(
                o.contains(&(Format::Rgb8, ColorTag::Unorm)),
                o.contains(&(Format::Rgba8, ColorTag::Unorm)),
                "{st:?} {t:?}: {o:?}"
            );
            assert!(!o.contains(&(Format::Rgb8, ColorTag::Srgb)), "{st:?} {t:?}");
        }
    }
    let mut p = REG.base_profile(Target::Cs, Subtype::Diffuse);
    p.format = Format::Rgb8;
    assert_eq!(
        field_lock(Target::Cs, &p, "color.tag"),
        Some("RGB8 has no _SRGB form")
    );
    let o = encoding_options(Target::Cs, &REG.base_profile(Target::Cs, Subtype::Diffuse));
    assert!(o
        .iter()
        .any(|((f, _), l)| *f == Format::Rgb8 && !l.ends_with(NOT_VALID)));
}

/// L62: the preset editor's `value_of` reads every key as the field views do, the keys the profile does not serialise
/// (`unset_default`) included.
#[test]
fn value_of_agrees_with_the_field_views() {
    let d = tempfile::tempdir().unwrap();
    let m = opened(d.path());
    let job = m.item("landscape/leaf.png").unwrap().job.clone().unwrap();
    let doc = serde_json::to_value(&job.profile).unwrap();
    let mut unserialised = 0;
    // The weighting rows' values are not profile values (Notes CP, NF4).
    for (key, _) in all_fields().into_iter().filter(|(f, _)| !is_weighting(f)) {
        let Some(view) = field_view(m.target, &job, key) else {
            continue;
        };
        if view.field == "format" {
            continue;
        }
        if doc
            .pointer(&format!("/{}", key.replace('.', "/")))
            .is_none()
        {
            unserialised += 1;
        }
        assert_eq!(
            sdc_gui::ui::presets::value_of(&job.profile, key),
            view.value,
            "{key}"
        );
    }
    assert!(unserialised > 0, "no key exercised unset_default");
}

/// Plan C Task 5: the BC1/BC3 search field reads "default" while the profile does not serialise it, and is locked
/// outside BC1 and BC3 (Note JI4: the Effort row writes it on BC1; the lock is the bulk skip reason).
#[test]
fn the_bc1_search_row_follows_the_radius_row_and_defaults() {
    let mut p = REG.base_profile(Target::Cs, Subtype::Diffuse);
    // `value_of` reads a key the profile does not serialise through `unset_default`.
    assert_eq!(
        sdc_gui::ui::presets::value_of(&p, "encoder.bc1_search"),
        serde_json::json!("default")
    );
    for (format, locked) in [
        (Format::Bc1, false),
        (Format::Bc3, false),
        (Format::Bc7, true),
        (Format::Bc4, true),
    ] {
        p.format = format;
        assert_eq!(
            field_lock(Target::Cs, &p, "encoder.bc1_search").is_some(),
            locked,
            "{format:?}"
        );
    }
    p.format = Format::Bc7;
    assert_eq!(
        field_lock(Target::Cs, &p, "encoder.bc1_search"),
        Some("BC1 and BC3 only")
    );
    assert!(field_help("encoder.bc1_search").is_some());
}

/// Moved from the drawer's test (Note JI4: the drawer's search rows are gone): the search fields keep their locks off
/// their formats (the bulk skip reasons), and a field the texture's own entry sets reads that value, edited.
#[test]
fn the_search_fields_keep_their_locks_and_header_reads_its_own_value() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(
        "landscape/rock01.png",
        "encoder.bc45_search_radius",
        serde_json::json!("max"),
    );
    m.set_field("landscape/rock01.png", "header", serde_json::json!("dx10"));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let job = m.item("landscape/rock01.png").unwrap().job.clone().unwrap();
    assert_eq!(job.profile.format, Format::Bc7, "fixture: a BC7 colour map");
    let search = field_view(m.target, &job, "encoder.bc1_search").unwrap();
    assert_eq!(search.lock, Some("BC1 and BC3 only"));
    assert_eq!(search.value, serde_json::json!("default"));
    let radius = field_view(m.target, &job, "encoder.bc45_search_radius").unwrap();
    assert_eq!(radius.lock, Some("BC4 and BC5 only"));
    let header = field_view(m.target, &job, "header").unwrap();
    assert_eq!(header.value, serde_json::json!("dx10"));
    assert!(header.edited);
}

/// Note HI9: every row of the texture panel has help for its `?`.
#[test]
fn every_field_row_has_help() {
    let rows = all_fields().into_iter().chain([EXR_STRAIGHT_FIELD]);
    for (f, label) in rows {
        assert!(field_help(f).is_some(), "{f} ({label}) has no help");
    }
}

/// Note HI9: the two colour rows say which is the source and which the output.
#[test]
fn input_content_and_dds_tag_name_each_other() {
    assert!(field_help("color.content").unwrap().contains("DDS tag"));
    assert!(field_help("color.tag").unwrap().contains("Input content"));
}

const LAMP: &str = "fx/lamp.hdr";

/// Note LZ2: a project whose `lamp.hdr` (peaking at 4) is a BC6H glow with its own `mips.filter = "kaiser"`, so the
/// plan resolves it to tent (a fallback) while the override stays in `sdc.toml`.
fn bright_glow(dir: &std::path::Path) -> sdc_gui::model::AppModel {
    let root = dir.join("textures");
    std::fs::create_dir_all(root.join("fx")).unwrap();
    image::DynamicImage::ImageRgb32F(image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgb([4.0 * x as f32 / 63.0, 2.0 * y as f32 / 63.0, 0.25f32])
    }))
    .save(root.join(LAMP))
    .unwrap();
    std::fs::write(
        root.join("sdc.toml"),
        "[files.\"fx/lamp.hdr\"]\nsubtype = \"glow\"\nformat = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\nalpha.policy = \"remove\"\nmips.filter = \"kaiser\"\n",
    )
    .unwrap();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(dir.join("export")),
        ..sdc_gui::settings::GuiSettings::default()
    };
    let mut m = sdc_gui::model::AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m
}

/// The Filter row's view and the job's resolved filter for `LAMP`.
fn lamp_filter(m: &sdc_gui::model::AppModel) -> (FieldView, MipFilter) {
    let job = m.item(LAMP).unwrap().job.clone().expect("a job");
    (filter_view(m.target, &job), job.profile.mips.filter)
}

/// The Filter row of a texture whose own Kaiser the range rule turned into tent still counts as edited, with the
/// fallback's reason kept. Catches the row reading only the provenance of the effective value (`fallback`), which
/// hides the reset and the pick of Tent. The full plan (`apply_plan`) alone.
#[test]
fn a_kaiser_override_that_falls_back_to_tent_keeps_its_reset() {
    let d = tempfile::tempdir().unwrap();
    let m = bright_glow(d.path());
    let (view, filter) = lamp_filter(&m);
    assert_eq!(filter, MipFilter::Tent, "premise: the range rule fell back");
    assert_eq!(view.provenance, "fallback", "the reason stays visible");
    assert!(view.edited, "the full plan: the override is authored here");
    assert_eq!(
        m.project.as_ref().unwrap().file_value(LAMP, "mips.filter"),
        Some(serde_json::json!("kaiser")),
        "premise: the override is in the project"
    );
}

/// The same row after the fast re-plan (`apply_partial`) of an edit to another field, with the edit's full plan still
/// parked: the partial's job (its Edge is Clamp) carries the same authored mark. Catches a fast re-plan that rebuilds
/// the job without the replaced Kaiser's provenance.
#[test]
fn the_fast_re_plan_keeps_the_kaiser_overrides_reset_too() {
    let d = tempfile::tempdir().unwrap();
    let mut m = bright_glow(d.path());
    let edge = |m: &sdc_gui::model::AppModel| {
        m.item(LAMP)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .mips
            .edge
    };
    assert_ne!(edge(&m), MipEdge::Clamp, "premise: Edge is not Clamp yet");
    m.hold_plan_results = true;
    m.select_item(LAMP);
    m.set_field(LAMP, "mips.edge", serde_json::json!("clamp"));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut partial = None;
    while partial.is_none() {
        assert!(
            std::time::Instant::now() < end,
            "the partial did not arrive"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        m.poll();
        for x in m.take_held() {
            if matches!(&x, sdc_gui::worker::WorkerMsg::Partial { seq, .. } if *seq == m.edit_seq) {
                partial = Some(x);
            }
        }
    }
    m.handle_held(partial.unwrap());
    assert_eq!(edge(&m), MipEdge::Clamp, "the partial replaced the job");
    let (view, filter) = lamp_filter(&m);
    assert_eq!(filter, MipFilter::Tent);
    assert_eq!(view.provenance, "fallback");
    assert!(view.edited, "the fast re-plan: the override is authored");
}
/// The expanded Filter row says why the shown Tent is not the Kaiser the file asked for, not "fallback value (type or
/// box filter)". Catches the generic fallback text, which names neither the range rule nor Kaiser.
#[test]
fn the_filter_row_says_why_kaiser_became_tent() {
    use egui_kittest::kittest::Queryable;
    let d = tempfile::tempdir().unwrap();
    let mut m = bright_glow(d.path());
    m.select_item(LAMP);
    open_texture_groups(&mut m);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 1600.0))
        .build_ui_state(
            |ui, model: &mut sdc_gui::model::AppModel| {
                model.poll();
                sdc_gui::ui::draw(ui, model)
            },
            m,
        );
    h.run();
    assert!(
        h.query_by_label(FILTER_RANGE_TEXT).is_some(),
        "the row's hint is {FILTER_RANGE_TEXT:?}"
    );
}

/// Picking Tent on that row writes Tent into the texture's own entry, where the combo showing Tent used to ignore the
/// click. Catches a pick filtered by "equals the effective filter".
#[test]
fn picking_tent_over_a_kaiser_fallback_writes_tent() {
    use eframe::egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT as _, Queryable};
    let d = tempfile::tempdir().unwrap();
    let mut m = bright_glow(d.path());
    m.select_item(LAMP);
    open_texture_groups(&mut m);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 1600.0))
        .build_ui_state(
            |ui, model: &mut sdc_gui::model::AppModel| {
                model.poll();
                sdc_gui::ui::draw(ui, model)
            },
            m,
        );
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Filter").click();
    h.run();
    let tent = h
        .query_all_by_label("Tent")
        .find(|n| n.accesskit_node().role() != Role::ComboBox)
        .expect("the Tent option");
    tent.click();
    h.step();
    assert_eq!(
        h.state()
            .project
            .as_ref()
            .unwrap()
            .file_value(LAMP, "mips.filter"),
        Some(serde_json::json!("tent"))
    );
}

/// Note NQ6: on an alpha-tested cutout, hovering Kaiser in the open Filter popup shows its trade-off note, and picking
/// it writes `kaiser` into the texture's own entry. Catches an option with no note, and a note that blocks the pick.
#[test]
fn kaiser_on_a_cutout_shows_its_note_and_can_be_picked() {
    use eframe::egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT as _, Queryable};
    const LEAF: &str = "fx/leaf.png";
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("fx")).unwrap();
    image::RgbaImage::from_fn(64, 64, |x, _| {
        image::Rgba([40, 160, 60, if x % 2 == 0 { 255 } else { 0 }])
    })
    .save(root.join(LEAF))
    .unwrap();
    std::fs::write(
        root.join("sdc.toml"),
        "[files.\"fx/leaf.png\"]\nsubtype = \"diffuse\"\nalpha.policy = \"cutout\"\n",
    )
    .unwrap();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(d.path().join("export")),
        ..sdc_gui::settings::GuiSettings::default()
    };
    let mut m = sdc_gui::model::AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.select_item(LEAF);
    open_texture_groups(&mut m);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 1600.0))
        .build_ui_state(
            |ui, model: &mut sdc_gui::model::AppModel| {
                model.poll();
                sdc_gui::ui::draw(ui, model)
            },
            m,
        );
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Filter").click();
    h.run();
    let kaiser = h
        .query_all_by_label("Kaiser")
        .find(|n| n.accesskit_node().role() != Role::ComboBox)
        .expect("the Kaiser option");
    kaiser.hover();
    h.run();
    assert!(
        h.query_by_label_contains("Tent shimmers least").is_some(),
        "the hover shows {KAISER_ALPHA_NOTE:?}"
    );
    h.get_by_role_and_label(Role::Button, "Kaiser").click();
    h.step();
    assert_eq!(
        h.state()
            .project
            .as_ref()
            .unwrap()
            .file_value(LEAF, "mips.filter"),
        Some(serde_json::json!("kaiser"))
    );
}

/// Note IP: the Format picker lists BC5 for a `pbr_normal` (the RED) and not for a coat normal; a Keep normal is not
/// offered it (Note IP3), though a current BC5 stays listed.
#[test]
fn a_pbr_normal_is_offered_bc5_and_a_coat_normal_is_not() {
    let has_bc5 = |p: &Profile| {
        format_choices(Target::Cs, p)
            .iter()
            .any(|((f, _), _)| *f == Format::Bc5)
    };
    let pbr = REG.base_profile(Target::Cs, Subtype::PbrNormal);
    assert!(has_bc5(&pbr), "{:?}", format_choices(Target::Cs, &pbr));
    for st in [Subtype::CoatNormal, Subtype::Normal] {
        assert!(!has_bc5(&REG.base_profile(Target::Cs, st)), "{st:?}");
    }
    let mut keep = pbr.clone();
    keep.mips.normal_base = NormalBase::Keep;
    assert!(!has_bc5(&keep));
    assert!(format_choices(Target::Cs, &keep)
        .iter()
        .any(|((f, _), _)| *f == Format::Bc7));
    keep.format = Format::Bc5;
    assert!(has_bc5(&keep), "the current format stays listed");
}

/// Notes IP, NZ1: a BC5 write is kept on a `pbr_normal`, refused on one that keeps its normal length (Note IP3) and on
/// a plain normal read by a shader that does not rebuild Z.
#[test]
fn a_bc5_format_write_is_kept_on_a_pbr_normal_only() {
    use sdc_gui::model::Answer;
    const N: &str = "landscape/rock01_normal.png";
    let wait = |m: &mut sdc_gui::model::AppModel| {
        assert!(
            m.wait_idle(std::time::Duration::from_secs(120)),
            "planning did not finish"
        );
    };
    let format = |m: &sdc_gui::model::AppModel| m.project.as_ref().unwrap().file_value(N, "format");
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_format(N, Format::Bc5, ColorTag::Unorm);
    wait(&mut m);
    assert_eq!(format(&m), Some(serde_json::json!("bc5")));
    let job = m.item(N).unwrap().job.as_ref().unwrap();
    assert_eq!(
        (job.profile.subtype, job.profile.format),
        (Subtype::PbrNormal, Format::Bc5)
    );
    assert!(
        !matches!(job.status, engine::policy::JobStatus::Blocked { .. }),
        "{:?}",
        job.warnings
    );

    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_field(N, "mips.normal_base", serde_json::json!("keep"));
    wait(&mut m);
    m.set_format(N, Format::Bc5, ColorTag::Unorm);
    wait(&mut m);
    assert_eq!(format(&m), None, "a Keep normal is not written XY-only");

    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_shader(
        "landscape/rock01",
        Some(engine::shader::Shader::Default.into()),
    );
    wait(&mut m);
    m.decide(N, Answer::Subtype(Subtype::Normal));
    wait(&mut m);
    m.set_format(N, Format::Bc5, ColorTag::Unorm);
    wait(&mut m);
    assert_eq!(format(&m), None, "BC5 is refused on a plain normal");
}

/// Note NS11: the bulk Format row and the Presets Format combo have a DDS tag row beside them, so they name the
/// format alone; the texture panel already did (HI11).
#[test]
fn bulk_and_presets_format_pickers_list_bare_formats() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let keys = vec![
        "landscape/rock01.png".to_string(),
        "landscape/rock01_normal.png".to_string(),
    ];
    let rows = sdc_gui::model::bulk::bulk_fields(&m, &keys);
    let row = rows.iter().find(|r| r.field == "format").unwrap();
    assert!(!row.option_reach.is_empty());
    for (label, value, _) in &row.option_reach {
        assert!(!label.contains('·'), "{label}");
        assert!(value.is_string(), "a bare format: {value}");
    }
    for st in [Subtype::Diffuse, Subtype::PbrAlbedo, Subtype::Normal] {
        let p = REG.base_profile(Target::Cs, st);
        let opts = sdc_gui::ui::presets::field_options("format", Target::Cs, &p);
        assert!(!opts.is_empty());
        let mut seen = vec![];
        for (value, label) in &opts {
            assert!(!label.contains('·'), "{label}");
            assert!(!seen.contains(label), "{label} twice");
            seen.push(label.clone());
            assert_eq!(value.as_array().map(Vec::len), Some(2), "{value}");
        }
    }
}

/// Note NZ2: wherever the engine allows RGB8 or RGBA8 (a grey map lists neither, Note JG), a texture's own pickers offer exactly one of the two: RGB8 where
/// it loses nothing (the alpha is gone and the file can be linear with a legacy header), else RGBA8. The current format
/// is the base one here, so it adds neither.
#[test]
fn one_uncompressed_colour_format_is_offered_per_texture() {
    use engine::config::{AlphaPolicy, HeaderForm};
    use sdc_gui::model::fields::texture_encodings;
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let item = m.item("landscape/rock01.png").unwrap();
    let opaque = item.analysis.as_deref().unwrap();
    assert_eq!(opaque.alpha, engine::presets::AlphaContent::None);
    let (mut three, mut four) = (0, 0);
    for target in [Target::Cs, Target::Vanilla] {
        for st in Subtype::ALL {
            let allowed = engine::policy::allowed_encodings(st, target);
            let grey = st.category() == Category::Grayscale;
            let has = |f: Format| !grey && allowed.iter().any(|p| p.0 == f);
            // (policy, analysis, whether the alpha is gone)
            for (policy, analysis, gone) in [
                (AlphaPolicy::Remove, Some(opaque), true),
                // An unread source is never known to lose nothing.
                (AlphaPolicy::Remove, None, false),
                (AlphaPolicy::Blend, Some(opaque), false),
                (AlphaPolicy::Data, None, false),
                // Note FM39: an empty `data` alpha, except the complex material's, which is written as 0.
                (
                    AlphaPolicy::Data,
                    Some(opaque),
                    st != Subtype::ComplexMaterial,
                ),
            ] {
                for header in [HeaderForm::Auto, HeaderForm::Dx10] {
                    let mut job = item.job.clone().unwrap();
                    job.shader = None;
                    job.profile = REG.base_profile(target, st);
                    job.profile.alpha.policy = policy;
                    job.profile.header = header;
                    assert!(!matches!(job.profile.format, Format::Rgba8 | Format::Rgb8));
                    let offered: Vec<Format> =
                        texture_encodings(target, &job, analysis, None, false)
                            .into_iter()
                            .map(|((f, _), _)| f)
                            .filter(|f| matches!(f, Format::Rgba8 | Format::Rgb8))
                            .collect();
                    let srgb_only =
                        has(Format::Rgba8) && !allowed.contains(&(Format::Rgba8, ColorTag::Unorm));
                    let want =
                        if has(Format::Rgb8) && gone && header != HeaderForm::Dx10 && !srgb_only {
                            three += 1;
                            vec![Format::Rgb8]
                        } else if has(Format::Rgba8) {
                            four += 1;
                            vec![Format::Rgba8]
                        } else {
                            assert!(!has(Format::Rgb8), "{st:?} has RGB8 alone");
                            vec![]
                        };
                    assert_eq!(offered, want, "{target:?} {st:?} {policy:?} {header:?}");
                }
            }
        }
    }
    assert!(three > 0 && four > 0, "both were met: {three} {four}");
}

/// Note PA1: which of BC1 and BC3 a texture's own pickers offer, over every type that takes them. BC1 is out where a kept
/// `data` alpha would be lost, BC3 where the alpha is gone and BC1 can be picked; the stored format is always in.
#[test]
fn bc1_and_bc3_are_offered_by_what_becomes_of_the_alpha() {
    use engine::presets::AlphaContent;
    use sdc_gui::model::fields::texture_encodings;
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let item = m.item("landscape/rock01.png").unwrap();
    let none = item.analysis.as_deref().unwrap();
    assert_eq!(none.alpha, AlphaContent::None);
    let mut full = none.clone();
    full.alpha = AlphaContent::Constant255;
    full.alpha_hist.eq255 = u64::from(full.width) * u64::from(full.height);
    let mut varying = none.clone();
    varying.alpha = AlphaContent::Varying;
    varying.alpha_hist.eq255 = 0;
    use AlphaPolicy::*;
    // (policy, analysis, swizzle, BC1 offered, BC3 offered)
    let table = [
        (Remove, Some(none), None, true, false),
        (Remove, Some(&varying), None, true, false),
        (Remove, None, None, true, true),
        (Data, Some(none), None, true, false),
        (Data, Some(&full), None, true, false),
        (Data, Some(&varying), None, false, true),
        (Data, None, None, false, true),
        (Data, Some(none), Some("rgbr"), false, true),
        (Data, Some(&varying), Some("rgb1"), true, false),
        (Cutout, Some(&varying), None, true, true),
        (Blend, Some(&varying), None, true, true),
        (CutoutBlend, Some(&varying), None, true, true),
    ];
    let mut types = 0;
    for target in [Target::Cs, Target::Vanilla] {
        for st in Subtype::ALL {
            let allowed = sdc_gui::model::format_rule::allowed(st, target);
            let has = |f: Format| allowed.iter().any(|p| p.0 == f);
            // A grey map and complex grass take neither, so BC3 is never hidden where it would stay BC3 (Note NH).
            assert_eq!(has(Format::Bc1), has(Format::Bc3), "{target:?} {st:?}");
            if !has(Format::Bc3) {
                continue;
            }
            types += 1;
            for (policy, analysis, swizzle, bc1, bc3) in table {
                let at = format!("{target:?} {st:?} {policy:?} {swizzle:?}");
                let mut job = item.job.clone().unwrap();
                job.shader = None;
                job.profile = REG.base_profile(target, st);
                job.profile.alpha.policy = policy;
                job.profile.channels.swizzle = swizzle.map(Into::into);
                let offered = |job: &engine::policy::ResolvedJob, f: Format| {
                    let all = texture_encodings(target, job, analysis, None, false);
                    all.iter().any(|((x, _), _)| *x == f)
                };
                let bc7 = allowed.iter().find(|p| p.0 == Format::Bc7).unwrap();
                (job.profile.format, job.profile.color.tag) = *bc7;
                // The empty alpha of a complex material is written as 0, which BC1 cannot store.
                let zero = st == Subtype::ComplexMaterial && policy == Data;
                // The columns are fixed values, landscape diffuse included: the lock is pinned in `landscape_bc1.rs`.
                let want = (bc1 && !zero, bc3 || zero);
                let got = (offered(&job, Format::Bc1), offered(&job, Format::Bc3));
                assert_eq!(got, want, "{at}");
                for f in [Format::Bc1, Format::Bc3] {
                    job.profile.format = f;
                    assert!(offered(&job, f), "{at}: the stored {f:?} stays listed");
                }
            }
        }
    }
    assert!(types > 10, "{types}");
}

/// Note PA1: a helper assigned to a packed map's alpha counts as an alpha kept, also an all-white one; the recipe's own opaque
/// default does not.
#[test]
fn a_helper_in_a_packed_alpha_keeps_bc3_offered() {
    use engine::presets::AlphaContent;
    use sdc_gui::model::{fields::texture_encodings, AppModel};
    let d = tempfile::tempdir().unwrap();
    const AO: &str = "landscape/rock01_ao.png";
    let mut m = pbr_opened_plain(d.path());
    image::GrayImage::from_pixel(64, 64, image::Luma([255]))
        .save(d.path().join("textures").join(AO))
        .unwrap();
    m.replan();
    let idle = |m: &mut AppModel| assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let pack = m.items.iter().find(|i| i.key.ends_with("rock01_rmaos"));
    let pack = pack.expect("the packed output").key.clone();
    m.set_field(&pack, "alpha.policy", serde_json::json!("data"));
    idle(&mut m);
    let offered = |m: &AppModel| {
        let i = m.item(&pack).unwrap();
        let a = i.analysis.as_deref().unwrap();
        assert_eq!(a.alpha, AlphaContent::Constant255, "premise");
        let all = texture_encodings(
            Target::Cs,
            i.job.as_ref().unwrap(),
            Some(a),
            i.source.as_ref(),
            false,
        );
        [Format::Bc1, Format::Bc3].map(|f| all.iter().any(|((x, _), _)| *x == f))
    };
    assert_eq!(offered(&m), [true, false], "the default specular");
    m.set_channel_helper(&pack, 3, Some(AO));
    idle(&mut m);
    assert_eq!(offered(&m), [false, true], "a white helper");
    m.set_field(&pack, "alpha.policy", serde_json::json!("remove"));
    idle(&mut m);
    assert_eq!(offered(&m), [true, false], "removed all the same");
}

/// Note PA5: a colour texture's own pickers leave out the formats that keep one or two channels. Every other type keeps
/// them, and so do the stored format and the list of a profile alone (bulk, Presets).
#[test]
fn a_colour_texture_is_not_offered_one_or_two_channels() {
    use engine::config::Category;
    use sdc_gui::model::fields::texture_encodings;
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let item = m.item("landscape/rock01.png").unwrap();
    let (mut colour, mut other) = (0, 0);
    for target in [Target::Cs, Target::Vanilla] {
        for st in Subtype::ALL {
            let mut job = item.job.clone().unwrap();
            job.shader = None;
            job.profile = REG.base_profile(target, st);
            let was = job.profile.format;
            let mut deep = item.source.unwrap();
            deep.bit_depth = 16;
            for f in [
                Format::Bc4,
                Format::Bc5,
                Format::R8,
                Format::L16,
                Format::Rg8,
            ] {
                let of =
                    |all: Vec<((Format, ColorTag), String)>| all.iter().any(|((x, _), _)| *x == f);
                let a = item.analysis.as_deref();
                let offered = |job: &engine::policy::ResolvedJob| {
                    of(texture_encodings(target, job, a, Some(&deep), false))
                };
                job.profile.format = was;
                let keeps = st.category() != Category::Color;
                assert!(keeps || was != f, "{st:?} is {f:?} by default");
                if was == f || !of(encoding_options(target, &job.profile)) {
                    continue;
                }
                *(if keeps { &mut other } else { &mut colour }) += 1;
                // Note NZ1 and IP3 judge a normal's.
                if st.category() != Category::Normal {
                    assert_eq!(offered(&job), keeps, "{target:?} {st:?} {f:?}");
                }
                job.profile.format = f;
                assert!(offered(&job), "{target:?} {st:?}: the stored {f:?}");
            }
        }
    }
    assert!(colour > 0 && other > 0, "both were met: {colour} {other}");
}

/// Note NZ1: a `pbr_normal`'s list is a plain normal's plus the two-channel formats, so the pick that retypes is the
/// only entry the plain type refuses.
#[test]
fn a_pbr_normal_list_adds_only_the_two_channel_formats() {
    let of = |st| engine::policy::allowed_encodings(st, Target::Cs);
    let plain = of(Subtype::Normal);
    let added: Vec<_> = of(Subtype::PbrNormal)
        .into_iter()
        .filter(|p| !plain.contains(p))
        .collect();
    assert_eq!(
        added,
        [
            (Format::Bc5, ColorTag::Unorm),
            (Format::Rg8, ColorTag::Unorm)
        ]
    );
    assert_eq!(of(Subtype::PbrNormal).len(), plain.len() + 2);
}

/// Note NS11 (owner Q-A): the set editor has no tag control, so its Format list (`encoding_options`) keeps the pair
/// labels. Under cs a type takes one BC7 tag: sRGB for PBR colour, linear for the rest.
#[test]
fn the_set_editor_still_offers_pair_labels() {
    let labels = |st| -> Vec<String> {
        encoding_options(Target::Cs, &REG.base_profile(Target::Cs, st))
            .into_iter()
            .map(|(_, l)| l)
            .collect()
    };
    let (pbr, plain) = (labels(Subtype::PbrAlbedo), labels(Subtype::Diffuse));
    assert!(pbr.contains(&"BC7 · sRGB".to_string()), "{pbr:?}");
    assert!(plain.contains(&"BC7 · linear".to_string()), "{plain:?}");
}

/// Note PP: a row the packed flow decides shows no ↺, though the normal's own entry holds the same value, and the Alpha
/// header says the flow has it instead of "not used". The guard row keeps its ↺ for the ticks that are the user's.
#[test]
fn a_packed_normals_flow_rows_have_no_reset() {
    use sdc_gui::model::panel_groups::{panel_views, summary, SummaryExtra};
    let own = "alpha.policy = \"data\"\nalpha.exact_opaque = false\n";
    for (extra, guard_edited) in [("", false), ("encoder.channel_guard.r = true\n", true)] {
        let d = tempfile::tempdir().unwrap();
        let toml = format!(
            "[files.\"x_flow.png\"]\nhelper.role = \"hairflow\"\n[files.\"x_n.png\"]\n{own}{extra}"
        );
        let m = flat_fixture(d.path(), &["x.png", "x_n.png", "x_flow.png"], &toml);
        let job = m.item("x_n.png").unwrap().job.as_ref().unwrap();
        assert!(job.fill.is_some(), "premise: {:?}", job.status);
        let views = panel_views(Target::Cs, job);
        let row = |f: &str| views.iter().find(|v| v.field == f).unwrap();
        for f in ["subtype", "alpha.policy"] {
            assert_eq!(
                (row(f).lock, row(f).edited),
                (Some(PACKED_LOCK), false),
                "{f}"
            );
        }
        let guard = row(CHANNEL_GUARD);
        assert_eq!((guard.lock, guard.edited), (None, guard_edited));
        let none = SummaryExtra { channels: None };
        let head = summary(PanelGroup::Alpha, &views, Target::Cs, &job.profile, &none);
        assert_eq!((head.text.as_str(), head.changed), (PACKED_LOCK, false));
    }
}
