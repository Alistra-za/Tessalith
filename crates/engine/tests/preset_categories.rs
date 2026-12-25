//! Note RC: a preset sets mipmaps per category at most (`[categories.color]`, `[categories.normal]`,
//! `[categories.data]`), never in its `[defaults]`. Every test here goes through `Engine::plan`, or what a run writes.
use engine::api::*;
use engine::codes::{Code, Severity};
use engine::config::{AlphaPolicy, Format, MipFilter, MipKeyword, MipLevels, Subtype, Target};
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{preset_filter, AcceptSuggestions, JobStatus, PresetFilter, ResolvedJob};
use engine::presets::{ConfigFile, PresetFile, PresetRegistry, TablePlace};
use engine::shader::MeshAlpha;
use image::{DynamicImage, ImageBuffer, Rgb, Rgba};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;

/// Where the skipped `[defaults] mips` of a preset belongs.
const MOVED: &str = "\"mips\": a preset sets its mipmaps in [categories.color], [categories.normal] and [categories.data], not for every texture";

fn image(alpha: bool) -> DynamicImage {
    let c = |x: u32, y: u32| [(x * 7 % 256) as u8, (y * 5 % 256) as u8, 90];
    match alpha {
        true => DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
            let [r, g, b] = c(x, y);
            Rgba([r, g, b, 128])
        })),
        false => DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| Rgb(c(x, y)))),
    }
}

/// `leaf` is alpha-tested and `veil` blended by their meshes, `rock` has no alpha; `rock` has a normal and an RMAOS.
fn fixture() -> TempDir {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/pbr");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, alpha) in [
        ("leaf", true),
        ("veil", true),
        ("rock", false),
        ("rock_n", false),
        ("rock_rmaos", false),
    ] {
        image(alpha).save(dir.join(format!("{name}.png"))).unwrap();
    }
    d
}

fn put(path: PathBuf, text: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

/// A preset file: `rest` holds more top-level keys, then tables.
fn preset(id: &str, base: &str, rest: &str) -> String {
    format!("schema_version = 1\nid = \"{id}\"\nversion = \"1\"\nbase = \"{base}\"\n{rest}")
}

fn request(d: &Path, chosen: &str, presets: &[String]) -> BatchRequest {
    let mut r = BatchRequest::new(vec![d.join("in")], d.join("out"), Target::Cs);
    r.recursive = true;
    r.validate = true;
    r.accept = AcceptSuggestions::High;
    r.preset = Some(chosen.into());
    for (blend, test, name) in [(false, true, "leaf"), (true, false, "veil")] {
        let threshold = 128;
        let mesh = MeshAlpha {
            blend,
            test,
            threshold,
        };
        r.mesh_alpha
            .insert(format!("textures/pbr/{name}"), vec![mesh]);
    }
    // Files given by themselves, a base before what is based on it.
    for (i, text) in presets.iter().enumerate() {
        r.preset_files
            .push(put(d.join("given").join(format!("{i}.toml")), text));
    }
    r
}

/// The plan, and the text of each CFG-SKIPPED and CFG-PRESET-SKIPPED.
fn plan(r: BatchRequest) -> (Plan, Vec<String>) {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "categories");
    let p = Engine::new()
        .unwrap()
        .plan(r, &rep, &CancelToken::default())
        .unwrap();
    let said = sink.take().into_iter().filter_map(|e| match e.kind {
        EventKind::Warning(w) if [Code::CfgSkipped, Code::CfgPresetSkipped].contains(&w.code) => {
            Some(w.message)
        }
        _ => None,
    });
    (p, said.collect())
}

fn job<'a>(p: &'a Plan, name: &str) -> &'a ResolvedJob {
    let mut jobs = p.jobs.iter();
    jobs.find(|j| j.input.file_stem().unwrap() == name)
        .unwrap_or_else(|| panic!("no job for {name}: {:#?}", p.jobs))
}

/// The filter of `name`'s job and where it came from.
fn filter(p: &Plan, name: &str) -> (MipFilter, String) {
    let j = job(p, name);
    (
        j.profile.mips.filter,
        j.provenance["mips.filter"].to_string(),
    )
}

fn ignored(j: &ResolvedJob) -> Vec<&str> {
    let notes = j.warnings.iter();
    notes
        .filter(|w| w.code == Code::CfgFilterIgnored)
        .map(|w| w.message.as_str())
        .collect()
}

/// `cs-max` names Kaiser for colour maps, so a normal and an RMAOS keep the box they always got, and nothing says that
/// a setting was ignored.
#[test]
fn cs_max_reports_nothing_on_a_plain_project() {
    let d = fixture();
    let (p, said) = plan(request(d.path(), "cs-max", &[]));
    assert_eq!(said, [""; 0]);
    for (name, want) in [
        ("rock", (MipFilter::Kaiser, "category:color:cs-max")),
        ("rock_n", (MipFilter::Box, "builtin")),
        ("rock_rmaos", (MipFilter::Box, "builtin")),
    ] {
        let j = job(&p, name);
        assert_eq!(filter(&p, name), (want.0, want.1.to_string()), "{name}");
        assert_eq!(j.status, JobStatus::Ready, "{name}: {:?}", j.warnings);
        assert_eq!(ignored(j), [""; 0], "{name}");
    }
}

/// Defaults, then categories, then types, then rules, each from the base to the child. The numbers say which table won.
#[test]
fn categories_lie_between_the_defaults_and_the_types_of_every_preset() {
    let d = fixture();
    let ground = preset(
        "ground",
        "cs-quality",
        "[defaults]\nresize_floor = 1\nheader = \"dx10\"\n[categories.color]\nresize_floor = 2\nmips.levels = 2\n[categories.normal]\nmips.levels = 3\n[subtypes.pbr_normal]\nresize_floor = 3\n[[rules]]\nmatch = { suffix = \"rmaos\" }\noverrides = { resize_floor = 4 }\n",
    );
    let middle = preset(
        "middle",
        "ground",
        "[defaults]\nresize_floor = 5\n[categories.color]\nresize_floor = 6\n[categories.data]\nresize_floor = 7\nmips.levels = 4\n",
    );
    let child = preset(
        "child",
        "middle",
        "[defaults]\nresize_floor = 8\n[categories.normal]\nresize_floor = 9\n",
    );
    let (p, said) = plan(request(d.path(), "child", &[ground, middle, child]));
    assert_eq!(said, [""; 0]);
    let of = |name: &str| {
        let m = &job(&p, name).profile;
        let from = |f: &str| job(&p, name).provenance[f].to_string();
        (
            m.resize_floor,
            from("resize_floor"),
            m.mips.levels,
            from("mips.levels"),
        )
    };
    let want = |floor, by: &str, levels, at: &str| {
        (
            floor,
            by.to_string(),
            MipLevels::Count(levels),
            at.to_string(),
        )
    };
    assert_eq!(
        of("rock"),
        want(6, "category:color:middle", 2, "category:color:ground")
    );
    assert_eq!(
        of("rock_n"),
        want(3, "preset:ground", 3, "category:normal:ground")
    );
    assert_eq!(
        of("rock_rmaos"),
        want(4, "rule:ground#0", 4, "category:data:middle")
    );
}

/// Outside mipmaps too a type of a base beats a category of the child. The HDR sky and the cubemap are colour, complex
/// grass and the two-channel maps are data.
#[test]
fn a_base_types_format_beats_a_childs_category() {
    let mut r = PresetRegistry::builtin().unwrap();
    r.add_toml(&preset(
        "mine",
        "cs-quality",
        "[categories.data]\nformat = \"rgba8\"\nresize_floor = 3\n[categories.normal]\nresize_floor = 2\n[categories.color]\nmips.levels = 3\nresize_floor = 1\n",
    ))
    .unwrap();
    let of = |st| r.profile("mine", Target::Cs, st).unwrap();
    for (st, format, floor) in [
        (Subtype::Envmask, Format::Bc4, 3),
        (Subtype::Flow, Format::Bc5, 3),
        (Subtype::Height, Format::Bc4, 256),
        (Subtype::Rmaos, Format::Rgba8, 3),
        (Subtype::ComplexGrass, Format::Rgba8, 3),
        (Subtype::Normal, Format::Bc7, 2),
        (Subtype::HairNormalFlow, Format::Bc7, 2),
        (Subtype::HdrSky, Format::Bc6hUf16, 1),
        (Subtype::Cubemap, Format::Bc7, 1),
        (Subtype::Diffuse, Format::Bc7, 1),
    ] {
        let p = of(st);
        assert_eq!((p.format, p.resize_floor), (format, floor), "{st:?}");
    }
    assert_eq!(of(Subtype::Diffuse).mips.levels, MipLevels::Count(3));
    let none = MipLevels::Keyword(MipKeyword::None);
    assert_eq!(of(Subtype::UiSky).mips.levels, none, "sdc-base's type");
}

/// What a preset on `cs-max` writes for colour maps: a filter for all of them, one for cutouts, and the wiki's example,
/// which sets the second alone.
#[test]
fn a_child_of_cs_max_sets_the_filters_of_colour_maps() {
    const MINE: &str = "category:color:mine";
    const MAX: &str = "category:color:cs-max";
    use MipFilter::{Box, Kaiser, Tent};
    let d = fixture();
    for (tables, leaf, veil, rock) in [
        (
            "[categories.color]\nmips = { filter = \"box\", alpha_filter = { cutout = \"tent\" } }\n",
            (Tent, MINE),
            (Box, MINE),
            (Box, MINE),
        ),
        (
            "[categories.color]\nmips = { alpha_filter = { cutout = \"tent\" } }\n",
            (Tent, MINE),
            (Kaiser, MAX),
            (Kaiser, MAX),
        ),
        // A type is later than a category, so its filter wins over the entry for cutouts.
        (
            "[categories.color]\nmips = { alpha_filter = { cutout = \"tent\" } }\n[subtypes.pbr_albedo]\nmips = { filter = \"box\" }\n",
            (Box, "preset:mine"),
            (Box, "preset:mine"),
            (Box, "preset:mine"),
        ),
        (
            "[categories.color]\nmips = { alpha_filter = { cutout = \"tent\" } }\n[[rules]]\nmatch = { alpha = \"varying\" }\noverrides = { mips = { filter = \"box\" } }\n[[rules]]\nmatch = { glob = \"**/pbr/**\", subtypes = [\"pbr_albedo\"] }\noverrides = { mips = { filter = \"kaiser\" } }\n",
            (Kaiser, "rule:mine#1"),
            (Kaiser, "rule:mine#1"),
            (Kaiser, "rule:mine#1"),
        ),
    ] {
        let (p, said) = plan(request(d.path(), "mine", &[preset("mine", "cs-max", tables)]));
        assert_eq!(said, [""; 0], "{tables}");
        assert_eq!(job(&p, "leaf").profile.alpha.policy, AlphaPolicy::Cutout);
        assert_eq!(job(&p, "veil").profile.alpha.policy, AlphaPolicy::Blend);
        for (name, (f, from)) in [("leaf", leaf), ("veil", veil), ("rock", rock)] {
            assert_eq!(filter(&p, name), (f, from.to_string()), "{name}\n{tables}");
            assert_eq!(job(&p, name).status, JobStatus::Ready, "{name}\n{tables}");
        }
        for name in ["rock_n", "rock_rmaos"] {
            assert_eq!(filter(&p, name).0, Box, "{name}\n{tables}");
        }
    }
}

/// A filter that one texture can't use is box with a notice, whichever table or rule of a preset set it. The same
/// setting in the project's own type table, rule or `[files]`, or in a scoped `--set`, is the user's error.
#[test]
fn a_presets_filter_falls_back_and_the_users_own_does_not() {
    let d = fixture();
    let mitchell = "mips = { filter = \"mitchell\" }\n";
    let rule = "[[rules]]\nmatch = { subtypes = [\"pbr_albedo\"] }\noverrides = { mips = { filter = \"mitchell\" } }\n";
    let cutout = "mips = { alpha_filter = { cutout = \"mitchell\" } }\n";
    for (id, tables, key) in [
        ("mine", format!("[categories.color]\n{mitchell}"), "filter"),
        (
            "mine",
            format!("[subtypes.pbr_albedo]\n{mitchell}"),
            "filter",
        ),
        ("mine", rule.to_string(), "filter"),
        // A preset can have the name that the project's rules go by.
        ("project", rule.to_string(), "filter"),
        (
            "mine",
            format!("[categories.color]\n{cutout}"),
            "alpha_filter.cutout",
        ),
        (
            "mine",
            format!("[subtypes.pbr_albedo]\n{cutout}"),
            "alpha_filter.cutout",
        ),
    ] {
        let (p, said) = plan(request(d.path(), id, &[preset(id, "cs-max", &tables)]));
        assert_eq!(said, [""; 0], "{tables}");
        let j = job(&p, "leaf");
        assert_eq!(j.status, JobStatus::Ready, "{tables}\n{:?}", j.warnings);
        assert_eq!(
            filter(&p, "leaf"),
            (MipFilter::Box, "fallback".to_string()),
            "{tables}"
        );
        let notes = ignored(j);
        let why = "alpha-tested and blended colour takes box, tent or Kaiser; Mitchell rings at cutout edges";
        let says =
            format!("mips.{key} = mitchell only affects colour maps; leaf.png uses box: {why}");
        assert_eq!(notes, [says], "{tables}");
        let mut notes = j.warnings.iter();
        let note = notes.find(|w| w.code == Code::CfgFilterIgnored).unwrap();
        assert_eq!(note.data["reason"], why, "{tables}");
    }

    // Over a preset whose own filter would fall back, so its permission isn't handed on.
    let mine = preset("mine", "cs-max", &format!("[categories.color]\n{mitchell}"));
    let files = format!("[files.\"textures/pbr/leaf.png\"]\n{mitchell}");
    for (project, set) in [
        (rule.to_string(), None),
        (format!("[subtypes.pbr_albedo]\n{mitchell}"), None),
        (format!("[subtypes.pbr_albedo]\n{cutout}"), None),
        (files, None),
        (
            String::new(),
            Some("subtype:pbr_albedo.mips.filter=mitchell"),
        ),
        (String::new(), Some("file:**/leaf.png.mips.filter=mitchell")),
    ] {
        let mut r = request(d.path(), "mine", std::slice::from_ref(&mine));
        r.project_config_inline = Some(ConfigFile::parse(&project, "sdc.toml").unwrap());
        r.overrides = set.iter().map(|s| parse_set(s).unwrap()).collect();
        let (p, _) = plan(r);
        let j = job(&p, "leaf");
        let bad = j.warnings.iter().filter(|w| w.code == Code::CfgInvalid);
        assert_eq!(bad.count(), 1, "{project}{set:?}\n{:?}", j.warnings);
        assert_ne!(j.status, JobStatus::Ready, "{project}{set:?}");
        assert_eq!(j.profile.mips.filter, MipFilter::Mitchell);
        assert_eq!(ignored(j), [""; 0]);
    }
    // The project's `[defaults]` and an unscoped `--set` fall back, as before.
    for (project, set) in [
        (format!("[defaults]\n{mitchell}"), None),
        (String::new(), Some("mips.filter=mitchell")),
    ] {
        let mut r = request(d.path(), "cs-max", &[]);
        r.project_config_inline = Some(ConfigFile::parse(&project, "sdc.toml").unwrap());
        r.overrides = set.iter().map(|s| parse_set(s).unwrap()).collect();
        let (p, _) = plan(r);
        assert_eq!(job(&p, "leaf").status, JobStatus::Ready);
        assert_eq!(filter(&p, "leaf").1, "fallback");
    }
}

/// `cs-max` on colour that can't take Kaiser: linear content, and a blended RGBA16F. A pin: the unscoped filter fell
/// back too. Catches a category that counts as scoped, which would block both.
#[test]
fn cs_max_blocks_no_colour_map_that_kaiser_does_not_fit() {
    let d = fixture();
    for (name, st, sets, why) in [
        (
            "rock",
            "diffuse",
            &["color.content=linear"][..],
            "tent, Mitchell and Kaiser are for sRGB colour only; this texture uses box",
        ),
        (
            "veil",
            "diffuse",
            &["format=rgba16f", "color.tag=n/a", "alpha.policy=blend"],
            "HDR mips use box, tent or Kaiser, and tent or Kaiser only on colour or HDR maps without alpha weighting",
        ),
    ] {
        let sets = sets
            .iter()
            .map(|s| format!("file:**/{name}.png.{s}"))
            .chain([format!("file:**/{name}.png.subtype={st}")]);
        let mut r = request(d.path(), "cs-max", &[]);
        r.overrides = sets.map(|s| parse_set(&s).unwrap()).collect();
        let (p, _) = plan(r);
        let j = job(&p, name);
        assert_eq!(j.status, JobStatus::Ready, "{name}: {:#?}", j.warnings);
        assert_eq!(
            filter(&p, name),
            (MipFilter::Box, "fallback".to_string()),
            "{name}"
        );
        let notes: Vec<_> = (j.warnings.iter())
            .filter(|w| w.code == Code::CfgFilterIgnored)
            .collect();
        assert_eq!(notes.len(), 1, "{name}: {:?}", j.warnings);
        assert_eq!(notes[0].severity, Severity::Info);
        assert_eq!(notes[0].data["filter"], "kaiser");
        assert_eq!(notes[0].data["used"], "box");
        assert_eq!(notes[0].data["reason"], why, "{name}");
        let says =
            format!("mips.filter = kaiser only affects colour maps; {name}.png uses box: {why}");
        assert_eq!(notes[0].message, says);
    }
}

/// `mips.alpha_filter` written as a list is the user's as the named one is: the user's Mitchell stops the job though a
/// preset had an entry there, and an empty list takes nothing away.
#[test]
fn a_replaced_alpha_filter_is_its_writers_own() {
    let d = fixture();
    let mine = |line: &str| {
        preset(
            "mine",
            "cs-quality",
            &format!("[subtypes.pbr_albedo]\n{line}"),
        )
    };
    let project = |line: &str| {
        let text = format!("[subtypes.pbr_albedo]\nalpha.policy = \"cutout\"\n{line}");
        Some(ConfigFile::parse(&text, "sdc.toml").unwrap())
    };

    let mut r = request(
        d.path(),
        "mine",
        &[mine("mips.alpha_filter.cutout = \"tent\"\n")],
    );
    r.project_config_inline = project("mips.alpha_filter = [\"mitchell\"]\n");
    let (p, _) = plan(r);
    let j = job(&p, "leaf");
    let bad = j.warnings.iter().filter(|w| w.code == Code::CfgInvalid);
    assert_eq!(bad.count(), 1, "{:?}", j.warnings);
    assert_eq!(ignored(j), [""; 0]);
    assert_eq!(
        filter(&p, "leaf"),
        (MipFilter::Mitchell, "project_config".to_string())
    );

    let mut r = request(d.path(), "mine", &[]);
    r.preset = Some("cs-quality".into());
    r.user_config = Some(put(
        d.path().join("config.toml"),
        "[subtypes.pbr_albedo]\nmips.alpha_filter.cutout = \"mitchell\"\n",
    ));
    r.project_config_inline = project("mips.alpha_filter = []\n");
    let (p, _) = plan(r);
    let j = job(&p, "leaf");
    let bad = j.warnings.iter().filter(|w| w.code == Code::CfgInvalid);
    assert_eq!(bad.count(), 1, "{:?}", j.warnings);
    assert_eq!(filter(&p, "leaf").1, "user_config");
}

/// An alpha filter that a later layer took away decides nothing, neither the filter nor how bad one is that doesn't fit.
/// Here `[defaults]` of the project hides a value of the user config, and each type of it hides that in turn (Note PV3).
#[test]
fn an_alpha_filter_that_is_gone_decides_nothing() {
    let d = fixture();
    let hidden =
        Subtype::ALL.map(|st| format!("[subtypes.{}]\nmips.alpha_filter = {{}}\n", st.id()));
    let project = "[defaults]\nmips.alpha_filter = false\n".to_owned() + &hidden.concat();
    put(d.path().join("in/sdc.toml"), &project);
    let mut r = request(d.path(), "cs-quality", &[]);
    r.user_config = Some(put(
        d.path().join("config.toml"),
        "[defaults]\nmips.filter = \"mitchell\"\n[subtypes.pbr_albedo]\nalpha.policy = \"cutout\"\nmips.alpha_filter.cutout = \"tent\"\n",
    ));
    let (p, said) = plan(r);
    assert_eq!(said, [""; 0]);
    let j = job(&p, "leaf");
    assert!(
        j.warnings.iter().all(|w| w.code != Code::CfgInvalid),
        "{:?}",
        j.warnings
    );
    assert_eq!(filter(&p, "leaf"), (MipFilter::Box, "fallback".to_string()));
    assert_eq!(ignored(j).len(), 1);
}

/// `mips` and `mips.alpha_filter` written as a list count like the named ones, in every table and rule of a preset and
/// of a project, also in a file with a fault, which is read by the cleaner.
#[test]
fn a_listed_mip_setting_counts_like_the_named_one() {
    let d = fixture();
    let alpha = [
        "mips.alpha_filter = [\"tent\", \"kaiser\"]",
        "mips.alpha_filter = { cutout = \"tent\", blend = \"kaiser\" }",
    ];
    let whole = [
        "mips = [\"full\", \"mitchell\", \"wrap\", false, 3, \"renormalize\", \"renormalize\", 0.25, true, \"auto\"]",
        "mips = { levels = \"full\", filter = \"mitchell\", edge = \"wrap\", anti_ringing = false, kaiser_width = 3, normal = \"renormalize\", normal_base = \"renormalize\", bake_clamp = 0.25, variance_bake = true, coverage = \"auto\" }",
    ];
    let st = "[subtypes.pbr_albedo]\n";
    let rule = "[[rules]]\nmatch = { subtypes = [\"pbr_albedo\"] }\n[rules.overrides]\n";
    let file = "[files.\"textures/pbr/leaf.png\"]\n";
    let bogus = "[defaults]\nbogus = 1\n[subtypes.pbr_albedo]\n";
    for (in_preset, head, pair) in [
        (true, "[categories.color]\n", &alpha),
        (true, "[categories.color]\n", &whole),
        (true, st, &alpha),
        (true, rule, &whole),
        (true, bogus, &alpha),
        (false, "[defaults]\n", &alpha),
        (false, st, &alpha),
        (false, st, &whole),
        (false, rule, &whole),
        (false, file, &whole),
        (false, bogus, &alpha),
    ] {
        let [list, named] = pair.map(|line| {
            let text = format!("{head}{line}\n");
            let (own, project) = match in_preset {
                true => (text.as_str(), ""),
                false => ("", text.as_str()),
            };
            let mine = preset("mine", "cs-quality", own);
            put(d.path().join("in/sdc.toml"), project);
            let (p, said) = plan(request(d.path(), "mine", &[mine]));
            let jobs: Vec<_> = (["leaf", "veil", "rock"].iter().map(|n| job(&p, n)))
                .map(|j| (j.profile.clone(), j.provenance.clone(), j.warnings.clone()))
                .collect();
            (said, jobs)
        });
        assert_eq!(list, named, "{in_preset} {head}");
        assert_eq!(list.0.len(), usize::from(head == bogus), "{:?}", list.0);
        let (leaf, from) = (&list.1[0].0.mips, &list.1[0].1["mips.filter"]);
        let want = match (pair == &alpha, in_preset) {
            (true, _) => MipFilter::Tent,
            (false, true) => MipFilter::Box,
            (false, false) => MipFilter::Mitchell,
        };
        assert_eq!(leaf.filter, want, "{in_preset} {head} {from}");
    }
    // One that doesn't fit is no value, as before.
    for line in [
        "mips = [\"full\", \"box\"]",
        "mips.alpha_filter = [\"cubic\"]",
    ] {
        put(d.path().join("in/sdc.toml"), "");
        let mine = preset(
            "mine",
            "cs-quality",
            &format!("[categories.color]\n{line}\n"),
        );
        let (_, said) = plan(request(d.path(), "mine", &[mine]));
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("not a value for this setting"), "{said:?}");
    }
}

/// A project's whole `mips` as a list, over a preset without a base that has a filter of its own for the type: the user's
/// Mitchell stops the job.
#[test]
fn a_projects_listed_mips_are_the_users_own() {
    let d = fixture();
    let whole = "[defaults]\ncolor = { content = \"srgb\", tag = \"unorm\" }\nalpha = { policy = \"remove\", threshold = 127, compare = \"gt\", exact_opaque = false }\nchannels = { flip_green = false, reconstruct_z = false, grayscale_source = \"r\" }\nformat = \"bc7\"\nheader = \"auto\"\nencoder = { effort = \"default\", perceptual = false, bc45_search_radius = \"default\" }\npacking = { enabled = true, roughness_default = 0.5, prefer = \"prepacked\" }\n[subtypes.pbr_albedo]\nmips.filter = \"tent\"\n";
    let mine = preset("mine", "", whole).replace("base = \"\"\n", "");
    let mut r = request(d.path(), "mine", &[mine]);
    let project = "[subtypes.pbr_albedo]\nalpha.policy = \"cutout\"\nmips = [\"full\", \"mitchell\", \"wrap\", false, 3, \"renormalize\", \"renormalize\", 0.25, true, \"auto\"]\n";
    r.project_config_inline = Some(ConfigFile::parse(project, "sdc.toml").unwrap());
    let (p, _) = plan(r);
    let j = job(&p, "leaf");
    let bad = j.warnings.iter().filter(|w| w.code == Code::CfgInvalid);
    assert_eq!(bad.count(), 1, "{:?}", j.warnings);
    assert_eq!(
        filter(&p, "leaf"),
        (MipFilter::Mitchell, "project_config".to_string())
    );
}

/// An older preset with mipmaps in `[defaults]` loads without them and says so once, from the folder and given by
/// itself. Everything else in it counts, and the files are written.
#[test]
fn an_older_presets_default_mips_are_left_out_with_one_notice() {
    let old = "[defaults]\nresize = \"half\"\nmips = { filter = \"box\", levels = 2, alpha_filter = { cutout = \"tent\" } }\nencoder.effort = \"fast\"\n";
    for (rest, levels) in [
        (old.to_string(), None),
        // Hidden by what lies above it, it is left out all the same.
        (
            format!("{old}[categories.color]\nmips = {{ levels = 3 }}\n"),
            Some(3),
        ),
        ("[defaults]\nresize = \"half\"\nmips = 5\n".into(), None),
        ("[defaults]\nresize = \"half\"\nmips = {}\n".into(), None),
        (
            "[defaults]\nresize = \"half\"\nmips.no_such = 1\nmips.levels = \"x\"\n".into(),
            None,
        ),
    ] {
        for in_folder in [false, true] {
            let d = fixture();
            let mut r = request(d.path(), "mine", &[preset("mine", "cs-max", &rest)]);
            let file = r.preset_files[0].clone();
            if in_folder {
                r.preset_files.clear();
                r.user_presets = Some(d.path().join("given"));
            }
            let sink = Arc::new(VecSink::default());
            let rep = Reporter::new(sink.clone(), "old");
            let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
            let p = engine.plan(r, &rep, &cancel).unwrap();
            let said: Vec<String> = (sink.take().into_iter())
                .filter_map(|e| match e.kind {
                    EventKind::Warning(w) if w.code.as_str().contains("SKIPPED") => {
                        Some(format!("{} {}", w.code.as_str(), w.message))
                    }
                    _ => None,
                })
                .collect();
            let want = format!("CFG-SKIPPED {}: skipped {MOVED}", file.display());
            assert_eq!(said, [want], "{rest}");
            assert_eq!(p.preset_id, "mine");
            assert_eq!(
                job(&p, "leaf").profile.mips.filter,
                MipFilter::Kaiser,
                "{rest}"
            );
            let full = MipLevels::Keyword(MipKeyword::Full);
            let rock = &job(&p, "rock").profile;
            assert_eq!(rock.mips.levels, levels.map_or(full, MipLevels::Count));
            assert_eq!(rock.resize, engine::config::ResizeMode::Half);
            let s = engine.run(p, &rep, &cancel).unwrap();
            assert_eq!((s.converted, s.failed, s.exit_code()), (5, 0, 0), "{rest}");
        }
    }
}

/// `validation.mips` is another setting and stays in `[defaults]`. Lost, there or inside the mipmaps that go, it still
/// asks (Note PV7), and so does a mipmap setting written as one quoted key.
#[test]
fn a_lost_check_beside_the_old_mips_still_asks() {
    let d = fixture();
    let old = "mips = { filter = \"box\" }\n";
    let fine = format!("[defaults]\n{old}validation.mips = \"smallest\"\n");
    let (p, said) = plan(request(
        d.path(),
        "mine",
        &[preset("mine", "cs-max", &fine)],
    ));
    assert_eq!(said.len(), 1, "{said:?}");
    let checks = &job(&p, "rock").profile.validation;
    assert_eq!(serde_json::to_value(checks).unwrap()["mips"], "smallest");
    for (rest, asks) in [
        (
            format!("[defaults]\n{old}validation.mips = \"of\"\n"),
            "write validation.mips",
        ),
        (
            "[defaults.mips]\nfilter = \"box\"\n[defaults.mips.validation]\nmips = \"all\"\n"
                .into(),
            "write validation.mips",
        ),
        (
            "[defaults]\n\"mips.filter\" = \"box\"\n".into(),
            "it is written as one quoted key",
        ),
        (
            "[categories.color]\n\"mips.filter\" = \"box\"\n".into(),
            "it is written as one quoted key",
        ),
        (
            "[categories.color]\nvalidation.mips = \"of\"\n".into(),
            "write validation.mips",
        ),
    ] {
        let r = request(d.path(), "mine", &[preset("mine", "cs-max", &rest)]);
        let rep = Reporter::new(Arc::new(NullSink), "asks");
        let e = Engine::new()
            .unwrap()
            .plan(r, &rep, &CancelToken::default())
            .map(|_| ())
            .unwrap_err();
        assert_eq!(e.exit_code(), 2, "{rest}");
        assert!(e.to_string().contains(asks), "{rest}\n{e}");
    }
}

/// A misspelt category and a misspelt key in a right one: each is one notice with what it means, and the rest counts.
#[test]
fn a_misspelt_category_and_a_misspelt_key_are_skipped_apart() {
    let d = fixture();
    let rest = "[categories.colour]\nmips.filter = \"tent\"\n[categories.color]\nmips.fliter = \"tent\"\nresize_floor = 5\n[categories.data]\ntarget = \"vanilla\"\nresize_reference = 3\npacking.enabled = true\n[categories.normal]\nformat = \"bc9\"\n";
    let r = request(d.path(), "mine", &[preset("mine", "cs-max", rest)]);
    let file = r.preset_files[0].display().to_string();
    let (p, said) = plan(r);
    let said: Vec<_> = said.iter().map(|s| s.replace(&file, "x")).collect();
    assert_eq!(
        said,
        [
            "x [categories.color]: skipped \"mips.fliter\": unknown setting; did you mean \"mips.filter\"?",
            "x [categories]: skipped \"colour\": unknown category; did you mean \"color\"?",
            "x [categories.data]: skipped \"resize_reference\": Tessalith sets it itself, and a hand-written value skews the size checks; remove it",
            "x [categories.data]: skipped \"target\": it has no effect there; remove it",
            "x [categories.normal]: skipped \"format = bc9\": not a value for this setting; using the default",
        ]
    );
    let rock = &job(&p, "rock").profile;
    assert_eq!(
        (rock.mips.filter, rock.resize_floor),
        (MipFilter::Kaiser, 5)
    );
}

/// The channel guard's A has two names in a category as in the other tables, and two values for it are one fault.
#[test]
fn a_category_takes_the_channel_guards_other_name() {
    let mut r = PresetRegistry::builtin().unwrap();
    r.add_toml(&preset(
        "mine",
        "cs-quality",
        "[categories.data]\nencoder.channel_guard.a = true\n",
    ))
    .unwrap();
    let exact = |st| {
        r.profile("mine", Target::Cs, st)
            .unwrap()
            .alpha
            .exact_opaque
    };
    assert!(exact(Subtype::Rmaos) && !exact(Subtype::Normal));
    let e = r
        .add_toml(&preset(
            "clash",
            "cs-quality",
            "[categories.data]\nencoder.channel_guard.a = true\nalpha.exact_opaque = false\n",
        ))
        .unwrap_err()
        .to_string();
    assert!(
        e.starts_with("CFG-INVALID: ") && e.contains("[categories.data]"),
        "{e}"
    );
}

/// A preset without a base, with every setting written out, as one could be written before: it stays usable.
/// Tessalith's own mipmap defaults lie under it, those alone, and what it sets for a type lies over them.
#[test]
fn a_standalone_preset_keeps_working_without_its_mips() {
    const BASE: &str = include_str!("../../../presets/sdc-base.toml");
    let (_, rest) = BASE.split_once("[defaults]").unwrap();
    let rest = rest.replace("bake_clamp = 0.25", "bake_clamp = 0.5");
    let rest = rest.replace("effort = \"default\"", "effort = \"fast\"");
    let own = "[subtypes.pbr_albedo]\nmips = { levels = 3 }";
    let rest = rest.replace("[subtypes.pbr_albedo]", own);
    let text = format!(
        "schema_version = 1\nid = \"alone\"\nversion = \"1\"\ntarget = \"cs\"\n[defaults]{rest}"
    );
    let d = fixture();
    let (p, said) = plan(request(d.path(), "alone", std::slice::from_ref(&text)));
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].ends_with(&format!("skipped {MOVED}")), "{said:?}");
    for (name, levels, from) in [
        ("rock", MipLevels::Count(3), "preset:alone"),
        ("rock_n", MipLevels::Keyword(MipKeyword::Full), "builtin"),
    ] {
        let j = job(&p, name);
        assert_eq!(j.status, JobStatus::Ready, "{name}: {:?}", j.warnings);
        assert_eq!(j.profile.mips.levels, levels, "{name}");
        assert_eq!(j.provenance["mips.levels"].to_string(), from, "{name}");
        assert_eq!(j.provenance["mips.bake_clamp"].to_string(), "builtin");
        assert_eq!(j.profile.mips.bake_clamp, 0.25, "{name}");
        assert_eq!(j.provenance["encoder.effort"].to_string(), "preset:alone");
    }

    // The mipmaps alone: another setting it lacks is still missed.
    let mut r = PresetRegistry::builtin().unwrap();
    let mut without: toml::Table = toml::from_str(&text).unwrap();
    let defaults = without["defaults"].as_table_mut().unwrap();
    defaults.remove("mips");
    defaults.remove("packing");
    r.add_toml(&toml::to_string(&without).unwrap()).unwrap();
    let e = r.check_preset("alone").unwrap_err().to_string();
    assert!(e.contains("missing field `packing`"), "{e}");
}

/// A preset without categories keeps the hash it had before they existed, and `[categories]` counts in it.
#[test]
fn a_preset_without_categories_keeps_its_hash() {
    let text = preset(
        "mine",
        "cs-quality",
        "[defaults]\nresize = \"half\"\n[subtypes.diffuse]\nmips = { filter = \"kaiser\" }\n[[rules]]\nmatch = { suffix = \"n\" }\noverrides = { mips = { levels = 3 } }\n",
    );
    let hash = |text: &str| {
        let mut r = PresetRegistry::builtin().unwrap();
        r.add_toml(text).unwrap();
        r.sha256("mine").unwrap()
    };
    // Recorded before `[categories]` was added.
    assert_eq!(
        hash(&text),
        "60fa040bc78883b5a58538b8c9eb090cf7edfd4e9ed6a4092203e7c9182b9b46"
    );
    let more = format!("{text}[categories.data]\nmips = {{ levels = 3 }}\n");
    assert_ne!(hash(&more), hash(&text));
}

/// The project's own file has no categories, and its `[defaults] mips` stays the user's choice for one project.
#[test]
fn the_projects_file_takes_mips_and_no_categories() {
    let c = ConfigFile::parse("[defaults]\nmips.filter = \"tent\"\n", "sdc.toml").unwrap();
    assert_eq!(c.defaults["mips"]["filter"], "tent");
    let d = fixture();
    let mut r = request(d.path(), "cs-max", &[]);
    r.project_config = Some(put(
        d.path().join("in/sdc.toml"),
        "[defaults]\nmips.filter = \"tent\"\n[categories.color]\nmips.filter = \"box\"\n",
    ));
    let (p, said) = plan(r);
    assert_eq!(
        said,
        ["sdc.toml: skipped \"categories\": unknown setting"],
        "{said:?}"
    );
    assert_eq!(
        filter(&p, "rock"),
        (MipFilter::Tent, "project_config".into())
    );
}

/// A format from a category is the preset's, as one from its other tables is: an 8-bit colour map that a user's preset
/// makes BC6H is refused.
#[test]
fn a_categorys_format_is_the_presets_own_choice() {
    let d = fixture();
    // The tag is the type's in `sdc-base`, over any category.
    let seen = |table: &str| {
        let tables =
            format!("subtypes.pbr_albedo.color.tag = \"n/a\"\n{table}.format = \"bc6h_uf16\"\n");
        let text = preset("mine", "cs-quality", &tables);
        let (p, _) = plan(request(d.path(), "mine", &[text]));
        let j = job(&p, "rock").clone();
        let codes: Vec<_> = j.warnings.iter().map(|w| (w.code, w.severity)).collect();
        (j.status, codes, j.format_from_preset, j.profile)
    };
    let (by_type, by_category) = (seen("subtypes.pbr_albedo"), seen("categories.color"));
    assert!(by_type.1.iter().any(|(c, _)| *c == Code::FmtBc6hSource));
    assert_eq!(by_category, by_type);
}

/// What the preset editor reads: a draft as the loader reads it, and the tables that reach a type, in order, each with
/// its preset and its place, so an editor can leave its own out.
#[test]
fn a_draft_and_its_tables_are_the_loaders() {
    use engine::config::PresetCategory;
    let raw = |text: &str| toml::from_str::<toml::Table>(text).unwrap();
    let text = preset(
        "mine",
        "cs-max",
        "[defaults]\nresize_floor = 1\n[categories.data]\nencoder.channel_guard.a = true\n[categories.color]\nmips.levels = 3\n[subtypes.ui_sky]\nresize_floor = 2\n",
    );
    let draft = PresetFile::from_table(raw(&text), "draft").unwrap();
    let data = &draft.categories[&PresetCategory::Data];
    assert_eq!(data["alpha"]["exact_opaque"], true, "{data}");
    let old = preset("mine", "cs-max", "[defaults]\nmips.levels = 3\n");
    let e = PresetFile::from_table(raw(&old), "draft").unwrap_err();
    assert!(e.to_string().contains("[categories.color]"), "{e}");

    let r = PresetRegistry::builtin().unwrap();
    let mut chain = r.chain("cs-max").unwrap();
    chain.push(&draft);
    let color = TablePlace::Category(PresetCategory::Color);
    let own = TablePlace::Subtype(Subtype::UiSky);
    let tables: Vec<_> = PresetRegistry::tables_of(&chain, Subtype::UiSky).collect();
    let places: Vec<_> = tables.iter().map(|t| (t.preset, t.place)).collect();
    assert_eq!(
        places,
        [
            ("sdc-base", TablePlace::Defaults),
            ("cs-max", TablePlace::Defaults),
            ("mine", TablePlace::Defaults),
            ("cs-max", color),
            ("mine", color),
            ("sdc-base", own),
            ("mine", own),
        ]
    );
    // `ui_sky` has no mipmaps in `sdc-base`, over the draft's own category.
    let levels = tables
        .iter()
        .filter_map(|t| t.patch.pointer("/mips/levels"));
    let levels = serde_json::json!(levels.collect::<Vec<_>>());
    assert_eq!(levels, serde_json::json!(["full", 3, "none"]));
}

/// The filter the preset editor shows is the one a job gets: the entry for the alpha policy where it wins, and box
/// where the texture can't use the winner.
#[test]
fn the_editors_filter_is_the_jobs() {
    let category = "[categories.color]\nmips = { filter = \"mitchell\", alpha_filter = { cutout = \"tent\" } }\n";
    let rule = "[[rules]]\nmatch = { subtypes = [\"pbr_albedo\"] }\noverrides = { mips = { filter = \"mitchell\" } }\n";
    let barred =
        "alpha-tested and blended colour takes box, tent or Kaiser; Mitchell rings at cutout edges";
    let (filter_key, entry) = ("mips.filter", "mips.alpha_filter.cutout");
    use MipFilter::{Box, Mitchell, Tent};
    for (tables, name, policy, key, filter, fallback) in [
        (
            category.to_string(),
            "leaf",
            AlphaPolicy::Cutout,
            entry,
            Tent,
            None,
        ),
        (
            category.to_string(),
            "veil",
            AlphaPolicy::Blend,
            filter_key,
            Mitchell,
            Some((Box, barred)),
        ),
        (
            category.to_string(),
            "rock",
            AlphaPolicy::Remove,
            filter_key,
            Mitchell,
            None,
        ),
        (
            format!("{category}{rule}"),
            "leaf",
            AlphaPolicy::Cutout,
            filter_key,
            Mitchell,
            Some((Box, barred)),
        ),
    ] {
        let text = preset("mine", "cs-max", &tables);
        let d = fixture();
        let (p, _) = plan(request(d.path(), "mine", std::slice::from_ref(&text)));
        let j = job(&p, name);
        assert_eq!(j.profile.alpha.policy, policy);

        let mut r = PresetRegistry::builtin().unwrap();
        r.add_toml(&text).unwrap();
        let chain = r.chain("mine").unwrap();
        let rules = &chain.last().unwrap().rules;
        let patches: Vec<_> = PresetRegistry::tables_of(&chain, Subtype::PbrAlbedo)
            .map(|t| t.patch)
            .chain(rules.iter().map(|r| &r.overrides))
            .collect();
        let mut doc = serde_json::json!({});
        for patch in &patches {
            engine::presets::merge_json(&mut doc, patch);
        }
        let shown =
            engine::presets::finish_profile(doc, Target::Cs, Subtype::PbrAlbedo).map(|mut p| {
                p.alpha.policy = policy;
                preset_filter(&p, patches)
            });
        let want = PresetFilter {
            key,
            filter,
            fallback,
        };
        assert_eq!(shown, Ok(want), "{name}\n{tables}");
        assert_eq!(
            j.profile.mips.filter,
            fallback.map_or(filter, |(to, _)| to),
            "{name}\n{tables}"
        );
    }
}
