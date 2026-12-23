//! Which `[files]` table of `sdc.toml` an edit of a packed texture reaches, for every setting (Note PU11): its own, never
//! the one its key names once the dot in it is read as a file extension.
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use engine::codes::Code;
use engine::config::{AlphaPolicy, ColorTag, Format, GreenConvention, PackRecipe, RawMap};
use image::{GrayImage, Luma, Rgb, RgbImage, Rgba, RgbaImage};
use sdc_gui::model::bulk::{bulk_fields, plan_bulk_edit, BulkOp, Change};
use sdc_gui::model::pack_fills::{fill_rows, FillRow};
use sdc_gui::model::{Answer, AppModel};
use sdc_gui::worker::WorkerMsg;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::Path;
use support::idle;

const ROCK: &str = "pbr/rock_rmaos";
/// Its key without what follows the last dot is [`ROCK`].
const DOTTED: &str = "pbr/rock_rmaos.v2_rmaos";
const IRON: &str = "pbr/iron_rmaos";
/// Packed under the name of a file that is there too, so no `[files]` name is its alone.
const TIN: &str = "pbr/tin_rmaos";
const WALL: &str = "pbr/wall.png";

const EFFORT: &str = "encoder.effort";
const WEIGHTS: &str = "encoder.bc7_weights";
const ACK: Code = Code::PackSizeMismatch;

/// The packed sets `rock`, `rock_rmaos.v2`, `iron` and `tin` and a lone diffuse, with `more` in `sdc.toml`.
fn project(dir: &Path, more: &str) -> AppModel {
    let pbr = dir.join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    let mut toml = String::from("[subtypes.rmaos]\nformat = \"bc7\"\n");
    let mut colour = |n: &str, st: &str| {
        RgbImage::from_fn(16, 16, |x, _| Rgb([(x * 16) as u8, 90, 90]))
            .save(pbr.join(format!("{n}.png")))
            .unwrap();
        writeln!(toml, "[files.\"pbr/{n}.png\"]\nsubtype = \"{st}\"").unwrap();
    };
    for base in ["rock", "rock_rmaos.v2", "iron", "tin"] {
        colour(base, "pbr_albedo");
        let end = if base == "tin" {
            "specular"
        } else {
            "roughness"
        };
        GrayImage::from_fn(16, 16, |x, _| Luma([(x * 9) as u8]))
            .save(pbr.join(format!("{base}_{end}.png")))
            .unwrap();
    }
    colour("wall", "diffuse");
    RgbaImage::from_pixel(16, 16, Rgba([120, 0, 200, 255]))
        .save(pbr.join("tin_rmaos.png"))
        .unwrap();
    let root = dir.join("textures");
    std::fs::write(root.join("sdc.toml"), toml + more).unwrap();
    let mut m = support::opened_as_the_app(root, dir.join("export"));
    support::open_texture_groups(&mut m);
    for key in [ROCK, DOTTED, IRON, TIN] {
        let job = m.item(key).and_then(|i| i.job.as_ref());
        assert!(job.is_some_and(|j| j.pack.is_some()), "premise: {key}");
    }
    m
}

fn text(m: &AppModel) -> String {
    m.project.as_ref().unwrap().text()
}

/// What the landed plan resolves for `key`: a value of its profile, or whether [`ACK`] is allowed there.
fn planned(m: &AppModel, key: &str, field: &str) -> Value {
    let job = m.item(key).and_then(|i| i.job.as_ref()).expect("a job");
    let p = serde_json::to_value(&job.profile).unwrap();
    let at = format!("/{}", field.replace('.', "/"));
    p.pointer(&at).cloned().unwrap_or(Value::Null)
}

type Edit = fn(&mut AppModel, &str);

/// One row: its name, the field the plan is read by, the value of the other texture's table, the edit, the value it
/// gives, the lines it writes into a new table, and the reset.
struct Row {
    name: &'static str,
    field: &'static str,
    other: Value,
    edit: Edit,
    want: Value,
    lines: &'static str,
    reset: Option<Edit>,
}

/// Every field of the rows, as another texture's table holds them.
const HELD: &str = "encoder = { effort = \"max\", bc7_weights = \"alpha4\", perceptual = false, channel_guard = { g = true } }\n\
    resize = \"half\"\nresize_floor = 4\nformat = \"rgba8\"\ncolor.tag = \"unorm\"\nalpha = { policy = \"remove\" }\n\
    channels = { green_convention = \"directx\" }\nmips = { levels = 2, filter = \"box\" }\npacking.fill.ao = 7\n";

fn rows() -> Vec<Row> {
    vec![
        Row {
            name: "Effort",
            field: EFFORT,
            other: json!("max"),
            edit: |m, k| m.set_field(k, EFFORT, json!("fast")),
            want: json!("fast"),
            lines: "encoder.effort = \"fast\"\n",
            reset: Some(|m, k| m.clear_field(k, EFFORT)),
        },
        Row {
            name: "Resize",
            field: "resize",
            other: json!("half"),
            edit: |m, k| m.set_field(k, "resize", json!("quarter")),
            want: json!("quarter"),
            lines: "resize = \"quarter\"\n",
            reset: Some(|m, k| m.clear_field(k, "resize")),
        },
        Row {
            name: "Levels",
            field: "mips.levels",
            other: json!(2),
            edit: |m, k| m.set_field(k, "mips.levels", json!(3)),
            want: json!(3),
            lines: "mips.levels = 3\n",
            reset: Some(|m, k| m.clear_field(k, "mips.levels")),
        },
        Row {
            name: "Format",
            field: "format",
            other: json!("rgba8"),
            edit: |m, k| m.set_format(k, Format::Bc1, ColorTag::Unorm),
            want: json!("bc1"),
            lines: "format = \"bc1\"\ncolor.tag = \"unorm\"\n",
            reset: Some(|m, k| m.clear_field(k, "format")),
        },
        Row {
            name: "Alpha",
            field: "alpha.policy",
            other: json!("remove"),
            edit: |m, k| m.set_alpha(k, AlphaPolicy::Data),
            want: json!("data"),
            lines: "alpha.policy = \"data\"\n",
            reset: Some(|m, k| m.clear_alpha(k)),
        },
        Row {
            name: "weighting",
            field: WEIGHTS,
            other: json!("alpha4"),
            edit: |m, k| m.set_field(k, WEIGHTS, json!("alpha8")),
            want: json!("alpha8"),
            lines: "encoder.bc7_weights = \"alpha8\"\n",
            reset: Some(|m, k| m.clear_field(k, WEIGHTS)),
        },
        Row {
            name: "Channel guard",
            field: "encoder.channel_guard.g",
            other: json!(true),
            edit: |m, k| m.set_field(k, "encoder.channel_guard.r", json!(true)),
            want: Value::Null,
            lines: "encoder.channel_guard.r = true\n",
            reset: Some(|m, k| m.clear_field(k, "encoder.channel_guard")),
        },
        Row {
            name: "a decision",
            field: "alpha.policy",
            other: json!("remove"),
            edit: |m, k| m.decide(k, Answer::Alpha(AlphaPolicy::Data)),
            want: json!("data"),
            lines: "alpha.policy = \"data\"\n",
            reset: None,
        },
        Row {
            name: "Green",
            field: "channels.green_convention",
            other: json!("directx"),
            edit: |m, k| m.decide(k, Answer::Green(GreenConvention::Opengl)),
            want: json!("opengl"),
            lines: "channels.green_convention = \"opengl\"\n",
            reset: None,
        },
        Row {
            name: "a fill",
            field: "packing.fill.ao",
            other: json!(7),
            edit: |m, k| m.set_pack_fill(k, RawMap::Ao, Some(99)),
            want: json!(99),
            lines: "packing.fill.ao = 99\n",
            reset: Some(|m, k| m.set_pack_fill(k, RawMap::Ao, None)),
        },
        Row {
            name: "one bulk edit",
            field: EFFORT,
            other: json!("max"),
            edit: |m, k| m.apply_bulk_edit(&[k.to_string()], EFFORT, BulkOp::Set(json!("fast"))),
            want: json!("fast"),
            lines: "encoder.effort = \"fast\"\n",
            reset: Some(|m, k| m.apply_bulk_edit(&[k.to_string()], EFFORT, BulkOp::Clear)),
        },
        Row {
            name: "bulk Effort over formats",
            field: EFFORT,
            other: json!("max"),
            edit: |m, k| m.apply_bulk_effort(&[k.to_string()], "fast"),
            want: json!("fast"),
            lines: "encoder.effort = \"fast\"\n",
            reset: None,
        },
    ]
}

/// The failures of every case together, so one run on the old code shows each row.
fn none_failed(failed: Vec<String>) {
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

/// Only `rock_rmaos` has a table. Catches an edit or a reset of `rock_rmaos.v2_rmaos` that lands there, and a second undo
/// step.
#[test]
fn an_edit_leaves_the_table_of_the_texture_before_the_dot_alone() {
    let mut failed = vec![];
    for r in rows() {
        let d = tempfile::tempdir().unwrap();
        // BC7 has the Effort, weighting and guard rows; the other table's format is not this texture's.
        let mut m = project(d.path(), &format!("[files.\"{ROCK}\"]\n{HELD}"));
        let before = text(&m);
        let inherited = planned(&m, DOTTED, r.field);
        assert_eq!(planned(&m, ROCK, r.field), r.other, "premise: {}", r.name);
        assert_ne!(inherited, r.want, "premise: {}", r.name);
        let check =
            |failed: &mut Vec<String>, m: &AppModel, what: &str, want_text: &str, want: &Value| {
                if text(m) != want_text {
                    failed.push(format!("{} {what}: sdc.toml is\n{}", r.name, text(m)));
                }
                let got = [ROCK, DOTTED].map(|k| planned(m, k, r.field));
                if got != [r.other.clone(), want.clone()] {
                    failed.push(format!("{} {what}: planned {got:?}", r.name));
                }
            };
        if let Some(reset) = r.reset {
            reset(&mut m, DOTTED);
            idle(&mut m);
            check(
                &mut failed,
                &m,
                "reset with nothing of its own",
                &before,
                &inherited,
            );
        }
        let steps = m.history.undo.len();
        (r.edit)(&mut m, DOTTED);
        idle(&mut m);
        let after = format!("{before}\n[files.\"{DOTTED}\"]\n{}", r.lines);
        // The guard row's tick is another channel than the one read.
        let want = if r.want.is_null() {
            &inherited
        } else {
            &r.want
        };
        check(&mut failed, &m, "edit", &after, want);
        if m.history.undo.len() != steps + 1 {
            failed.push(format!("{}: {} steps", r.name, m.history.undo.len()));
        }
        m.undo();
        idle(&mut m);
        check(&mut failed, &m, "undo", &before, &inherited);
        m.redo();
        idle(&mut m);
        if let Some(reset) = r.reset {
            reset(&mut m, DOTTED);
            idle(&mut m);
            check(&mut failed, &m, "reset", &before, &inherited);
        }
    }
    none_failed(failed);
}

/// `HELD` but its format, one line per field.
const LINES: &str = "encoder.effort = \"max\"\nencoder.bc7_weights = \"alpha4\"\nencoder.perceptual = false\n\
    encoder.channel_guard.g = true\nresize = \"half\"\nresize_floor = 4\nalpha.policy = \"remove\"\n\
    channels.green_convention = \"directx\"\nmips.levels = 2\nmips.filter = \"box\"\npacking.fill.ao = 7\n";

/// `table` with `lines` in place of the lines of the same fields, else at its end, and without the fields `gone`.
fn with_lines(table: &str, lines: &str, gone: &[&str]) -> String {
    let field = |l: &str| l.split(" = ").next().unwrap().to_string();
    let mut new: Vec<&str> = lines.lines().collect();
    let mut out = String::new();
    for l in table.lines().filter(|l| !gone.contains(&&*field(l))) {
        let at = new.iter().position(|n| field(n) == field(l));
        writeln!(out, "{}", at.map_or(l, |i| new.remove(i))).unwrap();
    }
    new.iter().for_each(|l| writeln!(out, "{l}").unwrap());
    out
}

/// The table spelled `iron_rmaos.png` is the texture's own, and the engine applies it after `iron_rmaos`. Catches a pick
/// it overrides, a second table, and a reset that leaves a field of the row or takes another row's.
#[test]
fn an_edit_and_a_reset_reach_the_table_under_the_full_name() {
    let full = format!("{IRON}.png");
    let mut failed = vec![];
    for r in rows() {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), &format!("[files.\"{full}\"]\n{LINES}"));
        let rest = text(&m);
        let head = rest.strip_suffix(LINES).expect("the last table");
        let steps = m.history.undo.len();
        (r.edit)(&mut m, IRON);
        idle(&mut m);
        // BC1 has no BC7 weighting, so the format pick takes it along.
        let hidden: &[&str] = if r.name == "Format" { &[WEIGHTS] } else { &[] };
        let table = if r.name == "Channel guard" {
            // The document keeps the channels together.
            let g = "encoder.channel_guard.g = true\n";
            LINES.replace(g, &format!("{g}{}", r.lines))
        } else {
            with_lines(LINES, r.lines, hidden)
        };
        if text(&m) != format!("{head}{table}") {
            failed.push(format!("{}: sdc.toml is\n{}", r.name, text(&m)));
        }
        let got = planned(&m, IRON, r.field);
        if !r.want.is_null() && got != r.want {
            failed.push(format!("{}: planned {got}", r.name));
        }
        if m.history.undo.len() != steps + 1 {
            failed.push(format!("{}: {} steps", r.name, m.history.undo.len()));
        }
        if let Some(reset) = r.reset {
            reset(&mut m, IRON);
            idle(&mut m);
            let mut gone: Vec<&str> = (r.lines.lines())
                .map(|l| l.split(" = ").next().unwrap())
                .collect();
            gone.extend(match r.name {
                "weighting" => &["encoder.perceptual"][..],
                "Channel guard" => &["encoder.channel_guard.g"],
                _ => &[],
            });
            if text(&m) != format!("{head}{}", with_lines(&table, "", &gone)) {
                failed.push(format!("{}: reset to\n{}", r.name, text(&m)));
            }
            m.undo();
            idle(&mut m);
        }
        m.undo();
        idle(&mut m);
        if text(&m) != rest {
            failed.push(format!("{}: undone to\n{}", r.name, text(&m)));
        }
    }
    none_failed(failed);
}

/// The engine allows a code any matching table lists, so an acknowledgement adds to the texture's own table alone.
#[test]
fn an_acknowledgement_is_written_to_the_textures_own_table() {
    let other = "allow = [\"FMT-BC1-ALPHA\"]\n";
    let line = format!("allow = [\"{}\"]\n", ACK.as_str());
    let both = {
        let mut l = ["FMT-BC1-ALPHA", ACK.as_str()];
        l.sort_by_key(|c| Code::parse(c));
        format!("allow = [\"{}\", \"{}\"]\n", l[0], l[1])
    };
    for (table, key, want) in [
        (
            ROCK.to_string(),
            DOTTED,
            format!("{other}\n[files.\"{DOTTED}\"]\n{line}"),
        ),
        (format!("{IRON}.png"), IRON, both),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), &format!("[files.\"{table}\"]\n{other}"));
        let before = text(&m);
        let head = before.strip_suffix(other).expect("the last table");
        m.decide(key, Answer::Acknowledge(ACK));
        idle(&mut m);
        assert_eq!(text(&m), format!("{head}{want}"), "{key}");
        m.undo();
        idle(&mut m);
        assert_eq!(text(&m), before, "{key}: undone");
    }
}

/// Reset all settings keeps the acknowledgements and clears the texture's own tables, both spellings, and no other's.
#[test]
fn reset_all_clears_the_textures_own_tables() {
    let allow = format!("allow = [\"{}\"]\n", ACK.as_str());
    let d = tempfile::tempdir().unwrap();
    let more = format!(
        "[files.\"{ROCK}\"]\nsubtype = \"diffuse\"\n{HELD}[files.\"{IRON}\"]\nresize = \"half\"\n[files.\"{IRON}.png\"]\n{HELD}{allow}"
    );
    let mut m = project(d.path(), &more);
    let before = text(&m);
    m.reset_all_settings(&[DOTTED.to_string()]);
    idle(&mut m);
    assert_eq!(text(&m), before, "nothing of its own");
    m.set_field(DOTTED, EFFORT, json!("fast"));
    idle(&mut m);
    let steps = m.history.undo.len();
    m.reset_all_settings(&[DOTTED.to_string(), IRON.to_string()]);
    idle(&mut m);
    let head = before.split(&format!("[files.\"{IRON}\"]")).next().unwrap();
    assert_eq!(text(&m), format!("{head}[files.\"{IRON}.png\"]\n{allow}"));
    assert_eq!(m.history.undo.len(), steps + 1);
    assert_eq!(planned(&m, ROCK, EFFORT), json!("max"));
    assert_eq!(planned(&m, IRON, "resize"), Value::Null);
    m.undo();
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), before);
}

/// Copy settings between the two, and from the full-name table. Catches a copy that reads or writes the other's table.
#[test]
fn copy_settings_reads_and_writes_each_textures_own_table() {
    let fields = [
        EFFORT,
        "resize",
        "format",
        WEIGHTS,
        "alpha.policy",
        "mips.levels",
    ]
    .map(String::from);
    let held = "encoder = { effort = \"max\", bc7_weights = \"alpha4\" }\nresize = \"half\"\nformat = \"bc7\"\ncolor.tag = \"unorm\"\n\
        alpha = { policy = \"remove\" }\nmips = { levels = 2 }\n";
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), &format!("[files.\"{ROCK}\"]\n{held}"));
    let before = text(&m);
    m.apply_copy_settings(DOTTED, &[ROCK.into(), WALL.into()], &fields);
    idle(&mut m);
    assert_eq!(text(&m), before, "a source with nothing of its own");
    let steps = m.history.undo.len();
    m.apply_copy_settings(ROCK, &[DOTTED.into()], &fields);
    idle(&mut m);
    let copied = format!(
        "\n[files.\"{DOTTED}\"]\nencoder.effort = \"max\"\nencoder.perceptual = false\nencoder.bc7_weights = \"alpha4\"\nresize = \"half\"\n\
        format = \"bc7\"\ncolor.tag = \"unorm\"\nalpha.policy = \"remove\"\nmips.levels = 2\n"
    );
    assert_eq!(text(&m), format!("{before}{copied}"));
    assert_eq!(m.history.undo.len(), steps + 1);
    assert_eq!(planned(&m, DOTTED, EFFORT), json!("max"));
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), before);
    m.set_field(DOTTED, EFFORT, json!("fast"));
    idle(&mut m);
    m.apply_copy_settings(DOTTED, &[ROCK.into()], &fields);
    idle(&mut m);
    let want = before.replace("\"max\"", "\"fast\"")
        + &format!("\n[files.\"{DOTTED}\"]\nencoder.effort = \"fast\"\n");
    assert_eq!(text(&m), want, "its one setting alone");
    // From a table under the full name, whose format names the tag beside it.
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), &format!("[files.\"{IRON}.png\"]\n{held}"));
    let before = text(&m);
    m.apply_copy_settings(IRON, &[DOTTED.into()], &fields);
    idle(&mut m);
    assert_eq!(text(&m), format!("{before}{copied}"));
    assert_eq!(planned(&m, DOTTED, "resize"), json!("half"));
}

/// One bulk edit of both textures writes a table each, and the rows count, show and reset each one's own.
#[test]
fn a_bulk_edit_of_both_writes_a_table_each() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(
        d.path(),
        &format!("[files.\"{ROCK}\"]\nencoder.effort = \"max\"\n"),
    );
    let before = text(&m);
    let keys = [ROCK.to_string(), DOTTED.to_string()];
    let row = |m: &AppModel| {
        let rows = bulk_fields(m, &keys);
        let r = rows.into_iter().find(|r| r.field == EFFORT).unwrap();
        (r.value, r.applies, r.edited)
    };
    assert_eq!(row(&m), (None, 2, 1));
    let steps = m.history.undo.len();
    m.apply_bulk_edit(&keys, EFFORT, BulkOp::Set(json!("fast")));
    assert_eq!(row(&m), (Some(json!("fast")), 2, 2), "while the plan runs");
    idle(&mut m);
    let edited = before.replace("max", "fast");
    let table = format!("\n[files.\"{DOTTED}\"]\nencoder.effort = \"fast\"\n");
    assert_eq!(text(&m), edited + &table);
    assert_eq!(row(&m), (Some(json!("fast")), 2, 2));
    assert_eq!(m.history.undo.len(), steps + 1);
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), before);
    m.set_field(ROCK, EFFORT, json!("fast"));
    let one = [DOTTED.to_string()];
    let rows = bulk_fields(&m, &one);
    let r = rows.iter().find(|r| r.field == EFFORT).unwrap();
    assert_eq!(
        (r.value.clone(), r.edited),
        (Some(json!("default")), 0),
        "the other's edit, while it runs"
    );
}

/// The recipe's two names, one of them of an output that is not planned. Catches a switch that moves the other texture's
/// fills or writes its table, and a Clear recipe offered for another's.
#[test]
fn a_recipe_switch_stays_in_the_textures_own_tables() {
    let d = tempfile::tempdir().unwrap();
    let more = format!(
        "[files.\"{ROCK}\"]\npacking = {{ recipe = \"rmaos\", fill = {{ ao = 7, metallic = 9 }} }}\n"
    );
    let mut m = project(d.path(), &more);
    let before = text(&m);
    assert_eq!(m.explicit_recipe(DOTTED), PackRecipe::Auto);
    assert!(m.recipe_written(ROCK) && !m.recipe_written(DOTTED));
    let own = |m: &AppModel, k: &str| {
        let rows = fill_rows(m, k).into_iter();
        rows.filter(|r| matches!(r, FillRow::Value { own_key: true, .. }))
            .count()
    };
    assert_eq!([ROCK, DOTTED].map(|k| own(&m, k)), [2, 0]);
    m.clear_packing_recipe(DOTTED);
    idle(&mut m);
    assert_eq!(text(&m), before, "nothing of its own to clear");
    m.set_pack_fill(DOTTED, RawMap::Ao, Some(50));
    idle(&mut m);
    assert_eq!(own(&m, DOTTED), 1);
    assert_eq!(m.set_packing_recipe(DOTTED, PackRecipe::Rfaos), None);
    idle(&mut m);
    const RFAOS: &str = "pbr/rock_rmaos.v2_rfaos";
    let table = "packing.fill.ao = 50\npacking.recipe = \"rfaos\"\n";
    assert_eq!(
        text(&m),
        format!("{before}\n[files.\"{RFAOS}\"]\n{table}"),
        "the fill moved with the recipe"
    );
    assert!(m.item(RFAOS).is_some() && m.item(ROCK).is_some());
    assert_eq!(planned(&m, RFAOS, "packing.fill.ao"), json!(50));
    m.clear_packing_recipe(RFAOS);
    idle(&mut m);
    let table = "packing.fill.ao = 50\n";
    let want = format!("{before}\n[files.\"{RFAOS}\"]\n{table}");
    assert_eq!(text(&m), want, "the recipe alone is cleared");
}

/// A file `zinc_rfaos.png` beside the packed `zinc` shares the name `zinc_rfaos`, whose table the engine reads before
/// `zinc_rmaos`. Catches a pick of RMAOS that the shared table's recipe would still decide.
#[test]
fn a_recipe_in_a_shared_table_refuses_the_pick() {
    let d = tempfile::tempdir().unwrap();
    let pbr = d.path().join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    let grey = GrayImage::from_fn(16, 16, |x, _| Luma([(x * 9) as u8]));
    let colour = RgbImage::from_pixel(16, 16, Rgb([120, 90, 90]));
    colour.save(pbr.join("zinc.png")).unwrap();
    grey.save(pbr.join("zinc_roughness.png")).unwrap();
    colour.save(pbr.join("zinc_rfaos.png")).unwrap();
    let mut m = project(
        d.path(),
        "[files.\"pbr/zinc.png\"]\nsubtype = \"pbr_albedo\"\n[files.\"pbr/zinc_rfaos\"]\npacking.recipe = \"rmaos\"\n",
    );
    const ZINC: &str = "pbr/zinc_rmaos";
    let job = m.item(ZINC).and_then(|i| i.job.as_ref());
    assert!(job.is_some_and(|j| j.pack.is_some()), "premise: packed");
    let before = text(&m);
    let why = m.set_packing_recipe(ZINC, PackRecipe::Rmaos);
    idle(&mut m);
    assert!(why.is_some_and(|w| w.contains("also matches another texture")));
    assert_eq!(text(&m), before);
}

/// The packed output of the set `rock_fuzz.v2` has a key that reads as a file `rock_fuzz`. Catches a PBR pick that types
/// it as the set's fuzz map.
#[test]
fn a_shader_pick_does_not_read_a_packed_key_as_a_fuzz_map() {
    let d = tempfile::tempdir().unwrap();
    let pbr = d.path().join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    let grey = GrayImage::from_fn(16, 16, |x, _| Luma([(x * 9) as u8]));
    let colour = RgbImage::from_pixel(16, 16, Rgb([120, 90, 90]));
    colour.save(pbr.join("rock_fuzz.v2.png")).unwrap();
    grey.save(pbr.join("rock_fuzz.v2_roughness.png")).unwrap();
    let mut m = project(
        d.path(),
        "[files.\"pbr/rock_fuzz.v2.png\"]\nsubtype = \"pbr_albedo\"\n",
    );
    let set = |m: &AppModel| {
        let views = sdc_gui::model::sets::views(m);
        let mut own = views.iter().filter(|v| {
            let packed = |k: &String| k == "pbr/rock_fuzz.v2_rmaos";
            v.members.iter().any(packed)
        });
        let v = own.next().expect("premise: the packed member");
        (v.id.clone(), v.shader_choice)
    };
    let before = text(&m);
    let pbr = Some(engine::shader::Shader::Pbr);
    m.set_shader(&set(&m).0, pbr);
    idle(&mut m);
    assert_eq!(set(&m).1, pbr, "premise: the pick was made");
    assert_eq!(text(&m), before);
}

/// The formats a type does not allow are cleaned up on their own. Catches a cleanup that resets another texture's format
/// because its table reads as this one's.
#[test]
fn the_format_cleanup_leaves_another_textures_format_alone() {
    let d = tempfile::tempdir().unwrap();
    // `[defaults]` gives every `_rmaos` the _SRGB tag, which the type does not allow; `rock_rmaos` has a valid pair.
    let more = format!(
        "[defaults]\ncolor.tag = \"srgb\"\n[files.\"{ROCK}\"]\nformat = \"rgba8\"\ncolor.tag = \"unorm\"\n"
    );
    let mut m = project(d.path(), &more);
    let both = |m: &AppModel| {
        [ROCK, DOTTED].map(|k| [planned(m, k, "format"), planned(m, k, "color.tag")])
    };
    let rock = [json!("rgba8"), json!("unorm")];
    assert_eq!(both(&m), [rock.clone(), [json!("bc7"), json!("unorm")]]);
    let p = m.project.as_ref().unwrap();
    assert!(p.has_file_key(DOTTED), "pinned in its own table");
    assert!(!p.has_file_key(TIN), "no pin under a name a file has too");
    m.set_format(DOTTED, Format::Bc1, ColorTag::Unorm);
    idle(&mut m);
    assert_eq!(both(&m), [rock, [json!("bc1"), json!("unorm")]]);
}

/// The fast re-plan and the full plan each show the edit on the texture it was made for.
#[test]
fn both_plans_show_the_edit_on_its_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(
        d.path(),
        &format!("[files.\"{ROCK}\"]\nresize = \"half\"\n"),
    );
    let both = |m: &AppModel| [ROCK, DOTTED].map(|k| planned(m, k, "resize"));
    m.hold_plan_results = true;
    m.set_field(DOTTED, "resize", json!("quarter"));
    let want = [json!("half"), json!("quarter")];
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut full = vec![];
    while m.plan_wait() {
        assert!(std::time::Instant::now() < end, "no partial plan");
        m.poll();
        for x in m.take_held() {
            match x {
                WorkerMsg::Partial { .. } => m.handle_held(x),
                x => full.push(x),
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(m.full_plan_pending(), "premise: only the fast one landed");
    assert_eq!(both(&m), want, "the fast re-plan");
    // The tables are read by what this plan holds too.
    m.clear_field(ROCK, "resize");
    m.clear_field(DOTTED, "resize");
    assert!(!text(&m).contains("resize"), "{}", text(&m));
    m.undo();
    m.undo();
    m.hold_plan_results = false;
    m.replan();
    idle(&mut m);
    assert_eq!(both(&m), want, "the full plan");
}

type App = Harness<'static, AppModel>;

fn harness(m: AppModel) -> App {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1600.0, 2000.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h
}

const NO_NAME: &str = "sdc.toml has no name for this texture alone, so a setting made here would change another texture too.";

/// A packed texture whose only name is a file's too refuses every edit with the reason. Catches one that writes the
/// file's table, and a click that does nothing without a word.
#[test]
fn a_packed_texture_with_no_name_of_its_own_refuses_with_the_reason() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), "");
    let before = text(&m);
    let steps = m.history.undo.len();
    for r in rows() {
        (r.edit)(&mut m, TIN);
        idle(&mut m);
        assert_eq!(text(&m), before, "{}", r.name);
        if let Some(reset) = r.reset {
            reset(&mut m, TIN);
            idle(&mut m);
            assert_eq!(text(&m), before, "{}: reset", r.name);
        }
    }
    m.decide(TIN, Answer::Acknowledge(ACK));
    idle(&mut m);
    assert_eq!(text(&m), before);
    let why = m.set_packing_recipe(TIN, PackRecipe::Rmaos);
    assert_eq!(why.as_deref(), Some(NO_NAME));
    let keys = [TIN.to_string(), IRON.to_string()];
    let plan = plan_bulk_edit(&m, &keys, EFFORT, &BulkOp::Set(json!("fast")));
    assert_eq!(
        plan.into_iter().map(|p| p.1).collect::<Vec<_>>(),
        [Change::Skip(NO_NAME.into()), Change::Write]
    );
    m.set_field(IRON, EFFORT, json!("fast"));
    idle(&mut m);
    m.apply_copy_settings(IRON, &keys[..1], &[EFFORT.to_string()]);
    let report = m.bulk.report.clone().unwrap();
    assert!(report.contains(NO_NAME), "{report}");
    m.undo();
    idle(&mut m);
    assert_eq!((text(&m), m.history.undo.len()), (before.clone(), steps));
    m.select_item(TIN);
    let mut h = harness(m);
    for (role, name) in [
        (Role::ComboBox, "Effort"),
        (Role::ComboBox, "Format"),
        (Role::ComboBox, "Filter"),
        (Role::CheckBox, "Mipmaps"),
    ] {
        let n = h.get_by_role_and_label(role, name);
        assert!(n.accesskit_node().is_disabled(), "{name}");
    }
    h.get_by_role_and_label(Role::ComboBox, "Effort").hover();
    h.run();
    assert!(h.query_all_by_label(NO_NAME).count() > 0, "the reason");
    let set = h.state().item(TIN).and_then(|i| i.set_key.clone()).unwrap();
    h.state_mut().select_set(&set);
    h.run();
    let combo = h.get_by_role_and_label(Role::ComboBox, "RMAOS format");
    assert!(combo.accesskit_node().is_disabled());
}

/// Pins today's bytes (they hold on the code before the fix too) over every row, an acknowledgement and a copy: a loose
/// texture's table gets the line and loses it, and a plain packed one gets a table under its key.
#[test]
fn every_edit_of_a_loose_or_plain_packed_texture_keeps_its_bytes() {
    let own = "[files.\"pbr/wall.png\"]\nsubtype = \"diffuse\"\n";
    let stem = "[files.\"pbr/wall\"]\nmips.filter = \"box\"\n";
    let ack = || Row {
        name: "an acknowledgement",
        field: EFFORT,
        other: Value::Null,
        edit: |m, k| m.decide(k, Answer::Acknowledge(ACK)),
        want: Value::Null,
        lines: "allow = [\"PACK-SIZE-MISMATCH\"]\n",
        reset: None,
    };
    let mut failed = vec![];
    for r in rows().into_iter().chain([ack()]) {
        for key in [WALL, IRON] {
            // A fill is a packed output's alone, and BC1 with a linear tag no diffuse's (the test below has its Format).
            if key == WALL && matches!(r.name, "a fill" | "Format") {
                continue;
            }
            let d = tempfile::tempdir().unwrap();
            let mut m = project(d.path(), stem);
            let before = text(&m);
            let edited = if key == WALL {
                before.replace(own, &format!("{own}{}", r.lines))
            } else {
                format!("{before}\n[files.\"{key}\"]\n{}", r.lines)
            };
            let steps = m.history.undo.len();
            (r.edit)(&mut m, key);
            idle(&mut m);
            if text(&m) != edited || m.history.undo.len() != steps + 1 {
                failed.push(format!("{} on {key}: sdc.toml is\n{}", r.name, text(&m)));
            }
            if let Some(reset) = r.reset {
                reset(&mut m, key);
                idle(&mut m);
                if text(&m) != before {
                    failed.push(format!("{} on {key}: reset to\n{}", r.name, text(&m)));
                }
            }
        }
    }
    none_failed(failed);
    for (from, to) in [(WALL, IRON), (IRON, WALL)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), stem);
        m.set_field(from, "resize", json!("half"));
        idle(&mut m);
        let before = text(&m);
        m.apply_copy_settings(from, &[to.into()], &["resize".to_string()]);
        idle(&mut m);
        let want = if to == WALL {
            before.replace(own, &format!("{own}resize = \"half\"\n"))
        } else {
            format!("{before}\n[files.\"{to}\"]\nresize = \"half\"\n")
        };
        assert_eq!(text(&m), want, "{from} to {to}");
    }
}

/// Pins today's bytes (they hold on the code before the fix too): a loose texture edits the one table its key finds, the
/// exact name before the stem's, and a plain packed one gets a table under its key. Catches loose textures sent through
/// the packed lookup, which would clear both tables.
#[test]
fn loose_and_plain_packed_textures_keep_their_tables() {
    let own = "[files.\"pbr/wall.png\"]\nsubtype = \"diffuse\"\n";
    let stem =
        "[files.\"pbr/wall\"]\nencoder.effort = \"max\"\nresize = \"half\"\nmips.levels = 2\n";
    let edits: [(Edit, &str); 5] = [
        (
            |m, k| m.set_field(k, EFFORT, json!("fast")),
            "encoder.effort = \"fast\"\n",
        ),
        (
            |m, k| m.set_field(k, "resize", json!("quarter")),
            "encoder.effort = \"fast\"\nresize = \"quarter\"\n",
        ),
        (
            |m, k| m.set_format(k, Format::Bc7, ColorTag::Unorm),
            "encoder.effort = \"fast\"\nresize = \"quarter\"\nformat = \"bc7\"\ncolor.tag = \"unorm\"\n",
        ),
        (
            |m, k| m.clear_field(k, EFFORT),
            "resize = \"quarter\"\nformat = \"bc7\"\ncolor.tag = \"unorm\"\n",
        ),
        (
            |m, k| m.clear_field(k, "format"),
            "resize = \"quarter\"\n",
        ),
    ];
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), stem);
    let before = text(&m);
    let (head, tail) = before.split_once(own).expect("the file's table");
    for (edit, lines) in &edits {
        let steps = m.history.undo.len();
        edit(&mut m, WALL);
        idle(&mut m);
        assert_eq!(text(&m), format!("{head}{own}{lines}{tail}"));
        assert_eq!(m.history.undo.len(), steps + 1);
    }
    m.reset_all_settings(&[WALL.to_string()]);
    idle(&mut m);
    // The recorder writes the type again once the entry is gone.
    assert!(text(&m).contains(stem), "{}", text(&m));
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), "");
    let before = text(&m);
    for (edit, lines) in &edits {
        edit(&mut m, IRON);
        idle(&mut m);
        assert_eq!(text(&m), format!("{before}\n[files.\"{IRON}\"]\n{lines}"));
    }
    m.reset_all_settings(&[IRON.to_string()]);
    idle(&mut m);
    assert_eq!(text(&m), before);
}
