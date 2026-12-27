//! Helper textures Task 2 (Note DY): hand-set packed fill targets, `helper.read` and `helper.invert` on packed sources.
use engine::api::*;
use engine::config::*;
use engine::events::*;
use engine::helper::{FillTarget, HelperRead, HelperSel};
use engine::image::{Rgba32F, SourceInfo};
use engine::pack::assemble::assemble_channels_with;
use engine::pack::*;
use engine::policy::*;
use image::{ImageBuffer, Luma};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use ChannelNeed::*;
use RawMap::*;

fn raw(files: &[(&str, RawMap)]) -> Vec<RawInput> {
    files
        .iter()
        .map(|(f, r)| RawInput {
            path: PathBuf::from(f),
            role: *r,
        })
        .collect()
}

fn fills(ids: &[&str]) -> HelperSel {
    HelperSel {
        fills: Some(ids.iter().map(|t| FillTarget::parse(t).unwrap()).collect()),
        ..Default::default()
    }
}

fn sel(entries: Vec<(&str, HelperSel)>) -> BTreeMap<PathBuf, HelperSel> {
    entries
        .into_iter()
        .map(|(p, s)| (PathBuf::from(p), s))
        .collect()
}

fn src(f: &str, role: RawMap) -> ChannelNeed {
    Source {
        path: PathBuf::from(f),
        role,
        invert: false,
        channel: None,
    }
}

fn reason<'a>(u: &'a [Unused], f: &str) -> &'a str {
    &u.iter()
        .find(|u| u.path == Path::new(f))
        .unwrap_or_else(|| panic!("{f} is not unused: {u:?}"))
        .reason
}

#[test]
fn no_selection_is_byte_for_byte_recipes_for_with() {
    let roles: Vec<RawMap> = RawMap::INPUTS.into_iter().chain([Rmaos]).collect();
    let empty = BTreeMap::new();
    for mask in 0u32..(1 << roles.len()) {
        let mut files: Vec<RawInput> = roles
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, r)| RawInput {
                path: PathBuf::from(format!("x_{}.png", r.id())),
                role: *r,
            })
            .collect();
        // A second source of the first role (M13).
        if let Some(first) = files.first().cloned() {
            files.push(RawInput {
                path: PathBuf::from(format!("b_{}.png", first.role.id())),
                role: first.role,
            });
        }
        for target in [Target::Cs, Target::Vanilla] {
            for recipe in [PackRecipe::Auto, PackRecipe::Rmaos, PackRecipe::Rfaos] {
                for complex in [false, true] {
                    assert_eq!(
                        recipes_for_sel(target, &files, recipe, complex, &empty),
                        recipes_for_with(target, &files, recipe, complex),
                        "{target:?} {recipe:?} {complex} {files:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn hand_fills_move_roughness_to_rmaos_g() {
    let files = raw(&[("x_metallic.png", Metallic), ("x_roughness.png", Roughness)]);
    let (r, u) = recipes_for_sel(
        Target::Cs,
        &files,
        PackRecipe::Auto,
        false,
        &sel(vec![("x_roughness.png", fills(&["rmaos.g"]))]),
    );
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].kind, RecipeKind::Rmaos);
    assert_eq!(r[0].channels[0], Missing(Slot::Roughness));
    assert_eq!(r[0].channels[1], src("x_roughness.png", Roughness));
    assert_eq!(
        reason(&u, "x_metallic.png"),
        "rmaos.g is filled by x_roughness.png"
    );
}

#[test]
fn hand_fill_creates_parallax() {
    let files = raw(&[("x_mask.png", Height)]);
    let s = HelperSel {
        role: Some(engine::helper::HelperRole::Raw(Height)),
        ..fills(&["p.r"])
    };
    let (r, u) = recipes_for_sel(
        Target::Cs,
        &files,
        PackRecipe::Auto,
        false,
        &sel(vec![("x_mask.png", s)]),
    );
    assert!(u.is_empty(), "{u:?}");
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].kind, RecipeKind::Parallax);
    assert_eq!(r[0].channels[0], src("x_mask.png", Height));
}

#[test]
fn hand_fill_creates_rmaos_with_suggested_sources() {
    // A lone specular starts no `_rmaos`; a hand-set fill does, and the specular then takes its A as today.
    let files = raw(&[("x_mask.png", Height), ("x_specular.png", Specular)]);
    let (r, u) = recipes_for_sel(
        Target::Cs,
        &files,
        PackRecipe::Auto,
        false,
        &sel(vec![("x_mask.png", fills(&["rmaos.b"]))]),
    );
    assert!(u.is_empty(), "{u:?}");
    assert_eq!(r[0].kind, RecipeKind::Rmaos);
    assert_eq!(r[0].channels[2], src("x_mask.png", Height));
    assert_eq!(r[0].channels[3], src("x_specular.png", Specular));
    assert_eq!(r[0].channels[0], Missing(Slot::Roughness));
}

#[test]
fn env_m_rejects_g() {
    let files = raw(&[("x_ao.png", Ao)]);
    let (r, u) = recipes_for_sel(
        Target::Vanilla,
        &files,
        PackRecipe::Auto,
        false,
        &sel(vec![("x_ao.png", fills(&["m.g"]))]),
    );
    assert!(r.is_empty(), "{r:?}");
    assert!(
        reason(&u, "x_ao.png").contains("the env-mask _m has only R"),
        "{u:?}"
    );
    // `rmaos.r` under vanilla is no target either.
    let (r, u) = recipes_for_sel(
        Target::Vanilla,
        &files,
        PackRecipe::Auto,
        false,
        &sel(vec![("x_ao.png", fills(&["rmaos.r"]))]),
    );
    assert!(r.is_empty(), "{r:?}");
    assert!(reason(&u, "x_ao.png").contains("rmaos.r"), "{u:?}");
}

#[test]
fn hand_fill_glossiness_into_roughness_is_inverted() {
    let files = raw(&[("x_mask.png", Glossiness), ("x_ao.png", Ao)]);
    let (r, _) = recipes_for_sel(
        Target::Cs,
        &files,
        PackRecipe::Auto,
        false,
        &sel(vec![("x_mask.png", fills(&["rmaos.r"]))]),
    );
    assert_eq!(
        r[0].channels[0],
        Source {
            path: "x_mask.png".into(),
            role: Glossiness,
            invert: true,
            channel: None
        }
    );
}

/// Note PR4: a hand-set fill is stored inverted only for glossiness into a roughness channel and roughness into the
/// complex `_m` G, and `helper.invert` flips that, over every fillable role and packed target. Catches an inversion
/// read from the role alone (gloss into `_m` G, or into A, inverted) or from the slot alone.
#[test]
fn hand_fill_inversion_follows_role_and_slot() {
    let targets: [(Target, PackRecipe, bool, &str, RecipeKind, usize); 14] = [
        (
            Target::Cs,
            PackRecipe::Auto,
            false,
            "rmaos.r",
            RecipeKind::Rmaos,
            0,
        ),
        (
            Target::Cs,
            PackRecipe::Auto,
            false,
            "rmaos.g",
            RecipeKind::Rmaos,
            1,
        ),
        (
            Target::Cs,
            PackRecipe::Auto,
            false,
            "rmaos.b",
            RecipeKind::Rmaos,
            2,
        ),
        (
            Target::Cs,
            PackRecipe::Auto,
            false,
            "rmaos.a",
            RecipeKind::Rmaos,
            3,
        ),
        (
            Target::Cs,
            PackRecipe::Rfaos,
            false,
            "rfaos.r",
            RecipeKind::Rfaos,
            0,
        ),
        (
            Target::Cs,
            PackRecipe::Rfaos,
            false,
            "rfaos.g",
            RecipeKind::Rfaos,
            1,
        ),
        (
            Target::Cs,
            PackRecipe::Rfaos,
            false,
            "rfaos.b",
            RecipeKind::Rfaos,
            2,
        ),
        (
            Target::Cs,
            PackRecipe::Rfaos,
            false,
            "rfaos.a",
            RecipeKind::Rfaos,
            3,
        ),
        (
            Target::Cs,
            PackRecipe::Auto,
            false,
            "p.r",
            RecipeKind::Parallax,
            0,
        ),
        (
            Target::Vanilla,
            PackRecipe::Auto,
            true,
            "m.r",
            RecipeKind::CpmM,
            0,
        ),
        (
            Target::Vanilla,
            PackRecipe::Auto,
            true,
            "m.g",
            RecipeKind::CpmM,
            1,
        ),
        (
            Target::Vanilla,
            PackRecipe::Auto,
            true,
            "m.b",
            RecipeKind::CpmM,
            2,
        ),
        (
            Target::Vanilla,
            PackRecipe::Auto,
            true,
            "m.a",
            RecipeKind::CpmM,
            3,
        ),
        (
            Target::Vanilla,
            PackRecipe::Auto,
            false,
            "m.r",
            RecipeKind::VanillaM,
            0,
        ),
    ];
    let automatic = [
        (Glossiness, "rmaos.r"),
        (Glossiness, "rfaos.r"),
        (Roughness, "m.g"),
    ];
    for (target, recipe, complex, id, kind, ch) in targets {
        for role in RawMap::ALL {
            for helper_invert in [false, true] {
                let files = raw(&[("x_h.png", role)]);
                let s = HelperSel {
                    invert: helper_invert,
                    ..fills(&[id])
                };
                let (r, u) =
                    recipes_for_sel(target, &files, recipe, complex, &sel(vec![("x_h.png", s)]));
                let at = format!("{role:?} -> {id} ({kind:?}), helper.invert {helper_invert}");
                let r = r
                    .iter()
                    .find(|r| r.kind == kind)
                    .unwrap_or_else(|| panic!("{at}: {u:?}"));
                let Source { path, invert, .. } = &r.channels[ch] else {
                    panic!("{at}: {:?}", r.channels[ch]);
                };
                assert_eq!(path, Path::new("x_h.png"), "{at}");
                assert_eq!(
                    *invert,
                    automatic.contains(&(role, id)) ^ helper_invert,
                    "{at}"
                );
            }
        }
    }
}

#[test]
fn read_and_invert_apply_to_suggested_slot() {
    let files = raw(&[("x_gloss.png", Glossiness)]);
    let s = HelperSel {
        read: Some(HelperRead::G),
        invert: true,
        ..Default::default()
    };
    let (r, _) = recipes_for_sel(
        Target::Cs,
        &files,
        PackRecipe::Auto,
        false,
        &sel(vec![("x_gloss.png", s)]),
    );
    assert_eq!(
        r[0].channels[0],
        Source {
            path: "x_gloss.png".into(),
            role: Glossiness,
            invert: false,
            channel: Some(1)
        }
    );
}

#[test]
fn two_assigned_helpers_first_by_path_wins() {
    let files = raw(&[("b_ao.png", Ao), ("a_ao.png", Ao)]);
    let (r, u) = recipes_for_sel(
        Target::Cs,
        &files,
        PackRecipe::Auto,
        false,
        &sel(vec![
            ("a_ao.png", fills(&["rmaos.b"])),
            ("b_ao.png", fills(&["rmaos.b"])),
        ]),
    );
    assert_eq!(r[0].channels[2], src("a_ao.png", Ao));
    assert_eq!(reason(&u, "b_ao.png"), "rmaos.b is filled by a_ao.png");
}

fn role(r: RawMap) -> HelperSel {
    HelperSel {
        role: Some(engine::helper::HelperRole::Raw(r)),
        ..Default::default()
    }
}

/// Fix round 1 (Ruling 8): a hand-set role is assigned and beats a name-guessed source of its role.
#[test]
fn hand_role_beats_name_guessed_source() {
    let files = raw(&[("x_ao.png", Ao), ("x_mask.png", Ao)]);
    let (r, u) = recipes_for_sel(
        Target::Cs,
        &files,
        PackRecipe::Auto,
        false,
        &sel(vec![("x_mask.png", role(Ao))]),
    );
    assert_eq!(r[0].channels[2], src("x_mask.png", Ao));
    assert!(reason(&u, "x_ao.png").contains("x_mask.png"), "{u:?}");
}

/// Fix round 1 (Ruling 8): a hand-set role and a hand-set fill on one channel are both assigned; first by path wins.
#[test]
fn hand_role_and_hand_fill_first_by_path_wins() {
    // The role sorts first: it keeps `rmaos.b`.
    let files = raw(&[("a_mask.png", Ao), ("b_mask.png", Height)]);
    let (r, u) = recipes_for_sel(
        Target::Cs,
        &files,
        PackRecipe::Auto,
        false,
        &sel(vec![
            ("a_mask.png", role(Ao)),
            ("b_mask.png", fills(&["rmaos.b"])),
        ]),
    );
    assert_eq!(r[0].channels[2], src("a_mask.png", Ao));
    assert_eq!(reason(&u, "b_mask.png"), "rmaos.b is filled by a_mask.png");
    // The fill sorts first: it takes `rmaos.b`.
    let files = raw(&[("a_mask.png", Height), ("b_mask.png", Ao)]);
    let (r, u) = recipes_for_sel(
        Target::Cs,
        &files,
        PackRecipe::Auto,
        false,
        &sel(vec![
            ("a_mask.png", fills(&["rmaos.b"])),
            ("b_mask.png", role(Ao)),
        ]),
    );
    assert_eq!(r[0].channels[2], src("a_mask.png", Height));
    assert_eq!(reason(&u, "b_mask.png"), "rmaos.b is filled by a_mask.png");
}

/// One in-memory pure-red 64x64 source assembled into R.
fn assemble_red(channel: Option<u8>) -> engine::pack::assemble::Assembled {
    let p = PathBuf::from("x_red.png");
    let channels = [
        ChannelSource::Source {
            path: p.clone(),
            role: Roughness,
            invert: false,
            channel,
        },
        ChannelSource::MirrorR,
        ChannelSource::MirrorR,
        ChannelSource::Opaque,
    ];
    let sources = [PackSource {
        read: None,
        path: p,
        role: Roughness,
        stamp: None,
    }];
    let info = SourceInfo {
        bit_depth: 8,
        channels: 3,
        has_alpha: false,
        is_float: false,
        stored_half: false,
        reread: false,
    };
    assemble_channels_with(
        &channels,
        &sources,
        GraySource::R,
        |_| Ok((64, 64)),
        |_| Ok((Rgba32F::new(64, 64, [1.0, 0.0, 0.0, 1.0]), info)),
    )
    .unwrap()
}

#[test]
fn luma_read_uses_luma_channel() {
    let a = assemble_red(Some(LUMA_CHANNEL));
    let r = a.image.px[0][0];
    assert!((r - 0.2126).abs() <= 1.0 / 255.0, "{r}");
    assert_eq!(
        ChannelSource::Source {
            path: "x_red.png".into(),
            role: Roughness,
            invert: false,
            channel: Some(LUMA_CHANNEL)
        }
        .provenance(GraySource::R),
        Some(engine::presets::Provenance::Source("x_red.png:luma".into()))
    );
}

#[test]
fn explicit_read_is_not_chan_not_gray() {
    assert!(assemble_red(Some(0)).non_gray.is_empty());
    assert_eq!(assemble_red(None).non_gray, [PathBuf::from("x_red.png")]);
}

fn gray(dir: &Path, name: &str) {
    let p = dir.join("in").join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(64, 64, |x, _| Luma([(x * 3) as u8]))
        .save(p)
        .unwrap();
}

fn plan(d: &Path, target: Target) -> Plan {
    let mut r = BatchRequest::new(vec![d.join("in")], d.join("out"), target);
    r.recursive = true;
    let rep = Reporter::new(Arc::new(VecSink::default()), "helper-packed");
    Engine::new()
        .unwrap()
        .plan(r, &rep, &CancelToken::default())
        .unwrap()
}

fn packed<'a>(p: &'a Plan, name: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.pack.is_some() && j.output.file_name().is_some_and(|n| n == name))
        .unwrap_or_else(|| panic!("no packed {name}"))
}

#[test]
fn value_fill_applies_only_without_helper() {
    let d = tempfile::tempdir().unwrap();
    for f in ["x.png", "x_roughness.png", "x_metallic.png"] {
        gray(d.path(), f);
    }
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[files.\"x_rmaos\".packing.fill]\nmetallic = 200\n",
    )
    .unwrap();
    let p = plan(d.path(), Target::Cs);
    let ch = &packed(&p, "x_rmaos.dds").pack.as_ref().unwrap().channels;
    assert!(matches!(ch[1], ChannelSource::Source { .. }), "{ch:?}");
    std::fs::remove_file(d.path().join("in/x_metallic.png")).unwrap();
    let p = plan(d.path(), Target::Cs);
    let ch = &packed(&p, "x_rmaos.dds").pack.as_ref().unwrap().channels;
    assert_eq!(
        ch[1],
        ChannelSource::Fill {
            role: Metallic,
            code: 200
        }
    );
}

/// Fix round 1: `packing.recipe = rfaos` holds for an `_rfaos` only a hand-set fill builds (no source starts one).
#[test]
fn configured_rfaos_builds_for_hand_fill_alone() {
    for (file, key, ch) in [
        ("x_specular.png", "x_specular", 3usize),
        ("x_metallic.png", "x_metallic", 0),
    ] {
        let d = tempfile::tempdir().unwrap();
        for f in ["x.png", file] {
            gray(d.path(), f);
        }
        let target = ["rfaos.r", "rfaos.g", "rfaos.b", "rfaos.a"][ch];
        std::fs::write(
            d.path().join("in/sdc.toml"),
            format!(
                "[files.\"x_rfaos\".packing]\nrecipe = \"rfaos\"\n[files.\"{key}\"]\nhelper.fills = [\"{target}\"]\n"
            ),
        )
        .unwrap();
        let p = plan(d.path(), Target::Cs);
        let ch_src = &packed(&p, "x_rfaos.dds").pack.as_ref().unwrap().channels[ch];
        match ch_src {
            ChannelSource::Source { path, .. } => assert!(path.ends_with(file), "{path:?}"),
            other => panic!("{file}: {target} is {other:?}"),
        }
        assert!(
            !p.jobs
                .iter()
                .any(|j| j.pack.is_some() && j.output.ends_with("x_rmaos.dds")),
            "{file}: no _rmaos"
        );
    }
}

/// Final review I2: `if-changed` sees a helper moved to another packed channel, added to a second one, or taken off
/// one it shared; every record names the channels (Note FM12), so a hand fill on the suggested channel changes
/// nothing. The steps use G:
/// a move into A (the review's input) already re-encoded before this fix by another path, so it is checked last.
#[test]
fn if_changed_sees_a_packed_channel_move() {
    let d = tempfile::tempdir().unwrap();
    for f in ["x_roughness.png", "x_ao.png"] {
        gray(d.path(), f);
    }
    let run = |fills: Option<&str>| {
        let toml = fills.map_or(String::new(), |f| {
            format!("[files.\"x_ao\"]\nhelper.fills = [{f}]\n")
        });
        std::fs::write(d.path().join("in/sdc.toml"), toml).unwrap();
        let mut r = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
        r.recursive = true;
        r.on_existing = OnExisting::IfChanged;
        let rep = Reporter::new(Arc::new(NullSink), "helper-packed");
        let e = Engine::new().unwrap();
        let p = e.plan(r, &rep, &CancelToken::default()).unwrap();
        let s = e.run(p, &rep, &CancelToken::default()).unwrap();
        (s.converted, s.up_to_date)
    };
    assert_eq!(run(None), (1, 0));
    assert_eq!(run(None), (0, 1), "nothing changed");
    let m = engine::manifest::Manifest::at(&d.path().join("out"))
        .load()
        .unwrap();
    let e = m.values().next().unwrap();
    assert!(
        e.sources
            .iter()
            .all(|s| s.fill.as_deref().is_some_and(|f| f.starts_with("ch:"))),
        "a default placement records its channels: {:?}",
        e.sources
    );
    // A hand fill on the suggested channel is the same record.
    assert_eq!(run(Some("\"rmaos.b\"")), (0, 1), "hand-set, same channel");
    assert_eq!(run(Some("\"rmaos.g\"")), (1, 0), "(a) B moved to G");
    assert_eq!(run(Some("\"rmaos.g\"")), (0, 1));
    assert_eq!(run(Some("\"rmaos.b\"")), (1, 0), "G moved back to B");
    assert_eq!(
        run(Some("\"rmaos.b\", \"rmaos.g\"")),
        (1, 0),
        "(b) a second channel"
    );
    assert_eq!(run(Some("\"rmaos.b\", \"rmaos.g\"")), (0, 1));
    assert_eq!(run(Some("\"rmaos.b\"")), (1, 0), "(c) Value on G");
    assert_eq!(run(None), (0, 1), "suggested again: the same channels");
    assert_eq!(run(Some("\"rmaos.a\"")), (1, 0), "the review's B to A");
    assert_eq!(run(Some("\"rmaos.a\"")), (0, 1));
}

/// Note HS3: a glossiness in R (inverted) and A (plain) stays mixed when `helper.invert` flips both, so only the
/// recorded inverted channels tell the two apart.
#[test]
fn if_changed_sees_an_invert_toggle_on_a_mixed_source() {
    let d = tempfile::tempdir().unwrap();
    gray(d.path(), "x_glossiness.png");
    let run = |invert: bool| {
        let mut toml =
            "[files.\"x_glossiness\"]\nhelper.fills = [\"rmaos.r\", \"rmaos.a\"]\n".to_string();
        if invert {
            toml.push_str("helper.invert = true\n");
        }
        std::fs::write(d.path().join("in/sdc.toml"), toml).unwrap();
        let mut r = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
        r.recursive = true;
        r.on_existing = OnExisting::IfChanged;
        let rep = Reporter::new(Arc::new(NullSink), "helper-packed");
        let e = Engine::new().unwrap();
        let p = e.plan(r, &rep, &CancelToken::default()).unwrap();
        let s = e.run(p, &rep, &CancelToken::default()).unwrap();
        (s.converted, s.up_to_date)
    };
    assert_eq!(run(false), (1, 0));
    assert_eq!(run(false), (0, 1));
    // Precondition: the glossiness feeds R inverted and A plain.
    let p = plan(d.path(), Target::Cs);
    let ch = &packed(&p, "x_rmaos.dds").pack.as_ref().unwrap().channels;
    let gloss = |c: &ChannelSource, inv: bool| {
        matches!(c, ChannelSource::Source { path, invert, .. }
            if *invert == inv && path.ends_with("x_glossiness.png"))
    };
    assert!(gloss(&ch[0], true) && gloss(&ch[3], false), "{ch:?}");
    assert_eq!(run(true), (1, 0), "the toggle flips R and A");
    assert_eq!(run(true), (0, 1));
    assert_eq!(run(false), (1, 0), "and back");
}

/// Note PR4: a hand-set glossiness is written (RGBA8) inverted into `_rmaos` R and as it is into A, and only R's
/// serialised provenance carries `1-`.
#[test]
fn hand_filled_glossiness_is_written_inverted_only_into_roughness() {
    let d = tempfile::tempdir().unwrap();
    gray(d.path(), "x_glossiness.png");
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[files.\"x_glossiness\"]\nhelper.fills = [\"rmaos.r\", \"rmaos.a\"]\n",
    )
    .unwrap();
    let mut r = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
    r.recursive = true;
    r.overrides = vec![engine::overrides::parse_set("format=rgba8").unwrap()];
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "helper-packed");
    let e = Engine::new().unwrap();
    let p = e.plan(r, &rep, &CancelToken::default()).unwrap();
    e.run(p, &rep, &CancelToken::default()).unwrap();
    let planned = sink
        .take()
        .iter()
        .find_map(|ev| match &ev.kind {
            EventKind::FilePlanned { job } if job.output.ends_with("x_rmaos.dds") => {
                Some(serde_json::to_value(&**job).unwrap())
            }
            _ => None,
        })
        .expect("x_rmaos.dds is planned");
    let prov = &planned["provenance"];
    assert_eq!(prov["pack.r"], "source:1-x_glossiness.png:R");
    assert_eq!(prov["pack.a"], "source:x_glossiness.png:R");
    let f =
        engine::dds::read_dds(&std::fs::read(d.path().join("out/x_rmaos.dds")).unwrap()).unwrap();
    let (w, h, range) = f.levels[0].clone();
    let engine::decode::Decoded::Ldr(px) =
        engine::decode::decode_level(f.format, w, h, &f.data[range]).unwrap()
    else {
        panic!("x_rmaos.dds: not LDR");
    };
    for (i, q) in px.iter().enumerate() {
        let g = ((i as u32 % 64) * 3) as u8;
        assert_eq!((q[0], q[3]), (255 - g, g), "texel {i}");
    }
}

/// Final re-review I2: two hand-set sources of one role (both `orm`) swap a channel; every slot either way holds a
/// source its role could fill, so only the exact channel list tells the layouts apart.
#[test]
fn if_changed_sees_a_channel_move_between_same_role_helpers() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("in")).unwrap();
    ImageBuffer::from_fn(64, 64, |x, _| Luma([(x * 3) as u8]))
        .save(d.path().join("in/x_ao.png"))
        .unwrap();
    ImageBuffer::from_fn(64, 64, |_, y| Luma([255 - (y * 3) as u8]))
        .save(d.path().join("in/x_metallic.png"))
        .unwrap();
    let run = |a: &str, b: &str| {
        std::fs::write(
            d.path().join("in/sdc.toml"),
            format!(
                "[files.\"x_ao\"]\nhelper.role = \"orm\"\nhelper.fills = [{a}]\n\
                 [files.\"x_metallic\"]\nhelper.role = \"orm\"\nhelper.fills = [{b}]\n"
            ),
        )
        .unwrap();
        let mut r = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
        r.recursive = true;
        r.on_existing = OnExisting::IfChanged;
        let rep = Reporter::new(Arc::new(NullSink), "helper-packed");
        let e = Engine::new().unwrap();
        let p = e.plan(r, &rep, &CancelToken::default()).unwrap();
        let s = e.run(p, &rep, &CancelToken::default()).unwrap();
        (s.converted, s.up_to_date)
    };
    let (a1, b1) = ("\"rmaos.r\"", "\"rmaos.g\", \"rmaos.b\"");
    let (a2, b2) = ("\"rmaos.r\", \"rmaos.b\"", "\"rmaos.g\"");
    assert_eq!(run(a1, b1), (1, 0));
    assert_eq!(run(a1, b1), (0, 1), "nothing changed");
    assert_eq!(run(a2, b2), (1, 0), "B moved from x_metallic to x_ao");
    assert_eq!(run(a2, b2), (0, 1));
}

#[test]
fn plan_honours_hand_set_fills() {
    let d = tempfile::tempdir().unwrap();
    for f in ["x.png", "x_roughness.png", "x_metallic.png"] {
        gray(d.path(), f);
    }
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[files.\"x_roughness\"]\nhelper.fills = [\"rmaos.g\"]\nhelper.read = \"luma\"\n",
    )
    .unwrap();
    let p = plan(d.path(), Target::Cs);
    let ch = &packed(&p, "x_rmaos.dds").pack.as_ref().unwrap().channels;
    match &ch[1] {
        ChannelSource::Source { path, channel, .. } => {
            assert!(path.ends_with("x_roughness.png"), "{path:?}");
            assert_eq!(*channel, Some(LUMA_CHANNEL));
        }
        other => panic!("G is {other:?}"),
    }
    assert!(
        !matches!(ch[0], ChannelSource::Source { .. }),
        "R lost its source: {ch:?}"
    );
}

/// Note PP: a hair flow starts no packed output and takes no packed channel, whatever its fill list holds, and is no
/// source of its own either. Catches the list forcing a recipe before the role is looked at.
#[test]
fn a_hair_flow_never_packs() {
    let files = raw(&[("x_flow.png", HairFlow), ("x_specular.png", Specular)]);
    let only_n = "a hair flow only fills N blue + alpha";
    for (target, complex, list, why) in [
        (Target::Cs, false, Some(&["rmaos.r"][..]), only_n),
        (Target::Cs, false, Some(&["p.r", "n.ba"][..]), only_n),
        (Target::Vanilla, true, Some(&["m.r"][..]), only_n),
        (Target::Cs, false, None, only_n),
        (
            Target::Cs,
            false,
            Some(&[][..]),
            "helper.fills is empty: not used",
        ),
    ] {
        let s = HelperSel {
            role: Some(engine::helper::HelperRole::Raw(HairFlow)),
            ..list.map(fills).unwrap_or_default()
        };
        let (r, u) = recipes_for_sel(
            target,
            &files,
            PackRecipe::Auto,
            complex,
            &sel(vec![("x_flow.png", s)]),
        );
        assert!(r.is_empty(), "{list:?}: {r:?}");
        assert_eq!(reason(&u, "x_flow.png"), why, "{list:?}");
    }
}

/// `in/<name>` in grey: `lo` at the left edge and one code more with each texel, so the texels tell the files apart.
fn ramp(dir: &Path, name: &str, lo: u8) {
    let p = dir.join("in").join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(64, 64, |x, _| Luma([lo + x as u8]))
        .save(p)
        .unwrap();
}

/// A plan of `in/` with uncompressed outputs, `sets` as `--set` and `edits` of its sets.
fn plan_named(d: &Path, sets: &[&str], edits: &[engine::sets::SetEdit]) -> Plan {
    let mut r = BatchRequest::new(vec![d.join("in")], d.join("out"), Target::Cs);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.set_edits = edits.to_vec();
    r.overrides = (sets.iter().chain(&["format=rgba8"]))
        .map(|s| engine::overrides::parse_set(s).unwrap())
        .collect();
    let rep = Reporter::new(Arc::new(NullSink), "helper-packed");
    Engine::new()
        .unwrap()
        .plan(r, &rep, &CancelToken::default())
        .unwrap()
}

/// The first row's left texel of `out/<name>` after a run of `p`.
fn first_texel(d: &Path, p: Plan, name: &str) -> [u8; 4] {
    let rep = Reporter::new(Arc::new(NullSink), "helper-packed");
    Engine::new()
        .unwrap()
        .run(p, &rep, &CancelToken::default())
        .unwrap();
    let f = engine::dds::read_dds(&std::fs::read(d.join("out").join(name)).unwrap()).unwrap();
    let (w, h, range) = f.levels[0].clone();
    match engine::decode::decode_level(f.format, w, h, &f.data[range]).unwrap() {
        engine::decode::Decoded::Ldr(px) => px[0],
        engine::decode::Decoded::Hdr(_) => panic!("{name}: not LDR"),
    }
}

/// The file names of the packed outputs, and every message about an unused map or a recipe that was not built.
fn packs(p: &Plan) -> (Vec<String>, Vec<String>) {
    use engine::codes::Code;
    let mut names: Vec<String> = (p.jobs.iter().filter(|j| j.pack.is_some()))
        .map(|j| j.output.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let said = (p.jobs.iter().flat_map(|j| &j.warnings))
        .filter(|w| matches!(w.code, Code::PackUnusedInput | Code::PackRecipeUnbuildable))
        .map(|w| w.message.clone())
        .collect();
    (names, said)
}

fn helper<'a>(p: &'a Plan, name: &str) -> &'a engine::helper::report::HelperReport {
    p.helpers
        .iter()
        .find(|h| h.path.ends_with(name))
        .unwrap_or_else(|| panic!("no report for {name}"))
}

/// The plan's `helper.fills` ids and its skipped ones with their reasons.
fn went(p: &Plan, name: &str) -> (Vec<String>, Vec<(String, String)>) {
    let h = helper(p, name);
    let skipped = h.skipped_targets.iter();
    (
        h.fills.iter().map(FillTarget::id).collect(),
        skipped.map(|(t, why)| (t.id(), why.clone())).collect(),
    )
}

const SKIN: &str = "set:x.shader=advanced_skin";
const FUZZ_G: &str = "the set packs _rfaos, whose G is fuzz, not metallic; use rfaos.g for fuzz, or set the packing recipe to rmaos for metallic";
const METAL_G: &str = "the set packs _rmaos, whose G is metallic, not fuzz; use rmaos.g for metallic, or pick the Advanced Skin shader for fuzz";

/// Note PY: a target under the other name of the packed output lands in the one the set packs and is a source for it: the
/// two reported sets, a written `rfaos` and a shader only the fixed map can follow, and a glossiness read from green.
/// Catches a target refused by its name, one dropped for the suggested source, and one that keeps neither read nor
/// inversion.
#[test]
fn an_rmaos_and_an_rfaos_target_are_one() {
    let list = |t: &str| format!("[files.x_roughness]\nhelper.fills = [\"{t}\"]\n");
    let recipe = |r: &str| format!("[files.x_{r}]\npacking.recipe = \"{r}\"\n");
    let gloss = "[files.x_mask]\nhelper.role = \"glossiness\"\nhelper.fills = [\"rmaos.r\"]\nhelper.read = \"g\"\n";
    let (ao, rough, mask) = ("x_ao.png", "x_roughness.png", "x_mask.png");
    // What, the maps, `sdc.toml`, `--set`, the suffix packed, and its R at the left edge.
    type Case<'a> = (&'a str, &'a [&'a str], String, &'a [&'a str], &'a str, u8);
    let cases: [Case; 7] = [
        (
            "report 1",
            &[ao, rough],
            list("rmaos.r"),
            &[SKIN],
            "rfaos",
            10,
        ),
        (
            "report 2",
            &[ao, rough],
            list("rfaos.r") + &recipe("rmaos"),
            &[SKIN],
            "rmaos",
            10,
        ),
        (
            "a written rfaos",
            &[rough],
            list("rmaos.r") + &recipe("rfaos"),
            &[],
            "rfaos",
            10,
        ),
        (
            "skin, alone",
            &[rough],
            list("rmaos.r"),
            &[SKIN],
            "rfaos",
            10,
        ),
        (
            "no skin, alone",
            &[rough],
            list("rfaos.r"),
            &[],
            "rmaos",
            10,
        ),
        (
            "gloss",
            &[ao, mask],
            gloss.into(),
            &[SKIN],
            "rfaos",
            255 - 80,
        ),
        (
            "inverted gloss",
            &[ao, mask],
            gloss.to_string() + "helper.invert = true\n",
            &[SKIN],
            "rfaos",
            80,
        ),
    ];
    let mut failed = vec![];
    for (what, files, toml, sets, suffix, want) in cases {
        let d = tempfile::tempdir().unwrap();
        gray(d.path(), "x.png");
        for f in files {
            match *f {
                "x_ao.png" => ramp(d.path(), f, 100),
                "x_roughness.png" => ramp(d.path(), f, 10),
                _ => ImageBuffer::from_pixel(64, 64, image::Rgb([20u8, 80, 140]))
                    .save(d.path().join("in").join(f))
                    .unwrap(),
            }
        }
        std::fs::write(d.path().join("in/sdc.toml"), toml).unwrap();
        let p = plan_named(d.path(), sets, &[]);
        let out = format!("x_{suffix}.dds");
        let got = packs(&p);
        if got != (vec![out.clone()], vec![]) {
            failed.push(format!("{what}: {got:?}"));
            continue;
        }
        let fixed = files.last().unwrap();
        let ids = went(&p, fixed);
        let ChannelSource::Source { path, .. } =
            &packed(&p, &out).pack.as_ref().unwrap().channels[0]
        else {
            failed.push(format!("{what}: R has no source"));
            continue;
        };
        if !path.ends_with(fixed) || ids != (vec![format!("{suffix}.r")], vec![]) {
            failed.push(format!("{what}: R from {path:?}, {ids:?}"));
        }
        let ao = if files.contains(&"x_ao.png") {
            100
        } else {
            255
        };
        let px = first_texel(d.path(), p, &out);
        if (px[0], px[2]) != (want, ao) {
            failed.push(format!("{what}: {px:?}"));
        }
    }
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

/// Note PY: green is metallic in one and fuzz in the other, so its name counts. The refusal keeps its reason when the same
/// list fills another channel or an alpha, and is the unused reason when nothing lands. Catches green taken for the other
/// map, and a reason lost to a target that landed.
#[test]
fn green_keeps_its_name_and_its_reason() {
    let d = tempfile::tempdir().unwrap();
    for f in ["x.png", "x_ao.png", "x_roughness.png", "x_mask.png"] {
        gray(d.path(), f);
    }
    let toml = |rough: &str, mask: &str| {
        let t = format!(
            "[files.x_roughness]\nhelper.fills = [{rough}]\n[files.x_mask]\nhelper.role = \"opacity\"\nhelper.fills = [{mask}]\n"
        );
        std::fs::write(d.path().join("in/sdc.toml"), t).unwrap();
    };
    let own = |v: &[&str]| -> Vec<String> { v.iter().map(|s| s.to_string()).collect() };
    let because = |v: &[(&str, &str)]| -> Vec<(String, String)> {
        v.iter()
            .map(|(t, w)| (t.to_string(), w.to_string()))
            .collect()
    };
    let diffuse = "file:**/x.png.subtype=diffuse";
    for (sets, suffix, green, why) in [
        (&[SKIN][..], "rfaos", "rmaos.g", FUZZ_G),
        (&[diffuse][..], "rmaos", "rfaos.g", METAL_G),
    ] {
        toml(
            &format!("\"cnr.a\", \"rmaos.r\", \"{green}\", \"rfaos.r\""),
            &format!("\"diffuse.a\", \"{green}\""),
        );
        let p = plan_named(d.path(), sets, &[]);
        let lines = engine::helper::report::skipped_lines(&p.helpers);
        assert_eq!(
            went(&p, "x_roughness.png"),
            (
                own(&[&format!("{suffix}.r")]),
                because(&[("cnr.a", "no _cnr planned"), (green, why)])
            )
        );
        assert_eq!(
            went(&p, "x_mask.png"),
            (own(&["diffuse.a"]), because(&[(green, why)]))
        );
        let line = format!("helper x_mask.png: {green} not filled: {why}");
        assert!(lines.contains(&line), "{lines:#?}");
        let j = packed(&p, &format!("x_{suffix}.dds"));
        assert!(
            matches!(
                j.pack.as_ref().unwrap().channels[1],
                ChannelSource::Default { .. }
            ),
            "{suffix} G"
        );
        // Alone, it lands nowhere and starts nothing: the AO packs the output.
        toml(&format!("\"{green}\""), "");
        let p = plan_named(d.path(), sets, &[]);
        assert_eq!(went(&p, "x_roughness.png"), (vec![], vec![]));
        let said = helper(&p, "x_roughness.png").not_used.clone().unwrap();
        assert!(said.contains(&format!("{green}: {why}")), "{said}");
    }
}

/// Note PY: the first file by path wins a channel, whichever name either uses, and the later one says so under the packed
/// name. Catches the exact name preferred.
#[test]
fn the_first_by_path_wins_whichever_name_it_uses() {
    let d = tempfile::tempdir().unwrap();
    gray(d.path(), "x.png");
    ramp(d.path(), "x_ao.png", 100);
    ramp(d.path(), "x_roughness.png", 10);
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[files.x_ao]\nhelper.fills = [\"rmaos.r\"]\n[files.x_roughness]\nhelper.fills = [\"rfaos.r\", \"rmaos.a\"]\n",
    )
    .unwrap();
    let p = plan_named(d.path(), &[SKIN], &[]);
    let lost = ("rfaos.r".to_string(), "filled by x_ao.png".to_string());
    assert_eq!(went(&p, "x_ao.png"), (vec!["rfaos.r".into()], vec![]));
    assert_eq!(
        went(&p, "x_roughness.png"),
        (vec!["rfaos.a".into()], vec![lost])
    );
    let px = first_texel(d.path(), p, "x_rfaos.dds");
    assert_eq!((px[0], px[3]), (100, 10));
}

/// Note PY: one fixed target fills both sets that use the file, one with an `_rmaos` and one with an `_rfaos`. Catches a
/// target bound to the output of the file's own set.
#[test]
fn a_shared_helper_fills_an_rmaos_and_an_rfaos() {
    let d = tempfile::tempdir().unwrap();
    for f in ["a/x.png", "b/y.png"] {
        gray(d.path(), f);
    }
    ramp(d.path(), "a/x_roughness.png", 10);
    ramp(d.path(), "a/x_ao.png", 60);
    ramp(d.path(), "b/y_ao.png", 100);
    let edits = [engine::sets::SetEdit::Share {
        file: "a/x_roughness.png".into(),
        to: "b/y".into(),
    }];
    let skin = ["set:b/y.shader=advanced_skin"];
    for t in ["rmaos.r", "rfaos.r"] {
        let toml = format!("[files.\"a/x_roughness\"]\nhelper.fills = [\"{t}\"]\n");
        std::fs::write(d.path().join("in/sdc.toml"), toml).unwrap();
        let p = plan_named(d.path(), &skin, &edits);
        assert_eq!(
            packs(&p),
            (vec!["x_rmaos.dds".into(), "y_rfaos.dds".into()], vec![]),
            "{t}"
        );
        assert_eq!(
            went(&p, "x_roughness.png"),
            (vec!["rmaos.r".into()], vec![])
        );
        for (out, ao) in [("a/x_rmaos.dds", 60), ("b/y_rfaos.dds", 100)] {
            let p = plan_named(d.path(), &skin, &edits);
            let px = first_texel(d.path(), p, out);
            assert_eq!((px[0], px[2]), (10, ao), "{t}: {out}");
        }
    }
}

/// Note PY: which file's key a written recipe is read from does not see the other name: `auto` starts from the AO `.tga`,
/// whose key holds the recipe. Catches a lookup that takes the fixed roughness `.png` for the first source.
#[test]
fn a_written_recipe_is_found_where_it_was() {
    let d = tempfile::tempdir().unwrap();
    gray(d.path(), "x.png");
    ramp(d.path(), "x_ao.tga", 100);
    ramp(d.path(), "x_roughness.png", 10);
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[files.x_roughness]\nhelper.fills = [\"rfaos.r\"]\n[files.\"x_rfaos.tga\"]\npacking.recipe = \"rfaos\"\n",
    )
    .unwrap();
    let p = plan_named(d.path(), &[], &[]);
    assert_eq!(packs(&p), (vec!["x_rfaos.dds".into()], vec![]));
    let px = first_texel(d.path(), p, "x_rfaos.dds");
    assert_eq!((px[0], px[2]), (10, 100));
}

/// Note PY: what the two names leave alone. A pre-packed image keeps its layout, vanilla refuses each under its own name,
/// and an empty list packs nothing.
#[test]
fn the_two_names_change_nothing_else() {
    let files = raw(&[("x_ao.png", Ao), ("x_rmaos.png", Rmaos)]);
    let s = sel(vec![("x_ao.png", fills(&["rfaos.b"]))]);
    let (r, u) = recipes_for_sel(Target::Cs, &files, PackRecipe::Auto, false, &s);
    assert_eq!((r.len(), r[0].kind), (1, RecipeKind::Rmaos));
    assert_eq!(r[0].channels[2], src("x_ao.png", Ao));
    assert!(u.is_empty(), "{u:?}");
    let files = raw(&[("x_roughness.png", Roughness)]);
    for (target, list, why) in [
        (
            Target::Vanilla,
            &["rfaos.r"][..],
            "rfaos.r: the vanilla target packs no _rfaos",
        ),
        (Target::Cs, &[][..], "helper.fills is empty: not used"),
    ] {
        let s = sel(vec![("x_roughness.png", fills(list))]);
        let (r, u) = recipes_for_sel(target, &files, PackRecipe::Rfaos, false, &s);
        assert!(r.is_empty(), "{r:?}");
        assert_eq!(reason(&u, "x_roughness.png"), why);
    }
}
