//! Note PX: `sdc export` against the window's Export, each on its own copy of one project. The staged `sdc.exe` runs the
//! staged `tessalith.exe` (`support::exes::stage_exes`); the window is its model with the app's defaults.
use crate::command_check::{disk, saved};
use crate::command_run::{age, older, records};
use crate::export_mode::{copy_tree, window};
use crate::file_outcomes::CASES;
use crate::support::{self, exes::Started, idle_long};
use engine::command_wire::{ExportResult, RunTotals};
use engine::inventory::OutputState;
use engine::outcome::{FileKind, FileState};
use engine::presets::AlsoTarget;
use sdc_gui::model::cs_pbr::Statics;
use sdc_gui::model::AppModel;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A temp folder by its long name: a CI runner's `TEMP` can be a short path (`RUNNER~1`).
pub(crate) fn long(d: &Path) -> PathBuf {
    let at = std::fs::canonicalize(d).unwrap();
    at.to_str().unwrap().strip_prefix(r"\\?\").unwrap().into()
}

/// `exe` started in `at`, with app data of its own in `app`.
fn command(exe: &Path, at: &Path, app: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(exe);
    c.args(args).current_dir(at);
    c.env("APPDATA", app.join("roaming"));
    c.env("LOCALAPPDATA", app.join("local"));
    c.env_remove("SDC_PROFILE");
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

pub(crate) fn sdc(at: &Path, app: &Path, args: &[&str]) -> Command {
    command(&support::exes::stage_exes().join("sdc.exe"), at, app, args)
}

#[test]
fn unknown_shader_commands_name_the_target_and_its_choices() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = crate::command_check::small(&at, "target='Trial'", "");
    let bin = at.join("bin");
    std::fs::create_dir_all(bin.join("targets")).unwrap();
    for exe in ["sdc.exe", "tessalith.exe"] {
        std::fs::copy(support::exes::stage_exes().join(exe), bin.join(exe)).unwrap();
    }
    let target = format!("{}\n[[group]]\nid='detail'\nname='Detail'\nslots=[{{suffix='',type='diffuse',required=true}}]", include_str!("../../../targets/classic-skyrim.toml"));
    std::fs::write(bin.join("targets/Trial.toml"), target).unwrap();
    let file = root.join("sdc-project.toml");
    for saved in [false, true] {
        let text = if saved {
            "[[sets]]\nid='textures/a/wall'\nshader='toon' # keep\n"
        } else {
            ""
        };
        std::fs::write(&file, text).unwrap();
        for verb in ["export", "status", "inspect", "convert"] {
            if saved && matches!(verb, "inspect" | "convert") {
                continue;
            }
            let mut args = vec![verb, "."];
            if matches!(verb, "convert" | "export") {
                args.extend(["-o", "out"]);
            }
            if !saved {
                args.extend(["--set", "set:wall.shader=toon"]);
            }
            let (code, out, err) = ended(
                command(&bin.join("sdc.exe"), &root, &at.join("app"), &args)
                    .output()
                    .unwrap(),
            );
            let msg = format!("{out}{err}");
            assert_eq!(code, 2, "{args:?}: {msg}");
            for word in ["toon", "Trial", "detail", "hair"] {
                assert!(msg.contains(word), "{args:?}: {msg}");
            }
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
            assert!(!root.join("out").exists());
        }
    }
}

#[test]
fn installed_maps_export_loose_group_sources() {
    installed_loose(false);
}

#[test]
fn extra_map_export_and_card() {
    installed_loose(true);
}

fn installed_loose(extra: bool) {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = crate::command_check::small(&at, "target='Trial'", "");
    std::fs::remove_file(root.join("textures/a/wall_n.png")).unwrap();
    let bin = at.join("bin");
    std::fs::create_dir_all(bin.join("types")).unwrap();
    std::fs::create_dir_all(bin.join("targets")).unwrap();
    for exe in ["sdc.exe", "tessalith.exe"] {
        std::fs::copy(support::exes::stage_exes().join(exe), bin.join(exe)).unwrap();
    }
    std::fs::write(bin.join("types/detail-pack.toml"),
        "schema_version=1\nname='Detail'\nlayout='normal_ag'\nformat='rgba8'\n[normal]\nfrom='_slope'\n[r]\nkind='height'\nfrom='_grain'\n[b]\nkind='gloss'\nneutral=90").unwrap();
    std::fs::write(bin.join("targets/Trial.toml"),
        "schema_version=1\nname='Trial'\nbased_on='cs'\nnewest_format='bc7'\n[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='_detailp',type='detail-pack',required=true}]").unwrap();
    if extra {
        std::fs::write(
            root.join("sdc.toml"),
            "target='Trial'\n[files.'textures/a/wall.png']\nsubtype='diffuse'",
        )
        .unwrap();
        std::fs::write(bin.join("targets/Trial.toml"),
        "schema_version=1\nname='Trial'\nbased_on='cs'\nnewest_format='bc7'\n[[extra]]\nsuffix='_detailp'\ntype='detail-pack'").unwrap();
        image::ImageBuffer::from_pixel(32, 32, image::Rgb([43u8; 3]))
            .save(root.join("textures/a/wall.png"))
            .unwrap();
    }
    for suffix in ["slope", "grain"] {
        image::ImageBuffer::from_fn(32, 32, |x, y| {
            image::Rgba([x as u8 * 6, y as u8 * 7, 200, 255])
        })
        .save(root.join(format!("textures/a/wall_{suffix}.png")))
        .unwrap();
    }
    let mut req =
        engine::api::BatchRequest::with_target(vec![root.clone()], at.join("engine"), None);
    req.targets_dir = Some(bin.join("targets"));
    req.recursive = true;
    let eng = engine::api::Engine::new().unwrap();
    let rep = engine::events::Reporter::new(
        std::sync::Arc::new(engine::events::VecSink::default()),
        "pack",
    );
    let cancel = engine::api::CancelToken::default();
    let p = eng.plan(req, &rep, &cancel).unwrap();
    let count = if extra { 2 } else { 1 };
    assert_eq!(p.jobs.len(), count);
    assert_eq!(eng.run(p, &rep, &cancel).unwrap().converted, count as u32);
    let out = "textures/a/wall_detailp.dds";
    let expected = std::fs::read(at.join("engine").join(out)).unwrap();
    for verb in ["export", "status"] {
        let args = if verb == "export" {
            vec![verb, ".", "-o", "../../cli"]
        } else {
            vec![verb, ".", "--json"]
        };
        let (code, out, err) = ended(
            command(&bin.join("sdc.exe"), &root, &at.join("app"), &args)
                .output()
                .unwrap(),
        );
        assert_eq!(code, 0, "{out} {err}");
        if verb == "status" {
            assert!(out.contains("wall_detailp"), "{out} {err}");
        }
    }
    assert!(std::fs::read(at.join("cli").join(out)).unwrap() == expected);
    let mut window = crate::settings_tab::target_window(&root, &bin.join("targets"));
    let key = "textures/a/wall_detailp";
    let rows = sdc_gui::model::pack_fills::fill_rows(&window, key);
    let text = format!("{rows:?}");
    assert!(
        text.contains("wall_grain.png") && text.contains("wall_slope.png"),
        "{text}"
    );
    assert_eq!(window.sets.len(), 1);
    let views = sdc_gui::model::sets::views(&window);
    assert!(views[0].slots.values().any(|s| s.item() == Some(key)));
    if extra {
        let v = &views[0];
        let slot = sdc_gui::model::sets::SlotKind::Extra(0);
        assert_eq!(v.slots[&slot].item(), Some(key));
        let chips = sdc_gui::model::bulk::kind_chips(&window, std::slice::from_ref(&v.key));
        assert!(chips
            .iter()
            .any(|c| c.kind == Some(slot) && c.members == [key]));
        let (code, report, err) = ended(
            command(
                &bin.join("sdc.exe"),
                &root,
                &at.join("app"),
                &[
                    "validate",
                    "../../cli/textures/a/wall_detailp.dds",
                    "--target",
                    "Trial",
                ],
            )
            .output()
            .unwrap(),
        );
        assert_eq!(code, 0, "{report} {err}");
        assert!(report.contains("(detail-pack"), "{report}");
        assert!(v.slot_label(slot).contains("_detailp"));
        assert!(sdc_gui::model::sets::view_row(v)
            .iter()
            .any(|c| c.kind == slot));
        assert!(sdc_gui::model::set_preview::member_slots(&window, v, None)
            .iter()
            .all(|s| s.kind != slot));
        let id = v.id.clone();
        window.set_extra_lock(&id, 0, true).unwrap();
        let pinned = sdc_gui::model::sets::locked_items(&window);
        assert!(pinned.contains_key(key));
        assert!(!pinned.contains_key("textures/a/wall.png"));
        window.set_extra_lock(&id, 0, false).unwrap();
        assert!(!sdc_gui::model::sets::locked_items(&window).contains_key(key));
        let rename = window.input_name_plan(&id, "textures/a/rock").unwrap();
        for tail in ["grain", "slope"] {
            assert!(rename
                .rows
                .iter()
                .any(|r| r.new.ends_with(&format!("rock_{tail}.png"))));
        }
    }
    support::choose_export(&mut window, at.join("window"));
    if extra {
        let current = sdc_gui::model::sets::views(&window);
        window.export_sets([current[0].key.clone()].into(), "Export wall".into());
        idle_long(&mut window);
        assert!(
            window.review.is_some() && window.review_gate().is_ok(),
            "{:?}",
            window.review_gate()
        );
        window.export_from_review();
        idle_long(&mut window);
        assert!(window.output_root().join("textures/a/wall.dds").is_file());
    } else {
        assert_eq!(press(&mut window), 0);
    }
    assert!(std::fs::read(window.output_root().join(out)).unwrap() == expected);
}

#[path = "../../engine/tests/common/closer.rs"]
mod closer;

#[test]
fn closer_colour_in_status_and_window() {
    use engine::config::{Format, Target};
    use sdc_gui::model::fields::field_view;
    let d = tempfile::tempdir().unwrap();
    let p = Pair {
        at: long(d.path()),
        _d: d,
        name: "Compare".into(),
    };
    for side in ["w", "h"] {
        let root = p.root(side);
        std::fs::create_dir_all(root.join("textures/pbr")).unwrap();
        std::fs::create_dir_all(root.join("textures/a")).unwrap();
        std::fs::write(root.join("sdc.toml"), "preset='cs-max'\n").unwrap();
        std::fs::write(
            root.join("sdc-project.toml"),
            "[[sets]]\nid='textures/pbr/rock'\nshader='landscape'\n",
        )
        .unwrap();
        closer::trial_image(false)
            .save(root.join("textures/a/skin.png"))
            .unwrap();
        image::GrayImage::from_pixel(64, 64, image::Luma([255]))
            .save(root.join("textures/a/skin_opacity.png"))
            .unwrap();
    }
    let names = ["textures/a/skin.png", "textures/pbr/rock.png"];
    for round in 0..3 {
        if round != 1 {
            for side in ["w", "h"] {
                closer::trial_image(round == 0)
                    .save(p.root(side).join(names[1]))
                    .unwrap();
            }
        }
        let mut m = window(&p.root("w"));
        let (code, out, err) = ended(
            sdc(&p.root("h"), &p.at.join("app"), &["status", ".", "--json"])
                .output()
                .unwrap(),
        );
        assert_eq!(code, 0, "{out} {err}");
        let status: Value = serde_json::from_str(&out).unwrap();
        for key in names {
            let expected = if key == names[1] && round < 2 {
                Format::Bc7
            } else {
                Format::Bc6hUf16
            };
            let job = m.item(key).unwrap().job.as_ref().unwrap();
            if key == names[0] {
                assert!(job.fill.is_some());
            } else {
                assert_eq!(job.profile.subtype.id(), "landscape_diffuse");
            }
            assert_eq!(job.profile.format, expected);
            let view = field_view(Target::Cs, job, "format").unwrap();
            assert!(
                view.provenance.contains("source sample"),
                "{}",
                view.provenance
            );
            let file = status["sets"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|s| s["textures"].as_array().unwrap())
                .find(|f| f["key"] == key)
                .unwrap();
            assert_eq!(file["format"], expected.id());
        }
        support::choose_export(&mut m, p.out("w"));
        assert_eq!(press(&mut m), 0);
        let r = p.export(&["-o", "out"]);
        assert_eq!(r.exit_code, 0, "{r:?}");
        p.same();
        assert_eq!(records(&p.out("w")).len(), if round == 2 { 3 } else { 2 });
    }
}

fn local_programs(at: &Path) -> PathBuf {
    let bin = at.join("bin");
    std::fs::create_dir_all(bin.join("targets")).unwrap();
    std::fs::create_dir(bin.join("types")).unwrap();
    for exe in ["sdc.exe", "tessalith.exe"] {
        std::fs::copy(support::exes::stage_exes().join(exe), bin.join(exe)).unwrap();
    }
    bin
}

#[test]
fn presets_and_targets_wiki_examples() {
    use std::fs;
    let page = include_str!("../../../docs/wiki/Presets-and-Targets.md");
    let blocks: Vec<_> = page
        .split("```")
        .skip(1)
        .step_by(2)
        .map(|block| block.strip_prefix("toml").unwrap().trim())
        .collect();
    let &[project, classic, group, kind, layers, extra, armor, max] = blocks.as_slice() else {
        panic!("Exercise every example")
    };
    assert_eq!(
        classic,
        include_str!("../../../targets/classic-skyrim.toml").trim()
    );
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let bin = local_programs(&at);
    fs::write(bin.join("targets/classic-skyrim.toml"), classic).unwrap();
    fs::write(
        bin.join("targets/my-game.toml"),
        format!("{classic}\n{group}\n{extra}"),
    )
    .unwrap();
    fs::write(bin.join("types/rock-detail.toml"), kind).unwrap();
    fs::write(bin.join("targets/layers.toml"), layers).unwrap();
    let run = |args: &[&str]| {
        let (code, out, err) = ended(
            command(&bin.join("sdc.exe"), &at, &at.join("app"), args)
                .output()
                .unwrap(),
        );
        assert_eq!(code, 0, "{args:?}\n{out}\n{err}");
    };
    let maps = at.join("OakBeam/textures");
    fs::create_dir_all(&maps).unwrap();
    let paint = |stem: &str, rgb: [u8; 3]| {
        image::ImageBuffer::from_pixel(8, 8, image::Rgb(rgb))
            .save(maps.join(format!("{stem}.png")))
            .unwrap()
    };
    paint("wall", [80, 99, 34]);
    let config = at.join("OakBeam/sdc.toml");
    fs::write(&config, project).unwrap();
    run(&["export", "OakBeam", "-o", "OakBeam-out"]);
    assert!(at.join("OakBeam-out/textures/wall.dds").is_file());
    fs::remove_file(config).unwrap();
    for (id, body) in [("my-armor", armor), ("my-max", max)] {
        let mut presets = engine::presets::PresetRegistry::builtin().unwrap();
        assert_eq!(presets.add_toml(body).unwrap(), id);
        presets.check_preset(id).unwrap();
        let file = format!("{id}.toml");
        fs::write(at.join(&file), body).unwrap();
        run(&["export", "OakBeam", "-o", id, "--preset", &file]);
        assert!(at.join(id).join("textures/wall.dds").is_file());
    }

    paint("rock", [120, 40, 80]);
    paint("rock_detailp", [90; 3]);
    paint("rock_m", [100; 3]);
    paint("wall_colormult", [64; 3]);
    paint("wall_roughnessmult", [100; 3]);
    paint("wall_detailnormal", [128, 128, 255]);
    let export = |mode: &str| {
        run(&[
            "export",
            "OakBeam",
            "-o",
            mode,
            "--target",
            mode,
            "--preset",
            "vanilla-quality",
        ])
    };
    export("my-game");
    for stem in ["rock", "rock_detailp", "rock_m", "wall", "wall_coatpack"] {
        assert!(
            at.join(format!("my-game/textures/{stem}.dds")).is_file(),
            "{stem}"
        );
    }

    for file in fs::read_dir(&maps).unwrap() {
        fs::remove_file(file.unwrap().path()).unwrap();
    }
    paint("rock_colormult", [55; 3]);
    paint("rock_roughnessmult", [91; 3]);
    paint("rock_detailnormal", [128, 128, 255]);
    export("layers");
    let output = at.join("layers/textures");
    let bytes = fs::read(output.join("rock_detailp.dds")).unwrap();
    assert_eq!(
        engine::dds::read_dds(&bytes).unwrap().format,
        engine::dds::DdsPixelFormat::Bc7 { srgb: false }
    );
    assert_eq!(fs::read_dir(output).unwrap().count(), 1);
}

/// Note XI. Cinder has its own stone and cloth shaders, plus an optional dust
/// map on ordinary materials. All data is linear and all mip filters are box.
#[test]
fn cinder_game() {
    use engine::api::{BatchRequest, CancelToken, Engine};
    use engine::events::{Reporter, VecSink};
    use std::fs;
    let d = tempfile::tempdir().unwrap();
    let p = Pair {
        at: long(d.path()),
        _d: d,
        name: "Cinder".into(),
    };
    let bin = local_programs(&p.at);
    let targets = bin.join("targets");
    let types = bin.join("types");
    fs::write(
        targets.join("cinder.toml"),
        r#"
schema_version=1
name="Cinder"
based_on="vanilla"
newest_format="bc7"
[[group]]
id="quarry"
name="Quarry"
slots=[
 {suffix="_strata",type="strata",required=true},
 {suffix="_relief",type="relief",required=true}
]
[[group]]
id="weave"
name="Weave"
slots=[
 {suffix="_fold",type="fold",required=true},
 {suffix="_wind",type="wind",required=true}
]
[[extra]]
suffix="_dust"
type="strata"
"#,
    )
    .unwrap();
    let define = |id: &str, layout: &str, body: &str| {
        fs::write(
            types.join(format!("{id}.toml")),
            format!("schema_version=1\nname='{id}'\nlayout='{layout}'\nformat='rgba8'\n{body}\n"),
        )
        .unwrap();
    };
    let strata = |neutral: u8| {
        define("strata","values",&format!(
        "[r]\nkind='data'\nfrom='_grain'\n[g]\nkind='roughness'\nfrom='_grit'\n[b]\nkind='height'\nfrom='_rise'\nneutral={neutral}\n[a]\nkind='opacity'\nfrom='_fade'"))
    };
    define("relief","normal_ag","[normal]\nfrom='_slope'\n[r]\nkind='height'\nfrom='_grain'\n[b]\nkind='gloss'\nfrom='_shine'");
    define("fold", "normal_rgb", "[normal]\n[a]\nkind='data'");
    define(
        "wind",
        "two_vectors",
        "[rg]\nkind='normal'\n[ba]\nkind='direction'",
    );

    let src = p.at.join("source");
    let maps = src.join("textures");
    fs::create_dir_all(&maps).unwrap();
    fs::write(
        src.join("sdc.toml"),
        r#"
target="cinder"
preset="vanilla-quality"
[files."textures/ash.png"]
subtype="generic_data"
format="rgba8"
[[rules]]
match={}
overrides={mips={filter="box"}}
"#,
    )
    .unwrap();

    // Four non-overlapping ranges on each input. Reorder the samples so that
    // every 2x2 spans several slopes, gloss and roughness values.
    let pixel = |i: u8| {
        let j = (i * 3) % 64;
        let x = 75 + j / 2;
        let y = 141 + (63 - j) / 2;
        let z = 127.5
            + (127.5_f64.powi(2) - (f64::from(x) - 127.5).powi(2) - (f64::from(y) - 127.5).powi(2))
                .sqrt();
        let theta = 0.45 + f64::from(j) * 0.004;
        let code = |v: f64| (127.5 * (1. + v)).round() as u8;
        (
            [x, y, z.round() as u8, 63 - j],
            [code(theta.cos()), code(theta.sin())],
            [j, 127 - j, 128 + j, 255 - j],
        )
    };
    for stem in [
        "stone_grain",
        "stone_grit",
        "stone_fade",
        "stone_slope",
        "stone_shine",
        "sail_fold",
        "sail_wind",
        "ash_dust",
        "ash",
    ] {
        image::ImageBuffer::from_fn(8, 8, |x, y| {
            let (n, dir, v) = pixel((y * 8 + x) as u8);
            let grey = |c| [c, c, c, 255];
            image::Rgba(match stem {
                "stone_grain" => grey(v[0]),
                "stone_grit" => grey(v[1]),
                "stone_fade" => grey(v[3]),
                "stone_shine" => grey(v[2]),
                "stone_slope" => [n[0], n[1], n[2], 255],
                "sail_fold" => n,
                "sail_wind" => [n[0], n[1], dir[0], dir[1]],
                _ => v,
            })
        })
        .save(maps.join(format!("{stem}.png")))
        .unwrap();
    }
    let sides = ["engine", "h", "w"];
    for side in sides {
        copy_tree(&src, &p.root(side));
    }
    let engine = Engine::new().unwrap();
    let rep = Reporter::new(std::sync::Arc::new(VecSink::default()), "cinder");
    let cancel = CancelToken::default();
    let names = [
        "stone_strata",
        "stone_relief",
        "sail_fold",
        "sail_wind",
        "ash_dust",
        "ash",
    ];
    for neutral in [132, 135] {
        strata(neutral);
        let edited = neutral == 135;
        let mut req = BatchRequest::with_target(vec![p.root("engine")], p.out("engine"), None);
        req.targets_dir = Some(targets.clone());
        req.recursive = true;
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let result = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!(
            (result.converted, result.up_to_date),
            if edited { (2, 4) } else { (6, 0) },
            "{result:?}"
        );
        let (code, out, err) = ended(
            command(
                &bin.join("sdc.exe"),
                &p.root("h"),
                &p.at.join("app"),
                &["export", ".", "-o", "../../out"],
            )
            .output()
            .unwrap(),
        );
        assert_eq!(code, 0, "{out} {err}");
        let mut m = crate::settings_tab::target_window(&p.root("w"), &targets);
        support::choose_export(&mut m, p.out("w"));
        assert_eq!(press(&mut m), 0);

        p.same();
        p.compare("engine", false);
        let files = p.files("engine", false);
        // One manifest append per write, including a ready-made texture whose
        // bytes stay the same when only the loose recipe's neutral changes.
        let writes = records(&p.out("engine"));
        for stem in names {
            let path = format!("textures/{stem}.dds");
            let changed = edited && matches!(stem, "stone_strata" | "ash_dust");
            assert_eq!(
                writes.iter().filter(|(_, _, f)| f.ends_with(&path)).count(),
                1 + usize::from(changed),
                "{stem}"
            );
            let dds = engine::dds::read_dds(&files[&format!("out/{path}")]).unwrap();
            assert_eq!(dds.mip_count, 4);
            for (w, h, range) in dds.levels {
                let engine::decode::Decoded::Ldr(pixels) =
                    engine::decode::decode_level(dds.format, w, h, &dds.data[range]).unwrap()
                else {
                    panic!()
                };
                for (i, actual) in pixels.iter().enumerate() {
                    // Independent reference from the original footprint, without
                    // using the packer, normal helpers or the preceding DDS mip.
                    let side = 8 / w as usize;
                    let mut sum = [0.; 10];
                    for dy in 0..side {
                        for dx in 0..side {
                            let sx = i % w as usize * side + dx;
                            let sy = i / w as usize * side + dy;
                            let (n, d, v) = pixel((sy * 8 + sx) as u8);
                            let [x, y, _, a] = n.map(f64::from);
                            let (x, y) = (x - 127.5, y - 127.5);
                            let z = (127.5_f64.powi(2) - x * x - y * y).sqrt();
                            let [r, g, b, alpha] = v.map(f64::from);
                            let terms = [
                                x,
                                y,
                                z,
                                r,
                                a,
                                f64::from(d[0]) - 127.5,
                                f64::from(d[1]) - 127.5,
                                if stem == "ash" { g } else { g * g },
                                if stem == "stone_relief" {
                                    (255. - b).powi(2)
                                } else {
                                    b
                                },
                                alpha,
                            ];
                            for (s, t) in sum.iter_mut().zip(terms) {
                                *s += t;
                            }
                        }
                    }
                    let [x, y, z, r, mask, u, v, g, b, a] = sum.map(|s| s / (side * side) as f64);
                    let normal = 127.5 / x.hypot(y).hypot(z);
                    let direction = 127.5 / u.hypot(v);
                    let [x, y, z] = [x, y, z].map(|c| 127.5 + c * normal);
                    let expected = match stem {
                        "stone_strata" => [r, g.sqrt(), f64::from(neutral), a],
                        "stone_relief" => [r, y, 255. - b.sqrt(), x],
                        "sail_fold" => [x, y, z, mask],
                        "sail_wind" => [x, y, 127.5 + u * direction, 127.5 + v * direction],
                        "ash_dust" => [r, g.sqrt(), b, a],
                        _ => [r, g, b, a],
                    }
                    .map(|c| c.round() as u8);
                    // One code for vector normalisation and rounding at a half step.
                    assert!(
                        actual
                            .iter()
                            .zip(expected)
                            .all(|(&a, b)| a.abs_diff(b) <= 1),
                        "{stem} {w} px {i}: {actual:?} vs {expected:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn extra_map_does_not_change_shader_jobs_json_or_other_outputs() {
    for (kind, stem, json) in [
        (
            FileKind::PgPatcher,
            "test/wall",
            "PBRNIFPatcher/textures.json",
        ),
        (FileKind::ComplexMaterial, "m/iron", "m/iron_m.json"),
        (
            FileKind::Xpmf,
            "landscape/rock01",
            "SKSE/Plugins/XPMF/tessalith_rock01.json",
        ),
        (FileKind::Hair, "hair/x", "textures/hair/x_n.json"),
    ] {
        let p = if kind == FileKind::PgPatcher {
            Pair::new(|dir| support::pbr_wall(dir, 90, [200, 20, 255]))
        } else {
            Pair::new(case(kind))
        };
        let dir = p.at.join("targets");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(p.at.join("types")).unwrap();
        std::fs::write(dir.join("Trial.toml"),"schema_version=1\nname='Trial'\nbased_on='cs'\nnewest_format='bc7'\n[[extra]]\nsuffix='_detailp'\ntype='detail-pack'\n").unwrap();
        std::fs::write(p.at.join("types/detail-pack.toml"),"schema_version=1\nname='Detail'\nlayout='values'\nformat='rgba8'\n[r]\nkind='data'\nfrom='_grain'").unwrap();
        let run = |side: &str, suffix: &str| {
            let root = p.root(side);
            let cfg = root.join("sdc.toml");
            let mut doc = std::fs::read_to_string(&cfg)
                .unwrap_or_default()
                .parse::<toml_edit::DocumentMut>()
                .unwrap();
            doc["target"] = toml_edit::value("Trial");
            std::fs::write(&cfg, doc.to_string()).unwrap();
            if !suffix.is_empty() {
                let base = [root.clone(), root.join("textures")]
                    .into_iter()
                    .find(|d| d.join(format!("{stem}.png")).exists())
                    .unwrap();
                support::colour(&base.join(format!("{stem}_{suffix}.png")), 71);
            }
            let mut w = crate::settings_tab::target_window(&root, &dir);
            support::choose_export(&mut w, p.out(side));
            idle_long(&mut w);
            let whole = p.at.join(side).to_str().unwrap().replace('\\', "/");
            let planned = w
                .items
                .iter()
                .filter(|i| i.extra.is_none())
                .filter_map(|i| i.job.as_ref())
                .map(|j| told_from(serde_json::to_value(j).unwrap(), &whole))
                .collect::<Vec<_>>();
            let code = press(&mut w);
            let mut files = p.files(side, false);
            assert!(
                files.keys().any(|s| s.ends_with(json)),
                "{stem} {:?}",
                files.keys().collect::<Vec<_>>()
            );
            assert_eq!(
                files.keys().filter(|s| s.ends_with("_detailp.dds")).count(),
                usize::from(!suffix.is_empty())
            );
            files.retain(|s, _| !s.ends_with("_detailp.dds"));
            for (name, data) in &mut files {
                if name.ends_with("manifest.jsonl") {
                    let lines = serde_json::Deserializer::from_slice(data)
                        .into_iter::<Value>()
                        .map(Result::unwrap)
                        .filter(|v| !v["output"].as_str().unwrap().ends_with("_detailp.dds"))
                        .collect::<Vec<_>>();
                    *data = serde_json::to_vec(&lines).unwrap();
                }
            }
            (planned, code, files)
        };
        let (base, exit, out) = run("w", "");
        for (side, source) in [("h", "grain"), ("ready", "detailp")] {
            if side == "ready" {
                copy_tree(&p.at.join("made").join(&p.name), &p.root(side));
            }
            set_out(&p.root(side), &p.out(side), &p.out(side));
            let (planned, code, files) = run(side, source);
            assert_eq!(code, exit);
            assert_eq!(planned, base, "{stem} {source}");
            assert!(
                out.keys().eq(files.keys()),
                "{stem}: {:?} vs {:?}",
                out.keys(),
                files.keys()
            );
            for (key, bytes) in &out {
                assert!(bytes == &files[key], "{stem} {source} changed {key}");
            }
        }
    }
}

#[test]
fn installed_maps_export_the_same_chain_and_validate_by_lane() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = crate::command_check::small(
        &at,
        "[files.'textures/a/wall_n.png']\nsubtype='trial'\n",
        "",
    );
    let bin = at.join("bin");
    std::fs::create_dir_all(bin.join("types")).unwrap();
    for exe in ["sdc.exe", "tessalith.exe"] {
        std::fs::copy(support::exes::stage_exes().join(exe), bin.join(exe)).unwrap();
    }
    let run = |args: &[&str], expected| {
        let (code, out, err) = ended(
            command(&bin.join("sdc.exe"), &root, &at.join("app"), args)
                .output()
                .unwrap(),
        );
        assert_eq!(code, expected, "{args:?} {out} {err}");
        format!("{out}{err}")
    };
    let path = bin.join("types/trial.toml");
    image::ImageBuffer::from_fn(32, 32, |x, y| {
        image::Rgba([x * 17 + y * 9, 255 - y * 5, 160 + x * 3, x * 11 + y * 19].map(|v| v as u8))
    })
    .save(root.join("textures/a/wall_n.png"))
    .unwrap();
    let def = "schema_version=1\nname='Trial'\nlayout='values'\nformat='rgba8'\n";
    let data = format!(
        "{def}[r]\nkind='height'\n[g]\nkind='roughness'\n[b]\nkind='gloss'\n[a]\nkind='opacity'"
    );
    let normal = format!(
        "{}[normal]\n[a]\nkind='roughness'",
        def.replace("values", "normal_rgb")
    );
    let ag = format!(
        "{}[normal]\n[r]\nkind='roughness'\n[b]\nkind='gloss'",
        def.replace("values", "normal_ag")
    );
    let pair = format!(
        "{}[rg]\nkind='direction'\n[ba]\nkind='normal'",
        def.replace("values", "two_vectors")
    );
    for (i, txt) in [data, normal, ag, pair].into_iter().enumerate() {
        std::fs::write(&path, txt).unwrap();
        let mut req = engine::api::BatchRequest::new(
            vec![root.clone()],
            at.join("engine"),
            engine::config::Target::Cs,
        );
        req.targets_dir = Some(bin.join("targets"));
        req.recursive = true;
        let eng = engine::api::Engine::new().unwrap();
        let rep = engine::events::Reporter::new(
            std::sync::Arc::new(engine::events::VecSink::default()),
            "map",
        );
        let cancel = engine::api::CancelToken::default();
        let p = eng.plan(req, &rep, &cancel).unwrap();
        assert_eq!(eng.run(p, &rep, &cancel).unwrap().converted, 1);
        run(&["convert", ".", "--recursive", "-o", "../../cli"], 0);
        run(&["export", ".", "-o", "../../window"], 0);
        let bytes =
            |where_: &str| std::fs::read(at.join(where_).join("textures/a/wall_n.dds")).unwrap();
        let expected = bytes("engine");
        let project = at.join(format!("model{i}"));
        copy_tree(&root, &project);
        let mut window = crate::settings_tab::target_window(&project, &bin.join("targets"));
        support::choose_export(&mut window, at.join(format!("output{i}")));
        assert_eq!(press(&mut window), 0);
        let written = std::fs::read(window.output_root().join("textures/a/wall_n.dds")).unwrap();
        assert!(written == expected, "model layout {i}");
        for folder in ["cli", "window"] {
            assert!(bytes(folder) == expected, "{folder} layout {i}");
        }
        run(
            &[
                "validate",
                "../../window/textures/a/wall_n.dds",
                "--subtype",
                "trial",
            ],
            0,
        );
    }
    run(
        &[
            "convert",
            ".",
            "--recursive",
            "--set",
            "subtype=generic_two_channel",
            "--set",
            "format=bc5",
            "--allow",
            "LOSS-ALPHA-DATA",
            "-o",
            "../../two",
        ],
        0,
    );
    let two = "../../two/textures/a/wall_n.dds";
    let fail = run(&["validate", two, "--subtype", "trial"], 4);
    assert!(fail.contains("cannot store all channels"), "{fail}");
    std::fs::create_dir(bin.join("targets")).unwrap();
    std::fs::write(bin.join("targets/game.toml"),
        "schema_version=1\nname='Game'\nbased_on='cs'\nnewest_format='bc7'\n[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='_detailp',type='trial',required=true}]").unwrap();
    // A DX10 R8G8B8A8_UNORM header on the same chain as the legacy output.
    let mut rgba = std::fs::read(at.join("window/textures/a/wall_n.dds")).unwrap();
    assert!(engine::dds::read_dds(&rgba).unwrap().dx10.is_none());
    for px in rgba[128..].as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    rgba[80..108].fill(0);
    rgba[80] = 4;
    rgba[84..88].copy_from_slice(b"DX10");
    rgba.splice(
        128..128,
        [28u32, 3, 0, 1, 0].into_iter().flat_map(u32::to_le_bytes),
    );
    std::fs::write(root.join("direct.dds"), rgba).unwrap();
    run(&["validate", "direct.dds", "--subtype", "trial"], 0);
    run(
        &[
            "validate",
            "direct.dds",
            "--subtype",
            "trial",
            "--target",
            "game",
        ],
        0,
    );
    for (file, code) in [("window", 0), ("two", 4)] {
        std::fs::copy(
            at.join(file).join("textures/a/wall_n.dds"),
            root.join("sample_detailp.dds"),
        )
        .unwrap();
        let report = run(
            &["validate", "sample_detailp.dds", "--target", "game"],
            code,
        );
        assert!(report.contains("(trial"), "{report}");
    }
}

#[test]
fn missing_or_broken_type_stops_even_save_before_any_write() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = crate::command_check::small(&at, "# kept\n", "");
    let before = disk(&root);
    let bin = at.join("bin");
    std::fs::create_dir_all(bin.join("types")).unwrap();
    for exe in ["sdc.exe", "tessalith.exe"] {
        std::fs::copy(support::exes::stage_exes().join(exe), bin.join(exe)).unwrap();
    }
    let file = bin.join("types/trial.toml");
    for (text, expected) in [(None, "trial.toml"), (Some("oops=1"), "oops")] {
        if let Some(text) = text {
            std::fs::write(&file, text).unwrap();
        }
        for flags in [
            &["convert", ".", "--recursive", "-o", "out"][..],
            &["export", ".", "-o", "out"],
            &["export", ".", "-o", "out", "--save"],
        ] {
            let args = [flags, &["--set", "subtype=trial"]].concat();
            let (code, out, err) = ended(
                command(&bin.join("sdc.exe"), &root, &at.join("app"), &args)
                    .output()
                    .unwrap(),
            );
            let msg = format!("{out}{err}");
            assert_eq!(code, 2, "{args:?} {msg}");
            assert!(msg.contains(expected), "{args:?} {msg}");
            assert_eq!(disk(&root), before, "{args:?} {msg}");
        }
    }
}

#[test]
fn named_target_commands_use_the_installation_and_never_fall_back() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = crate::command_check::small(&at, "# mode\ntarget='Absent'\n", "");
    let app = at.join("app");
    let bin = at.join("bin");
    std::fs::create_dir_all(bin.join("targets")).unwrap();
    for exe in ["sdc.exe", "tessalith.exe"] {
        std::fs::copy(support::exes::stage_exes().join(exe), bin.join(exe)).unwrap();
    }
    let path = bin.join("targets/Trial.toml");
    let rules = r#"schema_version=1
name='Old Game'
based_on='vanilla'
newest_format='bc3'
"#;
    std::fs::write(&path, rules).unwrap();
    let run = |args: &[&str]| {
        ended(
            command(&bin.join("sdc.exe"), &root, &app, args)
                .output()
                .unwrap(),
        )
    };
    for (id, why) in [("Absent", "Absent.toml"), ("Trial", "Trial.toml:2")] {
        let text = format!("# mode\ntarget='{id}'\n");
        std::fs::write(root.join("sdc.toml"), &text).unwrap();
        if id == "Trial" {
            std::fs::write(&path, rules.replace("name=", "typo=")).unwrap();
        }
        for cmd in ["status", "export"] {
            let (code, out, err) = run(&[cmd, ".", "--json"]);
            assert_eq!(code, 2, "{cmd} {out}{err}");
            let last: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
            assert!(last["target"].is_null(), "{cmd} {last}");
        }
        for args in [
            &["inspect", "."][..],
            &["convert", ".", "-o", "out"],
            &["status", "."],
            &[
                "export",
                ".",
                "-o",
                "out",
                "--save",
                "--set",
                "alpha.policy=remove",
            ],
            &["cubemap-marker", "-o", "marker.dds", "--target", id],
            &["validate", "none.dds", "--target", id],
            &["presets", "show", "vanilla-quality", "--target", id],
        ] {
            let (code, out, err) = run(args);
            let msg = format!("{out}{err}");
            assert_eq!(code, 2, "{args:?} {msg}");
            assert!(msg.contains(why), "{args:?} {msg}");
            if id == "Absent" {
                for word in ["cs", "vanilla", "Trial"] {
                    assert!(msg.contains(word), "{args:?} {msg}");
                }
            }
            assert!(!root.join("out").exists());
            assert_eq!(
                std::fs::read_to_string(root.join("sdc.toml")).unwrap(),
                text
            );
        }
    }
    std::fs::write(&path, rules).unwrap();
    for cmd in ["inspect", "convert"] {
        let mut args = vec![cmd, ".", "--recursive", "--json"];
        if cmd == "convert" {
            args.extend(["--dry-run", "--set", "subtype=normal"]);
        }
        let (code, out, err) = run(&args);
        assert_eq!(code, 0, "{cmd} {out}{err}");
        assert!(
            out.lines()
                .any(|s| serde_json::from_str::<Value>(s).unwrap()["target"] == "Trial"),
            "{out}"
        );
    }
    let (code, out, err) = run(&["validate", "none.dds", "--json", "--target", "trial"]);
    assert_eq!(code, 1, "{out}{err}");
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["target"],
        "Trial"
    );
    let (code, out, err) = run(&["cubemap-marker", "-o", "marker.dds", "--target", "trial"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(
        std::fs::metadata(root.join("marker.dds")).unwrap().len(),
        152
    );
    let (code, out, err) = run(&["status", ".", "--json"]);
    assert_eq!(code, 0, "{out}{err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["target"], "Trial");
    assert_eq!(v["preset"], "vanilla-quality");
    let (_, out, err) = run(&["status", "."]);
    assert!(
        out.contains("Old Game") && out.contains("Trial"),
        "{out}{err}"
    );
    let (code, out, err) = run(&[
        "export", ".", "--target", "tRIAl", "--save", "-o", "out", "--json",
    ]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(std::fs::read_to_string(root.join("sdc.toml"))
        .unwrap()
        .contains("tRIAl"));
    let last: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
    assert_eq!(last["kind"], "result");
    assert_eq!(last["target"], "Trial");
    assert_eq!(last["target_name"], "Old Game");
    assert_user_target(&out);
    // Compare independent, clean copies, including all DDS files and manifest records.
    let pair = Pair::new(|dir| {
        let root = crate::command_check::small(dir, "target='vanilla'\n", "");
        window(&root)
    });
    let mut config = std::fs::read(root.join("sdc.toml")).unwrap();
    config.extend_from_slice(b"\n[export]\nalso=['vanilla']\n");
    for side in ["w", "h"] {
        std::fs::write(pair.root(side).join("sdc.toml"), &config).unwrap();
    }
    let mut m = crate::settings_tab::target_window(&pair.root("w"), &bin.join("targets"));
    assert_eq!(m.plan_exit_code, None, "{}", m.status_line);
    assert_eq!(press(&mut m), 0);
    let mut headless = command(
        &bin.join("sdc.exe"),
        &pair.at.join("h"),
        &app,
        &[
            "export",
            &format!("Mod/{}", pair.name),
            "-o",
            "out",
            "--json",
        ],
    );
    let run_result = result(headless.output().unwrap());
    assert_eq!(run_result.exit_code, 0, "{run_result:?}");
    assert_eq!(
        run_result
            .notes
            .iter()
            .filter(|n| n.contains("Also export is off"))
            .count(),
        1
    );
    assert!(pair.out("w").join("textures/a/wall_n.dds").is_file());
    pair.same();

    let (code, out, err) = run(&[
        "presets",
        "show",
        "vanilla-quality",
        "--subtype",
        "diffuse",
        "--target",
        "trial",
    ]);
    assert_eq!(code, 0, "{out}{err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["profile"]["format"], "bc1");
    assert_eq!(v["target"], "Trial");
}

fn assert_user_target(out: &str) {
    let job = out
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|e| e["kind"] == "file_planned")
        .unwrap_or_else(|| panic!("{out}"));
    assert_eq!(job["job"]["provenance"]["target"], "user");
}

#[test]
fn named_target_flag_is_the_source_even_when_it_matches_the_project() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = crate::command_check::small(&at, "", "");
    let run = |args: &[&str]| ended(sdc(&root, &at.join("app"), args).output().unwrap());
    for id in ["Missing", "cs"] {
        let original = format!("# mode\ntarget='{id}'\n");
        std::fs::write(root.join("sdc.toml"), &original).unwrap();
        for cmd in ["export", "status"] {
            let (code, out, err) = run(&[cmd, ".", "--target", "Missing"]);
            let msg = format!("{out}{err}");
            assert_eq!(code, 2, "{msg}");
            assert!(
                msg.contains("--target")
                    && msg.contains("Missing.toml")
                    && !msg.contains("sdc.toml:2")
                    && !msg.contains("Run settings"),
                "{msg}"
            );
        }
        let (code, out, err) = run(&["export", ".", "--target", "vanilla", "-o", id, "--json"]);
        assert_eq!(code, 0, "{out}{err}");
        assert_user_target(&out);
        assert_eq!(
            std::fs::read_to_string(root.join("sdc.toml")).unwrap(),
            original
        );
    }
}

#[test]
fn named_target_failure_precedes_export_folder_and_also_settings() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for (args, extra) in [
        (&["export", "."][..], ""),
        (&["export", ".", "-o", "_sdc"][..], ""),
        (
            &["status", "."][..],
            "[export]\nalso=['vanilla']\n[export.names]\npbr='textures'\n",
        ),
    ] {
        let root =
            crate::command_check::small(&at, &format!("# mode\ntarget='Missing'\n{extra}"), "");
        let (code, out, err) = ended(sdc(&root, &at.join("app"), args).output().unwrap());
        assert_eq!(code, 2, "{out}{err}");
        let msg = format!("{out}{err}");
        assert!(
            msg.contains("Missing.toml") && msg.contains("sdc.toml:2"),
            "{msg}"
        );
    }
}

#[test]
fn named_target_window_refuses_to_plan_a_missing_mode() {
    let d = tempfile::tempdir().unwrap();
    let root = crate::command_check::small(d.path(), "target='Trial'", "");
    let mut m = crate::settings_tab::target_window(&root, &d.path().join("targets"));
    assert_eq!(m.plan_exit_code, Some(2), "{}", m.status_line);
    assert!(m.status_line.contains("Trial.toml"), "{}", m.status_line);
    m.dialog = None;
    m.status_line = "Unrelated status".into();
    assert!(m.review_gate().unwrap_err().contains("Trial"));
    assert!(m.export_hold().unwrap().contains("Trial"));
    m.header_export_clicked();
    assert!(
        matches!(m.dialog,Some(sdc_gui::model::Dialog::Error(ref why)) if why.contains("Trial"))
    );
}

/// Its exit code, stdout and stderr.
fn ended(o: std::process::Output) -> (i32, String, String) {
    let text = |b| String::from_utf8(b).unwrap();
    (o.status.code().unwrap(), text(o.stdout), text(o.stderr))
}

/// The result of a `--json` run, whose exit code is that of the process.
#[track_caller]
pub(crate) fn result(o: std::process::Output) -> ExportResult {
    let (code, out, err) = ended(o);
    let last = out
        .lines()
        .last()
        .unwrap_or_else(|| panic!("{code}: {err}"));
    let v: Value = serde_json::from_str(last).unwrap();
    assert_eq!(v["kind"], "result", "{code}: {last} {err}");
    let r: ExportResult = serde_json::from_value(v).unwrap();
    assert_eq!(r.exit_code, code);
    r
}

/// `[project]` of the project at `root` names `out` as the export folder and `also` as the Also location.
fn set_out(root: &Path, out: &Path, also: &Path) {
    let toml = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&toml).unwrap_or_default();
    let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
    for (key, to) in [("export_folder", out), ("also_location", also)] {
        doc["project"][key] = toml_edit::value(to.to_str().unwrap());
    }
    std::fs::write(toml, doc.to_string()).unwrap();
}

/// Takes the `[files]` settings out of `sdc.toml` that the app chooses again by itself, so that they wait at the next open.
fn drop_choices(root: &Path) {
    let toml = root.join("sdc.toml");
    let Ok(text) = std::fs::read_to_string(&toml) else {
        return;
    };
    let mut all: toml_edit::DocumentMut = text.parse().unwrap();
    let Some(files) = all.remove("files") else {
        return;
    };
    std::fs::write(&toml, all.to_string()).unwrap();
    let again = window(root).choices_made();
    all.insert("files", files);
    for c in again {
        let mut at = all["files"].get_mut(&c.key);
        let (above, last) = match c.field.rsplit_once('.') {
            Some((above, last)) => (above.split('.').collect(), last),
            None => (vec![], &*c.field),
        };
        for part in above {
            at = at.and_then(|t| t.get_mut(part));
        }
        let Some(table) = at.and_then(|t| t.as_table_like_mut()) else {
            continue;
        };
        if table.get(last).and_then(|v| v.as_str()) == c.value.as_ref().and_then(Value::as_str) {
            table.remove(last);
        }
    }
    std::fs::write(&toml, all.to_string()).unwrap();
}

/// `v` with the paths below `at` told from there and without times. A record's paths can have `/` and another case.
fn told_from(v: Value, at: &str) -> Value {
    let text = |s: String| {
        let s = s.replace('\\', "/");
        match s.get(..at.len()) {
            Some(head) if head.eq_ignore_ascii_case(at) => format!("<at>{}", &s[at.len()..]),
            _ => s,
        }
    };
    match v {
        Value::String(s) => text(s).into(),
        Value::Array(a) => a.into_iter().map(|v| told_from(v, at)).collect(),
        Value::Object(o) => {
            let times = ["ts", "mtime_ns"];
            let rest = o.into_iter().filter(|(k, _)| !times.contains(&&**k));
            rest.map(|(k, v)| (text(k), told_from(v, at))).collect()
        }
        other => other,
    }
}

/// Two copies of one project, `<at>/<side>/Mod/<name>`, each with `<at>/<side>/out` to export to: `w` is the window's and
/// `h` the command's. Below `Mod`, because a project can be a `textures` folder or in one.
pub(crate) struct Pair {
    _d: tempfile::TempDir,
    pub(crate) at: PathBuf,
    /// The project from the folder the first copy was made in.
    name: String,
}

impl Pair {
    /// The automatic choices are not saved, and the command's copy keeps the export folder of the project it was made from.
    pub(crate) fn new(open: impl FnOnce(&Path) -> AppModel) -> Pair {
        Pair::new_in("", open)
    }

    /// `new` with its folder named `<temp>/<folder>`.
    fn new_in(folder: &str, open: impl FnOnce(&Path) -> AppModel) -> Pair {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path()).join(folder);
        std::fs::create_dir_all(&at).unwrap();
        let first = at.join("made");
        std::fs::create_dir(&first).unwrap();
        let made = saved(open(&first));
        drop_choices(&made);
        let name = made.strip_prefix(&first).unwrap().to_str().unwrap();
        let name = name.replace('\\', "/");
        let p = Pair { _d: d, at, name };
        for side in ["w", "h"] {
            copy_tree(&made, &p.root(side));
        }
        set_out(&p.root("w"), &p.out("w"), &p.out("w"));
        p
    }

    pub(crate) fn root(&self, side: &str) -> PathBuf {
        self.at.join(side).join("Mod").join(&self.name)
    }

    pub(crate) fn out(&self, side: &str) -> PathBuf {
        self.at.join(side).join("out")
    }

    /// `sdc export` of a side, started beside its `Mod`, with relative folders.
    pub(crate) fn command(&self, side: &str, more: &[&str]) -> Command {
        let root = format!("Mod/{}", self.name);
        let args = [&["export", &root, "--json"], more].concat();
        sdc(&self.at.join(side), &self.at.join("app"), &args)
    }

    #[track_caller]
    pub(crate) fn export(&self, more: &[&str]) -> ExportResult {
        result(self.command("h", more).output().unwrap())
    }

    /// The export folder of a side and the project's hash records, by path; of a manifest its records in their own order, or
    /// with `last` the last one of each file.
    fn files(&self, side: &str, last: bool) -> BTreeMap<String, Vec<u8>> {
        let at = self.at.join(side);
        let whole = at.to_str().unwrap().replace('\\', "/");
        let records = self.root(side).join("_sdc/generated.json");
        let all = walkdir::WalkDir::new(self.out(side)).into_iter();
        let all = all.map(|e| e.unwrap().into_path());
        let all = all.chain(records.is_file().then_some(records));
        let read = |p: PathBuf| {
            let mut bytes = std::fs::read(&p).unwrap();
            let line = |l: &str| told_from(serde_json::from_str(l).unwrap(), &whole);
            if p.ends_with("_sdc/generated.json") {
                bytes = line(std::str::from_utf8(&bytes).unwrap())
                    .to_string()
                    .into();
            } else if p.ends_with("_sdc/manifest.jsonl") {
                let lines = std::str::from_utf8(&bytes).unwrap().lines().map(line);
                let mut lines: Vec<Value> = lines.collect();
                if last {
                    let by_file = lines.into_iter().map(|v| (v["output"].to_string(), v));
                    lines = by_file.collect::<BTreeMap<_, _>>().into_values().collect();
                }
                // The workers of a run append in any order.
                let mut all: Vec<_> = lines.iter().map(|v| format!("{v:#}")).collect();
                all.sort();
                bytes = all.join("\n").into();
            }
            let name = p.strip_prefix(&at).unwrap().to_string_lossy();
            (name.replace('\\', "/"), bytes)
        };
        all.filter(|p| p.is_file()).map(read).collect()
    }

    /// Both sides hold the same files with the same bytes.
    #[track_caller]
    pub(crate) fn same(&self) {
        self.same_files(false);
    }

    /// `last`: the sides may have recorded a file a different number of times.
    #[track_caller]
    pub(crate) fn same_files(&self, last: bool) {
        self.compare("h", last);
    }

    #[track_caller]
    fn compare(&self, side: &str, last: bool) {
        let (theirs, ours) = (self.files("w", last), self.files(side, last));
        let names = |f: &BTreeMap<String, Vec<u8>>| f.keys().cloned().collect::<Vec<_>>();
        assert_eq!(names(&ours), names(&theirs), "{side} against window");
        for (name, own) in &ours {
            if *own != theirs[name] {
                let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
                match name.ends_with(".dds") {
                    true => panic!("{name} differs"),
                    false => assert_eq!(text(own), text(&theirs[name]), "{name}"),
                }
            }
        }
    }

    /// The files an export made on a side, below its export folder and without Tessalith's own.
    pub(crate) fn made(&self, side: &str) -> BTreeSet<String> {
        let all = self.files(side, false).into_keys();
        let all = all.filter_map(|p| Some(p.strip_prefix("out/")?.to_string()));
        all.filter(|p| !p.contains("_sdc/")).collect()
    }

    /// Of paths in the command's export folder, those below it.
    pub(crate) fn below<'a>(&self, paths: impl Iterator<Item = &'a PathBuf>) -> BTreeSet<String> {
        let out = self.out("h");
        let below = |p: &PathBuf| {
            let p: PathBuf = p.components().collect();
            let p = p.strip_prefix(&out);
            p.unwrap().to_str().unwrap().replace('\\', "/")
        };
        paths.map(below).collect()
    }
}

/// The window's Export to its end, and the exit code the command has for it (PX34).
#[track_caller]
fn press(m: &mut AppModel) -> i32 {
    let open = m.undecided() > 0;
    support::export_through(m);
    let why = (&m.status_line, &m.dialog, m.review_gate());
    assert!(m.export.running.is_some(), "{why:?}");
    idle_long(m);
    assert!(m.export_finished() && m.export.error.is_none());
    let rows = &m.export.not_written;
    assert!(rows.is_empty(), "{rows:?}");
    let lost = m.export.files.iter().any(|f| f.state.is_failure());
    i32::from(open || lost || m.export.omissions.iter().any(|o| o.failure))
}

/// What the project's folder holds, with dates, without the hash records of an export.
fn inputs(root: &Path) -> BTreeMap<PathBuf, (std::time::SystemTime, Option<String>)> {
    let mut all = disk(root);
    all.retain(|p, (_, hash)| hash.is_some() && !p.starts_with(root.join("_sdc")));
    all
}

/// The project `open` makes, exported by the window and by the command: first `expect`, by name, then every byte. `asks`:
/// it has open questions. Beside that: a dry run before the export names the files it makes, a second export makes none
/// again, and neither the project nor the folder it once exported to changes.
#[track_caller]
fn same_files(open: impl FnOnce(&Path) -> AppModel, asks: bool, expect: &[&str]) -> Pair {
    let p = Pair::new(open);
    let (root, first) = (p.root("h"), p.at.join("made"));
    let (untouched, before) = (disk(&root), (inputs(&root), disk(&first)));

    let mut args = vec!["-o", "out"];
    let said = p.export(&[&args[..], &["--dry-run"]].concat());
    assert_eq!(said.questions.is_empty(), !asks, "{:#?}", said.questions);
    if asks {
        args.push("--accept-questions");
    }
    assert!(!p.out("h").exists() && disk(&root) == untouched);
    let mut m = window(&p.root("w"));
    // Before the first file: no folder of the one lies in the other's.
    assert!(!said.roots.is_empty() && said.roots.iter().all(|r| r.starts_with(p.out("h"))));
    assert!(
        m.output_root().starts_with(p.out("w")),
        "{:?}",
        m.output_root()
    );

    let code = press(&mut m);
    let r = p.export(&args);
    assert_eq!(r.exit_code, code, "{r:#?}");
    let made = p.made("h");
    for name in expect {
        assert!(made.contains(*name), "no {name} in {made:#?}");
    }
    p.same();

    let writes = |s: &OutputState| {
        matches!(
            s,
            OutputState::WillWrite { .. } | OutputState::DecidedByRun(_)
        )
    };
    let due = said.planned.iter().filter(|f| writes(&f.state));
    assert_eq!(p.below(due.map(|f| &f.output)), made, "the dry run");
    let of = |r: &ExportResult, states: &[FileState]| {
        let of = r.files.iter().filter(|f| states.contains(&f.state));
        p.below(of.map(|f| &f.path))
    };
    assert_eq!(of(&r, &[FileState::Written, FileState::Created]), made);

    let had = disk(&p.out("h"));
    let again = p.export(&args);
    assert_eq!(
        (again.exit_code, of(&again, &[FileState::Current])),
        (code, made)
    );
    let kept = |all: &BTreeMap<PathBuf, _>| {
        let mut all = all.clone();
        all.retain(|p, _| !p.iter().any(|part| part == "_sdc"));
        all
    };
    assert_eq!(kept(&disk(&p.out("h"))), kept(&had));
    assert_eq!((inputs(&root), disk(&first)), before, "a project changed");
    p
}

/// One of `CASES`. The CS PBR one has no scan, so its statics are set by hand.
fn case(kind: FileKind) -> impl FnOnce(&Path) -> AppModel {
    let c = CASES.into_iter().find(|c| c.kind == kind).unwrap();
    move |d| {
        let mut m = (c.open)(d);
        if kind == FileKind::CsPbr {
            m.set_cs_statics(c.set.unwrap(), Statics::Always);
        }
        m
    }
}

pub(crate) fn also(d: &Path) -> AppModel {
    let mut m = support::projects::also::project(d);
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_also_tick(AlsoTarget::Cm, true);
    m
}

/// One test for each project, so that they run beside each other: its name, the project, whether it asks, and its files.
macro_rules! same_files {
    ($($name:ident: $open:expr, $asks:literal, [$($file:literal),* $(,)?];)*) => {
        $(#[test]
        fn $name() {
            same_files($open, $asks, &[$($file),*]);
        })*
    };
}

// The projects of `support` without a case: `many_sets` has its sets in memory alone; `cs_opened_chosen` and
// `opened_unchosen` have the folder of `opened`, and `ready_project` that of `decided_sets`; `pbr_with_edited_json` is
// `a_project_exported_before` but for its export folder, which no copy takes along.
same_files! {
    textures: |d| support::textures_fixture(d, &["a/wall.png", "a/wall_n.png"], ""), false,
        ["textures/a/wall.dds", "textures/a/wall_n.dds"];
    a_flat_folder: |d| support::flat_fixture(d, &["wall.png", "wall_n.png"], ""), false,
        ["wall.dds", "wall_n.dds"];
    decided_sets: support::opened_chosen_decided, false,
        ["textures/g/a.dds", "textures/g/a_n.dds", "textures/g/u.dds", "textures/g/u_n.dds"];
    an_undecided_alpha: |d| support::project_with(d, &["a"], &["w"]), true,
        ["textures/g/a.dds", "textures/g/w_n.dds"];
    undecided_files: support::opened, true,
        ["textures/landscape/rock01.dds", "textures/landscape/rock01_rmaos.dds"];
    a_pbr_set_beside_undecided_files: case(FileKind::PgPatcher), true,
        ["textures/pbr/landscape/rock01.dds", "PBRNIFPatcher/textures.json"];
    undecided_types: support::auto_project, true,
        ["textures/teeth_n.dds"];
    a_plain_pbr_set: support::pbr_opened_plain, true,
        ["textures/pbr/landscape/rock01.dds", "PBRNIFPatcher/textures.json"];
    a_pbr_landscape_set: support::pbr_opened_chosen_decided, false,
        ["textures/pbr/landscape/rock01.dds", "textures/landscape/leaf.dds", "PBRNIFPatcher/textures.json"];
    a_project_exported_before: |d| support::pbr_clean_exported(d).0, false,
        ["textures/pbr/landscape/rock01.dds", "PBRNIFPatcher/textures.json"];
    sets_without_files: support::key_less_json_sets, true,
        ["textures/pbr/landscape/rock01.dds", "PBRNIFPatcher/textures.json"];
    pbr_sets_outside_textures_pbr: support::no_albedo_pair, false,
        ["textures/pbr/arch/wall.dds", "textures/pbr/arch/leaf_n.dds", "PBRNIFPatcher/textures.json"];
    a_project_inside_textures: |d| support::no_albedo_pair_at(d, "arch", &[]), false,
        ["textures/pbr/wall.dds", "textures/pbr/leaf_n.dds", "PBRNIFPatcher/arch.json"];
    a_packed_rmaos: |d| support::pbr_wall(d, 90, [200, 20, 255]), false,
        ["textures/pbr/test/wall_rmaos.dds", "PBRNIFPatcher/textures.json"];
    every_kind_of_slot: |d| support::full_rows(d, 3), true,
        ["textures/pbr/architecture/plain_p.dds", "PBRNIFPatcher/textures.json"];
    a_dds_file_encoded_again: |d| {
        let root = support::dds_pbr_sets(d, &["one", "two"]);
        let again = "[files.\"pbr/one/one.dds\"]\nreencode = true\n";
        std::fs::write(root.join("sdc.toml"), again).unwrap();
        support::opened_as_the_app(root, d.join("export"))
    }, false, ["textures/pbr/one/one.dds", "PBRNIFPatcher/textures.json"];
    cs_pbr_json: case(FileKind::CsPbr), true,
        ["PBRTextureSets/LandscapeRock01.json", "PBRMaterialObjects/SnowMaterialObject1P.json"];
    complex_material_json: case(FileKind::ComplexMaterial), false,
        ["m/iron_m.dds", "m/iron_m.json"];
    an_xpmf_profile: case(FileKind::Xpmf), true,
        ["SKSE/Plugins/XPMF/tessalith_rock01.json"];
    skin_json: case(FileKind::CsSkin), false,
        ["textures/x/h.dds", "textures/x/h.csskin.json"];
    a_hair_flow_map: case(FileKind::Hair), false,
        ["textures/hair/x_n.dds", "textures/hair/x_n.json"];
    a_packed_hair_flow: |d| support::projects::hair::project(d, true), false,
        ["textures/hair/x_n.dds", "textures/hair/x_n.json"];
    a_borrowed_copy: case(FileKind::Copy), true,
        ["textures/landscape/leaf_n.dds"];
    an_also_export: also, false,
        ["Mod PBR/textures/pbr/arm/steel.dds", "Mod PBR/PBRNIFPatcher/Mod.json", "Mod Vanilla/textures/arm/steel.dds"];
    // Named in the PBR folder alone: the same bytes are what counts in the two others.
    an_also_export_outside_textures_pbr: |d| {
        let mut m = support::no_albedo_pair(d);
        m.set_also_tick(AlsoTarget::Vanilla, true);
        m.set_also_tick(AlsoTarget::Cm, true);
        m
    }, false, ["textures PBR/textures/pbr/arch/leaf_n.dds", "textures PBR/PBRNIFPatcher/textures.json"];
    a_vanilla_xpmf_profile: |d| {
        use support::projects::xpmf::{opened_pbr_dir, PBR_ID};
        let mut m = opened_pbr_dir(d);
        let block = json!({"shelterFade": 40}).as_object().cloned();
        m.sets_doc.as_mut().unwrap().set_xpmf(PBR_ID, block);
        m.set_also_tick(AlsoTarget::Vanilla, true);
        m
    }, false, ["textures PBR/SKSE/Plugins/XPMF/tessalith_rock01.json", "textures Vanilla/SKSE/Plugins/XPMF/tessalith_rock01.json"];
    a_pbr_set_without_a_diffuse: |d| crate::pbr_folder::gate(d, ""), false,
        ["textures/pbr/arch/gate/Gate_n.dds", "textures/pbr/arch/gate/Gate_rmaos.dds"];
    typed_names_outside_textures_pbr: |d| {
        use crate::pbr_folder::GATE;
        const WALL: &str = "textures/b/wall";
        let parts = &["_n", "_roughness", "_ao"];
        let wall = &["", "_n", "_roughness", "_ao"];
        let mut m = crate::slot_links::cape_project(d, &[(GATE, parts, ""), (WALL, wall, "rename = \"rip\"")]);
        m.set_also_tick(AlsoTarget::Vanilla, true);
        m.set_also_tick(AlsoTarget::Cm, true);
        idle_long(&mut m);
        m.rename_set(GATE, "textures/arch/gate/Door").unwrap();
        m
    }, false, [
        "Mod PBR/textures/pbr/arch/gate/door_n.dds", "Mod PBR/textures/pbr/b/rip.dds",
        "Mod Vanilla/textures/arch/gate/door_n.dds", "Mod Vanilla/textures/b/rip.dds",
        "Mod CM/textures/arch/gate/door_m.dds", "Mod CM/textures/b/rip_m.dds",
    ];
    a_linked_slot: |d| {
        use crate::slot_follow::{eye, STEEL};
        let mut m = eye(d);
        let link = sdc_gui::model::bulk::MenuAction::SlotLink {
            set: STEEL.into(),
            n: 8,
            item: format!("{STEEL}_rmaos"),
        };
        assert_eq!(m.run_menu(link), None);
        m
    }, false, ["textures/pbr/armor/steel_rmaos.dds"];
}

/// The type of every texture waits in both copies right before each export, and the command says which ones it took. The
/// window saves them with its export. Catches a command that exports only what is saved, and one that saves.
#[test]
fn the_automatic_choices_wait_for_both() {
    let p = Pair::new(support::projects::also::project);
    let [w, h] = ["w", "h"].map(|side| p.root(side).join("sdc.toml"));
    let types = |toml: &Path| std::fs::read_to_string(toml).is_ok_and(|t| t.contains("subtype"));
    let mut m = window(&p.root("w"));
    assert!(
        m.needs_write() && !m.unsaved() && !types(&w),
        "the window's"
    );
    let choices = m.choices_made();
    assert!(choices.iter().filter(|c| c.field == "subtype").count() >= 5);
    press(&mut m);
    assert!(types(&w));
    let waiting = window(&p.root("h"));
    assert!(waiting.needs_write() && !types(&h), "the command's");
    assert_eq!(waiting.choices_made(), choices);
    let r = p.export(&["-o", "out"]);
    assert_eq!((r.exit_code, r.choices), (0, choices));
    assert!(!types(&h));
    assert!(p.made("h").contains("textures/clutter/cup.dds"));
    p.same();
}

/// Catches a command that exports nowhere, or into the project, without `-o`, and one that takes the export folder for the
/// Also location.
#[test]
fn the_saved_folder_counts_without_an_o() {
    let p = Pair::new(also);
    for side in ["w", "h"] {
        set_out(&p.root(side), &p.out(side), &p.out(side).join("also"));
    }
    press(&mut window(&p.root("w")));
    assert_eq!(p.export(&[]).exit_code, 0);
    assert!(p.made("h").contains("also/Mod PBR/PBRNIFPatcher/Mod.json"));
    p.same();
}

/// A project inside `textures` that was exported once, below another folder named so, and then a slot path with no file in the
/// game; the one there is lies above the export folder. Both ask about it in the same words. Catches a command that takes the
/// folders above its `-o` for a place of the game.
#[test]
fn a_file_above_the_export_folder_answers_neither() {
    use crate::slot_follow::{no_file_rows, store_scan, WRONG};
    let p = Pair::new_in("textures", |d| {
        let root = d.join("textures/armor");
        std::fs::create_dir_all(&root).unwrap();
        let parts = &["_n", "_roughness", "_ao"];
        crate::slot_links::cape_project(&root, &[("steel", parts, "")])
    });
    press(&mut window(&p.root("w")));
    assert_eq!(p.export(&["-o", "out"]).exit_code, 0);
    assert!(p.made("h").contains("textures/pbr/steel_rmaos.dds"));
    p.same();

    let above = p.at.parent().unwrap().join(WRONG.replace('\\', "/"));
    std::fs::create_dir_all(above.parent().unwrap()).unwrap();
    std::fs::write(above, b"no mod's").unwrap();
    for side in ["w", "h"] {
        let toml = p.root(side).join("sdc-project.toml");
        let text = std::fs::read_to_string(&toml).unwrap();
        let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
        let sets = doc["sets"].as_array_of_tables_mut().unwrap();
        sets.get_mut(0).unwrap()["slot8"] = toml_edit::value(WRONG);
        std::fs::write(toml, doc.to_string()).unwrap();
    }
    // Where the command looks for a scan.
    let scans = p.at.join("app/local/sdc");
    std::fs::create_dir_all(&scans).unwrap();
    let mut m = window(&p.root("w"));
    store_scan(&mut m, &scans, true, &[]);
    let asked = no_file_rows(&m);
    assert_eq!(asked.len(), 1);
    let r = p.export(&["-o", "out"]);
    let theirs: Vec<_> = r.questions.iter().map(|q| q.text.clone()).collect();
    assert_eq!((r.exit_code, theirs), (1, asked));
}

/// Records of an older encode version, the same ones on both sides: both exports keep those files. Then **Re-encode every
/// output** of the window, which has no switch for the older ones alone, and `--ev` give the same files again, every one with
/// a record of today. Catches an `--ev` that leaves one out or encodes it another way.
#[test]
fn outputs_of_an_older_version() {
    let p = Pair::new(also);
    press(&mut window(&p.root("w")));
    assert_eq!(p.export(&["-o", "out"]).exit_code, 0);
    let first = p.made("h");
    let old = |side: &str| {
        let out = p.out(side);
        let below = |f: PathBuf| f.strip_prefix(&out).unwrap().to_path_buf();
        older(&out).into_iter().map(below).collect::<BTreeSet<_>>()
    };
    for side in ["w", "h"] {
        age(&p.out(side), |f| !f.ends_with("steel_rmaos.dds"));
    }
    let aged = old("h");
    assert!(aged.len() > 5 && aged == old("w"), "guard: {aged:?}");

    press(&mut window(&p.root("w")));
    let r = p.export(&["-o", "out"]);
    let RunTotals::Also(totals) = &r.run else {
        panic!("{:?}", r.run);
    };
    let kept = totals.phases.iter().map(|(_, s)| s.kept_older_encode);
    assert_eq!((r.exit_code, kept.sum::<u32>()), (0, aged.len() as u32));
    assert_eq!((old("h"), old("w")), (aged.clone(), aged));
    p.same();

    let lines = records(&p.out("h")).len();
    let mut m = window(&p.root("w"));
    m.reencode_all = true;
    press(&mut m);
    assert_eq!(p.export(&["-o", "out", "--ev"]).exit_code, 0);
    assert!(records(&p.out("h")).len() > lines, "guard: it encoded");
    assert_eq!((old("h"), old("w")), ([].into(), [].into()));
    assert_eq!(p.made("h"), first);
    // The window's tick also encodes the one file that was not old.
    p.same_files(true);
}

/// Waits until the program held at `<folder>/reached` is there.
#[track_caller]
pub(crate) fn reached(folder: &Path) {
    let since = Instant::now();
    while !folder.join("reached").exists() {
        assert!(since.elapsed() < Duration::from_secs(120), "never reached");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A window has the project open with an edit nobody saved. The command exports what is on the disk; then both export the same
/// changed texture at once, into one folder. Catches a command that waits for the window, takes its edit, or leaves half a
/// file; and a window that takes the command's files for someone else's once it has read the project again.
#[test]
fn a_window_beside_it() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let (app, hooks) = (at.join("app"), at.join("hooks"));
    std::fs::create_dir(&hooks).unwrap();
    let root = saved(support::projects::also::project(&at));
    let out = at.join("out");
    let json = out.join("PBRNIFPatcher/Mod.json");
    let level = |json: &Path| {
        let doc: Value = serde_json::from_slice(&std::fs::read(json).unwrap()).unwrap();
        doc["entries"][0]["specular_level"].clone()
    };
    let mut m = window(&root);
    m.set_json_value(
        "textures/pbr/arm/steel",
        "specular_level",
        Some(json!(0.07)),
    );
    idle_long(&mut m);
    let args = ["export", root.to_str().unwrap(), "--json"];
    let r = result(sdc(&at, &app, &args).output().unwrap());
    assert_eq!((r.exit_code, &r.changed_on_disk), (0, &vec![]), "{r:#?}");
    assert_ne!(level(&json), 0.07);
    assert!(m.unsaved(), "guard: the edit still waits");

    support::flat_png(&root.join("textures/clutter"), "cup.png", [10, 200, 30]);
    m.replan();
    idle_long(&mut m);
    let mut held = sdc(&at, &app, &args);
    held.env("SDC_TEST_HOLD", format!("convert:{}", hooks.display()));
    let mut held = Started::new(&mut held);
    reached(&hooks);
    support::export_through(&mut m);
    assert!(m.export.running.is_some(), "{}", m.status_line);
    std::fs::write(hooks.join("go"), "").unwrap();
    let r = result(held.ended());
    idle_long(&mut m);
    assert!(m.export_finished() && r.run != RunTotals::None, "{r:#?}");
    assert_eq!(r.changed_on_disk, [root.join("sdc-project.toml")]);
    assert!([Value::Null, json!(0.07)].contains(&level(&json)));

    // What an export with nobody beside it makes of the same project.
    let alone = at.join("alone");
    let o = [&args[..], &["-o", alone.to_str().unwrap()]].concat();
    assert_eq!(result(sdc(&at, &app, &o).output().unwrap()).exit_code, 0);
    let dds = |out: &Path| {
        let all = disk(out).into_iter();
        let all = all.filter(|(p, _)| p.extension().is_some_and(|e| e == "dds"));
        let all = all.map(|(p, (_, hash))| (p.strip_prefix(out).unwrap().to_path_buf(), hash));
        all.collect::<BTreeMap<_, _>>()
    };
    assert_eq!(dds(&out).len(), 5);
    assert_eq!(dds(&out), dds(&alone));

    m.save().unwrap();
    m.reload_documents();
    idle_long(&mut m);
    assert_eq!(press(&mut m), 0);
    assert_eq!(level(&json), 0.07);
}

/// Ctrl+Break, because Windows sends a Ctrl+C to no single group of processes; `sdc` takes both. Catches a cancel that ends
/// `sdc` alone, one that is lost, and one that ends well.
#[test]
fn a_cancelled_export_ends_with_1() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let (app, hooks) = (at.join("app"), at.join("hooks"));
    std::fs::create_dir(&hooks).unwrap();
    let root = saved(support::projects::also::project(&at));
    let args = ["export", root.to_str().unwrap()];
    let mut c = sdc(&at, &app, &args);
    c.env("SDC_TEST_HOLD", format!("convert:{}", hooks.display()));
    let mut held = Started::new(&mut c);
    reached(&hooks);
    held.ctrl_break();
    let (code, out, err) = ended(held.ended());
    assert_eq!((code, &*out), (1, ""), "{err}");
    assert!(err.contains("sdc: The export was cancelled"), "{err}");
    assert!(!at.join("out/textures").exists());
    let (code, _, err) = ended(sdc(&at, &app, &args).output().unwrap());
    assert_eq!(code, 0, "{err}");
}

/// The staged `tessalith.exe` with other texts in its version resource: an older release, and this one from before it could
/// run a command. Catches a check that is made on neither or that starts the program to ask it.
#[test]
fn an_older_tessalith_is_refused() {
    let wide = |s: &str| {
        s.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    };
    let find = |all: &[u8], what: &[u8]| all.windows(what.len()).position(|w| w == what);
    const VERSION: &str = env!("CARGO_PKG_VERSION");
    let staged = support::exes::stage_exes();
    let exe = std::fs::read(staged.join("tessalith.exe")).unwrap();
    let old = VERSION.replace(|c: char| c.is_ascii_digit(), "0");
    let needs = "sdc runs this command with the tessalith.exe in its own folder, and both must come from the same release";
    for (key, from, to, says) in [
        (
            "ProductVersion",
            VERSION,
            &*old,
            format!("is version {old}, and this sdc.exe is {VERSION}"),
        ),
        (
            "TessalithHeadless",
            "TessalithHeadless",
            "TessalithWindowed",
            "can't run a command without a window".into(),
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        let root = saved(support::projects::also::project(&at));
        let bin = at.join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::copy(staged.join("sdc.exe"), bin.join("sdc.exe")).unwrap();
        let mut patched = exe.clone();
        let near = find(&patched, &wide(key)).expect("the resource");
        let near = near + find(&patched[near..], &wide(from)).unwrap();
        patched[near..near + 2 * to.len()].copy_from_slice(&wide(to));
        std::fs::write(bin.join("tessalith.exe"), patched).unwrap();
        let before = disk(&at);
        let args = ["export", root.to_str().unwrap()];
        let o = command(&bin.join("sdc.exe"), &at, &at.join("app"), &args).output();
        let said = format!(
            "sdc: {} {says}. {needs}\n",
            bin.join("tessalith.exe").display()
        );
        assert_eq!(ended(o.unwrap()), (2, String::new(), said));
        assert_eq!(disk(&at), before);
    }
}

/// The example of CLI-Reference, done as it stands there: its images, its two files and its commands, with what the page says
/// they print. `C:\Work` is a temp folder here.
#[test]
fn the_guides_example_runs() {
    const WORK: &str = r"C:\Work";
    let page = include_str!("../../../docs/wiki/CLI-Reference.md").replace('\r', "");
    let head = "\n### Example: export a PBR set with its PGPatcher JSON\n";
    let section = page.split_once(head).expect("the example").1;
    let section = section.split("\n### ").next().unwrap();
    let section = section.split("\n## ").next().unwrap();
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let here = |text: &str| text.replace(WORK, at.to_str().unwrap());
    let (mut exports, mut printed, mut images) = (0, None, 0);
    for block in section.split("```").skip(1).step_by(2) {
        let (kind, body) = block.split_once('\n').unwrap();
        // The steps are a list, which indents its blocks.
        let lines = body.lines().map(|l| l.strip_prefix("   ").unwrap_or(l));
        let body = &lines.map(|l| format!("{l}\n")).collect::<String>();
        match kind {
            "text" if images == 0 => {
                for line in body.lines() {
                    let file = PathBuf::from(here(line));
                    match line.strip_suffix(".png").unwrap() {
                        l if l.ends_with("_n") => support::flat(&file),
                        l if l.ends_with("_rmaos") => {
                            let name = file.file_name().unwrap().to_str().unwrap();
                            support::flat_png(file.parent().unwrap(), name, [200, 20, 255]);
                        }
                        _ => support::colour(&file, 90),
                    }
                    images += 1;
                }
            }
            "text" => {
                let printed: String = printed.take().expect("a command before it");
                assert_eq!(
                    printed.trim_end(),
                    body.trim_end(),
                    "the page is on the right"
                );
            }
            "toml" => {
                let name = body.lines().next().unwrap().strip_prefix("# ").unwrap();
                std::fs::write(here(name), here(body)).unwrap();
            }
            "powershell" => {
                for line in body
                    .lines()
                    .filter(|l| !l.is_empty() && *l != format!("cd {WORK}"))
                {
                    let words: Vec<&str> = line.split(' ').collect();
                    assert_eq!(words[0], "sdc", "{line}");
                    let o = sdc(&at, &at.join("app"), &words[1..]).output().unwrap();
                    let (code, out, err) = ended(o);
                    assert_eq!(code, 0, "{line}: {err}");
                    if words[1] == "presets" {
                        serde_json::from_str::<Value>(&out).unwrap();
                        continue;
                    }
                    exports += 1;
                    printed = Some(err.replace(at.to_str().unwrap(), WORK));
                }
            }
            other => panic!("{other}"),
        }
    }
    assert!(printed.is_none(), "the page shows what the last one prints");
    assert_eq!((images, exports), (3, 2));
    assert!(at.join("OakBeam-out/PBRNIFPatcher/OakBeam.json").is_file());
}

#[test]
fn validate_checks_every_output_and_exits_4_on_a_bad_one() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("Mod/checker.png"), 42);
    let run = |args: &[&str]| {
        let args = [&["export", "Mod", "-o", "out", "--json"][..], args].concat();
        result(
            sdc(&at, &at.join("app"), &args)
                .env("SDC_TEST_FAIL_VALIDATION", "checker")
                .output()
                .unwrap(),
        )
    };
    let first = run(&[]);
    assert_eq!(first.exit_code, 0, "{first:?}");
    assert!(!first.validated);
    support::colour(&at.join("Mod/other.png"), 71);
    for checked in [1, 0] {
        let r = run(&["--validate"]);
        assert_eq!(r.exit_code, 4, "{r:?}");
        assert!(r.validated);
        let RunTotals::Plain { summary, .. } = r.run else {
            panic!()
        };
        let s = engine::api::BatchSummary::from(summary);
        assert_eq!(
            (
                s.converted,
                s.checked,
                s.checked_failed,
                s.validation_failed
            ),
            (1, checked, checked, 1 - checked)
        );
    }
}

#[test]
fn property_limits_ev() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let out = at.join("out");
    support::colour(&at.join("Mod/a.png"), 42);
    support::colour(&at.join("Mod/b.png"), 71);
    std::fs::write(
        at.join("Mod/sdc.toml"),
        r#"[files."a.png"]
format = "bc1"
[files."b.png"]
format = "bc7"
"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        let args = [&["export", "Mod", "-o", "out", "--json"][..], args].concat();
        let r = result(sdc(&at, &at.join("app"), &args).output().unwrap());
        assert_eq!(r.exit_code, 0, "{r:?}");
    };
    run(&[]);
    age(&out, |_| true);
    assert_eq!(older(&out).len(), 2);
    run(&["--ev", "--property", "bc7"]);
    assert_eq!(older(&out), BTreeSet::from([out.join("a.dds")]));
}

/// The command-line programs see the same sources, project and user settings.
#[track_caller]
fn compare_dds(at: &Path, flags: &[&str]) -> ExportResult {
    let app = at.join("app");
    let run = |args: &[&str]| sdc(at, &app, args).args(flags).output().unwrap();
    let (code, _, err) = ended(run(&[
        "convert",
        "Mod",
        "--recursive",
        "--accept-suggestions",
        "high",
        "-o",
        "converted",
    ]));
    assert_eq!(code, 0, "convert {flags:?}: {err}");
    let output = run(&["export", "Mod", "-o", "out", "--json", "--accept-questions"]);
    let r = result(output);
    assert_eq!(r.exit_code, 0, "export {flags:?}: {r:?}");
    let dds = |folder: &str| {
        let root = at.join(folder);
        walkdir::WalkDir::new(&root)
            .into_iter()
            .map(Result::unwrap)
            .filter(|e| e.path().extension().is_some_and(|x| x == "dds"))
            .map(|e| {
                (
                    e.path().strip_prefix(&root).unwrap().to_owned(),
                    std::fs::read(e.path()).unwrap(),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    let (expected, mut actual) = (dds("converted"), dds("out"));
    if flags.contains(&"set:wall.shader=pbr") {
        // Note RL: only export writes the PGPatcher files. Its match names the path below textures/pbr.
        let json = r
            .files
            .iter()
            .find(|f| f.kind == FileKind::PgPatcher)
            .unwrap();
        let record: Value = serde_json::from_slice(&std::fs::read(&json.path).unwrap()).unwrap();
        assert_eq!(record["entries"][0]["match1"], r"a\wall.dds");
        actual = actual
            .into_iter()
            .map(|(path, bytes)| {
                let file = path.strip_prefix("textures/pbr").unwrap();
                (Path::new("textures").join(file), bytes)
            })
            .collect();
    }
    assert!(!expected.is_empty(), "{flags:?}");
    assert_eq!(
        expected.keys().collect::<Vec<_>>(),
        actual.keys().collect::<Vec<_>>(),
        "{flags:?}"
    );
    for (path, bytes) in expected {
        assert!(actual[&path] == bytes, "{flags:?}: {path:?}");
    }
    r
}

#[test]
fn the_flags_give_converts_bytes() {
    for flags in [
        &["--target", "vanilla"][..],
        &[],
        &["--preset", "cs-compact"],
        &["--preset", "custom.toml"],
        &["--set", "encoder.effort=fast"],
        &["--set", "subtype:normal.mips.levels=none"],
        &["--set", "file:**/steel.png.format=bc1"],
    ] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        let root = at.join("Mod");
        support::colour(&root.join("textures/a/steel.png"), 91);
        support::flat(&root.join("textures/a/steel_n.png"));
        if flags.contains(&"custom.toml") {
            std::fs::write(
                at.join("custom.toml"),
                "schema_version = 1\nid = 'local'\nversion = '1.0.0'\nbase = 'cs-compact'\n",
            )
            .unwrap();
        }
        if flags.contains(&"file:**/steel.png.format=bc1") {
            std::fs::write(
                root.join("sdc.toml"),
                "[files.'textures/a/steel.png']\nformat = 'bc7'\n",
            )
            .unwrap();
        }
        let before = disk(&root);
        compare_dds(&at, flags);
        assert_eq!(disk(&root), before);
    }
}

#[test]
fn scope_and_preset_precedence_match_convert() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for name in ["wall", "floor"] {
        support::colour(&at.join(format!("Mod/textures/a/{name}.png")), 102);
    }
    let config = at.join("app/roaming/sdc/config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(config, "target='vanilla'\npreset='vanilla-compact'\n").unwrap();
    std::fs::write(
        at.join("Mod/sdc.toml"),
        "target='cs'\npreset='cs-compact'\n",
    )
    .unwrap();
    compare_dds(
        &at,
        &[
            "--preset",
            "vanilla-quality",
            "--set",
            "file:**/wall.png.alpha.threshold=47",
            "--set",
            "subtype:diffuse.alpha.threshold=46",
            "--set",
            "alpha.threshold=45",
            "--set",
            "alpha.threshold=44",
            "--set",
            "subtype:normal.alpha.threshold=99",
            "--set",
            "subtype=diffuse",
            "--set",
            "file:**/*.png.mips.bake_clamp=0.3",
            "--set",
            "file:**/floor.png.mips.bake_clamp=0.4",
        ],
    );
    let files = records(&at.join("out"));
    assert_eq!(files.len(), 2);
    for (_, v, file) in files {
        let profile = &v["profile"];
        let wall = file.ends_with("wall.dds");
        assert_eq!(profile["target"], "cs");
        assert_eq!(v["preset"]["id"], "vanilla-quality");
        assert_eq!(profile["alpha"]["threshold"], if wall { 47 } else { 46 });
        let clamp = profile["mips"]["bake_clamp"].as_f64().unwrap();
        assert!((clamp - if wall { 0.3 } else { 0.4 }).abs() < 0.00001);
    }
}

#[test]
fn a_set_keeps_the_engines_normal_and_reports_its_choice() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("Mod/textures/a/wall.png"), 91);
    support::flat(&at.join("Mod/textures/a/wall_n.png"));
    let r = compare_dds(
        &at,
        &[
            "--set",
            "set:wall.shader=pbr",
            "--set",
            "file:**/wall.png.subtype=pbr_albedo",
            "--set",
            "subtype:normal.mips.levels=none",
        ],
    );
    let chosen: Vec<_> = r.choices.iter().filter(|c| c.field == "subtype").collect();
    assert_eq!(chosen.len(), 1, "{chosen:?}");
    assert!(chosen[0].key.ends_with("wall_n.png"));
    assert_eq!(chosen[0].value, Some(json!("normal")));
}

#[test]
fn reencoding_dds_and_packing_hair_match_convert() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("src/textures/a/wall.png"), 91);
    let o = sdc(
        &at,
        &at.join("app"),
        &[
            "convert",
            "src",
            "--recursive",
            "--target",
            "vanilla",
            "--set",
            "subtype=diffuse",
            "-o",
            "source",
        ],
    )
    .output()
    .unwrap();
    assert!(o.status.success(), "{o:?}");
    std::fs::create_dir_all(at.join("Mod/textures/a")).unwrap();
    std::fs::copy(
        at.join("source/textures/a/wall.dds"),
        at.join("Mod/textures/a/wall.dds"),
    )
    .unwrap();
    compare_dds(
        &at,
        &[
            "--target",
            "vanilla",
            "--set",
            "subtype=diffuse",
            "--set",
            "reencode=true",
        ],
    );

    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = at.join("Mod/textures/a");
    support::flat(&root.join("x_n.png"));
    image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgb([255u8, 128 + x as u8, 0]))
        .save(root.join("x_flow.png"))
        .unwrap();
    compare_dds(&at, &["--set", "file:**/x_flow.png.helper.role=hairflow"]);
    assert!(at.join("out/textures/a/x_n.dds").exists());
    assert!(!at.join("out/textures/a/x_flow.dds").exists());
}

#[test]
fn also_matches_convert_and_a_loose_pbr_set_only_adds_its_records() {
    for also in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        let root = at.join("Mod");
        for (file, rgb) in [
            ("pbr/arm/steel", [200, 200, 200]),
            ("pbr/arm/steel_n", [128, 128, 255]),
            ("pbr/arm/steel_rmaos", [128, 255, 200]),
            ("clutter/cup", [90, 120, 150]),
            ("clutter/cup_n", [128, 128, 255]),
        ] {
            support::projects::also::png(
                &root.join(format!("textures/{file}.png")),
                [rgb[0], rgb[1], rgb[2], 255],
            );
        }
        if also {
            std::fs::write(root.join("sdc.toml"), "[export]\nalso=['vanilla','cm']\n").unwrap();
        }
        let before = disk(&root);
        let flags = ["--set", "encoder.effort=fast"];
        let r = compare_dds(&at, if also { &flags } else { &[] });
        assert!(r.files.iter().any(|f| f.kind == FileKind::PgPatcher));
        let added: BTreeSet<_> = disk(&root)
            .into_keys()
            .filter(|f| !before.contains_key(f))
            .collect();
        assert_eq!(
            added,
            BTreeSet::from([
                root.join("_sdc"),
                root.join("_sdc/generated.json"),
                root.join("_sdc/generated.lock")
            ])
        );
    }
}

#[test]
fn a_flag_changes_no_project_file() {
    let p = Pair::new(support::projects::also::project);
    let app = p.at.join("app");
    std::fs::create_dir_all(app.join("roaming/sdc")).unwrap();
    std::fs::write(
        app.join("roaming/sdc/gui.toml"),
        "validate_exports = true\n",
    )
    .unwrap();
    let root = p.root("h");
    let before = || {
        let files = ["sdc.toml", "sdc-project.toml"].map(|k| std::fs::read(root.join(k)).unwrap());
        (files, disk(&app))
    };
    let keep = before();
    let flags = [
        "-o",
        "out",
        "--target",
        "cs",
        "--preset",
        "cs-compact",
        "--set",
        "set:cup.shader=default",
        "--set",
        "encoder.effort=fast",
    ];
    let dry = p.export(&[&flags[..], &["--dry-run"]].concat());
    assert_eq!(dry.exit_code, 0, "{dry:?}");
    assert_eq!(before(), keep);
    let hooks = p.at.join("hold");
    std::fs::create_dir(&hooks).unwrap();
    let mut c = p.command("h", &flags);
    c.env("SDC_TEST_HOLD", format!("convert:{}", hooks.display()));
    let mut held = Started::new(&mut c);
    reached(&hooks);
    held.ctrl_break();
    assert_eq!(result(held.ended()).exit_code, 1);
    assert_eq!(before(), keep);
    let r = p.export(&flags);
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert!(r.validated);
    assert_eq!(before(), keep);
}

#[test]
fn preset_answers_a_preset_that_is_not_loaded() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let toml = at.join("Mod/sdc.toml");
    support::colour(&at.join("Mod/wall.png"), 81);
    std::fs::write(&toml, "preset = 'gone'\n").unwrap();
    let run = |args: &[&str]| {
        result(
            sdc(
                &at,
                &at.join("app"),
                &["export", "Mod", "-o", "out", "--json"],
            )
            .args(args)
            .output()
            .unwrap(),
        )
    };
    assert_eq!(run(&[]).exit_code, 2);
    let r = run(&["--preset", "cs-compact"]);
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert_eq!(records(&at.join("out"))[0].1["profile"]["format"], "bc1");
    assert_eq!(std::fs::read_to_string(toml).unwrap(), "preset = 'gone'\n");
}

#[test]
fn an_unknown_set_id_exits_2() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("Mod/wall.png"), 81);
    let before = disk(&at);
    for more in [&[][..], &["--dry-run"]] {
        let r = result(
            sdc(
                &at,
                &at.join("app"),
                &[
                    "export",
                    "Mod",
                    "-o",
                    "out",
                    "--json",
                    "--set",
                    "set:nothing/here.shader=hair",
                ],
            )
            .args(more)
            .output()
            .unwrap(),
        );
        assert_eq!(r.exit_code, 2, "{r:?}");
        assert!(r.message.unwrap().contains("nothing/here"));
        assert_eq!(disk(&at), before);
    }
}

#[test]
fn the_summary_keeps_the_words_of_the_flags_and_names_a_missed_glob() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("Mod/wall.png"), 81);
    let args = [
        "--target",
        "cs",
        "--preset",
        "cs-compact",
        "--set",
        "file:**/lost.png.format=bc1",
        "--ev",
        "--property",
        "Mips,bc7",
    ];
    let run = |verb| {
        let mut cmd = sdc(&at, &at.join("app"), &[verb, "Mod", "-o", "out"]);
        cmd.args(args);
        cmd
    };
    let (_, _, convert) = ended(
        run("convert")
            .args(["--recursive", "--accept-suggestions", "high", "--dry-run"])
            .output()
            .unwrap(),
    );
    let warning = convert
        .lines()
        .find(|s| s.contains("matches no input file"))
        .unwrap();
    let (code, _, text) = ended(run("export").output().unwrap());
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(warning), "{text}");
    let line = text
        .lines()
        .find(|s| s.starts_with("Settings of this run: "))
        .unwrap();
    let r = result(run("export").arg("--json").output().unwrap());
    let settings = serde_json::to_value(r).unwrap()["settings"].clone();
    for flag in [
        "--target cs",
        "--preset cs-compact",
        "--set file:**/lost.png.format=bc1",
        "--ev",
        "--property Mips,bc7",
    ] {
        assert!(line.contains(flag), "{line}");
        assert!(
            settings.as_array().unwrap().contains(&json!(flag)),
            "{settings}"
        );
    }
}

#[test]
fn the_flags_equal_the_saved_project() {
    for case in ["skin_json", "pbr", "short", "vanilla", "also", "skin"] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        let root = at.join("Mod");
        let mut toml = String::new();
        let mut sets = String::new();
        let (flag, value, saved) = match case {
            "pbr" => {
                support::colour(&root.join("textures/a/steel.png"), 91);
                support::flat(&root.join("textures/a/steel_n.png"));
                support::colour(&root.join("textures/a/steel_rmaos.png"), 103);
                toml.push_str("[files.'textures/a/steel.png']\nsubtype='pbr_albedo'\n[files.'textures/a/steel_n.png']\nsubtype='pbr_normal'\n");
                sets.push_str("[[sets]]\nid='textures/a/steel'\nshader='pbr'\n");
                (
                    "--set",
                    "set:textures/a/steel.shader=default",
                    sets.replace("'pbr'", "'default'"),
                )
            }
            "short" => {
                for folder in ["armor", "weapons"] {
                    support::colour(&root.join(format!("{folder}/iron.png")), 92);
                    support::colour(&root.join(format!("{folder}/iron_m.png")), 137);
                    writeln!(toml, "[files.'{folder}/iron_m.png']\nsubtype='envmask'").unwrap();
                    writeln!(sets, "[[sets]]\nid='{folder}/iron'\nshader='default'").unwrap();
                    if folder == "armor" {
                        sets.push_str("[sets.cm]\nexport=true\n");
                    }
                }
                (
                    "--set",
                    "set:iron.shader=complex_material",
                    sets.replace("'default'", "'complex_material'"),
                )
            }
            "skin" | "skin_json" => {
                toml.push_str("[files.'textures/a/body_n.png']\nsubtype='pbr_normal'\n");
                // With a diffuse, the RFAOS identifies the wet and detail maps as skin maps too.
                if case == "skin_json" {
                    support::colour(&root.join("textures/a/body.png"), 79);
                    support::colour(&root.join("textures/a/body_rfaos.png"), 119);
                }
                for name in ["body_n", "body_wet", "body_detail_n"] {
                    support::colour(&root.join(format!("textures/a/{name}.png")), 92);
                }
                (
                    "--set",
                    "set:body.shader=advanced_skin",
                    "[[sets]]\nid='textures/a/body'\nshader='advanced_skin'\n".to_string(),
                )
            }
            "vanilla" => {
                support::colour(&root.join("m/iron.png"), 94);
                support::colour(&root.join("m/iron_m.png"), 128);
                support::colour(&root.join("landscape/rock.png"), 100);
                toml.push_str("[files.'m/iron_m.png']\nsubtype='complex_material'\n");
                sets.push_str("[[sets]]\nid='m/iron'\nshader='complex_material'\n[sets.cm]\nexport=true\n[[sets]]\nid='landscape/rock'\n[sets.xpmf]\neditorIds=['MatoA']\nshelterFade=40\n");
                ("--target", "vanilla", sets.clone())
            }
            _ => {
                support::colour(&root.join("wall.png"), 90);
                toml.push_str("[export]\nalso=['vanilla']\n");
                ("--target", "vanilla", sets.clone())
            }
        };
        let run = |to, flags: &[&str]| {
            result(
                sdc(
                    &at,
                    &at.join("app"),
                    &["export", "Mod", "--json", "-o", to, "--accept-questions"],
                )
                .args(flags)
                .output()
                .unwrap(),
            )
        };
        std::fs::write(root.join("sdc-project.toml"), sets).unwrap();
        std::fs::write(root.join("sdc.toml"), &toml).unwrap();
        let flagged = run("flagged", &[flag, value]);
        if flag == "--target" {
            toml.insert_str(0, "target='vanilla'\n");
        }
        std::fs::write(root.join("sdc-project.toml"), saved).unwrap();
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
        let plain = run("saved", &[]);
        assert_eq!(
            (flagged.exit_code, &flagged.message),
            (plain.exit_code, &plain.message),
            "{case}: {flagged:?} {plain:?}"
        );
        if case == "also" {
            assert_ne!(plain.exit_code, 0);
            assert!(!at.join("flagged").exists() && !at.join("saved").exists());
            continue;
        }
        assert_eq!(plain.exit_code, 0, "{case}: {plain:?}");
        let files = |name: &str| {
            let out = at.join(name);
            disk(&out)
                .into_iter()
                .filter_map(|(p, (_, hash))| {
                    hash?;
                    let rel = p.strip_prefix(&out).unwrap();
                    (!rel.starts_with("_sdc")).then(|| rel.to_owned())
                })
                .collect::<BTreeSet<_>>()
        };
        let expected = files("saved");
        assert!(!expected.is_empty());
        assert_eq!(files("flagged"), expected, "{case}");
        for path in &expected {
            let bytes = |side: &str| std::fs::read(at.join(side).join(path)).unwrap();
            assert!(bytes("flagged") == bytes("saved"), "{case}: {path:?}");
        }
        let has = |kind| plain.files.iter().any(|f| f.kind == kind);
        match case {
            "pbr" => assert!(has(FileKind::PgPatcher), "{plain:?}"),
            "vanilla" => assert!(
                has(FileKind::ComplexMaterial) && has(FileKind::Xpmf),
                "{plain:?}"
            ),
            "skin_json" => assert!(has(FileKind::CsSkin), "no skin JSON"),
            "skin" => {
                for name in ["body_wet.dds", "body_detail_n.dds"] {
                    assert!(
                        plain.files.iter().any(|f| f.path.ends_with(name)
                            && f.set.as_deref() == Some("textures/a/body")),
                        "{plain:?}"
                    );
                }
            }
            _ => assert!(has(FileKind::ComplexMaterial) && expected.len() == 5),
        }
    }
}

#[test]
fn a_dry_run_names_missed_globs_even_with_also() {
    let p = Pair::new(support::projects::also::project);
    for also in [true, false] {
        if !also {
            std::fs::write(p.root("h").join("sdc.toml"), "").unwrap();
        }
        let r = p.export(&[
            "--dry-run",
            "-o",
            "out",
            "--set",
            "file:**/lost.png.format=bc1",
        ]);
        assert_eq!(r.exit_code, 0, "{r:?}");
        assert!(
            r.notes
                .iter()
                .any(|n| n.contains("file:**/lost.png") && n.contains("matches no input file")),
            "{:?}",
            r.notes
        );
    }
}

#[test]
fn preset_alone_keeps_the_engines_normal() {
    for extra in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        let root = at.join("Mod");
        support::colour(&root.join("textures/a/wall.png"), 83);
        image::ImageBuffer::from_fn(64, 64, |x, y| {
            image::Rgba([128u8, 128, 255, ((x + y) * 2) as u8])
        })
        .save(root.join("textures/a/wall_n.png"))
        .unwrap();
        std::fs::write(
            root.join("sdc.toml"),
            "[files.'textures/a/wall.png']\nsubtype='pbr_albedo'\n",
        )
        .unwrap();
        let run = |verb, out, flags: &[&str]| {
            sdc(&at, &at.join("app"), &[verb, "Mod", "-o", out])
                .args(flags)
                .output()
                .unwrap()
        };
        let window = run(
            "export",
            "plain",
            &[
                "--jobs",
                "2",
                "--mem-budget",
                "512M",
                "--ev",
                "--validate",
                "--json",
            ],
        );
        let r = result(window);
        assert!(
            r.choices
                .iter()
                .any(|c| c.value == Some(json!("pbr_normal"))),
            "{r:?}"
        );
        let mut args = vec!["--preset", "cs-compact"];
        if extra {
            args.extend(["--set", "encoder.effort=default"]);
        }
        let conv = run(
            "convert",
            "conv",
            &[&args[..], &["--recursive", "--accept-suggestions", "high"]].concat(),
        );
        assert!(conv.status.success(), "{conv:?}");
        let r = result(run("export", "out", &[&args[..], &["--json"]].concat()));
        assert_eq!(r.exit_code, 0, "{r:?}");
        let normal = |folder: &str| {
            let (_, _, file) = records(&at.join(folder))
                .into_iter()
                .find(|(_, _, p)| p.ends_with("wall_n.dds"))
                .unwrap();
            std::fs::read(file).unwrap()
        };
        assert!(
            normal("conv") == normal("out"),
            "normal bytes differ, {args:?}"
        );
        assert!(
            r.choices.iter().any(|c| c.value == Some(json!("normal"))),
            "{r:?}"
        );
    }
}

#[test]
fn target_alone_keeps_the_engines_refusal() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("Mod/textures/a/wall.png"), 89);
    std::fs::write(
        at.join("Mod/sdc.toml"),
        "target='cs'\n[files.'textures/a/wall.png']\nformat='bc7'\ncolor.tag='srgb'\n",
    )
    .unwrap();
    for extra in [&[][..], &["--set", "encoder.effort=fast"]] {
        for verb in ["convert", "export"] {
            let mut cmd = sdc(
                &at,
                &at.join("app"),
                &[verb, "Mod", "-o", verb, "--target", "vanilla", "--json"],
            );
            if verb == "convert" {
                cmd.args(["--recursive", "--accept-suggestions", "high"]);
            }
            let (code, out, err) = ended(cmd.args(extra).output().unwrap());
            assert_eq!(code, 1, "{verb} {extra:?}: {err}");
            assert!(
                format!("{out}{err}").contains("TAG-SRGB-VANILLA"),
                "{out} {err}"
            );
            assert!(!at.join(verb).join("textures/a/wall.dds").exists());
        }
    }
}

#[test]
fn also_filters_by_property_groups() {
    let p = Pair::new(also);
    let out = p.at.join("h/out");
    let run = |flags: &[&str]| {
        let r = p.export(&[&["-o", "out"][..], flags].concat());
        assert_eq!(r.exit_code, 0, "{r:?}");
    };
    run(&[]);
    age(&out, |f| {
        f.ends_with("steel_n.dds")
            || f.ends_with("steel_m.dds")
            || f.ends_with("steel_rmaos.dds")
            || f.ends_with("steel.dds")
    });
    let old = older(&out);
    let keep: BTreeSet<_> = old
        .iter()
        .filter(|f| {
            !(f.ends_with("steel_m.dds")
                || f.ends_with("steel_n.dds") && f.starts_with(out.join("Mod Vanilla")))
        })
        .cloned()
        .collect();
    assert_eq!(old.len() - keep.len(), 2, "{old:?}");
    assert!(keep.len() >= 3);
    run(&[
        "--ev",
        "--property",
        "bc7,normal",
        "--property",
        "complex_material",
    ]);
    assert_eq!(older(&out), keep);
}

fn selected_run(at: &Path, inputs: &[&str], to: &str, flags: &[&str]) -> ExportResult {
    result(
        sdc(at, &at.join("app"), &["export", "--json", "-o", to])
            .args(inputs)
            .args(flags)
            .output()
            .unwrap(),
    )
}

const MODES: [(&str, bool); 4] = [
    ("if-changed", false),
    ("skip", false),
    ("reencode", false),
    ("reencode", true),
];

fn locked(path: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .unwrap()
}

#[test]
fn gaps_json_and_borrowed_copy_ownership() {
    for c in CASES {
        let p = Pair::new(case(c.kind));
        for (mode, replace) in MODES {
            let to = if replace { "replace" } else { mode };
            let dir = p.at.join("h").join(to);
            let run = |dry| {
                let mut flags = vec!["-o", to, "--accept-questions", "--on-existing", mode];
                if replace {
                    flags.push("--overwrite-foreign");
                }
                if dry {
                    flags.push("--dry-run");
                }
                p.export(&flags)
            };
            let dry = run(true);
            let paths: Vec<_> = dry
                .planned
                .iter()
                .filter(|f| f.kind == c.kind)
                .map(|f| f.output.clone())
                .collect();
            assert!(!paths.is_empty(), "{mode} {:?}: {dry:?}", c.kind);
            assert!(!dir.exists());
            let check = |r: &ExportResult, state| {
                for path in &paths {
                    assert!(
                        r.files.iter().any(|f| f.path == *path && f.state == state),
                        "{path:?} wanted {state:?}: {r:?}"
                    );
                }
            };
            check(&run(false), FileState::Created);
            let read = || {
                paths
                    .iter()
                    .map(|p| std::fs::read(p).unwrap())
                    .collect::<Vec<_>>()
            };
            let ours = read();
            check(&run(false), FileState::Current);
            for path in &paths {
                std::fs::write(path, br#"{"mine":true}"#).unwrap();
            }
            let locks: Vec<_> = paths.iter().map(|p| locked(p)).collect();
            let blocked = run(false);
            assert_eq!(blocked.exit_code, 1, "{blocked:?}");
            if blocked.blocks.is_empty() {
                check(&blocked, FileState::Kept);
            } else {
                assert!(
                    blocked.blocks.iter().any(|b| b.text.contains("can't read")
                        && paths
                            .iter()
                            .any(|p| b.text.contains(p.file_name().unwrap().to_str().unwrap()))),
                    "{blocked:?}"
                );
            }
            drop(locks);
            let edited = read();
            assert!(edited.iter().all(|bytes| bytes == br#"{"mine":true}"#));
            for recorded in [true, false] {
                if !recorded {
                    std::fs::remove_file(p.root("h").join("_sdc/generated.json")).unwrap();
                    for path in &paths {
                        std::fs::write(path, br#"{"mine":true}"#).unwrap();
                    }
                }
                let dry = run(true);
                for path in &paths {
                    let row = dry
                        .planned
                        .iter()
                        .find(|f| f.output == *path)
                        .unwrap_or_else(|| panic!("{mode} {path:?}: {dry:?}"));
                    // Only a copy or a JSON made from bytes about to change needs the run.
                    let deferred = mode == "reencode"
                        && matches!(c.kind, FileKind::Copy | FileKind::CsSkin | FileKind::Hair);
                    let correct = if deferred {
                        matches!(row.state, OutputState::DecidedByRun(_))
                    } else if replace {
                        matches!(row.state, OutputState::WillWrite { exists: true })
                    } else {
                        matches!(row.state, OutputState::Kept(_))
                    };
                    assert!(correct, "{mode} {row:?}");
                }
                assert!(read() == edited);
                let real = run(false);
                if !replace {
                    assert_eq!(real.exit_code, 1, "{real:?}");
                }
                check(
                    &real,
                    if replace {
                        FileState::Replaced
                    } else {
                        FileState::Kept
                    },
                );
                assert!(
                    read()
                        == if replace {
                            ours.clone()
                        } else {
                            edited.clone()
                        }
                );
            }
        }
    }
}

#[test]
fn reencode_keeps_identical_dds_without_a_record_until_explicitly_allowed() {
    for (extra, record) in [
        (&[][..], "manifest.jsonl"),
        (&["--manual"][..], "manual.jsonl"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        support::colour(&at.join("Mod/textures/cup.png"), 73);
        let run = |flags: &[&str]| selected_run(&at, &["Mod"], "out", &[extra, flags].concat());
        let file = at.join("out/textures/cup.dds");
        let record = at.join("out/_sdc").join(record);
        assert_eq!(run(&[]).exit_code, 0);
        let bytes = std::fs::read(&file).unwrap();
        std::fs::remove_file(&record).unwrap();
        let kept = run(&["--on-existing", "reencode"]);
        assert_eq!(kept.exit_code, 1, "{kept:?}");
        assert!(
            kept.files
                .iter()
                .any(|f| f.path == file && f.state == FileState::Kept),
            "{kept:?}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        let allowed = run(&["--on-existing", "reencode", "--overwrite-foreign"]);
        assert_eq!(allowed.exit_code, 0, "{allowed:?}");
        assert!(
            allowed
                .files
                .iter()
                .any(|f| f.path == file && f.state == FileState::Written),
            "{allowed:?}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        assert!(record.is_file());
        let again = run(&[]);
        assert!(
            again
                .files
                .iter()
                .any(|f| f.path == file && f.state == FileState::Current),
            "{again:?}"
        );
    }
}

#[test]
fn gaps_dds_and_also_copy_ownership() {
    for flags in [&[][..], &["--manual"], &["--target", "cs"]] {
        let also = flags.contains(&"--target");
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        let src = at.join(if also {
            "Mod/textures/a/cup_n.png"
        } else {
            "Mod/textures/a/cup.png"
        });
        support::colour(&src, 73);
        if also {
            std::fs::write(at.join("Mod/sdc.toml"), "[export]\nalso=['vanilla']\n").unwrap();
        }
        for (mode, replace) in MODES {
            let dest = if replace { "replace" } else { mode };
            let export = |to, dry| {
                let mut args = [flags, &["--on-existing", mode]].concat();
                if replace {
                    args.push("--overwrite-foreign");
                }
                if dry {
                    args.push("--dry-run");
                }
                selected_run(&at, &["Mod"], to, &args)
            };
            let path = |to: &str| {
                at.join(to).join(if also {
                    "Mod Vanilla/textures/a/cup_n.dds"
                } else {
                    "textures/a/cup.dds"
                })
            };
            let test = |to, kept, code| {
                let dry = export(to, true);
                let row = dry
                    .planned
                    .iter()
                    .find(|f| f.output == path(to))
                    .unwrap_or_else(|| panic!("{dry:?}"));
                // A new PBR source leaves the Vanilla copy to the run (PX17).
                let deferred = also
                    && path(to).exists()
                    && mode != "skip"
                    && (to != dest || mode == "reencode");
                if deferred {
                    assert!(matches!(row.state, OutputState::DecidedByRun(_)), "{row:?}");
                }
                assert_eq!(
                    matches!(row.state, OutputState::Kept(_)),
                    kept && !deferred,
                    "{mode} {flags:?} {row:?}"
                );
                let real = export(to, false);
                assert_eq!(
                    (dry.exit_code, real.exit_code),
                    (if deferred { 0 } else { code }, code),
                    "{mode} {flags:?} {row:?} {:?}",
                    real.files
                );
                let f = real
                    .files
                    .iter()
                    .find(|f| f.path == path(to))
                    .unwrap_or_else(|| panic!("{real:?}"));
                assert_eq!(f.state == FileState::Kept, kept, "{f:?}");
            };
            support::colour(&src, 73);
            test(dest, false, 0);
            let file = path(dest);
            let old = std::fs::read(&file).unwrap();
            if mode == "reencode" && !replace {
                let again = export(dest, false);
                let encoded = if also {
                    assert!(
                        again
                            .files
                            .iter()
                            .any(|f| f.path == file && f.state == FileState::Current),
                        "{again:?}"
                    );
                    at.join(dest).join("Mod PBR/textures/a/cup_n.dds")
                } else {
                    file.clone()
                };
                assert!(
                    again
                        .files
                        .iter()
                        .any(|f| f.path == encoded && f.state == FileState::Written),
                    "{again:?}"
                );
                assert_eq!(std::fs::read(&file).unwrap(), old);
            }
            if also {
                assert!(
                    records(&at.join(dest))
                        .iter()
                        .any(|(_, v, p)| *p == file && !v["copied_from"].is_null()),
                    "{mode} {file:?}"
                );
                support::flat(&src);
            } else {
                support::colour(&src, 186);
            }
            test(dest, mode == "skip", 0);
            assert_eq!(std::fs::read(&file).unwrap() == old, mode == "skip");
            for to in [dest, &format!("{dest}-foreign")] {
                let file = path(to);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, b"foreign").unwrap();
                let lock = locked(&file);
                if mode == "skip" {
                    test(to, true, 0);
                } else {
                    for dry in [true, false] {
                        let r = export(to, dry);
                        if flags.contains(&"--manual") {
                            assert_eq!(r.exit_code, 1, "{r:?}");
                            assert!(
                                r.planned
                                    .iter()
                                    .any(|f| matches!(f.state, OutputState::Failed(_)))
                                    || r.files.iter().any(|f| f.state == FileState::Kept),
                                "{r:?}"
                            );
                        } else {
                            assert_eq!(r.exit_code, 1, "{r:?}");
                            assert!(
                                r.blocks.iter().any(|b| b
                                    .text
                                    .contains(file.file_name().unwrap().to_str().unwrap())
                                    && b.text.contains("could not be read")),
                                "{r:?}"
                            );
                        }
                    }
                }
                drop(lock);
                assert_eq!(std::fs::read(&file).unwrap(), b"foreign");
                test(to, !replace, i32::from(!replace && mode != "skip"));
                assert_eq!(std::fs::read(&file).unwrap() == b"foreign", !replace);
            }
        }
    }
}

#[test]
fn gaps_suggestions_wait_even_for_high_names() {
    for also in ["", "[export]\nalso=['vanilla']"] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        support::colour(&at.join(STEEL_PNG), 129);
        std::fs::write(at.join("Mod/sdc.toml"), also).unwrap();
        for level in ["none", "high"] {
            for dry in [true, false] {
                let mut args = vec!["--accept-suggestions", level];
                if dry {
                    args.push("--dry-run");
                }
                let r = selected_run(&at, &["Mod"], "out", &args);
                assert_eq!(r.exit_code, i32::from(level == "none"), "{r:?}");
                assert_eq!(r.questions.is_empty(), level == "high", "{r:?}");
                assert_eq!(at.join("out").exists(), level == "high" && !dry);
            }
        }
    }
}

#[test]
fn gaps_allow_and_preset_files() {
    for (config, extra) in [
        ("", &[][..]),
        ("[export]\nalso=['vanilla']", &[]),
        ("", &["--manual"]),
    ] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        let wall = at.join("Mod/textures/a/wall_ultra.png");
        std::fs::create_dir_all(wall.parent().unwrap()).unwrap();
        image::RgbImage::from_pixel(2, 2, image::Rgb([128, 128, 255]))
            .save(wall)
            .unwrap();
        std::fs::write(at.join("Mod/sdc.toml"), config).unwrap();
        for (id, suffix) in [("first", "ultra"), ("second", "extra")] {
            std::fs::write(at.join(format!("{id}.toml")),format!("schema_version=1\nid='{id}'\nversion='1.0.0'\nbase='cs-quality'\n[suffix_aliases]\n{suffix}='n'\n[subtypes.normal]\nmips={{levels=1}}\n")).unwrap();
        }
        if extra.is_empty() {
            support::colour(&at.join("Mod/textures/a/rock_i.png"), 92);
        }
        let mut args = [
            extra,
            &[
                "--preset-file",
                "first.toml",
                "--preset-file",
                "second.toml",
                "--allow",
                "SUG-LOW-CONFIDENCE",
                "--allow",
                "DIM-SMALL",
            ],
        ]
        .concat();
        if extra.is_empty() {
            args.extend([
                "--save",
                "--target",
                "cs",
                "--on-existing",
                "skip",
                "--accept-suggestions",
                "high",
            ]);
        }
        for dry in [true, false] {
            let mut flags = args.clone();
            if dry {
                flags.push("--dry-run");
            }
            let r = selected_run(&at, &["Mod"], "out", &flags);
            assert_eq!(r.exit_code, 0, "{r:?}");
            let root = if config.is_empty() {
                "out"
            } else {
                "out/Mod PBR"
            };
            let out = at.join(root).join("textures/a");
            let names: &[&str] = if extra.is_empty() {
                &["wall_n.dds", "rock_i.dds"]
            } else {
                &["wall_ultra.dds"]
            };
            for name in names {
                let p = out.join(name);
                assert_eq!(r.planned.iter().any(|f| f.output == p), dry, "{p:?} {r:?}");
                assert_eq!(p.is_file(), !dry, "{r:?}");
            }
            let text = std::fs::read_to_string(at.join("Mod/sdc.toml")).unwrap();
            assert!(
                ["allow", "first", "skip", "high"]
                    .iter()
                    .all(|s| !text.contains(s)),
                "{text}"
            );
        }
    }
}

#[test]
fn gaps_facegen_composer_jobs_and_bytes() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("faces/head.png"), 81);
    let run = |verb| {
        let o = sdc(
            &at,
            &at.join("app"),
            &[
                verb,
                at.join("faces").to_str().unwrap(),
                "-o",
                at.join("out").to_str().unwrap(),
                "--target",
                "cs",
                "--overwrite-foreign",
                "--json",
                "--set",
                "file:head.png.subtype=diffuse",
            ],
        )
        .output()
        .unwrap();
        let (code, out, err) = ended(o);
        assert_eq!(code, 0, "{err}");
        let jobs: Vec<Value> = out
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|e| e["job_key"].is_string())
            .map(|mut e| {
                if e["kind"] == "file_planned" {
                    assert_eq!(e["job"]["provenance"]["target"], "user");
                }
                for field in ["seq", "batch", "ts"] {
                    e.as_object_mut().unwrap().remove(field);
                }
                e
            })
            .collect();
        assert!(jobs.iter().any(|e| e["kind"] == "file_planned"));
        assert!(jobs.iter().any(|e| e["kind"] == "file_done"));
        (jobs, std::fs::read(at.join("out/head.dds")).unwrap())
    };
    let (jobs, dds) = run("convert");
    std::fs::write(at.join("out/head.dds"), b"other").unwrap();
    let (actual, bytes) = run("export");
    assert_eq!(actual, jobs);
    assert!(bytes == dds);
}

fn metal(at: &Path) {
    let dir = at.join("Mod/textures/a");
    for name in ["steel", "iron"] {
        support::colour(&dir.join(format!("{name}.png")), 83);
        support::flat(&dir.join(format!("{name}_n.png")));
    }
    std::fs::write(at.join("Mod/sdc.toml"), "").unwrap();
}

const STEEL_PNG: &str = "Mod/textures/a/steel.png";

#[test]
fn gaps_config_replaces_only_the_project_config() {
    for (file, body) in [
        ("Mod/other.toml", "[files.'textures/a/steel.png']\nmips.levels='none'\n"),
        ("other.toml", "[inputs.'Mod/textures/a/iron.png']\nas='Mod/textures/a/brass.png'\n[[rules]]\nmatch.glob='textures/a/steel.png'\noverrides.mips.levels='none'\n"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        metal(&at);
        let own = at.join("Mod/sdc.toml");
        let original = "[defaults]\nmips.levels=2\n";
        std::fs::write(&own, original).unwrap();
        std::fs::write(at.join(file), body).unwrap();
        let lock = locked(&own);
        let flags = ["--config", file];
        let dry = selected_run(&at, &["Mod"], "out", &["--config", file, "--dry-run"]);
        assert_eq!(dry.exit_code, 0, "{dry:?}");
        assert!(!at.join("out").exists());
        compare_dds(&at, &flags);
        if file == "other.toml" {
            assert!(at.join("out/textures/a/brass.dds").is_file());
        }
        let bytes = std::fs::read(at.join("out/textures/a/steel.dds")).unwrap();
        assert_eq!(bytes[28..32], 1u32.to_le_bytes(), "{file}");
        std::fs::write(at.join("Mod/sdc-project.toml"), "[").unwrap();
        let bad = selected_run(&at, &["Mod"], "other", &flags);
        assert_eq!(bad.exit_code, 2, "{bad:?}");
        assert!(bad.message.unwrap().contains("sdc-project.toml"));
        drop(lock);
        assert_eq!(std::fs::read_to_string(own).unwrap(), original);
        assert_eq!(std::fs::read_to_string(at.join(file)).unwrap(), body);
    }
}

#[test]
fn gaps_config_is_an_input_even_with_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let path = "out/textures/a/steel.dds";
    let config = at.join(path);
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, "# config").unwrap();
    for dry in [true, false] {
        let mut flags = vec![
            "--config",
            path,
            "--on-existing",
            "reencode",
            "--overwrite-foreign",
        ];
        if dry {
            flags.push("--dry-run");
        }
        let r = selected_run(&at, &["Mod"], "out", &flags);
        assert_eq!(r.exit_code, 2, "{r:?}");
        assert!(r.message.unwrap().contains("steel.dds"));
        assert_eq!(std::fs::read(&config).unwrap(), b"# config");
    }
}

#[test]
fn gaps_config_warning_advice_keeps_the_given_name() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join(STEEL_PNG), 83);
    let name = "Mod/other.toml";
    std::fs::write(
        at.join(name),
        "target='vanilla'\n[files.'textures/a/steel.png']\nsubtype='pbr_albedo'",
    )
    .unwrap();
    for extra in [
        &[][..],
        &["--dry-run"],
        &["--accept-questions"],
        &["--allow", "CFG-UNAVAILABLE", "--verbose"],
    ] {
        let cmd = sdc(
            &at,
            &at.join("app"),
            &["export", "Mod", "-o", "out", "--config", name],
        )
        .args(extra)
        .output()
        .unwrap();
        let (code, _, err) = ended(cmd);
        assert_eq!(code, i32::from(!extra.contains(&"--allow")), "{err}");
        assert!(
            err.contains("other.toml")
                && err.contains("CFG-UNAVAILABLE")
                && !err.contains("sdc.toml"),
            "{err}"
        );
    }
}

#[test]
fn gaps_config_diagnostics_name_the_supplied_file() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let config = at.join("Mod/alternate.toml");
    let check = |file: &str, code, contains: &str| {
        for extra in [&[][..], &["--json"]] {
            let dry = if code == 0 { &["--dry-run"][..] } else { &[] };
            let cmd = sdc(
                &at,
                &at.join("app"),
                &["export", "Mod", "-o", "out", "--config", file],
            )
            .args(dry)
            .args(extra)
            .output()
            .unwrap();
            let (exit, stdout, stderr) = ended(cmd);
            if !extra.is_empty() {
                let row: Value = serde_json::from_str(stdout.lines().last().unwrap()).unwrap();
                let reason = match code {
                    2 => &row["message"],
                    1 => &row["questions"][0]["fix"],
                    _ => &row["skipped_settings"][0],
                };
                assert!(reason.as_str().unwrap().contains("alternate.toml"), "{row}");
            }
            let text = stdout + &stderr;
            assert_eq!(exit, code, "{text}");
            assert!(
                text.contains("alternate.toml")
                    && text.contains(contains)
                    && !text.contains("sdc.toml"),
                "{text}"
            );
            assert!(!at.join("out").exists());
        }
    };
    let name = "Mod/alternate.toml";
    check(name, 2, "does not exist");
    std::fs::create_dir(&config).unwrap();
    check(name, 2, "folder");
    std::fs::remove_dir(&config).unwrap();
    std::fs::write(&config, "[").unwrap();
    check(name, 2, "alternate.toml");
    std::fs::write(&config, "preset='nobody'").unwrap();
    check(name, 2, "nobody");
    let lock = locked(&config);
    check(name, 2, "alternate.toml");
    drop(lock);
    std::fs::write(
        &config,
        "[files.'textures/a/steel.png']\nsubtype='not-a-type'",
    )
    .unwrap();
    check(name, 2, "not-a-type");
    std::fs::write(
        at.join("alternate.toml"),
        "[files.'Mod/textures/a/steel.png']\nmips.levels=1",
    )
    .unwrap();
    check("alternate.toml", 2, "[files]");
    std::fs::write(&config, "").unwrap();
    image::RgbImage::new(2, 2).save(at.join(STEEL_PNG)).unwrap();
    check(name, 1, "DIM-SMALL");
}

#[test]
fn one_file_exports_its_set() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let one = selected_run(&at, &[STEEL_PNG], "part", &[]);
    assert_eq!(one.exit_code, 0, "{one:?}");
    assert_eq!(one.files.len(), 2, "{one:?}");
    assert_eq!(records(&at.join("part")).len(), 2);
    assert_eq!(selected_run(&at, &["Mod"], "whole", &[]).exit_code, 0);
    for name in ["steel.dds", "steel_n.dds"] {
        let bytes = |out: &str| std::fs::read(at.join(out).join("textures/a").join(name)).unwrap();
        assert!(bytes("whole") == bytes("part"));
    }
    assert!(!at.join("part/textures/a/iron.dds").exists());
}

#[test]
fn a_question_elsewhere_stops_nothing() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    support::half_alpha(&at.join("Mod/textures/a/odd.png"));
    let all = selected_run(&at, &["Mod"], "all", &[]);
    assert!(!all.questions.is_empty(), "{all:?}");
    let r = selected_run(&at, &[STEEL_PNG], "one", &[]);
    assert!(r.questions.is_empty() && r.exit_code == 0, "{r:?}");
    assert_eq!(r.files.len(), 2);
}

#[test]
fn a_file_below_a_project_uses_its_settings() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    std::fs::write(at.join("Mod/sdc.toml"), "target='vanilla'\n").unwrap();
    let r = selected_run(&at, &[STEEL_PNG, "Mod/textures/a/iron.png"], "out", &[]);
    assert_eq!(r.project, at.join("Mod"));
    assert_eq!(r.files.len(), 4);
    assert!(records(&at.join("out"))
        .iter()
        .all(|(_, v, _)| v["profile"]["target"] == "vanilla"));
    std::fs::write(at.join("Mod/textures/sdc-project.toml"), "").unwrap();
    let r = selected_run(&at, &[STEEL_PNG], "nested", &[]);
    assert_eq!(r.project, at.join("Mod/textures"));
}

#[test]
fn set_reaches_only_the_named_files() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let r = selected_run(
        &at,
        &[STEEL_PNG],
        "out",
        &[
            "--set",
            "alpha.threshold=51",
            "--set",
            "subtype:diffuse.alpha.threshold=54",
            "--set",
            "file:**/*_n.png.alpha.threshold=59",
            "--set",
            "encoder.effort=fast",
        ],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    let files = records(&at.join("out"));
    assert_eq!(files.len(), 2);
    for (_, v, path) in files {
        let profile = &v["profile"];
        if path.ends_with("steel.dds") {
            assert_eq!(profile["alpha"]["threshold"], 54);
            assert_eq!(profile["encoder"]["effort"], "fast");
        } else {
            assert_ne!(profile["encoder"]["effort"], "fast");
            assert_ne!(profile["alpha"]["threshold"], 59);
        }
    }
    let missed =
        |line: &String| line.contains("file:**/*_n.png") && line.contains("matches no input file");
    let RunTotals::Plain { lines, .. } = &r.run else {
        panic!("{r:?}")
    };
    let preview = selected_run(
        &at,
        &[STEEL_PNG],
        "preview",
        &["--dry-run", "--set", "file:**/*_n.png.alpha.threshold=59"],
    );
    assert!(
        preview.notes.iter().any(missed) && lines.iter().any(missed),
        "{:?} {lines:?}",
        preview.notes
    );
    let allowed = selected_run(
        &at,
        &[STEEL_PNG],
        "shader",
        &["--set", "set:steel.shader=pbr"],
    );
    assert_eq!(allowed.exit_code, 0, "{allowed:?}");
    assert!(
        allowed
            .files
            .iter()
            .any(|f| f.kind == FileKind::PgPatcher && f.path.is_file()),
        "{allowed:?}"
    );
    let r = selected_run(&at, &[STEEL_PNG], "bad", &["--set", "set:iron.shader=pbr"]);
    assert_eq!(r.exit_code, 2);
    assert!(r.message.unwrap().contains("iron"));
    assert!(!at.join("bad").exists());
}

#[test]
fn the_other_sets_entries_stay() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for set in ["steel", "iron"] {
        for (suffix, rgb) in [("", [132, 97, 84, 255]), ("_n", [128, 128, 255, 255])] {
            support::projects::also::png(
                &at.join(format!("Mod/textures/pbr/a/{set}{suffix}.png")),
                rgb,
            );
        }
    }
    std::fs::write(at.join("Mod/sdc.toml"), "").unwrap();
    // With explicit shaders the same two inputs work on Vanilla, where RMAOS needs a decision.
    std::fs::write(at.join("Mod/sdc-project.toml"),"[[sets]]\nid='textures/pbr/a/steel'\nshader='pbr'\n[[sets]]\nid='textures/pbr/a/iron'\nshader='pbr'\n").unwrap();
    let first = selected_run(&at, &["Mod"], "out", &[]);
    assert_eq!(first.exit_code, 0, "{first:?}");
    let file = &first
        .files
        .iter()
        .find(|f| f.kind == FileKind::PgPatcher)
        .unwrap()
        .path;
    let bytes = || std::fs::read(file).unwrap();
    let before = bytes();
    let json: Value = serde_json::from_slice(&before).unwrap();
    assert_eq!(json["entries"].as_array().unwrap().len(), 2);
    let others = || {
        records(&at.join("out"))
            .into_iter()
            .filter(|(_, _, p)| p.file_name().unwrap().to_string_lossy().starts_with("iron"))
            .map(|(_, v, p)| (v, std::fs::read(p).unwrap()))
            .collect::<Vec<_>>()
    };
    let kept = others();
    assert_eq!(kept.len(), 2);
    let record = at.join("Mod/_sdc/generated.json");
    let sha = std::fs::read(&record).unwrap();
    std::fs::write(at.join("Mod/one.toml"), "target='cs'").unwrap();
    for flags in [
        &[][..],
        &["--set", "format=bc7"],
        &["--on-existing", "reencode"],
        &["--on-existing", "reencode", "--overwrite-foreign"],
        &["--on-existing", "skip"],
        &["--config", "Mod/one.toml"],
        &["--preset", "cs-compact"],
        &["--target", "vanilla"],
        &["--target", "cs"],
    ] {
        let r = selected_run(&at, &["Mod/textures/pbr/a/steel.png"], "out", flags);
        assert_eq!(r.exit_code, 0, "{flags:?}: {r:?}");
        assert!(others() == kept);
        assert_eq!(bytes(), before);
        if flags.contains(&"--target") || flags.contains(&"--preset") || flags.contains(&"--config")
        {
            assert!(
                r.notes
                    .iter()
                    .any(|n| n.contains("PGPatcher") && n.contains("next")),
                "{r:?}"
            );
            assert_eq!(std::fs::read(&record).unwrap(), sha);
            assert!(r.files.iter().all(|f| f.kind != FileKind::PgPatcher));
        } else {
            assert!(r.files.iter().any(|f| f.kind == FileKind::PgPatcher));
        }
    }
}

#[test]
fn save_without_a_setting_exits_2() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    for args in [&["--jobs", "2"][..], &["--preset", "missing.toml"]] {
        let (code, _, err) = ended(
            sdc(
                &at,
                &at.join("app"),
                &["export", "Mod", "--save", "-o", "out"],
            )
            .args(args)
            .output()
            .unwrap(),
        );
        assert_eq!(code, 2);
        assert!(
            err.contains("--save")
                && err.contains("--preset")
                && !err.contains("unexpected argument"),
            "{err}"
        );
        assert!(!at.join("out").exists());
    }
}

#[test]
fn save_writes_only_the_flags() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let doc = at.join("Mod/sdc.toml");
    let original =
        "# mine\ntarget = 'cs' # target\nfuture = 9\n[defaults]\nalpha.threshold = 58 # data\n";
    std::fs::write(&doc, original).unwrap();
    let r = selected_run(
        &at,
        &["Mod"],
        "out",
        &["--save", "--set", "alpha.threshold=62"],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert!(r.notes.iter().any(|n| n.contains("saved")));
    assert!(!r.choices.is_empty());
    assert!(r.settings.iter().any(|s| s == "--save"));
    assert_eq!(
        std::fs::read_to_string(&doc).unwrap(),
        original.replace("58", "62")
    );
    assert!(!at.join("Mod/sdc-project.toml").exists());
    assert!(r.changed_on_disk.is_empty());
}

#[test]
fn a_folder_without_a_project_gets_one() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::half_alpha(&at.join("Mod/odd.png"));
    let r = selected_run(
        &at,
        &["Mod"],
        "out",
        &["--save", "--target", "cs", "--preset", "cs-compact"],
    );
    assert!(!r.questions.is_empty(), "{r:?}");
    assert!(r.notes.iter().any(|n| n.contains("saved")));
    assert_eq!(r.exit_code, 1, "{r:?}");
    assert!(!at.join("out").exists());
    let text = std::fs::read_to_string(at.join("Mod/sdc.toml")).unwrap();
    let doc: toml::Value = toml::from_str(&text).unwrap();
    assert_eq!(doc["target"].as_str(), Some("cs"));
    assert_eq!(doc["preset"].as_str(), Some("cs-compact"));
    assert_eq!(doc.as_table().unwrap().len(), 2);
}

#[test]
fn each_scope_has_its_place() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let set = at.join("Mod/sdc-project.toml");
    let old = "# keep\n[[sets]]\nid='textures/a/steel'\nshader = \"pbr\" # note\nfuture=9\n";
    std::fs::write(&set, old).unwrap();
    let doc = || {
        toml::from_str::<toml::Value>(&std::fs::read_to_string(at.join("Mod/sdc.toml")).unwrap())
            .unwrap()
    };
    let r = selected_run(
        &at,
        &["Mod"],
        "out",
        &[
            "--save",
            "--set",
            "alpha.threshold=54",
            "--set",
            "subtype:diffuse.encoder.effort=fast",
            "--set",
            "file:*_n.png.alpha.threshold=66",
            "--set",
            "set:steel.shader=default",
        ],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    let got = doc();
    assert_eq!(got["defaults"]["alpha"]["threshold"].as_integer(), Some(54));
    assert_eq!(
        got["subtypes"]["diffuse"]["encoder"]["effort"].as_str(),
        Some("fast")
    );
    let files = got["files"].as_table().unwrap();
    assert_eq!(files.len(), 2);
    for name in ["steel", "iron"] {
        assert_eq!(
            files[&format!("textures/a/{name}_n.png")]["alpha"]["threshold"].as_integer(),
            Some(66)
        );
    }
    assert_eq!(
        std::fs::read_to_string(&set).unwrap(),
        old.replace("\"pbr\"", "\"default\"")
    );
    assert!(
        r.notes
            .iter()
            .any(|n| n.contains("2") && n.contains("steel_n.png") && n.contains("iron_n.png")),
        "{r:?}"
    );
    let r = selected_run(
        &at,
        &[STEEL_PNG],
        "part",
        &[
            "--save",
            "--set",
            "alpha.threshold=61",
            "--target",
            "vanilla",
        ],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert!(
        r.notes
            .iter()
            .any(|n| n.contains("2") && n.contains("out of date")),
        "{r:?}"
    );
    let got = doc();
    assert_eq!(got["target"].as_str(), Some("vanilla"));
    assert_eq!(got["defaults"]["alpha"]["threshold"].as_integer(), Some(54));
    assert_eq!(
        got["files"]["textures/a/steel.png"]["alpha"]["threshold"].as_integer(),
        Some(61)
    );
    assert_eq!(got["files"].as_table().unwrap().len(), 3);
}

#[test]
fn an_unsavable_setting_writes_neither_document() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    for setting in [
        "file:absent.png.format=bc7",
        "set:missing.shader=pbr",
        "subtype=diffuse",
        "subtype:rmaos.format=bc7",
        "reencode=true",
        "format=bogus",
    ] {
        // Invalid values stop in sdc. Missing matches stop after Tessalith plans.
        let (code, _, err) = ended(
            sdc(
                &at,
                &at.join("app"),
                &[
                    "export",
                    "Mod",
                    "-o",
                    "out",
                    "--save",
                    "--set",
                    "set:steel.shader=default",
                    "--set",
                    "alpha.threshold=59",
                    "--set",
                    setting,
                ],
            )
            .output()
            .unwrap(),
        );
        assert_eq!(code, 2, "{setting}: {err}");
        let reason = match setting {
            "set:missing.shader=pbr" => {
                "Planning failed: --set set:missing.shader: no set named 'missing'"
            }
            "format=bogus" => "--set 'format=bogus'",
            _ => "--save:",
        };
        assert!(err.contains(reason), "{setting}: {err}");
        assert_eq!(std::fs::read(at.join("Mod/sdc.toml")).unwrap(), b"");
        assert!(!at.join("Mod/sdc-project.toml").exists());
        assert!(!at.join("out").exists());
    }
}

#[test]
fn a_dry_run_saves_nothing() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let file = at.join("Mod/sdc.toml");
    let before = "[files.'textures/a/steel.png']\nalpha.threshold=73\n";
    std::fs::write(&file, before).unwrap();
    assert_eq!(selected_run(&at, &["Mod"], "out", &[]).exit_code, 0);
    let original = disk(&at.join("out"));
    let flags = ["--save", "--set", "alpha.threshold=59"];
    let plan = selected_run(
        &at,
        &["Mod"],
        "out",
        &[flags[0], flags[1], flags[2], "--dry-run"],
    );
    assert_eq!(plan.exit_code, 0, "{plan:?}");
    assert!(
        plan.notes.iter().any(|n| n.contains("steel.png")),
        "{plan:?}"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    assert!(!plan.notes.iter().any(|n| n.contains("saved")));
    assert_eq!(disk(&at.join("out")), original);
    assert_eq!(plan.planned.len(), 4);
    for file in &plan.planned {
        let expected = if file.output.ends_with("steel.dds") {
            OutputState::Current
        } else {
            OutputState::WillWrite { exists: true }
        };
        assert_eq!(file.state, expected, "{file:?}");
    }
    let did = selected_run(&at, &["Mod"], "out", &flags);
    assert_eq!(did.exit_code, 0, "{did:?}");
    assert_eq!(did.files.len(), plan.planned.len());
    assert!(did.notes.iter().any(|n| n.contains("steel.png")));
    let latest: BTreeMap<_, _> = records(&at.join("out"))
        .into_iter()
        .map(|(_, v, path)| (path, v))
        .collect();
    assert_eq!(latest.len(), 4);
    for (path, v) in latest {
        assert_eq!(
            v["profile"]["alpha"]["threshold"],
            if path.ends_with("steel.dds") { 73 } else { 59 }
        );
    }
}

#[test]
fn save_equals_the_edit_in_the_window() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = saved(support::projects::also::project(&at));
    copy_tree(&root, &at.join("Mod"));
    let key = "textures/pbr/arm/steel.png";
    let mut m = window(&root);
    m.set_field(key, "encoder.effort", json!("fast"));
    idle_long(&mut m);
    m.save().unwrap();
    support::export_through(&mut m);
    idle_long(&mut m);
    assert!(m.export_finished() && m.export.error.is_none());
    let r = selected_run(
        &at,
        &[&format!("Mod/{key}")],
        "cmd",
        &["--save", "--set", "encoder.effort=fast"],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert!(r.files.iter().any(|f| f.kind == FileKind::PgPatcher));
    assert!(r.files.iter().any(|f| f.path.ends_with("steel.dds")));
    for f in &r.files {
        let rel = f.path.strip_prefix(at.join("cmd")).unwrap();
        assert!(
            std::fs::read(&f.path).unwrap() == std::fs::read(at.join("out").join(rel)).unwrap(),
            "{rel:?}"
        );
    }
    let text = std::fs::read_to_string(at.join("Mod/sdc.toml")).unwrap();
    let doc: toml::Value = toml::from_str(&text).unwrap();
    assert_eq!(
        doc["files"][key]["encoder"]["effort"].as_str(),
        Some("fast")
    );
}

/// A flag edit must survive the trip through TOML, even when it changes which files a later flag matches.
fn save_pair(at: &Path, inputs: &[&str], flags: &[&str]) {
    let plain = selected_run(at, inputs, "plain", flags);
    assert_eq!(plain.exit_code, 0, "{plain:?}");
    let mut save = flags.to_vec();
    save.push("--save");
    let saved = selected_run(at, inputs, "saved", &save);
    assert_eq!(saved.exit_code, 0, "{saved:?}");
    let bytes = |out: &str, r: &ExportResult| {
        let root = at.join(out);
        r.files
            .iter()
            .map(|f| {
                (
                    f.path.strip_prefix(&root).unwrap().to_owned(),
                    std::fs::read(&f.path).unwrap(),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    let expected = bytes("plain", &plain);
    let actual = bytes("saved", &saved);
    assert!(!expected.is_empty());
    assert_eq!(
        expected.keys().collect::<Vec<_>>(),
        actual.keys().collect::<Vec<_>>()
    );
    for (path, content) in expected {
        assert!(actual[&path] == content, "different bytes at {path:?}");
    }
}
fn saved_values(at: &Path) -> toml::Value {
    toml::from_str(&std::fs::read_to_string(at.join("Mod/sdc.toml")).unwrap()).unwrap()
}

#[test]
fn save_matches_the_new_type() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("Mod/textures/a/wall.png"), 94);
    support::flat(&at.join("Mod/textures/a/wall_n.png"));
    std::fs::write(at.join("Mod/sdc.toml"), "").unwrap();
    save_pair(
        &at,
        &["Mod/textures/a/wall.png", "Mod/textures/a/wall_n.png"],
        &[
            "--set",
            "file:wall.png.subtype=normal",
            "--set",
            "subtype:normal.mips.levels=none",
        ],
    );
    assert_eq!(
        saved_values(&at)["files"]["textures/a/wall.png"]["mips"]["levels"].as_str(),
        Some("none")
    );
}

#[test]
fn save_matches_the_new_target() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let dir = at.join("Mod/textures/pbr/a");
    support::colour(&dir.join("steel.png"), 94);
    support::colour(&dir.join("steel_rmaos.png"), 112);
    support::flat(&dir.join("steel_n.png"));
    std::fs::write(at.join("Mod/sdc.toml"), "target='vanilla'\n").unwrap();
    save_pair(
        &at,
        &["Mod"],
        &["--target", "cs", "--set", "subtype:pbr_albedo.format=bc7"],
    );
}

#[test]
fn save_matches_the_new_join() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let dir = at.join("Mod/textures/a");
    support::flat(&dir.join("body_n.png"));
    support::colour(&dir.join("body_wet.png"), 83);
    std::fs::write(
        at.join("Mod/sdc-project.toml"),
        "[[sets]]\nid='textures/a/body'\nshader='default'\n",
    )
    .unwrap();
    let inputs = &["Mod/textures/a/body_wet.png"];
    let flags = &["--set", "set:body.shader=advanced_skin"];
    // HG2 and HG3: with a diffuse and no skin maps the explicit shader alone cannot join _wet.
    support::colour(&dir.join("body.png"), 90);
    let plain = selected_run(&at, inputs, "plain", flags);
    let saved = selected_run(&at, inputs, "saved", &["--save", flags[0], flags[1]]);
    assert_eq!(plain.exit_code, 2);
    assert_eq!((saved.exit_code, saved.message), (2, plain.message));
    assert!(!at.join("saved").exists() && !at.join("plain").exists());
    std::fs::remove_file(dir.join("body.png")).unwrap();
    save_pair(&at, inputs, flags);
    assert!(at.join("saved/textures/a/body_wet.dds").exists());
}

#[test]
fn save_matches_the_new_dds_job() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("wall.png"), 94);
    let o = sdc(
        &at,
        &at.join("app"),
        &[
            "convert",
            "wall.png",
            "-o",
            "Mod/textures/a",
            "--set",
            "subtype=diffuse",
        ],
    )
    .output()
    .unwrap();
    assert!(o.status.success());
    std::fs::write(at.join("Mod/sdc.toml"), "").unwrap();
    save_pair(
        &at,
        &["Mod/textures/a/wall.dds"],
        &[
            "--set",
            "reencode=true",
            "--set",
            "subtype:diffuse.encoder.effort=fast",
        ],
    );
    assert_eq!(
        saved_values(&at)["files"]["textures/a/wall.dds"]["encoder"]["effort"].as_str(),
        Some("fast")
    );
}

#[test]
fn save_uses_the_deciding_table() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    std::fs::write(at.join("Mod/sdc.toml"),"[files.'textures/a/STEEL.PNG']\nalpha.threshold=50\n[files.'textures/a/steel']\nencoder.effort='ultrafast'\n").unwrap();
    save_pair(&at, &[STEEL_PNG], &["--set", "encoder.effort=fast"]);
    assert!(records(&at.join("saved"))
        .iter()
        .any(|(_, v, f)| f.ends_with("steel.dds") && v["profile"]["encoder"]["effort"] == "fast"));
}

#[test]
fn save_spares_a_shared_stem() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    image::RgbImage::new(64, 64)
        .save(at.join("Mod/textures/a/steel.tga"))
        .unwrap();
    std::fs::write(
        at.join("Mod/sdc.toml"),
        "[files.'textures/a/steel']\nalpha.threshold=50\n",
    )
    .unwrap();
    let r = selected_run(
        &at,
        &[STEEL_PNG],
        "out",
        &["--save", "--set", "encoder.effort=fast"],
    );
    let doc = saved_values(&at);
    assert!(
        doc["files"]["textures/a/steel"].get("encoder").is_none(),
        "{doc:?}"
    );
    assert_eq!(
        doc["files"]["textures/a/steel.png"]["encoder"]["effort"].as_str(),
        Some("fast"),
        "{r:?}"
    );
}

#[test]
fn save_matches_virtual_packs() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let dir = at.join("Mod/textures/pbr/a");
    for (name, v) in [("steel", 94), ("steel_roughness", 77), ("steel_ao", 63)] {
        support::colour(&dir.join(format!("{name}.png")), v);
    }
    support::flat(&dir.join("steel_n.png"));
    save_pair(
        &at,
        &["Mod"],
        &["--set", "file:**/*_rmaos.*.mips.variance_bake=false"],
    );
    assert_eq!(
        saved_values(&at)["files"]["textures/pbr/a/steel_rmaos"]["mips"]["variance_bake"].as_bool(),
        Some(false)
    );
}

#[test]
fn save_writes_every_cube_face() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for (n, side) in ["px", "nx", "py", "ny", "pz", "nz"].iter().enumerate() {
        support::colour(
            &at.join(format!("Mod/textures/cubemaps/sky_{side}.png")),
            90 + n as u8,
        );
    }
    save_pair(
        &at,
        &["Mod"],
        &["--set", "file:**/sky_*.png.cubemap.face_size=256"],
    );
    let doc = saved_values(&at);
    let faces = doc["files"].as_table().unwrap();
    assert_eq!(faces.len(), 6);
    assert!(faces
        .values()
        .all(|v| v["cubemap"]["face_size"].as_integer() == Some(256)));
}

#[test]
fn save_updates_an_existing_guard() {
    for (table, scope) in [
        ("defaults", ""),
        ("subtypes.diffuse", "subtype:diffuse."),
        ("files.'textures/a/steel.png'", "file:steel.png."),
    ] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        metal(&at);
        let path = at.join("Mod/sdc.toml");
        std::fs::write(
            &path,
            format!("[{table}]\nencoder.channel_guard.a=false # keep\n"),
        )
        .unwrap();
        save_pair(
            &at,
            &["Mod"],
            &["--set", &format!("{scope}encoder.channel_guard.a=true")],
        );
        let first = std::fs::read_to_string(&path).unwrap();
        assert!(
            first.contains("# keep") && first.contains("true") && !first.contains("false"),
            "{first}"
        );
        std::fs::write(
            &path,
            format!("[{table}]\nencoder.channel_guard.a='bad' # keep\n"),
        )
        .unwrap();
        let args = [
            "--save",
            "--set",
            &format!("{scope}alpha.exact_opaque=true"),
        ];
        let _ = selected_run(&at, &["Mod"], "invalid", &args);
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("'bad' # keep"));
        std::fs::write(&path,format!("[{table}]\nencoder.channel_guard.a=false # keep\nalpha.exact_opaque=false # canonical\n")).unwrap();
        let r = selected_run(&at, &["Mod"], "both", &args);
        assert_eq!(r.exit_code, 0, "{r:?}");
        let text = std::fs::read_to_string(path).unwrap();
        assert!(
            text.contains("# keep")
                && text.contains("# canonical")
                && text.contains("true")
                && !text.contains("false"),
            "{text}"
        );
    }
}
#[test]
fn save_keeps_the_rest_of_a_list() {
    for (table, scope) in [("defaults", ""), ("subtypes.diffuse", "subtype:diffuse.")] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        metal(&at);
        let path = at.join("Mod/sdc.toml");
        let invalid = format!("[{table}]\nmips=['all','box'] # keep\n");
        assert!(engine::config_clean::list_keys("mips", &json!(["all", "box"])).is_none());
        std::fs::write(&path, &invalid).unwrap();
        let r = selected_run(
            &at,
            &["Mod"],
            "invalid",
            &["--save", "--set", &format!("{scope}mips.levels=none")],
        );
        assert_eq!(r.exit_code, 2);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid);
        assert!(!at.join("invalid").exists());
        std::fs::write(&path, format!("[{table}]\nmips=['full','box','wrap',false,4,'renormalize','renormalize',0.25,true,'auto'] # keep\n")).unwrap();
        save_pair(
            &at,
            &["Mod"],
            &["--set", &format!("{scope}mips.levels=none")],
        );
        let text = std::fs::read_to_string(path).unwrap();
        assert!(
            text.contains("# keep") && text.contains("box") && text.contains("none"),
            "{text}"
        );
    }
}
#[test]
fn save_shader_writes_no_empty_document() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let dir = at.join("Mod/textures/a");
    support::colour(&dir.join("steel.png"), 94);
    support::flat(&dir.join("steel_n.png"));
    save_pair(&at, &["Mod"], &["--set", "set:steel.shader=pbr"]);
    assert!(!at.join("Mod/sdc.toml").exists());
}

#[test]
fn save_shader_keeps_old_keys_and_separate_records() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let dir = at.join("Mod/textures/pbr/a");
    support::colour(&dir.join("steel.png"), 94);
    support::colour(&dir.join("steel_rmaos.png"), 103);
    support::flat(&dir.join("steel_n.png"));
    let sets = at.join("Mod/sdc-project.toml");
    let before = "[[sets]]\nid='textures/pbr/a/steel'\nshader=\"pbr\" # mine\nlock_cubemap=true\n";
    std::fs::write(&sets, before).unwrap();
    let first = selected_run(&at, &["Mod"], "first", &[]);
    assert_eq!(first.exit_code, 0, "{first:?}");
    assert!(at.join("Mod/_sdc/generated.json").exists());
    let r = selected_run(
        &at,
        &["Mod"],
        "out",
        &["--save", "--set", "set:steel.shader=default"],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert_eq!(
        std::fs::read_to_string(sets).unwrap(),
        before.replace("\"pbr\"", "\"default\"")
    );
}

fn manual(at: &Path, inputs: &[&str], out: &str, flags: &[&str]) -> ExportResult {
    selected_run(at, inputs, out, &[&["--manual"][..], flags].concat())
}

fn answer(at: &Path, field: &str) {
    let (code, out, err) = ended(
        sdc(
            at,
            &at.join("app"),
            &["export", "--manual", "src", "-o", "out"],
        )
        .output()
        .unwrap(),
    );
    assert_eq!(code, 1, "{out} {err}");
    let said = format!("{out}\n{err}");
    assert!(
        !said.contains("Mesh scan:") && !said.contains("in sdc.toml") && !said.contains("[files]"),
        "{said}"
    );
    let arg = said
        .lines()
        .filter_map(|line| line.split_once("--set "))
        .map(|(_, s)| s)
        .find(|s| s.contains(field))
        .unwrap_or_else(|| panic!("{said}"));
    assert!(!said.contains("six faces"), "{said}");
    paste(at, "src", arg, 0);
}

#[test]
fn manual_writes_one_dds_per_image() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for name in [
        "steel",
        "steel_ao",
        "steel_roughness",
        "steel_metallic",
        "odd_zzz",
    ] {
        support::colour(&at.join(format!("src/{name}.png")), 95);
    }
    support::flat(&at.join("src/steel_n.png"));
    let r = manual(&at, &["src"], "out", &[]);
    assert_eq!(r.exit_code, 1, "{r:?}");
    let root = at.join("out");
    for name in [
        "steel",
        "steel_ao",
        "steel_roughness",
        "steel_metallic",
        "steel_n",
    ] {
        assert!(root.join(format!("{name}.dds")).is_file(), "{r:?}");
    }
    assert!(!root.join("steel_rmaos.dds").exists() && !root.join("odd_zzz.dds").exists());
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 6);
    assert!(root.join("_sdc/manual.jsonl").is_file());
    assert!(!root.join("_sdc/manifest.jsonl").exists());
    answer(&at, "subtype=");
    assert!(root.join("odd_zzz.dds").is_file());
}

#[test]
fn an_open_alpha_question_is_listed_with_its_flag() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::half_alpha(&at.join("src/odd.png"));
    answer(&at, "alpha.policy=");
    assert!(at.join("out/odd.dds").is_file());
}

#[test]
fn files_named_alone_dont_meet() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let inputs = [
        "x_n.png",
        "x_rmaos.png",
        "x_height.png",
        "x_opacity.png",
        "x.png",
        "sky_e_px.png",
        "sky_e_nx.png",
        "sky_e_py.png",
        "sky_e_ny.png",
        "sky_e_pz.png",
        "sky_e_nz.png",
    ];
    for (i, name) in inputs.iter().enumerate() {
        support::colour(&at.join(name), 80 + i as u8);
    }
    let faces = manual(
        &at,
        &inputs[5..],
        "faces",
        &["--set", "subtype=cubemap", "--dry-run"],
    );
    assert_eq!(faces.planned.len(), 6, "{faces:?}");
    for name in &inputs[5..] {
        assert!(
            faces.planned.iter().any(
                |f| f.output.ends_with(Path::new(name).with_extension("dds"))
                    && matches!(f.state, OutputState::NotMade { .. })
            ),
            "{faces:?}"
        );
    }
    // Give the faces a type of their own. There is no six-image layout here.
    let flags = ["--set", "file:sky_*.png.subtype=generic_data"];
    let r = manual(&at, &inputs, "all", &flags);
    assert_eq!(r.exit_code, 0, "{r:?}");
    for name in inputs {
        let alone = manual(&at, &[name], "alone", &flags);
        assert_eq!(alone.exit_code, 0, "{alone:?}");
        let file = Path::new(name).with_extension("dds");
        assert!(
            std::fs::read(at.join("all").join(&file)).unwrap()
                == std::fs::read(at.join("alone").join(&file)).unwrap(),
            "{name}"
        );
    }
}

#[test]
fn manual_ignores_the_project() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    set_out(&at.join("Mod"), &at.join("other"), &at.join("also"));
    let doc = at.join("Mod/sdc.toml");
    let config = at.join("app/roaming/sdc/config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, "target='vanilla'\n").unwrap();
    for (out, text) in [
        (
            "one",
            "target='cs'\n[files.'textures/a/steel.png']\nsubtype='normal'\n",
        ),
        ("two", "[broken"),
    ] {
        std::fs::write(&doc, text).unwrap();
        let r = manual(&at, &["Mod"], out, &[]);
        assert_eq!(r.exit_code, 0, "{r:?}");
        let raw = std::fs::read_to_string(at.join(out).join("_sdc/manual.jsonl")).unwrap();
        let mut rows = raw
            .lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap());
        assert!(
            rows.any(
                |v| v["profile"]["subtype"] == "diffuse" && v["profile"]["target"] == "vanilla"
            ),
            "{raw}"
        );
        assert_eq!(std::fs::read_to_string(&doc).unwrap(), text);
    }
    assert!(
        !at.join("other").exists() && !at.join("also").exists() && !at.join("Mod/_sdc").exists()
    );
}

#[test]
fn manual_gives_converts_bytes_for_a_lone_file() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("a.png"), 91);
    support::flat(&at.join("b_n.png"));
    image::Rgb32FImage::from_pixel(64, 64, image::Rgb([0.4, 0.5, 0.6]))
        .save(at.join("c.exr"))
        .unwrap();
    for (name, ty) in [
        ("a.png", "diffuse"),
        ("b_n.png", "normal"),
        ("c.exr", "diffuse"),
    ] {
        let flags = [
            "--set",
            &format!("subtype={ty}"),
            "--set",
            "alpha.policy=remove",
        ];
        let r = manual(&at, &[name], "one", &flags);
        assert_eq!(r.exit_code, 0, "{r:?}");
        let o = sdc(&at, &at.join("app"), &["convert", name, "-o", "two"])
            .args(flags)
            .output()
            .unwrap();
        assert!(o.status.success(), "{o:?}");
        let file = Path::new(name).with_extension("dds");
        assert!(
            std::fs::read(at.join("one").join(&file)).unwrap()
                == std::fs::read(at.join("two").join(&file)).unwrap(),
            "{name}"
        );
    }
}

#[test]
fn two_game_folders_in_both_orders() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let mut inputs = ["A/textures/armor", "B/textures/weapons", "a.png"];
    for path in [
        "A/textures/armor/b/x.png",
        "B/textures/weapons/y.png",
        "a.png",
    ] {
        support::colour(&at.join(path), 90);
    }
    for out in ["one", "two"] {
        let r = manual(&at, &inputs, out, &[]);
        assert_eq!(r.exit_code, 0, "{r:?}");
        for path in [
            "textures/armor/b/x.dds",
            "textures/weapons/y.dds",
            "a.dds",
            "_sdc/manual.jsonl",
        ] {
            assert!(at.join(out).join(path).is_file(), "{path} {r:?}");
        }
        inputs.reverse();
    }
}

#[test]
fn names_mean_nothing_with_ignore_suffixes() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let src = at.join("src");
    let presets = at.join("app/roaming/sdc/presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::write(presets.join("ultra.toml"),
        "schema_version=1\nid='ultra'\nversion='1.0.0'\nbase='cs-quality'\n[suffix_aliases]\nrmaosultrahigh='rmaos'\n[defaults]\nmips.levels='none'\n[[rules]]\nmatch={suffix='n'}\noverrides={mips={levels=3}}\n[[rules]]\nmatch={set_has='n'}\noverrides={mips={levels=2}}\n").unwrap();
    let names = [
        "a",
        "textures/clutter/x_height_generated",
        "textures/landscape/x_normalgl",
        "textures/terrain/x_normaldx",
        "textures/pbr/hair/x_rmaosultrahigh",
        "textures/sky/x_n",
        "textures/interface/x_basecolor",
        "textures/cubemaps/sky_e_px",
        "textures/lod/hair_opacity",
        "textures/hair/x_n",
    ];
    let pixels = image::RgbImage::from_fn(64, 64, |x, y| {
        image::Rgb([(88 + x) as u8, (91 + y * 2) as u8, 240])
    });
    for name in names {
        let path = src.join(format!("{name}.png"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        pixels.save(path).unwrap();
    }
    for (out, ty, fmt) in [
        ("one", "diffuse", "bc7"),
        ("two", "generic_data", "bc7"),
        ("three", "normal", "bc7"),
        ("four", "pbr_normal", "bc5"),
        ("five", "pbr_albedo", "bc7"),
    ] {
        let flags = [
            "--preset",
            "ultra",
            "--ignore-suffixes",
            "--set",
            &format!("subtype={ty}"),
            "--set",
            &format!("format={fmt}"),
            "--set",
            "alpha.policy=remove",
        ];
        let r = manual(&at, &["src"], out, &flags);
        assert_eq!(r.exit_code, 0, "{r:?}");
        let expected = std::fs::read(at.join(out).join("a.dds")).unwrap();
        let records = std::fs::read_to_string(at.join(out).join("_sdc/manual.jsonl")).unwrap();
        let first: Value = serde_json::from_str(records.lines().next().unwrap()).unwrap();
        assert_eq!(first["preset"]["id"], "ultra");
        if ty == "pbr_albedo" {
            let (_, out, err) = ended(
                sdc(
                    &at,
                    &at.join("app"),
                    &[
                        &["export", "--manual", "src", "-o", "check", "--verbose"][..],
                        &flags,
                    ]
                    .concat(),
                )
                .output()
                .unwrap(),
            );
            assert!(
                !format!("{out}{err}").contains("TAG-SRGB-LOD"),
                "{out}{err}"
            );
        }
        for name in names {
            let file = at.join(out).join(format!("{name}.dds"));
            assert!(
                std::fs::read(&file).unwrap() == expected,
                "{file:?} {ty} {fmt}"
            );
        }
        let dry = manual(&at, &["src"], out, &[&flags[..], &["--dry-run"]].concat());
        assert_eq!(dry.planned.len(), names.len());
        assert!(
            dry.planned.iter().all(|f| f.state == OutputState::Current),
            "{dry:?}"
        );
    }
}

#[test]
fn ignore_suffixes_takes_types_per_file() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let config = at.join("app/roaming/sdc/config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config,"[defaults]\nalpha.threshold=71\n[[rules]]\nmatch={glob='**/*.png'}\noverrides={mips={levels='none'}}\n").unwrap();
    let r = manual(
        &at,
        &["Mod"],
        "out",
        &[
            "--ignore-suffixes",
            "--set",
            "file:**/steel.png.subtype=normal",
            "--set",
            "file:iron_n.png.subtype=diffuse",
        ],
    );
    assert_eq!(r.exit_code, 1, "{r:?}");
    let text = std::fs::read_to_string(at.join("out/_sdc/manual.jsonl")).unwrap();
    let rows: Vec<Value> = text
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row["profile"]["alpha"]["threshold"], 71);
        assert_ne!(row["profile"]["mips"]["levels"], "none");
    }
    for (file, ty) in [("steel.dds", "normal"), ("iron_n.dds", "diffuse")] {
        assert!(
            rows.iter()
                .any(|v| v["output"].as_str().unwrap().ends_with(file)
                    && v["profile"]["subtype"] == ty),
            "{text}"
        );
    }
}

#[test]
fn manual_and_a_normal_export_keep_each_others_files() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    support::colour(&at.join("loose/textures/a/steel.png"), 35);
    for (out, first, second) in [("one", true, false), ("two", false, true)] {
        let run = |loose: bool, flags: &[&str]| {
            if loose {
                manual(&at, &["loose"], out, flags)
            } else {
                selected_run(&at, &["Mod"], out, flags)
            }
        };
        let start = run(first, &[]);
        assert_eq!(start.exit_code, 0, "{start:?}");
        let read = || std::fs::read(at.join(out).join("textures/a/steel.dds")).unwrap();
        let before = read();
        let kept = run(second, &[]);
        assert_eq!(kept.exit_code, 1, "{kept:?}");
        assert!(read() == before);
        let changed = run(second, &["--overwrite-foreign"]);
        assert_eq!(changed.exit_code, 0, "{changed:?}");
        assert!(read() != before);
        assert_eq!(run(first, &[]).exit_code, 1);
    }
}

#[test]
fn one_output_for_two_inputs_writes_neither() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("A/a.png"), 80);
    support::colour(&at.join("B/a.png"), 90);
    let inputs = ["A/a.png", "B"];
    let dry = manual(&at, &inputs, "out", &["--dry-run"]);
    assert_eq!(dry.exit_code, 1, "{dry:?}");
    assert_eq!(dry.planned.len(), 2);
    assert!(dry
        .planned
        .iter()
        .all(|f| matches!(f.state, OutputState::Duplicate(_))));
    assert_eq!(manual(&at, &inputs, "out", &[]).exit_code, 1);
    assert!(!at.join("out/a.dds").exists());
}

#[test]
fn a_dry_run_of_manual_is_what_the_run_does() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for name in ["a", "b", "c"] {
        support::colour(&at.join(format!("src/{name}.png")), 80);
    }
    let r = manual(&at, &["src"], "out", &[]);
    assert_eq!(r.exit_code, 0, "{r:?}");
    std::fs::write(at.join("out/b.dds"), "mine").unwrap();
    support::colour(&at.join("src/odd_zzz.png"), 96);
    let flags = ["--set", "file:c.png.mips.levels=none"];
    let before = disk(&at);
    let dry = manual(&at, &["src"], "out", &[flags[0], flags[1], "--dry-run"]);
    assert_eq!(dry.exit_code, 1, "{dry:?}");
    assert_eq!(before, disk(&at));
    let state = |name: &str| {
        &dry.planned
            .iter()
            .find(|f| f.output.ends_with(name))
            .unwrap()
            .state
    };
    assert_eq!(state("a.dds"), &OutputState::Current);
    assert!(matches!(state("b.dds"), OutputState::Kept(_)));
    assert_eq!(state("c.dds"), &OutputState::WillWrite { exists: true });
    assert!(matches!(state("odd_zzz.dds"), OutputState::NotMade { .. }));
    let r = manual(&at, &["src"], "out", &flags);
    assert_eq!(r.exit_code, 1, "{r:?}");
    for (name, want) in [
        ("a.dds", FileState::Current),
        ("b.dds", FileState::Kept),
        ("c.dds", FileState::Written),
    ] {
        assert!(
            r.files
                .iter()
                .any(|f| f.path.ends_with(name) && f.state == want),
            "{r:?}"
        );
    }
    assert!(!at.join("out/odd_zzz.dds").exists());
}

#[test]
fn manual_keeps_sources_and_unreadable_records() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("a.png"), 91);
    let r = manual(&at, &["a.png"], "src", &[]);
    assert_eq!(r.exit_code, 0, "{r:?}");
    let image = at.join("src/a.dds");
    let old = std::fs::read(&image).unwrap();
    let copy = manual(&at, &["src/a.dds"], "skip", &[]);
    assert_eq!(copy.exit_code, 0, "{copy:?}");
    assert!(!at.join("skip/a.dds").exists());
    let flags = [
        "--overwrite-foreign",
        "--set",
        "reencode=true",
        "--set",
        "mips.levels=none",
    ];
    assert_eq!(manual(&at, &["src/a.dds"], "src", &flags).exit_code, 1);
    assert!(std::fs::read(&image).unwrap() == old);
    std::fs::create_dir_all(at.join("other/_sdc/manual.jsonl")).unwrap();
    let dry = manual(
        &at,
        &["src/a.dds"],
        "other",
        &[&flags[..], &["--dry-run"]].concat(),
    );
    assert_eq!(dry.exit_code, 1, "{dry:?}");
    assert!(matches!(dry.planned[0].state, OutputState::Failed(_)));
    let run = manual(&at, &["src/a.dds"], "other", &flags);
    assert_eq!(run.exit_code, 3, "{run:?}");
    assert!(!at.join("other/a.dds").exists());
    assert!(at.join("other/_sdc/manual.jsonl").is_dir());
}

#[test]
fn manual_accepts_a_single_strip_as_a_cube() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    image::RgbImage::from_fn(384, 64, |x, y| {
        image::Rgb([x as u8, y as u8, (x / 2) as u8])
    })
    .save(at.join("sky_px.png"))
    .unwrap();
    let r = manual(
        &at,
        &["sky_px.png"],
        "out",
        &["--ignore-suffixes", "--set", "subtype=cubemap"],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    let plain = manual(&at, &["sky_px.png"], "plain", &["--set", "subtype=cubemap"]);
    assert_eq!(plain.exit_code, 0, "{plain:?}");
    assert!(
        std::fs::read(at.join("plain/sky_px.dds")).unwrap()
            == std::fs::read(at.join("out/sky_px.dds")).unwrap()
    );
    let bytes = std::fs::read(at.join("out/sky_px.dds")).unwrap();
    let caps = u32::from_le_bytes(bytes[112..116].try_into().unwrap());
    assert_eq!(caps & 0xfe00, 0xfe00);
}

pub(crate) fn named_project(at: &Path, names: &str, config: &str, sets: &str) {
    for n in names.split_whitespace() {
        let path = at.join(format!("Mod/textures/pbr/a/{n}.png"));
        if n.ends_with("_n") {
            support::flat(&path);
        } else {
            support::colour(&path, 93);
        }
    }
    std::fs::write(at.join("Mod/sdc.toml"), config).unwrap();
    std::fs::write(at.join("Mod/sdc-project.toml"), sets).unwrap();
}
const PBR_STEEL: &str = "Mod/textures/pbr/a/steel.png";
#[test]
fn named_export_keeps_another_sets_fuzz_switch() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    named_project(
        &at,
        "steel steel_n steel_rmaos iron iron_n iron_fuzz",
        "[files.'textures/pbr/a/iron.png']\nsubtype='skin_albedo'\n",
        "",
    );
    let all = selected_run(&at, &["Mod"], "out", &[]);
    assert_eq!(all.exit_code, 0, "{all:?}");
    let json = at.join("out/PBRNIFPatcher/Mod.json");
    let bytes = std::fs::read(&json).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["entries"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let record = at.join("Mod/_sdc/generated.json");
    let hash = std::fs::read(&record).unwrap();
    let part = selected_run(&at, &[PBR_STEEL], "out", &["--set", "encoder.effort=fast"]);
    assert_eq!(part.exit_code, 0, "{part:?}");
    assert!(
        std::fs::read(&json).unwrap() == bytes,
        "{}",
        std::fs::read_to_string(json).unwrap()
    );
    assert_eq!(std::fs::read(record).unwrap(), hash);
}

#[test]
fn named_cs_borrow_writes_no_copy_or_record() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    named_project(&at,"steel steel_rmaos iron iron_n iron_rmaos","","[[sets]]\nid='textures/pbr/a/steel'\nshader='pbr'\n[sets.borrow]\nslot2='textures/pbr/a/iron'\n");
    let all = selected_run(&at, &["Mod"], "out", &[]);
    assert_eq!(all.exit_code, 0, "{all:?}");
    let copy = at.join("out/textures/pbr/a/steel_n.dds");
    let record = at.join("Mod/_sdc/generated.json");
    let hash = std::fs::read(&record).unwrap();
    assert!(
        std::fs::read_to_string(at.join("out/PBRNIFPatcher/Mod.json"))
            .unwrap()
            .contains("slot2")
    );
    assert!(!copy.exists());
    for flags in [["--preset", "cs-compact"], ["--target", "cs"]] {
        let r = selected_run(&at, &[PBR_STEEL], "out", &flags);
        assert_eq!(r.exit_code, 0, "{r:?}");
        assert!(!copy.exists(), "{flags:?}");
        assert_eq!(std::fs::read(&record).unwrap(), hash);
    }
}
#[test]
fn named_file_keeps_its_hair_json() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = saved(support::projects::hair::project(&at, true));
    for (out, flags) in [
        ("one", ["--preset", "cs-compact"]),
        ("two", ["--target", "cs"]),
    ] {
        let r = selected_run(
            &at,
            &[root.join("hair/x_n.png").to_str().unwrap()],
            out,
            &flags,
        );
        assert_eq!(r.exit_code, 0, "{r:?}");
        assert!(
            r.files
                .iter()
                .any(|f| f.kind == FileKind::Hair && f.path.is_file()),
            "{r:?}"
        );
    }
}
#[test]
fn named_shared_raw_selects_its_own_set() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    named_project(
        &at,
        "steel steel_n steel_roughness iron iron_n",
        "",
        "[[sets]]\nid='textures/pbr/a/iron'\nshare=['textures/pbr/a/steel_roughness.png']\n",
    );
    let input = "Mod/textures/pbr/a/steel_roughness.png";
    let r = selected_run(&at, &[input], "out", &[]);
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert!(
        at.join("out/textures/pbr/a/steel.dds").exists()
            && !at.join("out/textures/pbr/a/iron.dds").exists(),
        "{r:?}"
    );
}

#[test]
fn named_raw_setting_does_not_reach_a_shared_pack() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    named_project(
        &at,
        "steel steel_n steel_roughness iron iron_n",
        "",
        "[[sets]]\nid='textures/pbr/a/iron'\nshare=['textures/pbr/a/steel_roughness.png']\n",
    );
    let all = selected_run(&at, &["Mod"], "out", &[]);
    assert_eq!(all.exit_code, 0, "{all:?}");
    let read = || {
        let doc: Value =
            serde_json::from_slice(&std::fs::read(at.join("out/PBRNIFPatcher/Mod.json")).unwrap())
                .unwrap();
        doc["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j.to_string().contains("iron"))
            .unwrap()
            .clone()
    };
    let old = read();
    let r = selected_run(
        &at,
        &["Mod/textures/pbr/a/steel_roughness.png"],
        "out",
        &["--set", "packing.enabled=false"],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert_eq!(read(), old);
    let both = selected_run(
        &at,
        &[
            "Mod/textures/pbr/a/steel_roughness.png",
            "Mod/textures/pbr/a/iron_n.png",
        ],
        "both",
        &["--set", "packing.enabled=false"],
    );
    assert_eq!(both.exit_code, 0, "{both:?}");
    assert!(
        at.join("both/textures/pbr/a/iron_rmaos.dds").is_file(),
        "{both:?}"
    );
}
#[test]
fn named_cube_accepts_every_face() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let names = ["px", "nx", "py", "ny", "pz", "nz"]
        .map(|side| format!("Mod/textures/cubemaps/sky_{side}.png"));
    for (n, file) in names.iter().enumerate() {
        support::colour(&at.join(file), 90 + n as u8);
    }
    std::fs::write(at.join("Mod/sdc.toml"), "").unwrap();
    for name in &names {
        let r = selected_run(&at, &[name], "out", &[]);
        assert_eq!(r.exit_code, 0, "{name} {r:?}");
        assert!(at.join("out/textures/cubemaps/sky.dds").is_file());
    }
}
#[test]
fn named_files_through_junctions_use_the_real_project() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    std::fs::write(at.join("Mod/sdc.toml"), "target='vanilla'\n").unwrap();
    crate::command_check::dir_link(&at.join("Link"), &at.join("Mod/textures/a"));
    crate::command_check::dir_link(&at.join("Root"), &at.join("Mod"));
    for (out, files) in [
        ("one", vec!["Link/steel.png"]),
        (
            "two",
            vec!["Root/textures/a/steel.png", "Mod/textures/a/iron.png"],
        ),
    ] {
        let r = selected_run(&at, &files, out, &["--set", "encoder.effort=fast"]);
        assert_eq!(r.exit_code, 0, "{r:?}");
        let data = records(&at.join(out));
        assert_eq!(data.len(), files.len() * 2);
        for (_, v, path) in data {
            assert_eq!(v["profile"]["target"], "vanilla");
            if path.ends_with("steel.dds") {
                assert_eq!(v["profile"]["encoder"]["effort"], "fast");
            }
        }
    }
}
#[test]
fn named_files_mix_verbatim_and_ordinary_paths() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let path = std::fs::canonicalize(at.join(STEEL_PNG)).unwrap();
    let r = selected_run(
        &at,
        &[path.to_str().unwrap(), "mod/TEXTURES/a/Iron.png"],
        "out",
        &[],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert_eq!(r.files.len(), 4);
}
#[test]
fn named_files_ignore_a_folder_named_sdc_toml() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    std::fs::create_dir_all(at.join("Mod/textures/sdc.toml")).unwrap();
    let r = selected_run(&at, &[STEEL_PNG], "out", &[]);
    assert_eq!(r.project, at.join("Mod"));
    assert_eq!(r.exit_code, 0, "{r:?}");
}
#[test]
fn ignore_suffixes_describes_contents_without_a_name() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::flat(&at.join("x_n.png"));
    let (code, out, err) = ended(
        sdc(
            &at,
            &at.join("app"),
            &[
                "export",
                "--manual",
                "--ignore-suffixes",
                "x_n.png",
                "-o",
                "out",
                "--set",
                "subtype=diffuse",
            ],
        )
        .output()
        .unwrap(),
    );
    assert_eq!(code, 0, "{out} {err}");
    assert!(
        err.contains("SUG-CONTRADICTION") && !err.contains("file name"),
        "{err}"
    );
}

#[test]
fn named_link_keeps_the_project_that_discovered_it() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    support::colour(&at.join("other/brass.png"), 93);
    crate::command_check::dir_link(&at.join("Mod/Link"), &at.join("other"));
    let r = selected_run(&at, &["Mod/Link/brass.png"], "out", &[]);
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert_eq!(r.project, at.join("Mod"));
    assert!(at.join("out/Link/brass.dds").is_file(), "{r:?}");
}

#[test]
fn save_a_cube_spares_a_shared_face_table() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let dir = at.join("Mod/textures/cubemaps");
    for side in ["px", "nx", "py", "ny", "pz", "nz"] {
        support::colour(&dir.join(format!("sky_{side}.png")), 91);
    }
    image::RgbImage::from_fn(64, 64, |x, y| image::Rgb([x as u8 * 4, y as u8 * 4, 91]))
        .save(dir.join("sky_nx.tga"))
        .unwrap();
    std::fs::write(at.join("Mod/sdc.toml"),"[inputs.'textures/cubemaps/sky_nx.tga']\nas='textures/cubemaps/other.tga'\n[files.'textures/cubemaps/sky_nx']\nencoder.effort='ultrafast' # keep\n[files.'textures/cubemaps/sky_nx.tga']\nsubtype='diffuse'\n").unwrap();
    let r = selected_run(
        &at,
        &["Mod"],
        "saved",
        &["--save", "--set", "file:**/sky_*.png.encoder.effort=fast"],
    );
    let doc = saved_values(&at);
    assert_eq!(
        doc["files"]["textures/cubemaps/sky_nx"]["encoder"]["effort"].as_str(),
        Some("ultrafast"),
        "{r:?}"
    );
    assert_eq!(
        doc["files"]["textures/cubemaps/sky_nx.png"]["encoder"]["effort"].as_str(),
        Some("fast")
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
}

fn plan_refusal(file: &str, flags: &[&str]) {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let before = disk(&at);
    let plain = selected_run(&at, &[file], "out", flags);
    assert_eq!(plain.exit_code, 2, "{plain:?}");
    let mut save = flags.to_vec();
    save.push("--save");
    let r = selected_run(&at, &[file], "out", &save);
    assert_eq!((r.exit_code, r.message), (plain.exit_code, plain.message));
    assert_eq!(disk(&at), before);
}
#[test]
fn save_stops_at_the_vanilla_refusal() {
    for setting in ["color.tag=srgb", "format=bc6h_uf16"] {
        plan_refusal("Mod", &["--target", "vanilla", "--set", setting]);
    }
}
#[test]
fn save_names_the_missing_shader_set() {
    plan_refusal(
        "Mod",
        &[
            "--set",
            "set:steel.shader=pbr",
            "--set",
            "set:missing.shader=pbr",
        ],
    );
}
#[test]
fn save_reports_the_plan_before_selecting() {
    plan_refusal(STEEL_PNG, &["--set", "set:missing.shader=pbr"]);
}

/// Paste the printed flag, including its quotes, into both PowerShell versions when installed.
fn paste(at: &Path, inputs: &str, arg: &str, want: i32) {
    let script = format!(
        "& $env:SDC_TEST_EXE export --manual {inputs} -o out --set {arg}\nexit $LASTEXITCODE"
    );
    for shell in ["powershell.exe", "pwsh.exe"] {
        let output = command(
            Path::new(shell),
            at,
            &at.join("app"),
            &["-NoProfile", "-NonInteractive", "-Command", &script],
        )
        .env("SDC_TEST_EXE", support::exes::stage_exes().join("sdc.exe"))
        .output();
        if shell == "pwsh.exe"
            && output
                .as_ref()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            eprintln!("skipped: pwsh is not installed");
            continue;
        }
        let (code, out, err) = ended(output.unwrap());
        assert_eq!(code, want, "{shell} {script}\n{out} {err}");
    }
}

#[test]
fn manual_answer_survives_powershell() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let name = "a$b`c [x]=test_zzz";
    support::colour(&at.join(format!("src/{name}.png")), 96);
    answer(&at, "subtype=");
    assert!(at.join(format!("out/{name}.dds")).is_file());
}

#[test]
fn manual_curly_quotes_survive_powershell() {
    for quote in ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        let name = format!("king{quote}s_zzz");
        support::colour(&at.join(format!("src/{name}.png")), 96);
        answer(&at, "subtype=");
        assert!(at.join(format!("out/{name}.dds")).is_file());
    }
}

#[test]
fn manual_cube_question_gives_the_flag() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("src/sky_e_px.png"), 96);
    answer(&at, "subtype=");
    assert!(at.join("out/sky_e_px.dds").is_file());
}

#[test]
fn manual_answers_distinguish_identical_short_paths() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let folders = ["A/textures/armor", "B/textures/weapons"];
    for dir in folders {
        support::colour(&at.join(dir).join("odd_zzz.png"), 96);
    }
    let (_, out, err) = ended(
        sdc(
            &at,
            &at.join("app"),
            &["export", "--manual", folders[0], folders[1], "-o", "out"],
        )
        .output()
        .unwrap(),
    );
    let said = format!("{out}\n{err}");
    for (here, other) in [("armor", "weapons"), ("weapons", "armor")] {
        let arg = said
            .lines()
            .filter_map(|line| line.split_once("--set "))
            .map(|(_, s)| s)
            .find(|s| s.contains(here))
            .unwrap_or_else(|| panic!("{said}"));
        paste(&at, &folders.join(" "), arg, 1);
        let output = |dir: &str| at.join(format!("out/textures/{dir}/odd_zzz.dds"));
        assert!(output(here).is_file() && !output(other).exists());
        std::fs::remove_file(output(here)).unwrap();
    }
}

#[test]
fn manual_spares_an_input_even_with_overwrite_foreign() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("dir1/a.png"), 96);
    support::colour(&at.join("old/a.png"), 60);
    assert_eq!(manual(&at, &["old"], "seed", &[]).exit_code, 0);
    let old = std::fs::read(at.join("seed/a.dds")).unwrap();
    std::fs::create_dir(at.join("dir2")).unwrap();
    crate::command_check::dir_link(&at.join("link"), &at.join("dir2"));
    let file = at.join("dir2/a.dds");
    std::fs::write(&file, &old).unwrap();
    for out in ["link", "dir2"] {
        for flags in [
            &["--overwrite-foreign", "--dry-run"][..],
            &["--overwrite-foreign"],
            &[
                "--on-existing",
                "reencode",
                "--overwrite-foreign",
                "--dry-run",
            ],
            &["--on-existing", "reencode", "--overwrite-foreign"],
        ] {
            let r = manual(&at, &["dir1/a.png", "dir2/a.dds"], out, flags);
            assert!(
                std::fs::read(&file).unwrap() == old,
                "{out} changed a source"
            );
            assert_eq!(r.exit_code, 1, "{out} {r:?}");
        }
    }
}

#[test]
fn manual_walk_skips_only_its_own_unchanged_outputs() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for (dir, out) in [
        ("src", "src"),
        ("mod/textures/a", "mod"),
        ("nested/textures/b", "nested/textures/b"),
    ] {
        support::colour(&at.join(dir).join("wall.png"), 96);
        walk_twice(&at, dir, out);
    }
    let flags = ["--set", "reencode=true", "--overwrite-foreign"];
    let named = manual(&at, &["src", "src/wall.dds"], "src", &flags);
    assert_eq!(named.exit_code, 1, "{named:?}");
    let dds = at.join("src/wall.dds");
    std::fs::write(&dds, "mine").unwrap();
    let changed = manual(&at, &["src"], "src", &["--overwrite-foreign"]);
    assert_eq!(changed.exit_code, 1, "{changed:?}");
    assert_eq!(std::fs::read(dds).unwrap(), b"mine");
}

fn walk_twice(at: &Path, dir: &str, out: &str) {
    let run = || manual(at, &[dir], out, &["--set", "reencode=true"]);
    assert_eq!(run().exit_code, 0);
    let again = run();
    assert_eq!(again.exit_code, 0, "{again:?}");
    assert_eq!(again.files.len(), 1);
    assert_eq!(again.files[0].state, FileState::Current);
}

#[test]
fn manual_walk_uses_the_written_case() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("work/Textures/Armor/wall.png"), 96);
    walk_twice(&at, "work/textures/armor", "work");
    let changed = manual(
        &at,
        &["work/Textures/Armor"],
        "work",
        &["--set", "reencode=true"],
    );
    assert_eq!(changed.files.len(), 1, "{changed:?}");
    assert!(changed.questions.is_empty(), "{changed:?}");
}

#[test]
fn manual_walk_uses_the_written_junction() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("outside/a/wall.png"), 96);
    std::fs::create_dir_all(at.join("mod/textures")).unwrap();
    crate::command_check::dir_link(&at.join("mod/textures/a"), &at.join("outside/a"));
    walk_twice(&at, "mod/textures/a", "mod");
}

#[test]
fn manual_walk_keeps_a_dds_bound_for_another_path() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("other/work/a.png"), 96);
    assert_eq!(manual(&at, &["other"], "out", &[]).exit_code, 0);
    let r = manual(
        &at,
        &["out/work"],
        "out",
        &["--set", "reencode=true", "--set", "format=bc1"],
    );
    assert!(at.join("out/a.dds").is_file(), "{r:?}");
}

#[test]
fn manual_walk_keeps_a_link_at_the_recorded_path() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("other/a.png"), 96);
    assert_eq!(manual(&at, &["other"], "out", &[]).exit_code, 0);
    let file = at.join("out/a.dds");
    let target = at.join("other/target.dds");
    std::fs::rename(&file, &target).unwrap();
    std::fs::hard_link(&target, &file).unwrap();
    let check = || {
        let r = manual(
            &at,
            &["out"],
            "out",
            &["--set", "reencode=true", "--dry-run"],
        );
        assert_eq!(r.exit_code, 1, "{r:?}");
        assert!(
            r.planned.iter().any(|p| p.source.as_ref() == Some(&file)),
            "{r:?}"
        );
    };
    check();
    std::fs::remove_file(&file).unwrap();
    match std::os::windows::fs::symlink_file(&target, &file) {
        Ok(()) => check(),
        Err(e) if e.raw_os_error() == Some(1314) => {
            eprintln!("skipped: no privilege for a file symlink ({e})")
        }
        Err(e) => panic!("{e}"),
    }
}

fn manual_text(at: &Path, args: &[&str]) -> String {
    let (code, out, err) = ended(
        sdc(
            at,
            &at.join("app"),
            &[&["export", "--manual"][..], args].concat(),
        )
        .output()
        .unwrap(),
    );
    assert_eq!(code, 0, "{out} {err}");
    format!("{out}\n{err}")
}

#[test]
fn manual_names_sources_left_in_the_output() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("src/a.png"), 95);
    support::colour(&at.join("src/out/b.png"), 92);
    for flags in [&["--dry-run"][..], &[]] {
        let text = manual_text(&at, &[&["src", "-o", "src/out"][..], flags].concat());
        assert!(text.contains("b.png") && text.contains("Skipped"), "{text}");
    }
}

#[test]
fn manual_warns_about_missed_file_flags() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("src/steel.png"), 95);
    for extra in [&[][..], &["--ignore-suffixes", "--set", "subtype=diffuse"]] {
        for flags in [&["--dry-run"][..], &[]] {
            let text = manual_text(
                &at,
                &[
                    &[
                        "src",
                        "-o",
                        "out",
                        "--set",
                        "file:steel.png.format=bc1",
                        "--set",
                        "file:stel.png.format=bc1",
                    ][..],
                    extra,
                    flags,
                ]
                .concat(),
            );
            assert!(
                text.contains("file:stel.png\" matches no input")
                    && !text.contains("file:steel.png\" matches no input"),
                "{text}"
            );
        }
    }
}

#[test]
fn manual_filter_notice_never_names_a_stand_in() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::flat(&at.join("steel_n.png"));
    let text = manual_text(
        &at,
        &[
            "steel_n.png",
            "-o",
            "out",
            "--ignore-suffixes",
            "--set",
            "subtype=normal",
            "--set",
            "mips.filter=kaiser",
            "--verbose",
        ],
    );
    assert!(
        text.contains("CFG-FILTER-IGNORED") && !text.contains("a.png uses box"),
        "{text}"
    );
}

#[test]
fn manual_summary_counts_files_and_names_the_input() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join("other/steel.png"), 95);
    let dry = manual_text(&at, &["other/steel.png", "-o", "out", "--dry-run"]);
    let text = manual_text(&at, &["other/steel.png", "-o", "out"]);
    assert!(
        text.contains("steel.png: 1 file")
            && !text.contains("0 sets")
            && dry.contains("steel.png: dry run"),
        "{text}{dry}"
    );
}

#[test]
fn manual_single_cross_checks_the_size_of_one_face() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for size in [2, 64] {
        image::RgbImage::from_fn(4 * size, 3 * size, |x, y| {
            if x / size == 1 || y / size == 1 {
                image::Rgb([x as u8, y as u8, 180])
            } else {
                image::Rgb([0, 0, 0])
            }
        })
        .save(at.join("sky_px.png"))
        .unwrap();
        let args = [
            "sky_px.png",
            "-o",
            "out",
            "--set",
            "subtype=cubemap",
            "--verbose",
        ];
        if size == 2 {
            let r = manual(&at, &["sky_px.png"], "out", &args[3..5]);
            assert_eq!(r.exit_code, 1, "{r:?}");
            assert!(!at.join("out/sky_px.dds").exists());
        } else {
            let text = manual_text(&at, &args);
            assert!(!text.contains("DIM-RESIZED"), "{text}");
        }
    }
}

fn named_scan(alpha: bool) {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let scan = at.join("app/local/sdc/scan.db");
    std::fs::create_dir_all(scan.parent().unwrap()).unwrap();
    let tex = "textures/a/steel.dds";
    support::colour(&at.join(STEEL_PNG), 93);
    if alpha {
        support::half_alpha(&at.join(STEEL_PNG));
        crate::sets_model::scan_db_alpha(&scan, tex, &[(0, Some(1 << 9), Some(119), 0, false)]);
    } else {
        crate::edge_evidence::scan(&scan, &[(tex, &[0])]);
    }
    std::fs::write(at.join("Mod/sdc.toml"), "[defaults]\nmips.edge='auto'\n").unwrap();
    for (input, out) in [("Mod", "all"), (STEEL_PNG, "one")] {
        let r = selected_run(&at, &[input], out, &["--set", "encoder.effort=fast"]);
        assert_eq!(r.exit_code, 0, "{input} {r:?}");
        let rows = records(&at.join(out));
        let profile = &rows[0].1["profile"];
        if alpha {
            assert_eq!(profile["alpha"]["policy"], "cutout", "{input} {profile}");
            assert_eq!(profile["alpha"]["threshold"], 119);
        } else {
            assert_eq!(
                profile["edge_evidence"],
                json!({"u_wrap":false,"v_wrap":false}),
                "{input} {profile}"
            );
        }
    }
    let bytes = |out: &str| std::fs::read(at.join(out).join(tex)).unwrap();
    assert!(bytes("one") == bytes("all"));
}
#[test]
fn named_scan_alpha() {
    named_scan(true);
}
#[test]
fn named_scan_edges() {
    named_scan(false);
}

#[test]
fn named_target_keeps_the_folder_refusal() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join(STEEL_PNG), 83);
    support::flat(&at.join("Mod/textures/a/steel_n.png"));
    std::fs::write(
        at.join("Mod/sdc.toml"),
        "[files.'textures/a/steel_n.png']\nsubtype='normal'\nformat='bc7'\ncolor.tag='srgb'\n",
    )
    .unwrap();
    for (input, out) in [("Mod", "all"), (STEEL_PNG, "one")] {
        let r = selected_run(&at, &[input], out, &["--target", "vanilla"]);
        assert_eq!(r.exit_code, 1, "{input} {r:?}");
        assert!(
            serde_json::to_string(&r)
                .unwrap()
                .contains("TAG-SRGB-VANILLA"),
            "{r:?}"
        );
        assert!(!at.join(out).join("textures/a/steel_n.dds").exists());
    }
}

fn named_normal(flags: &[&str]) {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::colour(&at.join(STEEL_PNG), 83);
    support::half_alpha(&at.join("Mod/textures/a/steel_n.png"));
    std::fs::write(
        at.join("Mod/sdc.toml"),
        "[files.'textures/a/steel.png']\nsubtype='pbr_albedo'\n",
    )
    .unwrap();
    for (input, out) in [("Mod", "all"), (STEEL_PNG, "one")] {
        let r = selected_run(&at, &[input], out, flags);
        assert_eq!(r.exit_code, 0, "{input} {r:?}");
    }
    let bytes = |out: &str| std::fs::read(at.join(out).join("textures/pbr/a/steel_n.dds")).unwrap();
    assert!(
        bytes("one") == bytes("all"),
        "{flags:?} changed the sibling"
    );
}
#[test]
fn named_preset_leaves_the_normal_alone() {
    named_normal(&["--preset", "cs-compact"]);
}
#[test]
fn named_shader_applies_to_the_whole_set() {
    named_normal(&["--set", "set:steel.shader=pbr"]);
}

/// A rule's helper selector is skipped. A file's is legal. Neither can
/// turn a finished recipe back into raw material. Mips prove both matched.
#[test]
fn folder_pack_keeps_its_recipe_under_a_helper_rule() {
    for role in ["none", "roughness"] {
        let rule = format!("[[rules]]\nmatch.glob='**/*_rmaos.png'\noverrides.helper.role='{role}'\noverrides.mips.levels='none'\n");
        let file = format!(
            "[files.'textures/pbr/a/steel_rmaos.png']\nhelper.role='{role}'\nmips.levels='none'\n"
        );
        for (settings, skipped) in [(rule, true), (file, false)] {
            let d = tempfile::tempdir().unwrap();
            let at = long(d.path());
            named_project(&at, "steel steel_n steel_roughness steel_ao", &settings, "");
            let r = compare_dds(&at, &[]);
            assert_eq!(
                r.skipped_settings
                    .iter()
                    .any(|s| s.contains("overrides.helper")),
                skipped,
                "{r:?}"
            );
            let pack = |folder: &str| {
                let records = crate::command_run::records(&at.join(folder));
                let (_, row, _) = records
                    .into_iter()
                    .find(|(_, _, path)| path.ends_with("steel_rmaos.dds"))
                    .unwrap();
                assert_eq!(row["provenance"]["subtype"], "recipe:rmaos");
                assert_eq!(row["profile"]["mips"]["levels"], "none");
                assert_eq!(row["sources"].as_array().unwrap().len(), 2);
                row
            };
            let (converted, exported) = (pack("converted"), pack("out"));
            for field in [
                "profile",
                "provenance",
                "profile_sha256",
                "output_sha256",
                "encode_version",
            ] {
                assert_eq!(
                    converted[field], exported[field],
                    "{field}, helper.role={role}"
                );
            }
        }
    }
}

#[test]
fn named_raw_file_is_not_a_pack_with_the_same_name() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    named_project(&at,"steel steel_n iron iron_n iron_rmaos",
    "[files.'textures/pbr/a/iron_rmaos.png']\nhelper.role='roughness'\n",
    "[[sets]]\nid='textures/pbr/a/steel'\nadd=['textures/pbr/a/iron_rmaos.png']\n[[sets]]\nid='textures/pbr/a/iron'\nshare=['textures/pbr/a/iron_rmaos.png']\n");
    let r = selected_run(
        &at,
        &[
            "Mod/textures/pbr/a/iron_rmaos.png",
            "Mod/textures/pbr/a/iron_n.png",
        ],
        "out",
        &["--set", "packing.enabled=false"],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert!(
        at.join("out/textures/pbr/a/iron_rmaos.dds").is_file(),
        "{r:?}"
    );
}

#[test]
fn named_project_alias_keeps_the_callers_paths() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    crate::command_check::dir_link(&at.join("Alias"), &at.join("Mod"));
    let r = selected_run(
        &at,
        &["Alias/textures/a/steel.png", "Mod/textures/a/iron.png"],
        "Alias/out",
        &[],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert_eq!(r.project, at.join("Alias"));
    assert_eq!(r.files.len(), 4);
    assert!(at.join("Mod/out/textures/a/iron.dds").is_file());
}

#[test]
fn named_loose_link_keeps_its_siblings() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::flat(&at.join("Elsewhere/steel_n.png"));
    support::colour(&at.join("Elsewhere/steel.png"), 93);
    crate::command_check::dir_link(&at.join("LooseAlias"), &at.join("Elsewhere"));
    let r = selected_run(&at, &["LooseAlias/steel.png"], "alias-out", &[]);
    assert_eq!(r.project, at.join("LooseAlias"));
    assert_eq!(r.files.len(), 2);
    support::flat(&at.join("Loose/steel_n.png"));
    support::colour(&at.join("Shared/base.png"), 93);
    match std::os::windows::fs::symlink_file(at.join("Shared/base.png"), at.join("Loose/steel.png"))
    {
        Ok(()) => {}
        Err(e) if e.raw_os_error() == Some(1314) => {
            eprintln!("skipped: no right to make a symbolic link ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    }
    let r = selected_run(&at, &["Loose/steel.png"], "out", &[]);
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert_eq!(r.project, at.join("Loose"));
    assert!(at.join("out/steel.dds").is_file() && at.join("out/steel_n.dds").is_file());
}

fn review12_overlap(flag: &str, manual: bool, json: bool) {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let (input, output) = if json {
        named_project(&at, "steel steel_rmaos", "", "");
        ("Mod", "out/PBRNIFPatcher/Mod.json")
    } else {
        support::colour(&at.join("Mod/textures/a/ü.png"), 83);
        std::fs::write(at.join("Mod/sdc.toml"), "").unwrap();
        let input = if manual {
            "Mod/textures/a/ü.png"
        } else {
            "Mod"
        };
        (input, "out/textures/a/Ü.dds")
    };
    let path = at.join(output);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text = if flag == "--config" {
        "# alternate"
    } else {
        "schema_version=1\nid='extra'\nversion='1.0.0'\nbase='cs-quality'\n"
    };
    std::fs::write(&path, text).unwrap();
    let selected = at.join("selected.toml");
    let name = if flag == "--preset" {
        std::fs::hard_link(&path, &selected).unwrap();
        "selected.toml"
    } else {
        output
    };
    let results = [true, false].map(|dry| {
        let mut flags = vec![
            flag,
            name,
            "--on-existing",
            "reencode",
            "--overwrite-foreign",
        ];
        if manual {
            flags.push("--manual");
        }
        if dry {
            flags.push("--dry-run");
        }
        selected_run(&at, &[input], "out", &flags)
    });
    assert_eq!(
        std::fs::read(&path).unwrap(),
        text.as_bytes(),
        "{flag} manual={manual}"
    );
    for r in results {
        assert_eq!(r.exit_code, 2, "{flag} manual={manual} {r:?}");
        let why = r.message.unwrap();
        assert!(
            why.contains(flag) && why.contains("also an output"),
            "{why}"
        );
    }
}

#[test]
fn review12_config_unicode_overlap() {
    review12_overlap("--config", false, false);
}
#[test]
fn review12_preset_json_overlap() {
    review12_overlap("--preset-file", false, true);
}
#[test]
fn review12_manual_preset_overlap() {
    review12_overlap("--preset-file", true, false);
}
#[test]
fn review12_selected_preset_overlap() {
    for manual in [false, true] {
        review12_overlap("--preset", manual, false);
    }
}

#[test]
fn review12_config_parent_alias() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    crate::command_check::dir_link(&at.join("Link"), &at.join("Mod"));
    let settings = "[files.'textures/a/steel.png']\nmips.levels=1\n";
    let alias = "[inputs.'textures/a/steel.png']\nas='textures/a/brass.png'\n";
    std::fs::write(at.join("Mod/alt.toml"), format!("{settings}{alias}")).unwrap();
    let lock = locked(&at.join("Mod/sdc.toml"));
    let path = at.join("out/textures/a/brass.dds");
    for input in ["Mod", STEEL_PNG] {
        let r = selected_run(
            &at,
            &[input],
            "out",
            &["--dry-run", "--config", "Link/alt.toml"],
        );
        assert!(r.planned.iter().any(|f| f.output == path), "{r:?}");
    }
    let r = selected_run(&at, &["Mod"], "out", &["--config", "Link/alt.toml"]);
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert_eq!(std::fs::read(path).unwrap()[28..32], 1u32.to_le_bytes());
    drop(lock);
}

#[test]
fn review12_invalid_alias_names_no_default_config() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    std::fs::write(
        at.join("Mod/alt.toml"),
        "[inputs.'textures/a/steel.png']\nas='../escape.png'\n",
    )
    .unwrap();
    let o = sdc(
        &at,
        &at.join("app"),
        &[
            "export",
            "Mod",
            "-o",
            "out",
            "--config",
            "Mod/alt.toml",
            "--verbose",
        ],
    )
    .output()
    .unwrap();
    let text = String::from_utf8(o.stderr).unwrap();
    assert!(
        text.contains("cannot leave") && !text.contains("sdc.toml"),
        "{text}"
    );
}

#[test]
fn replacing_a_broken_coat_normal_keeps_the_entry_in_the_plan() {
    use crate::slot_links::{cape_project, B, E};
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let normal = r"textures\pbr\b\cape_n.dds";
    let slot = format!("slot7 = '{normal}'");
    let mut m = cape_project(
        &at.join("Mod"),
        &[(B, &["", "_n"], ""), (E, &["", "_n"], &slot)],
    );
    m.set_json_name("coat");
    saved(m);
    for (out, flags) in [
        (
            "reencode",
            &["--on-existing", "reencode", "--overwrite-foreign"][..],
        ),
        ("foreign", &["--overwrite-foreign"][..]),
    ] {
        let path = at.join(out).join(normal);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"broken").unwrap();
        let dry = selected_run(&at, &["Mod"], out, &[flags, &["--dry-run"]].concat());
        assert_eq!(std::fs::read(&path).unwrap(), b"broken");
        let run = selected_run(&at, &["Mod"], out, flags);
        assert_eq!(run.exit_code, 0, "{run:?}");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(
            engine::dds::read_dds(&bytes).unwrap().format,
            engine::dds::DdsPixelFormat::Bc7 { srgb: false }
        );
        let json = std::fs::read_to_string(at.join(out).join("PBRNIFPatcher/coat.json")).unwrap();
        assert!(json.contains("slot7"), "{json}");
        assert_eq!(dry.exit_code, run.exit_code, "{dry:?}");
        assert!(
            dry.entries
                .iter()
                .any(|e| e.set == E && e.entry.as_ref().is_some_and(|v| v["slot7"] == normal)),
            "{dry:?}"
        );
    }
}

#[test]
fn review12_skipped_coat_normal_needs_blue() {
    use crate::slot_links::{cape_project, B, E};
    use sdc_gui::model::sets::SlotCommand;
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = at.join("Mod");
    let mut m = cape_project(&root, &[(B, &["", "_n"], ""), (E, &["", "_n"], "")]);
    m.save().unwrap();
    let first = selected_run(&at, &["Mod"], "out", &[]);
    assert_eq!(first.exit_code, 0, "{first:?}");
    let path = at.join("out/textures/pbr/b/cape_n.dds");
    let old = std::fs::read(&path).unwrap();
    assert_eq!(
        engine::dds::read_dds(&old).unwrap().format,
        engine::dds::DdsPixelFormat::Bc5
    );
    m.set_slot_command(E, 7, SlotCommand::Path(r"textures\pbr\b\cape_n.dds".into()))
        .unwrap();
    m.set_json_name("coat");
    saved(m);
    let preview = selected_run(
        &at,
        &["Mod"],
        "out",
        &["--on-existing", "skip", "--dry-run"],
    );
    let run = selected_run(&at, &["Mod"], "out", &["--on-existing", "skip"]);
    assert!(
        preview.entries.iter().any(|e| e.set == E
            && e.entry.is_none()
            && e.why.as_deref().is_some_and(|s| s.contains("BC5"))),
        "{preview:?}"
    );
    assert!(
        run.omissions
            .iter()
            .any(|o| o.set == E && o.why.contains("BC5")),
        "{run:?}"
    );
    assert_eq!(std::fs::read(path).unwrap(), old);
    let json = std::fs::read_to_string(at.join("out/PBRNIFPatcher/coat.json")).unwrap();
    assert!(!json.contains("slot7"), "{json}");
}

#[test]
fn review12_skipped_xpmf_normal_needs_blue() {
    use crate::xpmf_export::{with_moss, PBR_ID};
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let (mut m, path, named) = with_moss(&at);
    let root = m.root.clone().unwrap();
    let project = root.to_str().unwrap();
    m.save().unwrap();
    let first = selected_run(&at, &[project], "export", &[]);
    assert_eq!(first.exit_code, 0, "{first:?}");
    let old = std::fs::read(&path).unwrap();
    assert_eq!(
        engine::dds::read_dds(&old).unwrap().format,
        engine::dds::DdsPixelFormat::Bc5
    );
    m.set_xpmf_on(PBR_ID, true);
    idle_long(&mut m);
    m.set_xpmf_value(PBR_ID, "detailNormalTexture", Some(json!(named)));
    saved(m);
    let preview = selected_run(
        &at,
        &[project],
        "export",
        &["--on-existing", "skip", "--dry-run"],
    );
    let run = selected_run(&at, &[project], "export", &["--on-existing", "skip"]);
    assert!(
        run.files.iter().any(
            |f| f.kind == FileKind::Xpmf && f.why.as_deref().is_some_and(|s| s.contains("BC5"))
        ),
        "{run:?}"
    );
    assert!(
        preview.planned.iter().any(|f| f.kind == FileKind::Xpmf
            && matches!(&f.state,OutputState::NotMade{reason,..} if reason.contains("BC5"))),
        "{preview:?}"
    );
    assert_eq!(std::fs::read(path).unwrap(), old);
}

#[test]
fn review12_second_preset_alias_is_used() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for (file, suffix) in [("first", "ultra"), ("second", "extra")] {
        support::flat(&at.join(format!("Mod/textures/a/{file}_{suffix}.png")));
        let preset = format!("schema_version=1\nid='{file}'\nversion='1.0.0'\nbase='cs-quality'\n");
        let aliases = format!("[suffix_aliases]\n{suffix}='n'\n");
        std::fs::write(at.join(format!("{file}.toml")), preset + &aliases).unwrap();
    }
    let flags = [
        "--preset-file",
        "first.toml",
        "--preset-file",
        "second.toml",
    ];
    let r = selected_run(&at, &["Mod"], "out", &flags);
    for name in ["first", "second"] {
        assert!(
            at.join(format!("out/textures/a/{name}_n.dds")).is_file(),
            "{name} {r:?}"
        );
    }
}

#[test]
fn review12_manual_uses_preset_mips() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::flat(&at.join("Mod/rock_n.png"));
    let preset = "schema_version=1\nid='one'\nversion='1.0.0'\nbase='cs-quality'\n";
    let mips = "[subtypes.normal]\nmips={levels=1}\n";
    std::fs::write(at.join("one.toml"), format!("{preset}{mips}")).unwrap();
    let r = selected_run(
        &at,
        &["Mod"],
        "out",
        &["--manual", "--preset-file", "one.toml", "--preset", "one"],
    );
    assert_eq!(r.exit_code, 0, "{r:?}");
    let bytes = std::fs::read(at.join("out/rock_n.dds")).unwrap();
    assert_eq!(engine::dds::read_dds(&bytes).unwrap().mip_count, 1);
}

#[test]
fn review12_skip_survives_save() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let path = at.join("out/textures/a/steel.dds");
    support::bc1_dds(&path);
    let old = std::fs::read(&path).unwrap();
    let flags = ["--save", "--target", "vanilla", "--on-existing", "skip"];
    let r = selected_run(&at, &["Mod"], "out", &flags);
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert!(
        r.files
            .iter()
            .any(|f| f.path == path && f.state == FileState::Kept),
        "{r:?}"
    );
    assert!(std::fs::read_to_string(at.join("Mod/sdc.toml"))
        .unwrap()
        .contains("vanilla"));
    assert_eq!(std::fs::read(path).unwrap(), old);
}

#[test]
fn reencode_rewrites_current_dds() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    metal(&at);
    let run = |flags: &[&str]| selected_run(&at, &["Mod"], "out", flags);
    assert_eq!(run(&[]).exit_code, 0);
    let path = at.join("out/textures/a/steel.dds");
    let current = run(&["--dry-run"]);
    assert!(
        current
            .planned
            .iter()
            .any(|f| f.output == path && f.state == OutputState::Current),
        "{current:?}"
    );
    let dry = run(&["--on-existing", "reencode", "--dry-run"]);
    let real = run(&["--on-existing", "reencode"]);
    let replacing = dry
        .planned
        .iter()
        .any(|f| f.output == path && matches!(f.state, OutputState::WillWrite { exists: true }));
    assert!(replacing, "{dry:?}");
    assert!(
        real.files
            .iter()
            .any(|f| f.path == path && f.state == FileState::Written),
        "{real:?}"
    );
}

const GROUP_GAME: &str = r#"schema_version=1
name="Moon"
based_on="cs"
newest_format="bc6h"
[[group]]
id="stone"
name="Carved stone"
slots=[{suffix="",type="diffuse"},{suffix="_n",type="gray",required=true},{suffix="_DetailP",type="gray",required=true}]
[[group]]
id="wood"
name="Painted wood"
slots=[{suffix="_n",type="normal",required=true},{suffix="_grain",type="gray",required=true}]
"#;

#[test]
fn group_game_commands_name_the_group_and_export_the_window_bytes() {
    let pair = Pair::new(|dir| {
        let root = crate::command_check::small(dir, "target='Trial'\n", "");
        support::flat(&root.join("textures/a/wall_detailp.png"));
        support::flat(&root.join("textures/a/wall.png"));
        window(&root)
    });
    let bin = pair.at.join("bin");
    std::fs::create_dir_all(bin.join("targets")).unwrap();
    for exe in ["sdc.exe", "tessalith.exe"] {
        std::fs::copy(support::exes::stage_exes().join(exe), bin.join(exe)).unwrap();
    }
    std::fs::write(bin.join("targets/Trial.toml"), GROUP_GAME).unwrap();
    let run = |args: &[&str]| {
        ended(
            command(
                &bin.join("sdc.exe"),
                &pair.root("h"),
                &pair.at.join("app"),
                args,
            )
            .output()
            .unwrap(),
        )
    };
    for args in [
        &["inspect", ".", "--recursive"][..],
        &["convert", ".", "--recursive", "--dry-run", "-o", "out"],
        &["status", "."],
        &[
            "inspect",
            ".",
            "--recursive",
            "--set",
            "set:wall.shader=stone",
            "--verbose",
        ],
    ] {
        let (code, out, err) = run(args);
        let msg = format!("{out}{err}");
        assert_eq!(code, 0, "{args:?} {msg}");
        assert!(
            msg.contains("Carved stone") && msg.contains("(stone)"),
            "{args:?} {msg}"
        );
    }
    let (_, out, err) = run(&["inspect", ".", "--recursive", "--json"]);
    assert!(
        out.contains("auto:group") && out.contains("Carved stone"),
        "{out}{err}"
    );
    let (_, out, err) = run(&["status", ".", "--json"]);
    let status: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
    assert_eq!(status["sets"][0]["shader"], "stone", "{out}{err}");
    let mut m = crate::settings_tab::target_window(&pair.root("w"), &bin.join("targets"));
    assert_eq!(press(&mut m), 0);
    let (code, out, err) = ended(
        command(
            &bin.join("sdc.exe"),
            &pair.at.join("h"),
            &pair.at.join("app"),
            &["export", &format!("Mod/{}", pair.name), "-o", "out"],
        )
        .output()
        .unwrap(),
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        format!("{out}{err}").contains("Carved stone (stone)"),
        "{out}{err}"
    );
    for file in ["wall.dds", "wall_n.dds", "wall_DetailP.dds"] {
        let bytes = |side| std::fs::read(pair.out(side).join("textures/a").join(file)).unwrap();
        assert!(bytes("w") == bytes("h"), "{file}");
    }
}

pub(crate) fn group_window(d: &Path, saved: &str) -> AppModel {
    let root = crate::command_check::small(d, "target='Trial'\n", saved);
    for file in [
        "wall.png",
        "wall_detailp.png",
        "wood_grain.png",
        "other_n.png",
    ] {
        support::flat(&root.join("textures/a").join(file));
    }
    std::fs::write(d.join("Trial.toml"), GROUP_GAME).unwrap();
    crate::settings_tab::target_window(&root, d)
}

const WALL: &str = "textures/a/wall";
fn wall(m: &AppModel) -> sdc_gui::model::sets::SetView {
    sdc_gui::model::sets::set_views(m)
        .into_iter()
        .find(|v| v.id == WALL)
        .unwrap()
}
#[test]
fn group_game_slots_keep_order_and_are_refreshed() {
    use sdc_gui::model::sets::editor_cells;
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), "");
    let labels = |m: &AppModel| {
        let v = wall(m);
        editor_cells(&v)
            .iter()
            .map(|c| {
                (
                    v.slot_label(c.kind).to_string(),
                    c.fill.item().map(str::to_owned),
                )
            })
            .collect::<Vec<_>>()
    };
    let a = labels(&m);
    assert_eq!(a.len(), 3, "{a:?}");
    for ((title, item), end) in a.iter().zip(["the bare file", "_n", "_DetailP"]) {
        assert!(title.contains(end) && item.is_some(), "{a:?}");
    }
    let text = GROUP_GAME.replace("_DetailP", "_DETAILP");
    std::fs::write(d.path().join("Trial.toml"), text).unwrap();
    m.replan();
    idle_long(&mut m);
    assert!(labels(&m)[2].0.contains("_DETAILP"));
    m.set_shader(WALL, Some("wood".parse().unwrap()));
    idle_long(&mut m);
    assert!(labels(&m)[1].0.contains("_grain"));
    m.undo();
    idle_long(&mut m);
    assert!(labels(&m)[2].0.contains("_DETAILP"));
    m.set_target(engine::config::Target::Cs);
    idle_long(&mut m);
    assert_ne!(labels(&m), a);
    m.set_target_id("Trial".parse().unwrap());
    idle_long(&mut m);
    assert!(labels(&m)[2].0.contains("_DETAILP"));
}
#[test]
fn group_game_preview_and_game_slot_commands_stay_off() {
    use sdc_gui::model::{set_preview::fingerprint, sets::SlotCommand};
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), "");
    let key = wall(&m).key;
    m.settings.set_view_3d = true;
    m.select_set(&key);
    assert!(m.set_slot_command(WALL, 1, SlotCommand::Clear).is_err());
    assert!(fingerprint(&m, key.as_str()).is_none());
}
#[test]
fn group_game_repair_a_saved_choice_and_undo() {
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(
        d.path(),
        "[[sets]]\nid='textures/a/wall'\nshader='absent' # keep\n",
    );
    assert!(m.export_hold().unwrap().contains("absent"));
    let v = wall(&m);
    assert_eq!(v.shader_choice.unwrap().id(), "absent");
    m.set_shader(WALL, Some("stone".parse().unwrap()));
    idle_long(&mut m);
    assert_eq!(m.plan_exit_code, None, "{}", m.status_line);
    assert_eq!(wall(&m).shader.unwrap().shader.id(), "stone");
    m.undo();
    idle_long(&mut m);
    assert!(m.export_hold().unwrap().contains("absent"));
    assert!(m.sets_doc.as_ref().unwrap().text().contains("# keep"));
}
#[test]
fn group_game_drop_uses_the_ending_and_rename_keeps_it() {
    use sdc_gui::model::sets::{editor_cells, DropOutcome};
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), "[[sets]]\nid='textures/a/wall'\nshader='wood'\n");
    let cells = editor_cells(&wall(&m));
    let file = m.root.as_ref().unwrap().join("textures/a/wood_grain.png");
    assert!(m
        .slot_menu(WALL, cells[1].kind)
        .iter()
        .any(|i| i.label.contains("wood_grain") && i.disabled.is_none()));
    let drop = m.drop_file_on_slot(WALL, cells[1].kind, &[file]);
    assert!(
        matches!(drop.outcome, DropOutcome::Joined),
        "{:?}",
        drop.outcome
    );
    idle_long(&mut m);
    assert!(editor_cells(&wall(&m))[1]
        .fill
        .item()
        .unwrap()
        .ends_with("wood_grain.png"));
    m.rename_set(WALL, "textures/a/cliff").unwrap();
    idle_long(&mut m);
    let v = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id.ends_with("cliff"))
        .unwrap();
    assert_eq!(v.shader.unwrap().shader.id(), "wood");
}

#[test]
fn group_game_a_diffuse_does_not_ask_for_mesh_evidence() {
    let d = tempfile::tempdir().unwrap();
    let m = group_window(d.path(), "");
    let keys = m.mesh_vote_keys();
    assert!(keys.iter().all(|k| !k.ends_with("/wall")), "{keys:?}");
}
#[test]
fn group_game_an_edit_never_follows_the_pbr_shader() {
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), "[[sets]]\nid='textures/a/wall'\nshader='stone'\n");
    let normal = "textures/a/wall_n.png";
    let before = m.project.as_ref().unwrap().file_value(normal, "subtype");
    m.set_field("textures/a/wall.png", "subtype", json!("pbr_albedo"));
    idle_long(&mut m);
    assert_eq!(
        m.project.as_ref().unwrap().file_value(normal, "subtype"),
        before
    );
    assert_eq!(
        m.item(normal)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .subtype,
        engine::config::Subtype::Gray
    );
    assert_eq!(wall(&m).shader.unwrap().shader.id(), "stone");
}

#[test]
fn group_game_rename_input_leaving_the_group_uses_the_ordinary_output() {
    use sdc_gui::model::{bulk::MenuAction, rename::plan_rename, Dialog};
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), "");
    m.click_item("textures/a/wall_detailp.png", false, false);
    m.run_menu(MenuAction::RenameInputs);
    let Some(Dialog::Rename(r)) = &mut m.dialog else {
        panic!("no dialog")
    };
    r.recipe.suffix = "_big".into();
    let Some(Dialog::Rename(r)) = &m.dialog else {
        unreachable!()
    };
    let plan = plan_rename(&m, r);
    assert_eq!(plan.rows[0].new, "textures/a/wall_big_detailp.png");
    // Moving just this member leaves its required _n behind.
    assert_eq!(plan.rows[0].output, "textures/a/wall_big_detailp.dds");
    assert!(m.apply_rename());
    idle_long(&mut m);
    assert!(m
        .item("textures/a/wall_detailp.png")
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .output
        .ends_with(&plan.rows[0].output));
}

#[test]
fn group_game_missing_map_points_to_the_right_slot() {
    use sdc_gui::model::{bottom::problems, nav::SlotTarget, sets::editor_cells};
    let d = tempfile::tempdir().unwrap();
    let m = group_window(d.path(), "[[sets]]\nid='textures/a/wall'\nshader='wood'\n");
    let v = wall(&m);
    let slot = editor_cells(&v)[1].kind;
    let rows = problems(&m);
    let p = rows
        .iter()
        .find(|p| {
            p.code == Some(engine::codes::Code::ShaderMissingMap) && p.text.contains("_grain")
        })
        .unwrap();
    assert_eq!(p.target, Some(SlotTarget::Slot(slot)));
    assert!(v.slot_label(slot).contains("required"));
}

#[test]
fn group_game_a_hand_pick_is_shown_alongside_the_slot_type() {
    use engine::config::Subtype;
    use sdc_gui::model::{labels::type_info, sets::editor_cells};
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), "");
    m.set_field("textures/a/wall_n.png", "subtype", json!("diffuse"));
    idle_long(&mut m);
    let v = wall(&m);
    let title = v.slot_label(editor_cells(&v)[1].kind);
    for st in [Subtype::Gray, Subtype::Diffuse] {
        assert!(title.contains(type_info(st).label), "{title}");
    }
}

#[test]
fn group_game_duplicate_uses_the_destination_ending() {
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), "[[sets]]\nid='textures/a/wall'\nshader='wood'\n");
    let outcome = m.drop_choice("textures/a/wood_grain.png", WALL, DropChoice::Duplicate);
    assert!(matches!(outcome, DropOutcome::Joined), "{outcome:?}");
    idle_long(&mut m);
    assert!(m.item("textures/a/wall_grain.png").is_some());
}

#[test]
fn group_game_bulk_menu_keeps_two_slots_of_one_type_apart() {
    use sdc_gui::model::bulk::{kind_chips, members_of};
    let d = tempfile::tempdir().unwrap();
    let m = group_window(d.path(), "");
    let keys = [wall(&m).key];
    let chips = kind_chips(&m, &keys);
    assert_eq!(chips.len(), 4, "{chips:?}");
    for (chip, end) in chips
        .iter()
        .skip(1)
        .zip(["the bare file", "_n", "_DetailP"])
    {
        assert!(chip.label.contains(end), "{chip:?}");
        assert_eq!(chip.members.len(), 1);
        assert_eq!(members_of(&m, &keys, chip.kind), chip.members);
    }
}

#[test]
fn groups_review_only_writers_can_claim_a_texture_set_id() {
    let d = tempfile::tempdir().unwrap();
    let root = crate::command_check::small(
        d.path(),
        "target='Trial'\n",
        r#"
[[sets]]
id="textures/a/rock"
shader="stone"
[sets.cs_txst]
edids=["Rock01"]
[[sets]]
id="textures/a/cliff"
shader="pbr"
[sets.cs_txst]
edids=["Rock01"]
"#,
    );
    for stem in [
        "rock",
        "rock_n",
        "rock_detailp",
        "cliff",
        "cliff_n",
        "cliff_rmaos",
    ] {
        support::flat(&root.join(format!("textures/a/{stem}.png")));
    }
    std::fs::write(d.path().join("Trial.toml"), GROUP_GAME).unwrap();
    let m = crate::settings_tab::target_window(&root, d.path());
    let pending = sdc_gui::model::cs_pbr_export::prepare(&m).unwrap();
    assert!(pending.refused.is_empty(), "{:?}", pending.notes);
    assert!(
        pending
            .files
            .iter()
            .any(|(path, _)| path.contains("Rock01")),
        "{:?}",
        pending.files
    );
    assert_eq!(
        m.sets_doc
            .as_ref()
            .unwrap()
            .text()
            .matches("Rock01")
            .count(),
        2
    );
}

#[test]
fn groups_review_a_longer_ending_in_another_group_cannot_empty_a_card() {
    use sdc_gui::model::sets::{editor_cells, set_views};
    let d = tempfile::tempdir().unwrap();
    let root = crate::command_check::small(
        d.path(),
        "target='Trial'\n",
        "[[sets]]\nid='textures/a/rock_detail'\nshader='g2'\n",
    );
    for stem in ["rock_detail", "rock_detail_p", "rock_detail_x"] {
        support::flat(&root.join(format!("textures/a/{stem}.png")));
    }
    std::fs::write(d.path().join("Trial.toml"),r#"schema_version=1
name="Trial"
based_on="cs"
newest_format="bc6h"
[[group]]
id="g1"
name="First"
slots=[{suffix="_detail_p",type="normal",required=true}]
[[group]]
id="g2"
name="Second"
slots=[{suffix="",type="diffuse",required=true},{suffix="_p",type="gray",required=true},{suffix="_x",type="gray",required=true}]
"#).unwrap();
    let m = crate::settings_tab::target_window(&root, d.path());
    let v = set_views(&m)
        .into_iter()
        .find(|v| v.id == "textures/a/rock_detail")
        .unwrap();
    let cells = editor_cells(&v);
    assert_eq!(cells[1].fill.item(), Some("textures/a/rock_detail_p.png"));
    assert_eq!(cells[0].fill.item(), Some("textures/a/rock_detail.png"));
}

#[test]
fn round2_set_shader_repairs_the_saved_pick_for_this_export() {
    let text = "[[sets]]\nid='textures/a/wall'\nshader=\"stone\" # keep\n";
    for save in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        let root = crate::command_check::small(&at, "", text);
        let file = root.join("sdc-project.toml");
        let out = "out";
        let mut args = vec![
            "export",
            ".",
            "-o",
            out,
            "--target",
            "cs",
            "--set",
            "set:wall.shader=default",
        ];
        if save {
            args.push("--save");
        }
        let (code, stdout, err) = ended(sdc(&root, &at.join("app"), &args).output().unwrap());
        assert_eq!(code, 0, "{stdout}{err}");
        assert!(root.join(out).join("textures/a/wall_n.dds").exists());
        let expected = if save {
            text.replace("stone", "default")
        } else {
            text.into()
        };
        assert_eq!(std::fs::read_to_string(&file).unwrap(), expected);
    }
}

const STONE: &str = "[[sets]]\nid='textures/a/wall'\nshader='stone'\n";

#[test]
fn round16_a_group_holds_its_record_without_reading_or_redirecting_it() {
    use sdc_gui::model::{sets, txst_map};
    let d = tempfile::tempdir().unwrap();
    let text = format!("{STONE}[sets.txst]\nplugin='a.esp'\nformid='1'\nedid='Wall'\nslot1='textures/s/redirect.dds'\nslot2='textures/a/other_n.dds'\n");
    let mut m = group_window(d.path(), &text);
    let v = wall(&m);
    assert!(v.is_group());
    assert!(m.record_ignored(&v));
    assert!(v
        .slots
        .keys()
        .all(|s| matches!(s, sets::SlotKind::Group(..))));
    assert!(txst_map::record_paths(&m, &sets::views(&m)).is_empty());
    assert!(m.sets_doc.as_ref().unwrap().text().starts_with(&text));
    m.set_shader(WALL, Some("default".parse().unwrap()));
    idle_long(&mut m);
    assert!(wall(&m).txst.is_some());
    assert!(!txst_map::record_paths(&m, &sets::views(&m)).is_empty());
}

#[test]
fn round16_only_untouched_shader_writes_give_way_to_group_slots() {
    for (shader, diffuse) in [("pbr", "pbr_albedo"), ("advanced_skin", "skin_albedo")] {
        let d = tempfile::tempdir().unwrap();
        let mut m = group_window(
            d.path(),
            "[[sets]]\nid='textures/a/wall'\nshader='default'\n",
        );
        let get = |m: &AppModel, key| m.project.as_ref().unwrap().file_value(key, "subtype");
        let bare = "textures/a/wall.png";
        let n = "textures/a/wall_n.png";
        m.set_shader(WALL, Some(shader.parse().unwrap()));
        idle_long(&mut m);
        assert_eq!(get(&m, bare), Some(json!(diffuse)));
        let before = get(&m, n);
        m.set_shader(WALL, Some("stone".parse().unwrap()));
        idle_long(&mut m);
        assert_eq!(get(&m, bare), None);
        assert_eq!(get(&m, n), None);
        assert_eq!(
            m.item(n).unwrap().job.as_ref().unwrap().profile.subtype,
            engine::config::Subtype::Gray
        );
        m.undo();
        idle_long(&mut m);
        assert_eq!(get(&m, bare), Some(json!(diffuse)));
        assert_eq!(get(&m, n), before);
        m.redo();
        idle_long(&mut m);
        m.set_shader(WALL, Some(shader.parse().unwrap()));
        idle_long(&mut m);
        assert_eq!(get(&m, bare), Some(json!(diffuse)));
        assert_eq!(get(&m, n), before);
        m.undo();
        idle_long(&mut m);
        assert_eq!(get(&m, bare), None);
        assert!(wall(&m).is_group());
        m.redo();
        idle_long(&mut m);
        m.set_field(n, "subtype", json!("diffuse"));
        idle_long(&mut m);
        m.set_shader(WALL, Some("stone".parse().unwrap()));
        idle_long(&mut m);
        assert_eq!(get(&m, n), Some(json!("diffuse")));
    }
}

#[test]
fn round16_output_name_missing_and_shared_files_survive_on_group_cards() {
    let d = tempfile::tempdir().unwrap();
    let text = format!(
        "{STONE}output_name='custom'\nadd=['textures/a/notes.txt']\nshare=['textures/a/other_ao.png']\n"
    );
    // A file present on disk but absent from the plan stays missing (HE2).
    let root = crate::command_check::small(d.path(), "target='Trial'\n", &text);
    std::fs::write(root.join("textures/a/notes.txt"), "x").unwrap();
    for f in ["wall.png", "wall_detailp.png", "other_ao.png"] {
        support::flat(&root.join("textures/a").join(f));
    }
    std::fs::write(d.path().join("Trial.toml"), GROUP_GAME).unwrap();
    let mut m = crate::settings_tab::target_window(&root, d.path());
    let v = wall(&m);
    assert!(!v.missing.is_empty());
    assert!(v.shared_helpers.iter().any(|f| f.ends_with("other_ao.png")));
    assert_eq!(m.output_name_of(WALL).as_deref(), Some("custom"));
    assert!(sdc_gui::model::sets::output_name_paths(&m, &[v])
        .iter()
        .any(|(_, p)| p.ends_with("custom_n.dds")));
    m.stop_sharing(WALL, "textures/a/other_ao.png").unwrap();
    m.set_output_name(WALL, Some("second")).unwrap();
    idle_long(&mut m);
    assert!(wall(&m).shared_helpers.is_empty());
    assert_eq!(m.output_name_of(WALL).as_deref(), Some("second"));
}

#[test]
fn round16_cm_neither_warns_nor_hides_a_group_in_no_json() {
    use sdc_gui::model::{cm_json, sets_filter};
    let d = tempfile::tempdir().unwrap();
    let m = group_window(d.path(), &format!("{STONE}[sets.cm]\nexport=true\n"));
    let cm = cm_json::prepare(&m).unwrap();
    assert!(cm.notes.is_empty(), "{:?}", cm.notes);
    assert!(!sets_filter::writes_json(&m, &wall(&m)));
}

#[test]
fn round16_dormant_blocks_are_neither_source_nor_destination_for_copy() {
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), &format!("{STONE}[sets.cm]\nglossiness=80\nexport=true\n[sets.cs_txst]\nedids=['Wall']\n[[sets]]\nid='textures/a/other'\n[sets.cm]\nglossiness=20\nexport=false\n"));
    let before = m.sets_doc.as_ref().unwrap().text();
    let rows = m.json_rows("textures/a/other");
    assert!(!rows.is_empty());
    assert!(m.json_rows(WALL).is_empty());
    m.apply_copy_set_json("textures/a/other", true, &[WALL.into()], &rows);
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), before);
    assert!(sdc_gui::model::sets::cs_txst_sets(&m).is_empty());
}

#[test]
fn round16_duplicate_leaves_the_type_to_the_group() {
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), "[[sets]]\nid='textures/a/wall'\nshader='wood'\n");
    m.set_field("textures/a/wood_grain.png", "subtype", json!("normal"));
    idle_long(&mut m);
    let out = m.drop_choice("textures/a/wood_grain.png", WALL, DropChoice::Duplicate);
    assert!(matches!(out, DropOutcome::Joined), "{out:?}");
    idle_long(&mut m);
    let k = "textures/a/wall_grain.png";
    assert_eq!(m.project.as_ref().unwrap().file_value(k, "subtype"), None);
    assert_eq!(
        m.item(k).unwrap().job.as_ref().unwrap().profile.subtype,
        engine::config::Subtype::Gray
    );
}

#[test]
fn round16_a_bare_duplicate_must_really_fill_the_bare_slot() {
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), STONE);
    m.rename_set(WALL, "textures/a/rock_n").unwrap();
    idle_long(&mut m);
    let item = "textures/a/wood_grain.png";
    let out = m.drop_choice(item, "textures/a/rock_n", DropChoice::Duplicate);
    let result = match out {
        DropOutcome::AskReplace { kind, existing } => m.drop_replace(
            item,
            "textures/a/rock_n",
            DropChoice::Duplicate,
            kind,
            &existing,
        ),
        DropOutcome::Refused(s) => Err(s),
        other => panic!("{other:?}"),
    };
    let why = result.unwrap_err();
    assert!(why.contains("bare") && why.contains("_n"), "{why}");
    assert!(!m
        .root
        .as_ref()
        .unwrap()
        .join("textures/a/rock_n.png")
        .exists());
}

#[test]
fn round16_assign_cannot_take_a_real_sets_member_without_asking() {
    use sdc_gui::model::sets::editor_cells;
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), "[[sets]]\nid='textures/a/wall'\nshader='wood'\n[[sets]]\nid='textures/a/wood'\nshader='wood'\n");
    let slot = editor_cells(&wall(&m))[1].kind;
    let item = "textures/a/wood_grain.png";
    assert!(!m
        .slot_menu(WALL, slot)
        .iter()
        .any(|i| i.label.contains("wood_grain") && i.disabled.is_none()));
    assert!(m.move_into_slot(item, WALL, slot).is_err());
}

#[test]
fn round16_rename_predictions_agree_with_a_fresh_plan() {
    use sdc_gui::model::{bulk::MenuAction, rename::plan_rename, Dialog};
    for end in ["normal", "y"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = group_window(d.path(), "");
        let old = "textures/a/wall_detailp.png";
        let new = format!("textures/a/wall_{end}.png");
        m.click_item(old, false, false);
        m.run_menu(MenuAction::RenameInputs);
        let Some(Dialog::Rename(r)) = &mut m.dialog else {
            panic!()
        };
        r.typed.insert(old.into(), new.clone());
        let Some(Dialog::Rename(r)) = &m.dialog else {
            panic!()
        };
        let row = &plan_rename(&m, r).rows[0];
        assert!(!row
            .warning
            .as_deref()
            .unwrap_or_default()
            .contains("bare file"));
        if end == "normal" {
            assert!(row.problem.is_some(), "{row:?}");
        }
        let root = m.root.clone().unwrap();
        std::fs::rename(root.join(old), root.join(&new)).unwrap();
        if end == "normal" {
            std::fs::remove_file(root.join("textures/a/wall_n.png")).unwrap();
        }
        let again = crate::settings_tab::target_window(&root, d.path());
        let actual = &again.item(&new).unwrap().job.as_ref().unwrap().output;
        assert!(actual.ends_with(&row.output), "{row:?} vs {actual:?}");
    }
}

#[test]
fn round16_the_bare_slot_names_a_group_and_carries_the_saved_pick() {
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), STONE);
    assert!(m.input_name_of(WALL).is_some());
    m.set_input_name(WALL, "textures/a/cliff").unwrap();
    idle_long(&mut m);
    let text = m.sets_doc.as_ref().unwrap().text();
    assert!(
        text.contains("textures/a/cliff") && text.contains("stone"),
        "{text}"
    );
    assert!(m
        .item("textures/a/wall_detailp.png")
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .output
        .ends_with("cliff_DetailP.dds"));
}

#[test]
fn round16_cards_and_restored_filters_know_the_group() {
    use sdc_gui::model::sets::{badge_text, kind_text};
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(d.path(), STONE);
    let v = wall(&m);
    for label in [badge_text(&m, &v), kind_text(&m, &v)] {
        assert!(
            label.contains("Carved stone") || label.contains("group"),
            "{label}"
        );
    }
    m.settings.layout.sets_shader = Some("stone".into());
    sdc_gui::layout::restore_model(
        &m.settings.layout,
        &mut m.filter,
        &mut m.prefs,
        &mut m.sets_filter,
        &mut sdc_gui::model::view::ViewState::default(),
    );
    assert_eq!(m.sets_filter.shader.unwrap().id(), "stone");
}

#[test]
fn round16_replace_notices_a_second_group_member() {
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    let d = tempfile::tempdir().unwrap();
    let root = crate::command_check::small(
        d.path(),
        "target='Trial'\n",
        &format!("{STONE}add=['textures/a/another_n.png']\n"),
    );
    for f in [
        "wall.png",
        "wall_detailp.png",
        "another_n.png",
        "zinc_n.png",
    ] {
        support::flat(&root.join("textures/a").join(f));
    }
    std::fs::write(d.path().join("Trial.toml"), GROUP_GAME).unwrap();
    let mut m = crate::settings_tab::target_window(&root, d.path());
    let key = "textures/a/zinc_n.png";
    let choice = DropChoice::Move;
    let DropOutcome::AskReplace { kind, existing } = m.drop_choice(key, WALL, choice) else {
        panic!("not replacing")
    };
    m.drop_replace(key, WALL, choice, kind, &existing).unwrap();
    assert!(m.messages.entries().any(|e| e.text.contains("still fills")));
}

#[test]
fn round16_copy_does_not_change_a_groups_saved_values() {
    let d = tempfile::tempdir().unwrap();
    let mut m=group_window(d.path(),&format!("{STONE}[sets.cm]\nglossiness=80\n[[sets]]\nid='textures/a/other'\n[sets.cm]\nglossiness=20\n"));
    let rows = m.json_rows("textures/a/other");
    assert!(!rows.is_empty());
    let before = m.sets_doc.as_ref().unwrap().text();
    m.apply_copy_set_json("textures/a/other", true, &[WALL.into()], &rows);
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), before);
}

#[test]
fn round16_an_unknown_slot_ending_is_not_the_bare_file() {
    use sdc_gui::model::{bulk::MenuAction, rename::plan_rename, Dialog};
    let d = tempfile::tempdir().unwrap();
    let root = crate::command_check::small(d.path(), "target='Trial'\n", "");
    for f in ["rock.png", "rock_x.png"] {
        support::flat(&root.join("textures/a").join(f));
    }
    std::fs::write(
        d.path().join("Trial.toml"),
        GROUP_GAME
            .replace("{suffix=\"_n\",type=\"gray\",required=true},", "")
            .replace("_DetailP", "_x"),
    )
    .unwrap();
    let mut m = crate::settings_tab::target_window(&root, d.path());
    let key = "textures/a/rock_x.png";
    m.click_item(key, false, false);
    m.run_menu(MenuAction::RenameInputs);
    let Some(Dialog::Rename(r)) = &mut m.dialog else {
        panic!()
    };
    r.typed.insert(key.into(), "textures/a/rock_y.png".into());
    let Some(Dialog::Rename(r)) = &m.dialog else {
        panic!()
    };
    let row = &plan_rename(&m, r).rows[0];
    assert!(
        row.warning
            .as_ref()
            .is_some_and(|w| !w.contains("bare file")),
        "{row:?}"
    );
}

#[test]
fn round16_rename_inputs_follows_the_bare_file_to_a_referenced_id() {
    use sdc_gui::model::{rename::RenameMode, Dialog};
    let d = tempfile::tempdir().unwrap();
    let mut m = group_window(
        d.path(),
        &format!("[project]\norder=['textures/a/new_wall']\n{STONE}"),
    );
    m.click_item("textures/a/wall.png", false, false);
    m.open_rename(RenameMode::Inputs);
    let Some(Dialog::Rename(r)) = &mut m.dialog else {
        panic!()
    };
    r.recipe.prefix = "new_".into();
    assert!(m.apply_rename());
    idle_long(&mut m);
    let entries = m.sets_doc.as_ref().unwrap().entries();
    assert!(
        entries.iter().any(|e| e.id == "textures/a/new_wall"
            && e.shader.as_ref().is_some_and(|s| s.id() == "stone")),
        "{entries:?}"
    );
}

#[test]
fn round16_automatic_group_holds_the_saved_blocks_until_a_builtin_is_picked() {
    use sdc_gui::model::{cs_pbr::Kind, xpmf_json};
    let d = tempfile::tempdir().unwrap();
    let saved="[[sets]]\nid='textures/a/wall'\n[sets.cs_txst]\nedids=['Wall'] # keep\n[sets.cm]\nexport=true\n[sets.xpmf]\npbr=true\n";
    let mut m = group_window(d.path(), saved);
    assert!(wall(&m).is_group());
    assert!(m.cs_block(WALL, Kind::Txst).is_none());
    assert!(xpmf_json::prepare(&m).is_none());
    let before = m.sets_doc.as_ref().unwrap().text();
    m.remove_cs_block(WALL, Kind::Txst);
    m.set_cm_export(WALL, false);
    m.set_xpmf_on(WALL, false);
    m.set_json_value(WALL, "emissive", Some(json!(true)));
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), before);
    m.set_shader(WALL, Some("default".parse().unwrap()));
    idle_long(&mut m);
    assert_eq!(m.cs_block(WALL, Kind::Txst).unwrap().edids, ["Wall"]);
    assert!(m.cm_block(WALL).unwrap().export);
    assert!(m.sets_doc.as_ref().unwrap().text().contains("# keep"));
}

const STONEWALL: &str = "architecture/stone/stonewall";
const STONE_TARGET: &str = r#"
schema_version=1
name="Trial"
based_on="cs"
newest_format="bc6h"
[[group]]
id="stone"
name="Stone"
slots=[
 {suffix="",type="diffuse",required=true},
 {suffix="_n",type="normal"},
 {suffix="_detailp",type="gray",required=true},
 {suffix="_m",type="gray"}
]
"#;

fn stone_window(dir: &Path, target: &str) -> AppModel {
    let root = dir.join("textures");
    for tail in ["", "_n"] {
        let path = root.join(format!("{STONEWALL}{tail}.png"));
        support::flat(&path);
    }
    image::RgbImage::from_fn(256, 256, |x, _| image::Rgb([(x / 2) as u8, 40, 40]))
        .save(root.join(format!("{STONEWALL}_m.png")))
        .unwrap();
    std::fs::write(dir.join("Trial.toml"), target).unwrap();
    crate::settings_tab::target_window(&root, dir)
}

#[test]
fn group_transitions_stonewall_mask_follows_the_picked_group() {
    use engine::config::Subtype;
    let d = tempfile::tempdir().unwrap();
    let mut m = stone_window(d.path(), STONE_TARGET);
    m.set_target_id("Trial".parse().unwrap());
    idle_long(&mut m);
    m.save().unwrap();
    drop(m);
    let mut m = crate::settings_tab::target_window(&d.path().join("textures"), d.path());
    let key = format!("{STONEWALL}_m.png");
    let ty = |m: &AppModel| m.item(&key).unwrap().job.as_ref().unwrap().profile.subtype;
    assert_eq!(ty(&m), Subtype::Envmask);
    m.set_shader(STONEWALL, Some("stone".parse().unwrap()));
    idle_long(&mut m);
    assert_eq!(
        ty(&m),
        Subtype::Gray,
        "{}\n{}",
        m.project.as_ref().unwrap().text(),
        m.sets_doc.as_ref().unwrap().text()
    );
    m.undo();
    matches_full_plan(&mut m, "undo");
    assert_eq!(ty(&m), Subtype::Envmask);
    m.redo();
    matches_full_plan(&mut m, "redo");
    assert_eq!(ty(&m), Subtype::Gray);
}

pub(crate) fn matches_full_plan(m: &mut AppModel, step: &str) {
    use engine::api::CancelToken;
    use engine::events::{Reporter, VecSink};
    use engine::policy::ResolvedJob;
    idle_long(m);
    let mut req = m.request().unwrap();
    req.plan_only = true;
    req.command_targets = None;
    let events = std::sync::Arc::new(VecSink::default());
    let rep = Reporter::new(events.clone(), "fresh");
    let session = engine::session::Session::new().unwrap();
    let full = session.plan(req, &rep, &CancelToken::default()).unwrap();
    let jobs = |jobs: Vec<&ResolvedJob>| {
        let mut rows = jobs
            .into_iter()
            .map(|j| {
                (
                    j.input.clone(),
                    j.profile.subtype,
                    j.profile.format,
                    j.output.clone(),
                    j.warnings.clone(),
                )
            })
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    };
    assert!(!full.jobs.is_empty(), "{step}");
    assert_eq!(
        jobs(m.items.iter().filter_map(|i| i.job.as_ref()).collect()),
        jobs(full.jobs.iter().collect()),
        "{step}"
    );
    let view = sdc_gui::model::items::PlanView::build(
        &full,
        &events.take(),
        &session,
        m.root.as_deref().unwrap(),
    );
    let warnings = |sets: &[sdc_gui::model::items::SetItem]| {
        sets.iter()
            .map(|s| (s.key.clone(), s.warnings.clone()))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(warnings(&m.sets), warnings(&view.sets), "{step}");
}

fn check_stone_slots(m: &AppModel, step: &str, expected: &[&str]) {
    for (suffix, ty) in ["", "_n", "_m", "_detailp"].into_iter().zip(expected) {
        let key = format!("{STONEWALL}{suffix}.png");
        let job = m.item(&key).unwrap().job.as_ref().unwrap();
        assert_eq!(
            json!(job.profile.subtype),
            json!(ty),
            "{step}, {key}: {:?}\n{}",
            job.provenance.get("subtype"),
            m.project.as_ref().unwrap().text()
        );
    }
}

fn other_slots() -> String {
    STONE_TARGET
        .replace("diffuse", "gray")
        .replace("normal", "diffuse")
        + r#"
[[group]]
id="other"
name="Other"
slots=[
 {suffix="",type="normal",required=true},
 {suffix="_n",type="gray"},
 {suffix="_m",type="diffuse"},
 {suffix="_other",type="normal",required=true}
]
"#
}

#[test]
fn group_transitions_picks_reload_and_leave_match_full_plans() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stone_window(d.path(), &other_slots());
    m.set_target_id("Trial".parse().unwrap());
    matches_full_plan(&mut m, "mode");
    check_stone_slots(&m, "mode", &["diffuse", "normal", "envmask"]);
    for (pick, expected) in [
        ("stone", ["gray", "diffuse", "gray"]),
        ("other", ["normal", "gray", "diffuse"]),
        ("envmap", ["diffuse", "normal", "envmask"]),
        ("stone", ["gray", "diffuse", "gray"]),
    ] {
        m.set_shader(STONEWALL, Some(pick.parse().unwrap()));
        matches_full_plan(&mut m, pick);
        check_stone_slots(&m, pick, &expected);
    }
    let changed = other_slots().replace(
        "suffix=\"_m\",type=\"gray\"",
        "suffix=\"_M\",type=\"normal\"",
    );
    std::fs::write(d.path().join("Trial.toml"), changed).unwrap();
    m.replan();
    matches_full_plan(&mut m, "reload");
    check_stone_slots(&m, "reload", &["gray", "diffuse", "normal"]);
    m.set_shader(STONEWALL, None);
    matches_full_plan(&mut m, "back to Auto");
    check_stone_slots(&m, "back to Auto", &["diffuse", "normal", "envmask"]);
}

#[test]
fn group_transitions_auto_after_discovery_edits_and_mode_match_full_plans() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stone_window(d.path(), &other_slots());
    m.set_target_id("Trial".parse().unwrap());
    matches_full_plan(&mut m, "mode");
    let detail = format!("{STONEWALL}_detailp.png");
    support::flat(&d.path().join("textures").join(&detail));
    m.replan();
    let grouped = |m: &mut AppModel, step: &str| {
        matches_full_plan(m, step);
        let job = m.item(&detail).unwrap().job.as_ref().unwrap();
        assert_eq!(
            job.shader.as_ref().unwrap().provenance.to_string(),
            "auto:group",
            "{step}"
        );
        check_stone_slots(m, step, &["gray", "diffuse", "gray", "gray"]);
    };
    grouped(&mut m, "new file");
    m.remove_member(STONEWALL, &detail).unwrap();
    matches_full_plan(&mut m, "removed required member");
    check_stone_slots(
        &m,
        "removed required member",
        &["diffuse", "normal", "envmask"],
    );
    m.edit_docs("Add to set", None, true, |_, doc| {
        doc.add_member(STONEWALL, &detail)
    });
    grouped(&mut m, "member added");
    m.set_target(engine::config::Target::Cs);
    matches_full_plan(&mut m, "cs");
    check_stone_slots(&m, "cs", &["diffuse", "normal", "envmask"]);
    m.set_target_id("Trial".parse().unwrap());
    grouped(&mut m, "mode restored");
}

#[test]
fn group_transitions_same_type_chosen_by_hand_is_not_automatic() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stone_window(d.path(), &other_slots());
    let key = format!("{STONEWALL}_m.png");
    m.set_field(&key, "subtype", json!("envmask"));
    idle_long(&mut m);
    m.set_target_id("Trial".parse().unwrap());
    idle_long(&mut m);
    m.set_shader(STONEWALL, Some("stone".parse().unwrap()));
    matches_full_plan(&mut m, "hand pick");
    check_stone_slots(&m, "hand pick", &["gray", "diffuse", "envmask"]);
}
