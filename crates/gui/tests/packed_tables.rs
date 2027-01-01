//! Which `[files]` table of `sdc.toml` an edit of a packed texture reaches, for every setting (Note PU11): its own, never
//! the one its key names once the dot in it is read as a file extension.
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use engine::codes::Code;
use engine::config::{AlphaPolicy, ColorTag, Format, GreenConvention, PackRecipe, RawMap, Subtype};
use image::{GrayImage, Luma, Rgb, RgbImage, Rgba, RgbaImage};
use sdc_gui::model::bulk::{bulk_fields, plan_bulk_edit, BulkOp, Change};
use sdc_gui::model::items::{Decision, ItemStatus};
use sdc_gui::model::pack_fills::{fill_rows, FillRow};
use sdc_gui::model::{Answer, AppModel, Dialog};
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
pub(crate) const WALL: &str = "pbr/wall.png";

const EFFORT: &str = "encoder.effort";
const WEIGHTS: &str = "encoder.bc7_weights";
const ACK: Code = Code::LossAlphaData;

/// The packed sets `rock`, `rock_rmaos.v2`, `iron` and `tin` and a lone diffuse, with `more` in `sdc.toml`.
pub(crate) fn project(dir: &Path, more: &str) -> AppModel {
    project_as(dir, "bc7", more)
}

/// [`project`] with every `_rmaos` in the format `rmaos`.
fn project_as(dir: &Path, rmaos: &str, more: &str) -> AppModel {
    let pbr = dir.join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    let mut toml = format!("[subtypes.rmaos]\nformat = \"{rmaos}\"\n");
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

/// One row: its name, the field the plan is read by, the value of the other texture's table (none: it does not set the
/// field), the edit, the value it gives, the lines it writes into a new table, and the reset.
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
            field: "encoder.channel_guard.r",
            other: Value::Null,
            edit: |m, k| m.set_field(k, "encoder.channel_guard.r", json!(true)),
            want: json!(true),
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
        check(&mut failed, &m, "edit", &after, &r.want);
        if m.history.undo.len() != steps + 1 {
            failed.push(format!("{}: {} steps", r.name, m.history.undo.len()));
        }
        m.undo();
        idle(&mut m);
        check(&mut failed, &m, "undo", &before, &inherited);
        m.redo();
        idle(&mut m);
        check(&mut failed, &m, "redo", &after, &r.want);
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
        if got != r.want {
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

/// The engine allows a code any matching table lists, so an acknowledgement adds to the texture's own table alone, and
/// ends the block of that texture alone.
#[test]
fn an_acknowledgement_is_written_to_the_textures_own_table() {
    let other = "allow = [\"DIM-SMALL\"]\n";
    // Both say BC1 has no room for the alpha, and each blocks alone.
    let acks = [Code::FmtBc1Alpha, ACK];
    let allow = |more: &[Code]| {
        let mut l: Vec<Code> = acks.iter().chain(more).copied().collect();
        l.sort();
        let l: Vec<String> = l.iter().map(|c| format!("\"{}\"", c.as_str())).collect();
        format!("allow = [{}]\n", l.join(", "))
    };
    let asked = |m: &AppModel, key: &str| {
        let i = m.item(key).expect("planned");
        let acks = acks.map(|c| i.decisions.contains(&Decision::Acknowledge(c)));
        (acks, i.status.clone())
    };
    let blocked = ([true, true], ItemStatus::NeedsDecision);
    for (table, key, want) in [
        (
            ROCK.to_string(),
            DOTTED,
            format!("{other}\n[files.\"{DOTTED}\"]\n{}", allow(&[])),
        ),
        (format!("{IRON}.png"), IRON, allow(&[Code::DimSmall])),
    ] {
        let d = tempfile::tempdir().unwrap();
        let pbr = d.path().join("textures/pbr");
        std::fs::create_dir_all(&pbr).unwrap();
        // A specular map in the alpha, which BC1 does not store.
        for base in ["rock", "rock_rmaos.v2", "iron"] {
            grey(&pbr.join(format!("{base}_specular.png")));
        }
        let more = format!("[files.\"{table}\"]\n{other}");
        let mut m = project_as(d.path(), "bc1", &more);
        let before = text(&m);
        let head = before.strip_suffix(other).expect("the last table");
        let peer = if key == IRON { DOTTED } else { ROCK };
        for k in [key, peer] {
            assert_eq!(asked(&m, k), blocked, "premise: {k}");
        }
        for (n, c) in acks.into_iter().enumerate() {
            m.decide(key, Answer::Acknowledge(c));
            idle(&mut m);
            assert_eq!(asked(&m, key).0, [false, n == 0], "{key}");
        }
        assert_eq!(text(&m), format!("{head}{want}"), "{key}");
        assert_eq!(asked(&m, key).1, ItemStatus::Ready);
        assert_eq!(asked(&m, peer), blocked, "{peer}");
        m.undo();
        m.undo();
        idle(&mut m);
        assert_eq!(text(&m), before, "{key}: undone");
        assert_eq!(asked(&m, key), blocked);
    }
}

fn grey(path: &Path) {
    let i = GrayImage::from_fn(16, 16, |x, _| Luma([(x * 9) as u8]));
    i.save(path).unwrap();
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
    let named =
        "The [files] table \"pbr/zinc_rfaos\" in sdc.toml that also matches another texture";
    assert!(why.is_some_and(|w| w.contains(named)));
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
        (v.id.clone(), v.shader_choice.clone())
    };
    let before = text(&m);
    let pbr = Some(engine::shader::Shader::Pbr);
    m.set_shader(&set(&m).0, pbr.map(Into::into));
    idle(&mut m);
    assert_eq!(set(&m).1, pbr.map(Into::into), "premise: the pick was made");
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

/// Makes `edit` and lands its fast re-plan alone; the full plan's results stay held back until `hold_plan_results` goes.
pub(crate) fn fast_only(m: &mut AppModel, edit: impl FnOnce(&mut AppModel)) {
    m.hold_plan_results = true;
    edit(m);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while m.plan_wait() {
        assert!(std::time::Instant::now() < end, "no partial plan");
        m.poll();
        for x in m.take_held() {
            if matches!(x, WorkerMsg::Partial { .. }) {
                m.handle_held(x);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(m.full_plan_pending(), "premise: only the fast one landed");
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
    fast_only(&mut m, |m| m.set_field(DOTTED, "resize", json!("quarter")));
    let want = [json!("half"), json!("quarter")];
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

/// Note RJ16: the bulk Resize row's floor note is about the textures the row writes. TIN takes no edit (it has no name of
/// its own) and is not resized; IRON is, and its floor stops it. Catches a note TIN's settings take away.
#[test]
fn the_size_floor_note_leaves_out_a_texture_the_row_does_not_write() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), "");
    m.set_field(IRON, "resize", json!("half"));
    idle(&mut m);
    m.click_item(IRON, false, false);
    m.click_item(TIN, true, false);
    let row = m.bulk_view();
    let row = row.rows.iter().find(|r| r.field == "resize").unwrap();
    assert_eq!((row.applies, row.total), (1, 2), "premise");
    let mut h = harness(m);
    idle(h.state_mut());
    h.run();
    let note = "no effect: 16 px is under the 512 px size floor";
    assert!(h.query_all_by_label_contains(note).count() > 0);
}

const NO_NAME: &str = "sdc.toml has no name for this texture alone, so a setting made here would change another texture too.";

/// The reason where the recipe is what has no name to go to.
const NAME_TAKEN: &str = "A packing recipe change is written under the texture's name without a file extension, and that name also belongs to another texture.";

/// A packed texture whose only name is a file's too refuses every edit with the reason. Catches one that writes the
/// file's table, and a click that does nothing without a word.
#[test]
fn a_packed_texture_with_no_name_of_its_own_refuses_with_the_reason() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), "");
    let before = text(&m);
    let steps = m.history.undo.len();
    for r in rows() {
        m.bulk.report = None;
        let logged = m.messages.entries().count();
        (r.edit)(&mut m, TIN);
        idle(&mut m);
        assert_eq!(text(&m), before, "{}", r.name);
        let said: Vec<String> = (m.messages.entries().skip(logged))
            .map(|e| e.text.clone())
            .chain(m.bulk.report.clone())
            .collect();
        assert!(
            said.iter().any(|s| s.contains(NO_NAME)),
            "{}: {said:?}",
            r.name
        );
        if let Some(reset) = r.reset {
            reset(&mut m, TIN);
            idle(&mut m);
            assert_eq!(text(&m), before, "{}: reset", r.name);
        }
    }
    let logged = m.messages.entries().count();
    m.decide(TIN, Answer::Acknowledge(ACK));
    idle(&mut m);
    assert_eq!(text(&m), before);
    let said = m.messages.entries().nth(logged).map(|e| e.text.as_str());
    assert_eq!(said, Some(NO_NAME));
    let why = m.set_packing_recipe(TIN, PackRecipe::Rmaos);
    assert_eq!(why.as_deref(), Some(NAME_TAKEN));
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

/// `m` with `dialog` open while a reload runs that no longer finds the only source of [`DOTTED`], nor `wall.png`.
fn gone_under(mut m: AppModel, dir: &Path, dialog: Dialog) -> App {
    for f in ["rock_rmaos.v2_roughness.png", "wall.png"] {
        std::fs::remove_file(dir.join("textures/pbr").join(f)).unwrap();
    }
    m.hold_plan_results = true;
    m.reload_documents();
    m.dialog = Some(dialog);
    let mut h = harness(m);
    let m = h.state_mut();
    m.hold_plan_results = false;
    for msg in m.take_held() {
        m.handle_held(msg);
    }
    idle(m);
    h.run();
    let m = h.state();
    assert!(m.item(DOTTED).is_none() && m.item(WALL).is_none());
    assert!(m.dialog.is_some(), "premise: still open");
    h
}

/// Ruling A: the question stays open while its texture leaves the plan. Catches a Reset that clears `rock_rmaos`, whose
/// table the key of the one that is gone reads as, and one that says it reset a texture that is not there.
#[test]
fn reset_all_leaves_a_texture_that_is_gone_alone() {
    let d = tempfile::tempdir().unwrap();
    let more = format!("[files.\"{ROCK}\"]\n{HELD}[files.\"{IRON}\"]\nresize = \"half\"\n");
    let m = project(d.path(), &more);
    let before = text(&m);
    let keys = [DOTTED, WALL, IRON].map(String::from).to_vec();
    let mut h = gone_under(m, d.path(), Dialog::ConfirmResetAll(keys));
    h.get_by_role_and_label(Role::Button, "Reset").click();
    h.run();
    let m = h.state_mut();
    let iron = format!("[files.\"{IRON}\"]\nresize = \"half\"\n");
    assert_eq!(text(m), before.replace(&iron, ""));
    assert_eq!(
        m.bulk.report.as_deref(),
        Some("Reset all settings on 1 texture; 2 no longer in the plan: rock_rmaos.v2_rmaos, wall.png")
    );
    let steps = m.history.undo.len();
    m.reset_all_settings(&[DOTTED.to_string()]);
    assert_eq!(m.history.undo.len(), steps, "no step");
    let said = m.bulk.report.clone().unwrap();
    assert!(
        said.contains("1 no longer in the plan: rock_rmaos.v2_rmaos"),
        "{said}"
    );
}

/// Ruling A: Copy settings from and to a texture that has left the plan. Catches a checklist and an Apply that give the
/// value of `rock_rmaos` for the source that is gone, and a write into the table its key reads as.
#[test]
fn copy_settings_leaves_a_texture_that_is_gone_alone() {
    let more = format!(
        "[files.\"{ROCK}\"]\nencoder.effort = \"max\"\n[files.\"{DOTTED}.png\"]\nencoder.effort = \"fast\"\n"
    );
    let fields = vec![(EFFORT.to_string(), true)];
    let d = tempfile::tempdir().unwrap();
    let m = project(d.path(), &more);
    let before = text(&m);
    let dialog = Dialog::CopySettings {
        from: DOTTED.into(),
        to: vec![IRON.into()],
        fields: fields.clone(),
    };
    let mut h = gone_under(m, d.path(), dialog);
    let apply = h.get_by_role_and_label(Role::Button, "Apply");
    assert!(apply.accesskit_node().is_disabled());
    assert!(h.query_by_label_contains("no longer in the plan").is_some());
    for v in ["max", "fast"] {
        assert!(h.query_by_label(&format!("Effort: {v}")).is_none(), "{v}");
    }
    let m = h.state_mut();
    m.apply_copy_settings(DOTTED, &[IRON.into()], &[EFFORT.to_string()]);
    assert_eq!(text(m), before);
    let said = m.bulk.report.clone().unwrap_or_default();
    assert!(said.contains("no longer in the plan"), "{said}");

    let d = tempfile::tempdir().unwrap();
    let m = project(d.path(), &more);
    let dialog = Dialog::CopySettings {
        from: ROCK.into(),
        to: vec![DOTTED.into(), IRON.into()],
        fields,
    };
    let mut h = gone_under(m, d.path(), dialog);
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run();
    let m = h.state();
    let table = format!("\n[files.\"{IRON}\"]\nencoder.effort = \"max\"\n");
    assert_eq!(text(m), format!("{before}{table}"));
    let said = m.bulk.report.clone().unwrap();
    assert!(said.contains("Effort: written to 1 of 1"), "{said}");
    assert!(
        said.contains("1 no longer in the plan: rock_rmaos.v2_rmaos"),
        "{said}"
    );
}

/// `zinc.png` with a roughness map, and a file whose own name is both names of the `_rfaos` the set would pack, read as
/// another set's.
fn zinc(dir: &Path) -> AppModel {
    let pbr = dir.join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    let colour = RgbImage::from_pixel(16, 16, Rgb([120, 90, 90]));
    colour.save(pbr.join("zinc.png")).unwrap();
    colour.save(pbr.join("zinc_rfaos.png")).unwrap();
    grey(&pbr.join("zinc_roughness.png"));
    let m = project(
        dir,
        "[files.\"pbr/zinc.png\"]\nsubtype = \"pbr_albedo\"\n[inputs.\"pbr/zinc_rfaos.png\"]\nas = \"pbr/copper_rfaos.png\"\n",
    );
    let packed = m.item("pbr/zinc_rmaos").and_then(|i| i.job.as_ref());
    assert!(
        packed.is_some_and(|j| j.pack.is_some()),
        "premise: _rmaos from roughness"
    );
    m
}

pub(crate) const ZINC: &str = "pbr/zinc.png";

/// Ruling B: a type that takes the packed output to the other recipe, whose table cannot be written. Catches the type
/// written without it, from the Texture type row, a shader pick, a bulk edit and a copy.
#[test]
fn a_type_change_whose_recipe_cannot_follow_is_refused_as_a_whole() {
    let skin = json!(Subtype::SkinAlbedo);
    let d = tempfile::tempdir().unwrap();
    let mut m = zinc(d.path());
    let both = |m: &AppModel| (text(m), m.sets_doc.as_ref().unwrap().text());
    let before = both(&m);
    let steps = m.history.undo.len();
    let mut failed = vec![];
    let logged = m.messages.entries().count();
    m.set_field(ZINC, "subtype", skin.clone());
    idle(&mut m);
    let check = |m: &AppModel, failed: &mut Vec<String>, what: &str, logged: usize| {
        if both(m) != before {
            failed.push(format!("{what}: {:?}", both(m)));
        }
        let mut said = m.messages.entries().skip(logged);
        if !said.any(|e| e.text == NAME_TAKEN) {
            failed.push(format!("{what}: no reason"));
        }
    };
    check(&m, &mut failed, "the row", logged);
    while m.history.undo.len() > steps {
        m.undo();
        idle(&mut m);
    }

    let logged = m.messages.entries().count();
    m.decide(ZINC, Answer::Subtype(Subtype::SkinAlbedo));
    idle(&mut m);
    check(&m, &mut failed, "a decision", logged);
    while m.history.undo.len() > steps {
        m.undo();
        idle(&mut m);
    }

    let set = {
        let views = sdc_gui::model::sets::views(&m);
        let v = views.iter().find(|v| v.members.iter().any(|k| k == ZINC));
        v.expect("premise: a set").id.clone()
    };
    let logged = m.messages.entries().count();
    m.set_shader(&set, Some(engine::shader::Shader::AdvancedSkin.into()));
    idle(&mut m);
    check(&m, &mut failed, "the shader", logged);
    while m.history.undo.len() > steps {
        m.undo();
        idle(&mut m);
    }

    let keys = [ZINC.to_string(), WALL.to_string()];
    let skipped = [Change::Skip(NAME_TAKEN.into()), Change::Write];
    let plan = plan_bulk_edit(&m, &keys, "subtype", &BulkOp::Set(skin.clone()));
    if plan.iter().map(|p| &p.1).ne(&skipped) {
        failed.push(format!("the bulk plan: {plan:?}"));
    }
    let wall = "[files.\"pbr/wall.png\"]\nsubtype = \"diffuse\"\n";
    let want = before
        .0
        .replace(wall, &wall.replace("diffuse", "skin_albedo"));
    m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(skin));
    idle(&mut m);
    let said = m.bulk.report.clone().unwrap_or_default();
    if text(&m) != want || !said.contains("written to 1 of 2") || !said.contains(NAME_TAKEN) {
        failed.push(format!("bulk: {said}\n{}", text(&m)));
    }

    m.bulk.report = None;
    m.apply_copy_settings(WALL, &[ZINC.to_string()], &["subtype".to_string()]);
    idle(&mut m);
    let said = m.bulk.report.clone().unwrap_or_default();
    if text(&m) != want || !said.contains(NAME_TAKEN) {
        failed.push(format!("copy: {said}\n{}", text(&m)));
    }
    none_failed(failed);
}

/// Auto after Advanced Skin leaves the packed output as the Texture type row does on the same two types: the recipe and the
/// fills follow the type (Notes DQ, PU). Catches a way back of its own.
#[test]
fn auto_moves_the_packing_as_the_type_row_does() {
    use engine::shader::Shader;
    let written = "[files.\"pbr/zinc_rfaos\"]\npacking.recipe = \"rfaos\"\npacking.fill.ao = 99\n";
    let fill = "[files.\"pbr/zinc_fuzz.png\"]\nhelper.role = \"fuzz\"\n[files.\"pbr/zinc_rfaos\"]\npacking.fill.ao = 99\n";
    let metallic = "[files.\"pbr/zinc_rmaos\"]\npacking.fill.ao = 99\npacking.fill.metallic = 40\n";
    for more in [written, fill, metallic] {
        let run = |picks: bool| {
            let d = tempfile::tempdir().unwrap();
            let ends = ["roughness.png", "fuzz.png"];
            let ends = &ends[..if more == fill { 2 } else { 1 }];
            let mut m = zinc_of(d.path(), ends, &typed("pbr_albedo", more));
            let set = {
                let views = sdc_gui::model::sets::views(&m);
                let v = views.iter().find(|v| v.members.iter().any(|k| k == ZINC));
                v.expect("premise: a set").id.clone()
            };
            for (s, st) in [
                (Some(Shader::AdvancedSkin), Subtype::SkinAlbedo),
                (None, Subtype::PbrAlbedo),
            ] {
                if picks {
                    m.set_shader(&set, s.map(Into::into));
                } else {
                    m.set_field(ZINC, "subtype", json!(st));
                }
                idle(&mut m);
            }
            // A written recipe or a hand-assigned fuzz map already gave RFAOS.
            // Neither pick switched it, so the return leaves it and its fill alone.
            let key = if more == metallic { RMAOS } else { RFAOS };
            (text(&m), code(&m, key, 2))
        };
        let by_picks = run(true);
        assert_eq!(by_picks, run(false), "{more}");
        assert_eq!(by_picks.1, Some(99), "{more}");
    }
}

/// Two picks in a row give what the same picks give one by one: the second waits for the plan of the first, because which
/// fill is in force is read from it. Catches a masked glossiness written as a roughness.
#[test]
fn a_quick_second_pick_moves_no_masked_fill() {
    use engine::shader::Shader;
    let more = "[subtypes.skin_rfaos.packing.fill]\nroughness = 9\n[files.\"pbr/zinc_rfaos\"]\npacking.fill.glossiness = 51\n";
    let run = |quick: bool| {
        let d = tempfile::tempdir().unwrap();
        let mut m = zinc_of(d.path(), &["ao.png"], &typed("pbr_albedo", more));
        let set = {
            let views = sdc_gui::model::sets::views(&m);
            let v = views.iter().find(|v| v.members.iter().any(|k| k == ZINC));
            v.expect("premise: a set").id.clone()
        };
        m.set_shader(&set, Some(Shader::AdvancedSkin.into()));
        if quick {
            m.set_shader(&set, Some(Shader::Glow.into()));
        }
        idle(&mut m);
        m.set_shader(&set, Some(Shader::Glow.into()));
        idle(&mut m);
        (
            text(&m),
            (0..4).map(|n| code(&m, RMAOS, n)).collect::<Vec<_>>(),
        )
    };
    assert_eq!(run(true), run(false));
}

/// The SHADER-EXTRA-MAP row of such a texture: its Change type button is off, with the reason of the Texture type row.
#[test]
fn change_type_is_off_where_the_recipe_cannot_follow() {
    use sdc_gui::model::bottom::{problems, Fix, ProblemsFilter};
    let d = tempfile::tempdir().unwrap();
    let mut m = zinc(d.path());
    let set = {
        let views = sdc_gui::model::sets::views(&m);
        let v = views.iter().find(|v| v.members.iter().any(|k| k == ZINC));
        v.expect("premise: a set").id.clone()
    };
    m.edit_docs("t", None, true, |p, s| {
        p.set_file_value("pbr/zinc_rmaos", "packing.recipe", &json!("rmaos"));
        s.set_shader(&set, Some(engine::shader::Shader::AdvancedSkin.into()));
    });
    idle(&mut m);
    let rows = problems(&m);
    let named = rows.iter().find_map(|p| match &p.fix {
        Some(Fix::ChangeType {
            item, name, off, ..
        }) if item == ZINC => Some((name, off.as_deref())),
        _ => None,
    });
    let (name, off) = named.expect("the row");
    assert_eq!(off, Some(NAME_TAKEN));
    let name = name.clone();
    m.open_problems(Some(ProblemsFilter::Set(set)));
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    use egui_kittest::kittest::{NodeT, Queryable};
    assert!(h.get_by_label(&name).accesskit_node().is_disabled());
}

fn packed_sets(dir: &Path, n: usize) -> (AppModel, Vec<String>) {
    let root = dir.join("textures");
    std::fs::create_dir_all(root.join("pbr")).unwrap();
    let mut toml = String::new();
    let keys: Vec<String> = (0..n).map(|n| format!("pbr/s{n:03}.png")).collect();
    for k in &keys {
        support::flat(&root.join(k));
        support::flat(&root.join(k.replace(".png", "_roughness.png")));
        writeln!(toml, "[files.\"{k}\"]\nsubtype = \"pbr_albedo\"").unwrap();
        let other = k.replace("/s", "/other");
        writeln!(toml, "[inputs.\"{k}.gone\"]\nas = \"{other}\"").unwrap();
    }
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    (support::opened_as_the_app(root, dir.join("export")), keys)
}

/// A lookup of each file in every set per write would cost sixteen times as much on four times the sets.
/// The batch may rebuild ViewCache.views once, not once per file. Rebuilding the batch index can cost zero item lookups,
/// so a_bulk_edit_looks_up_each_set_and_each_refusal_once guards BatchOnce.views separately.
#[test]
fn leaving_skin_albedo_in_bulk_keeps_item_lookups_linear() {
    use sdc_gui::model::sets::{view_builds, views};
    use sdc_gui::model::{hot_calls, Hot};
    let run = |n| {
        let d = tempfile::tempdir().unwrap();
        let (mut m, keys) = packed_sets(d.path(), n);
        m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!("skin_albedo")));
        idle(&mut m);
        for k in &keys {
            assert_eq!(
                m.item(k).unwrap().job.as_ref().unwrap().profile.subtype,
                Subtype::SkinAlbedo,
                "{k}"
            );
        }
        views(&m);
        let builds = view_builds(&m);
        let before = hot_calls(Hot::ItemLookups);
        m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!("gray")));
        let lookups = hot_calls(Hot::ItemLookups) - before;
        // Taking the automatic RFAOS marks back (TV) changes the sets file, once for the batch.
        assert_eq!(view_builds(&m) - builds, 1, "rebuilt set views");
        for k in &keys {
            assert_eq!(
                m.project.as_ref().unwrap().file_value(k, "subtype"),
                Some(json!("gray")),
                "{k}"
            );
        }
        idle(&mut m);
        lookups
    };
    let (few, many) = (run(30), run(120));
    println!("Skin albedo to gray: 30 textures {few}, 120 textures {many} item lookups");
    assert!(
        few > 0 && many > few && many <= 5 * few,
        "30 textures {few}, 120 textures {many}"
    );
}

/// Operation counts of a bulk edit over many sets. Catches a search of every set for each texture, an index of the sets
/// built for each, and a search of every refusal for each planned write.
#[test]
fn a_bulk_edit_looks_up_each_set_and_each_refusal_once() {
    use sdc_gui::model::{hot_calls, Hot};
    const N: usize = 120;
    let d = tempfile::tempdir().unwrap();
    let (mut m, keys) = packed_sets(d.path(), N);
    let counts = || [Hot::LeadVisits, Hot::ViewIndexes, Hot::RefusalTests].map(hot_calls);
    let n = N as u64;
    let start = counts();
    let walks = sdc_gui::project::alias_walks();
    m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!("skin_albedo")));
    let [visits, indexes, _] = counts();
    let walks = sdc_gui::project::alias_walks() - walks;
    assert!(walks <= 2, "{walks} walks of the aliases");
    // The plan, the refusal and the write each look at the one set.
    assert_eq!(visits - start[0], 3 * n);
    assert_eq!(indexes - start[1], 2, "one for the plan, one for the batch");
    idle(&mut m);
    let recipes = text(&m).matches("packing.recipe = \"rfaos\"").count();
    assert_eq!(recipes, N, "premise: each recipe followed");
    // The landed type allows BC7; the one written since, which the guard reads, does not.
    // Off Skin albedo, where the follow also asks whether the set inherits `rfaos`: still a fixed cost per texture.
    let before = counts();
    m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!("gray")));
    let [visits, indexes, _] = counts();
    assert_eq!((visits - before[0], indexes - before[1]), (3 * n, 2));
    let start = counts()[2];
    m.apply_bulk_edit(&keys, "format", BulkOp::Set(json!("bc7")));
    let said = m.bulk.report.clone().unwrap();
    assert!(said.contains(&format!("written to 0 of {N}")), "{said}");
    assert_eq!(counts()[2] - start, n);
}

/// Sets only a fuzz map nobody assigned could switch. Catches a list or an index of the sets built, or the aliases walked,
/// for each of them. A walk of the list there is has no count.
#[test]
fn a_bulk_edit_of_sets_with_a_fuzz_map_builds_no_list_of_sets_for_each() {
    use sdc_gui::model::{hot_calls, sets::view_builds, Hot};
    let run = |n: usize| {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        std::fs::create_dir_all(root.join("pbr")).unwrap();
        let mut toml = String::new();
        let keys: Vec<String> = (0..n).map(|n| format!("pbr/s{n:03}.png")).collect();
        for k in &keys {
            support::flat(&root.join(k));
            for end in ["_metallic.png", "_fuzz.png"] {
                support::flat(&root.join(k.replace(".png", end)));
            }
            writeln!(toml, "[files.\"{k}\"]\nsubtype = \"pbr_albedo\"").unwrap();
        }
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
        let mut m = support::opened_as_the_app(root, d.path().join("export"));
        let walks = || sdc_gui::project::alias_walks() as u64;
        let counts = |m: &AppModel| [view_builds(m), hot_calls(Hot::ViewIndexes), walks()];
        let start = counts(&m);
        m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!("skin_albedo")));
        let end = counts(&m);
        assert!(!text(&m).contains("packing"), "premise: no recipe followed");
        [0, 1, 2].map(|i| end[i] - start[i])
    };
    let few = run(8);
    assert_eq!(run(40), few);
    assert_eq!(few[1], 2, "one for the plan, one for the batch");
}

/// [`project`] with a `zinc.png` and a `zinc_<end>` for each of `ends`.
pub(crate) fn zinc_of(dir: &Path, ends: &[&str], more: &str) -> AppModel {
    let pbr = dir.join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    let colour = RgbImage::from_pixel(16, 16, Rgb([120, 90, 90]));
    colour.save(pbr.join("zinc.png")).unwrap();
    for end in ends {
        grey(&pbr.join(format!("zinc_{end}")));
    }
    project(dir, more)
}

pub(crate) const RMAOS: &str = "pbr/zinc_rmaos";
pub(crate) const RFAOS: &str = "pbr/zinc_rfaos";

/// `zinc_rfaos.tga` is a file, so `zinc_rfaos`, the name that fits any first source, is its too. Catches a switch that
/// writes there, with a fill to take along or none.
#[test]
fn a_recipe_switch_to_a_name_another_file_has_is_refused() {
    let alias = "[inputs.\"pbr/zinc_rfaos.tga\"]\nas = \"pbr/copper_rfaos.tga\"\n";
    let fill = "[files.\"pbr/zinc_rmaos\"]\npacking.fill.specular = 40\n";
    for fill in [fill, ""] {
        let d = tempfile::tempdir().unwrap();
        let more = format!("{fill}{alias}");
        let mut m = zinc_of(d.path(), &["ao.tga", "metallic.png", "rfaos.tga"], &more);
        let before = text(&m);
        let why = m.set_packing_recipe(RMAOS, PackRecipe::Rfaos);
        idle(&mut m);
        assert_eq!(why.as_deref(), Some(NAME_TAKEN), "{fill}");
        assert_eq!(text(&m), before);
    }
}

/// Under a shader that does not read it, a fuzz map is no packing input. Catches a recipe looked up under its name.
#[test]
fn an_unread_fuzz_map_does_not_name_the_recipe() {
    let d = tempfile::tempdir().unwrap();
    let more = "[files.\"pbr/zinc.png\"]\nsubtype = \"diffuse\"\n[files.\"pbr/zinc_rfaos.png\"]\npacking.recipe = \"rmaos\"\n";
    let mut m = zinc_of(d.path(), &["fuzz.tga", "metallic.png"], more);
    let set = {
        let views = sdc_gui::model::sets::views(&m);
        let v = views.iter().find(|v| v.members.iter().any(|k| k == ZINC));
        v.expect("premise: a set").id.clone()
    };
    m.set_shader(&set, Some(engine::shader::Shader::Default.into()));
    idle(&mut m);
    let fuzz = m.item("pbr/zinc_fuzz.tga").and_then(|i| i.helper.clone());
    let fuzz = fuzz.expect("premise: listed as a helper");
    assert!(fuzz.outputs.is_empty(), "premise: unread");
    assert!(m.recipe_written(RMAOS));
}

/// Checks that `key` is the one of the set's two outputs that landed, with the fill `role` at 40.
fn landed(m: &AppModel, key: &str, role: &str) {
    let other = if key == RMAOS { RFAOS } else { RMAOS };
    assert!(m.item(other).is_none(), "{other}: {}", text(m));
    let fill = planned(m, key, &format!("packing.fill.{role}"));
    assert_eq!(fill, json!(40), "{key}: {}", text(m));
}

pub(crate) fn retype(m: &mut AppModel, st: Subtype) {
    m.set_field(ZINC, "subtype", json!(st));
    idle(m);
}

/// What the landed channel `ch` of the packed output `key` is filled with.
fn code(m: &AppModel, key: &str, ch: usize) -> Option<u8> {
    let job = m.item(key).and_then(|i| i.job.as_ref())?;
    match job.pack.as_ref()?.channels[ch] {
        engine::pack::ChannelSource::Fill { code, .. } => Some(code),
        _ => None,
    }
}

type Retype = fn(&mut AppModel, Subtype);

/// The two ways a user changes the type of `zinc.png`.
const TYPE_PATHS: [(&str, Retype); 2] = [
    ("the row", retype),
    ("bulk", |m, st| {
        let keys = [ZINC.to_string(), WALL.to_string()];
        m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!(st)));
        idle(m);
    }),
];

/// Runs `change` for each way, then Undo and Redo, on `more` and the maps `ends`: `check` holds after the change and the
/// Redo, and the text is back after the Undo.
fn each_way(ends: &[&str], more: &str, to: Subtype, check: impl Fn(&AppModel, &str, &str)) {
    for (way, change) in TYPE_PATHS {
        let d = tempfile::tempdir().unwrap();
        if to == Subtype::PbrAlbedo {
            followed_zinc(d.path());
        }
        let mut m = zinc_of(d.path(), ends, more);
        let before = text(&m);
        change(&mut m, to);
        let after = text(&m);
        assert_eq!(planned(&m, ZINC, "subtype"), json!(to), "{way}: {after}");
        check(&m, way, &before);
        m.undo();
        idle(&mut m);
        assert_eq!(text(&m), before, "{way}: Undo");
        m.redo();
        idle(&mut m);
        assert_eq!(text(&m), after, "{way}: Redo");
        check(&m, way, &before);
    }
}

/// A switch the type row made before this project was saved.
pub(crate) fn followed_zinc(dir: &std::path::Path) {
    let root = dir.join("textures");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("sdc-project.toml"),
        "[project.auto_recipe]\n\"pbr/zinc_rfaos\" = \"rfaos\"\n",
    )
    .unwrap();
}

pub(crate) fn typed(st: &str, more: &str) -> String {
    format!("[files.\"pbr/zinc.png\"]\nsubtype = \"{st}\"\n{more}")
}

/// The set's one map fills green, which is another map in the other output (Note PY), so the engine keeps the recipe.
/// Catches fills moved to an output that is never built, in both directions, with the hand-set list in one table or two.
#[test]
fn a_type_change_leaves_the_fills_of_a_recipe_it_cannot_change() {
    let two = "[files.\"pbr/zinc_roughness\"]\nhelper.fills = [\"rmaos.r\", \"rfaos.r\"]\n";
    for (st, to, key, own, recipe) in [
        ("pbr_albedo", Subtype::SkinAlbedo, RMAOS, "rmaos.g", ""),
        (
            "skin_albedo",
            Subtype::PbrAlbedo,
            RFAOS,
            "rfaos.g",
            "packing.recipe = \"rfaos\"\n",
        ),
    ] {
        // The name the other recipe would be written under is a file's too: no reason to refuse a type that writes none.
        let other = if key == RMAOS { "rfaos" } else { "rmaos" };
        let taken = format!("[inputs.\"pbr/zinc_{other}.tga\"]\nas = \"pbr/copper_{other}.tga\"\n");
        let file = format!("{other}.tga");
        let fills = |table: &str| format!("[files.\"{table}\"]\nhelper.fills = [\"{own}\"]\n");
        let full = fills("pbr/zinc_roughness.png");
        let bare = fills("pbr/zinc_roughness")
            + "[files.\"pbr/zinc_roughness.png\"]\nhelper.invert = true\n";
        for (helper, ends) in [
            (full.clone(), vec!["roughness.png"]),
            (two.to_string() + &full, vec!["roughness.png"]),
            (bare, vec!["roughness.png"]),
            (taken + &full, vec!["roughness.png", &*file]),
        ] {
            let more = typed(
                st,
                &format!("{helper}[files.\"{key}\"]\n{recipe}[files.\"{key}.png\"]\npacking.fill.ao = 40\n"),
            );
            each_way(&ends, &more, to, |m, way, before| {
                assert_eq!(code(m, key, 2), Some(40), "{way} {key}: {}", text(m));
                let settings = |t: &str| t.lines().filter(|l| l.contains("packing.")).count();
                assert_eq!(settings(&text(m)), settings(before), "{way}");
                assert!(m.dropped_fills.is_empty(), "{way}");
            });
        }
    }
}

/// A recipe only hand-set fills or a fuzz map with a hand-set role can start. Catches a switch refused, and the fill left
/// behind, because the landed channels alone would not start it.
#[test]
fn a_type_change_takes_the_fills_to_a_recipe_only_other_sources_start() {
    let hand = "[files.\"pbr/zinc_specular.png\"]\nhelper.fills = [\"rmaos.a\", \"rfaos.a\"]\n";
    let fill = "[files.\"pbr/zinc_rmaos\"]\npacking.fill.ao = 40\n";
    for (ends, more) in [
        (&["specular.png"][..], format!("{hand}{fill}")),
        (
            &["metallic.png", "fuzz.png"][..],
            format!("{fill}packing.recipe = \"rmaos\"\n[files.\"pbr/zinc_fuzz.png\"]\nhelper.role = \"fuzz\"\n"),
        ),
    ] {
        let more = typed("pbr_albedo", &more);
        each_way(ends, &more, Subtype::SkinAlbedo, |m, way, _| {
            assert_eq!(code(m, RFAOS, 2), Some(40), "{way} {ends:?}: {}", text(m));
        });
    }
}

/// A rule, alias, shader or the same edit can leave a fuzz map out of the recipe (PU11).
/// Only a confirmed switch with a writable destination takes the fill along.
#[test]
fn a_fuzz_map_nobody_assigned_moves_fills_only_on_a_landed_switch() {
    use engine::shader::Shader;
    const FUZZ: &str = "pbr/zinc_fuzz.png";
    let skin = || BulkOp::Set(json!(Subtype::SkinAlbedo));
    let bulk = |m: &mut AppModel, keys: [&str; 2]| {
        m.apply_bulk_edit(&keys.map(String::from), "subtype", skin());
    };
    let row: &dyn Fn(&mut AppModel, &str) =
        &|m, _| m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    let two_sets = "[[sets]]\nid = \"{}\"\nshader = \"default\"\n[[sets]]\nid = \"{}\"\n";
    let rule = "[[rules]]\nmatch = { glob = \"*_fuzz.png\" }\nsubtype = \"generic_data\"\n";
    let alias = format!("[inputs.\"{FUZZ}\"]\nas = \"pbr/zinc_n.png\"\n");
    let taken = "[inputs.\"pbr/zinc_rfaos.tga\"]\nas = \"pbr/copper_rfaos.tga\"\n";
    // What, its lines, its sets, the action, and whether the `_rmaos` stays.
    type Case<'a> = (
        &'a str,
        &'a str,
        &'a str,
        &'a dyn Fn(&mut AppModel, &str),
        bool,
    );
    let cases: [Case; 9] = [
        ("a rule", rule, "", row, true),
        ("an alias", &alias, "", row, true),
        ("a second entry", "", two_sets, row, true),
        ("bulk", "", "", &|m, _| bulk(m, [ZINC, FUZZ]), true),
        (
            "bulk, reversed",
            "",
            "",
            &|m, _| bulk(m, [FUZZ, ZINC]),
            true,
        ),
        ("the row", "", "", row, false),
        (
            "bulk, the diffuse",
            "",
            "",
            &|m, _| bulk(m, [ZINC, WALL]),
            false,
        ),
        (
            "a copy",
            "",
            "",
            &|m, _| m.apply_copy_settings(WALL, &[ZINC.to_string()], &["subtype".to_string()]),
            false,
        ),
        (
            "a shader pick",
            taken,
            "",
            &|m, set| {
                m.set_shader(set, Some(Shader::Pbr.into()));
                idle(m);
                m.set_shader(set, Some(Shader::AdvancedSkin.into()));
            },
            false,
        ),
    ];
    let mut failed = vec![];
    let mut set = String::new();
    for (what, lines, sets, edit, stays) in cases {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        std::fs::create_dir_all(&root).unwrap();
        if !sets.is_empty() {
            let doc = sets.replace("{}", &set);
            std::fs::write(root.join("sdc-project.toml"), doc).unwrap();
        }
        let more = format!("{lines}[files.\"{RMAOS}\"]\npacking.fill.ao = 40\n");
        let mut ends = vec!["metallic.png", "fuzz.png"];
        if lines == taken {
            ends.push("rfaos.tga");
        }
        let mut m = zinc_of(d.path(), &ends, &typed("diffuse", &more));
        m.accept = engine::policy::AcceptSuggestions::None;
        // What the opening recorded is off again.
        m.clear_field(FUZZ, "subtype");
        m.replan();
        idle(&mut m);
        assert!(!text(&m).contains(&format!("[files.\"{FUZZ}\"]")));
        m.set_field(WALL, "subtype", json!(Subtype::SkinAlbedo));
        idle(&mut m);
        assert_eq!(code(&m, RMAOS, 2), Some(40), "premise: {what}");
        set = {
            let views = sdc_gui::model::sets::views(&m);
            let v = views.iter().find(|v| v.members.iter().any(|k| k == ZINC));
            v.expect("premise: a set").id.clone()
        };
        let packing = |m: &AppModel| -> Vec<String> {
            let t = text(m);
            let at = t.lines().position(|l| l == format!("[files.\"{RMAOS}\"]"));
            let lines = t.lines().filter(|l| l.starts_with("packing."));
            (at.map(|_| RMAOS.to_string()).into_iter())
                .chain(lines.map(String::from))
                .collect()
        };
        let before = packing(&m);
        edit(&mut m, &set);
        idle(&mut m);
        // Not the landed type, which an explicit Advanced Skin gives a `diffuse` too.
        let written = m.project.as_ref().unwrap().file_value(ZINC, "subtype");
        let retyped = written == Some(json!(Subtype::SkinAlbedo));
        let refused = m.messages.entries().any(|e| e.text == NAME_TAKEN);
        let moved = !stays && lines != taken;
        if moved && code(&m, RFAOS, 2) != Some(40) {
            failed.push(format!("{what}: lost AO {}", text(&m)));
        }
        if (!moved && packing(&m) != before) || !retyped || refused {
            failed.push(format!("{what}: {retyped} {refused}\n{}", text(&m)));
        }
        if stays && code(&m, RMAOS, 2) != Some(40) {
            failed.push(format!("{what}: AO {:?}", code(&m, RMAOS, 2)));
        }
        if m.item(RMAOS).is_some() != stays {
            failed.push(format!("{what}: _rmaos stays: {}", !stays));
        }
    }
    none_failed(failed);
}

/// An inverse fill that a direct one from outside the tables masks: the channel holds the direct value. Catches the
/// inverse turned into a direct fill, which would then decide, a row that offers to reset what is not in force, and a
/// value in force that gives way to a masked one of the new output.
#[test]
fn a_masked_glossiness_never_becomes_the_roughness() {
    let preset = |st: &str| format!("[subtypes.{st}.packing.fill]\nroughness = 9\n");
    let both = preset("rmaos") + &preset("skin_rfaos");
    let of = |key: &str, fill: &str| format!("[files.\"{key}\"]\npacking.fill.{fill}\n");
    let own = of(RMAOS, "glossiness = 51");
    // The bit depth is known only once the output is packed, so the rule changes the profile, not the channel.
    let late = "[[rules]]\nmatch = { suffix = \"rmaos\", min_bit_depth = 8 }\noverrides.packing.fill.roughness = 9\n";
    let late = late.to_string() + &own;
    let mut failed = vec![];
    for (what, more, before, after, left) in [
        ("both types", both.clone() + &own, Some(9), Some(9), 0),
        ("the old type", preset("rmaos") + &own, Some(9), None, 0),
        (
            "the new type",
            preset("skin_rfaos") + &own,
            Some(204),
            Some(204),
            1,
        ),
        (
            "waiting under the new name",
            preset("skin_rfaos") + &of(&format!("{RFAOS}.tga"), "glossiness = 51"),
            None,
            Some(9),
            1,
        ),
        (
            "a value in force",
            of(RMAOS, "roughness = 40") + &of(RFAOS, "glossiness = 51"),
            Some(40),
            Some(40),
            1,
        ),
        ("a late rule", late.clone(), Some(204), Some(204), 1),
        (
            "never applied",
            of(&format!("{RMAOS}.tga"), "roughness = 40") + &of(RFAOS, "glossiness = 51"),
            None,
            Some(204),
            1,
        ),
    ] {
        for (way, change) in TYPE_PATHS {
            let d = tempfile::tempdir().unwrap();
            let mut m = zinc_of(d.path(), &["ao.png"], &typed("pbr_albedo", &more));
            assert_eq!(code(&m, RMAOS, 0), before, "premise: {what}");
            change(&mut m, Subtype::SkinAlbedo);
            let got = code(&m, RFAOS, 0);
            let fills = text(&m).matches("\npacking.fill").count();
            if (got, fills) != (after, left) {
                failed.push(format!(
                    "{what}, {way}: {got:?}, {fills} left\n{}",
                    text(&m)
                ));
            }
            let masked = before == Some(9);
            let said = m.dropped_fills.get(RFAOS).cloned().unwrap_or_default();
            let kept = said.contains("roughness fill 40 not moved") == (what == "never applied");
            if said.contains("glossiness fill removed") != masked || !kept {
                failed.push(format!("{what}, {way}: said {said:?}"));
            }
        }
    }
    let d = tempfile::tempdir().unwrap();
    let mut m = zinc_of(d.path(), &["ao.png"], &(both + &own));
    let row = |m: &AppModel| match fill_rows(m, RMAOS).swap_remove(0) {
        FillRow::Value { shown, own_key, .. } => (shown, own_key),
        r => panic!("{r:?}"),
    };
    if row(&m) != (9, false) {
        failed.push(format!("the row: {:?}", row(&m)));
    }
    m.set_pack_fill(RMAOS, RawMap::Roughness, Some(7));
    idle(&mut m);
    assert_eq!(row(&m), (7, true));
    m.set_pack_fill(RMAOS, RawMap::Roughness, None);
    idle(&mut m);
    assert_eq!(row(&m), (9, false));
    let d = tempfile::tempdir().unwrap();
    let m = zinc_of(d.path(), &["ao.png"], &late);
    if row(&m) != (204, true) {
        failed.push(format!("the row, a late rule: {:?}", row(&m)));
    }
    none_failed(failed);
}

/// The roughness channel under its other name, `glossiness`, which the engine inverts, alone or beside a direct value,
/// which wins. Catches the fill dropped by a switch, and both names left in the tables.
#[test]
fn a_switch_keeps_the_roughness_channel_under_either_name() {
    for (fills, want) in [
        ("packing.fill.glossiness = 51\n", 204),
        (
            "packing.fill.roughness = 9\npacking.fill.glossiness = 51\n",
            9,
        ),
        ("packing.fill.roughness = 9\n", 9),
    ] {
        for (st, to, from, key, recipe) in [
            ("pbr_albedo", Subtype::SkinAlbedo, RMAOS, RFAOS, ""),
            (
                "skin_albedo",
                Subtype::PbrAlbedo,
                RFAOS,
                RMAOS,
                "[files.\"pbr/zinc_rfaos\"]\npacking.recipe = \"rfaos\"\n",
            ),
        ] {
            // On the output there is, and in a table the new one already has.
            for table in ["", &*format!("[files.\"{key}.tga\"]\n")] {
                let more =
                    format!("{recipe}[files.\"{from}.png\"]\nresize = \"half\"\n{table}{fills}");
                each_way(&["ao.png"], &typed(st, &more), to, |m, way, _| {
                    assert_eq!(code(m, key, 0), Some(want), "{way} {key}: {}", text(m));
                    assert_eq!(text(m).matches("packing.fill").count(), 1, "{}", text(m));
                    assert!(m.dropped_fills.is_empty(), "{way}: {:?}", m.dropped_fills);
                });
            }
        }
    }
}

/// The roughness row of a channel filled by its other name. Catches one with no reset, one that shows the value before
/// the engine inverts it, and a pick or a reset that leaves the other name.
#[test]
fn the_roughness_row_knows_both_names() {
    let d = tempfile::tempdir().unwrap();
    let more = format!("[files.\"{RMAOS}.png\"]\npacking.fill.glossiness = 51\n");
    let mut m = zinc_of(d.path(), &["ao.png"], &more);
    let row = |m: &AppModel| match fill_rows(m, RMAOS).swap_remove(0) {
        FillRow::Value { shown, own_key, .. } => (shown, own_key),
        r => panic!("{r:?}"),
    };
    assert_eq!((code(&m, RMAOS, 0), row(&m)), (Some(204), (204, true)));
    m.set_pack_fill(RMAOS, RawMap::Roughness, Some(7));
    idle(&mut m);
    assert_eq!((code(&m, RMAOS, 0), row(&m)), (Some(7), (7, true)));
    assert!(!text(&m).contains("glossiness"), "{}", text(&m));
    m.undo();
    idle(&mut m);
    m.set_pack_fill(RMAOS, RawMap::Roughness, None);
    idle(&mut m);
    assert_eq!((code(&m, RMAOS, 0), row(&m).1), (None, false));
    assert!(!text(&m).contains("packing.fill"), "{}", text(&m));
}

/// The new recipe's own channel, filled in a table under another extension. Catches one left where the engine never
/// reads it, and a value of a second table left beside it.
#[test]
fn a_switch_collects_the_fill_of_the_channel_it_gains() {
    for (st, to, key, role, recipe) in [
        ("pbr_albedo", Subtype::SkinAlbedo, RFAOS, "fuzz", ""),
        (
            "skin_albedo",
            Subtype::PbrAlbedo,
            RMAOS,
            "metallic",
            "rfaos",
        ),
    ] {
        let recipe = match recipe {
            "" => String::new(),
            r => format!("[files.\"{RFAOS}\"]\npacking.recipe = \"{r}\"\n"),
        };
        let more = typed(
            st,
            &format!(
                "{recipe}[files.\"{key}.bmp\"]\npacking.fill.{role} = 5\n\
                 [files.\"{key}.tga\"]\npacking.fill.{role} = 77\n"
            ),
        );
        each_way(&["roughness.png"], &more, to, |m, way, _| {
            assert_eq!(code(m, key, 1), Some(77), "{way} {key}: {}", text(m));
            assert_eq!(text(m).matches("packing.fill").count(), 1, "{}", text(m));
            assert!(m.dropped_fills.is_empty(), "{way}: {:?}", m.dropped_fills);
        });
    }
}

/// The recipe of a generated packed texture is its type. Catches a type written into its table, where the engine never
/// reads it, from the panel or the model, and one that Copy settings carries to another texture.
#[test]
fn the_type_of_a_packed_texture_is_off_and_never_copied() {
    const WHY: &str = "the type comes from what is packed into this texture";
    let d = tempfile::tempdir().unwrap();
    let stale = format!("[files.\"{IRON}.png\"]\nsubtype = \"gray\"\nresize = \"half\"\n");
    let mut m = project(d.path(), &stale);
    let before = text(&m);
    for (what, edit) in [
        (
            "a pick",
            (|m| m.set_field(IRON, "subtype", json!("height"))) as fn(&mut AppModel),
        ),
        ("a decision", |m| {
            m.decide(IRON, Answer::Subtype(Subtype::Height))
        }),
    ] {
        let logged = m.messages.entries().count();
        edit(&mut m);
        idle(&mut m);
        assert_eq!(text(&m), before, "{what}");
        let mut said = m.messages.entries().skip(logged);
        assert!(said.any(|e| e.text == WHY), "{what}: no reason");
    }
    // The last clicked texture is the one the dialog copies from.
    m.click_item(WALL, false, false);
    m.click_item(IRON, true, false);
    m.open_copy_settings();
    let Some(Dialog::CopySettings { fields, .. }) = m.dialog.take() else {
        panic!("premise: the resize is offered");
    };
    assert!(fields.iter().any(|f| f.0 == "resize"), "{fields:?}");
    assert!(!fields.iter().any(|f| f.0 == "subtype"), "{fields:?}");
    m.apply_copy_settings(IRON, &[WALL.to_string()], &["subtype".to_string()]);
    idle(&mut m);
    assert_eq!(text(&m), before, "the copy");
    m.select_item(IRON);
    let mut h = harness(m);
    let row = h.get_by_role_and_label(Role::ComboBox, "Texture type");
    assert!(row.accesskit_node().is_disabled(), "the row is off");
    assert!(h.query_all_by_label(WHY).count() > 0, "the reason");
    let at = row.rect().center().y;
    let reset = h.get_by_label("Reset Texture type");
    assert!((reset.rect().center().y - at).abs() < 8.0);
    reset.click();
    h.run_steps(2);
    let m = h.state_mut();
    idle(m);
    assert_eq!(
        text(m),
        before.replace("subtype = \"gray\"\n", ""),
        "the reset"
    );
}

/// Catches Clear recipe hidden by an `auto` in a table that sorts after the one with the recipe.
#[test]
fn an_auto_in_another_table_does_not_hide_clear_recipe() {
    for name in [RMAOS, RFAOS] {
        let d = tempfile::tempdir().unwrap();
        let auto = format!("[files.\"{name}.tga\"]\npacking.recipe = \"auto\"\n");
        let more = format!("[files.\"{name}\"]\npacking.recipe = \"rfaos\"\n{auto}");
        let mut m = zinc_of(d.path(), &["metallic.png"], &more);
        assert!(m.recipe_written(RMAOS), "{name}");
        m.clear_packing_recipe(RMAOS);
        idle(&mut m);
        assert!(!text(&m).contains("packing.recipe"), "{}", text(&m));
        let d = tempfile::tempdir().unwrap();
        let m = zinc_of(d.path(), &["metallic.png"], &auto);
        assert!(!m.recipe_written(RMAOS), "{name}: `auto` alone");
    }
}

/// The notes of the fills a type change removed, one texture's or many. Catches **Undo this change** off right after the
/// change, and one texture's note that erases another's.
#[test]
fn a_type_changes_removed_fills_are_listed_with_undo() {
    use sdc_gui::model::bottom::{problems, Fix};
    let rows = |m: &AppModel| -> Vec<(String, Option<Fix>)> {
        let all = problems(m);
        let of = all.iter().filter(|p| p.text.contains("fill removed"));
        of.map(|p| (format!("{:?}: {}", p.at, p.text), p.fix.clone()))
            .collect()
    };
    for bulk in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let fill = |k: &str| format!("[files.\"{k}\"]\npacking.fill.metallic = 9\n");
        let more = typed("pbr_albedo", &(fill(RMAOS) + &fill(ROCK)));
        let mut m = zinc_of(d.path(), &["roughness.png"], &more);
        let before = text(&m);
        // `iron` has no fill to lose and is written last.
        let keys = if bulk {
            vec![
                ZINC.to_string(),
                "pbr/rock.png".into(),
                "pbr/iron.png".into(),
            ]
        } else {
            vec![ZINC.to_string()]
        };
        if bulk {
            let skin = json!(Subtype::SkinAlbedo);
            m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(skin));
            idle(&mut m);
        } else {
            retype(&mut m, Subtype::SkinAlbedo);
        }
        let got = rows(&m);
        assert_eq!(got.len(), if bulk { 2 } else { 1 }, "{got:?}");
        for (row, fix) in &got {
            assert!(row.ends_with("metallic fill removed (RFAOS has no metallic channel)"));
            assert_eq!(*fix, Some(Fix::UndoLast), "{row}");
        }
        let after = text(&m);
        m.undo();
        idle(&mut m);
        assert_eq!((text(&m), rows(&m).len()), (before, 0));
        m.redo();
        idle(&mut m);
        assert_eq!(text(&m), after);
    }
}

/// A source whose alias has no extension names the output with its own. Catches a recipe left in force under that name
/// after its fills moved.
#[test]
fn a_switch_finds_the_recipe_of_a_source_with_a_bare_alias() {
    let d = tempfile::tempdir().unwrap();
    let pbr = d.path().join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    grey(&pbr.join("source.png"));
    let more = "[inputs.\"pbr/source.png\"]\nas = \"pbr/zinc_roughness\"\n[files.\"pbr/zinc.png\"]\nsubtype = \"skin_albedo\"\n\
        [files.\"pbr/zinc_rfaos\"]\npacking.recipe = \"rfaos\"\n[files.\"pbr/zinc_rfaos.png\"]\npacking.fill.ao = 40\n";
    followed_zinc(d.path());
    let mut m = zinc_of(d.path(), &[], more);
    landed(&m, RFAOS, "ao");
    retype(&mut m, Subtype::PbrAlbedo);
    landed(&m, RMAOS, "ao");
    retype(&mut m, Subtype::SkinAlbedo);
    landed(&m, RFAOS, "ao");
}

/// The shader pick itself changes which source names the output. Catches a fill moved to the name the old shader gives.
#[test]
fn a_shader_pick_that_changes_the_first_source_keeps_the_fill() {
    use engine::shader::Shader;
    let d = tempfile::tempdir().unwrap();
    let more = "[files.\"pbr/zinc.png\"]\nsubtype = \"diffuse\"\n[files.\"pbr/zinc_rmaos\"]\npacking.fill.specular = 40\n\
        [files.\"pbr/zinc_rfaos.tga\"]\nresize = \"half\"\n";
    let mut m = zinc_of(d.path(), &["metallic.png", "ao.tga", "fuzz.png"], more);
    let set = {
        let views = sdc_gui::model::sets::views(&m);
        let v = views.iter().find(|v| v.members.iter().any(|k| k == ZINC));
        v.expect("premise: a set").id.clone()
    };
    m.set_shader(&set, Some(Shader::Default.into()));
    idle(&mut m);
    landed(&m, RMAOS, "specular");
    m.set_shader(&set, Some(Shader::AdvancedSkin.into()));
    idle(&mut m);
    landed(&m, RFAOS, "specular");
    m.set_shader(&set, Some(Shader::Default.into()));
    idle(&mut m);
    landed(&m, RMAOS, "specular");
}

/// The hand-set fills of the roughness are in one table and its invert in another. Catches a type change judged by a
/// first source that is not the engine's. Where the name without an extension is a file's too, it is refused whole.
#[test]
fn a_type_change_with_a_helper_in_two_tables_keeps_the_fill() {
    let more = "[files.\"pbr/zinc_roughness\"]\nhelper.fills = [\"rmaos.r\", \"rfaos.r\"]\n\
        [files.\"pbr/zinc_roughness.png\"]\nhelper.invert = true\n[files.\"pbr/zinc.png\"]\nsubtype = \"pbr_albedo\"\n\
        [files.\"pbr/zinc_rmaos\"]\npacking.fill.specular = 40\n";
    let ends = ["roughness.png", "ao.tga", "rfaos.tga"];
    let d = tempfile::tempdir().unwrap();
    let dormant = "[files.\"pbr/zinc_rfaos.tga\"]\nresize = \"half\"\n";
    let mut m = zinc_of(d.path(), &ends[..2], &format!("{more}{dormant}"));
    landed(&m, RMAOS, "specular");
    retype(&mut m, Subtype::SkinAlbedo);
    landed(&m, RFAOS, "specular");
    retype(&mut m, Subtype::PbrAlbedo);
    landed(&m, RMAOS, "specular");

    let d = tempfile::tempdir().unwrap();
    let alias = "[inputs.\"pbr/zinc_rfaos.tga\"]\nas = \"pbr/copper_rfaos.tga\"\n";
    let mut m = zinc_of(d.path(), &ends, &format!("{more}{alias}"));
    let before = text(&m);
    retype(&mut m, Subtype::SkinAlbedo);
    assert_eq!(text(&m), before);
    landed(&m, RMAOS, "specular");
    assert!(m.messages.entries().any(|e| e.text == NAME_TAKEN));
}

/// A pre-packed image keeps its own layout whatever the recipe says. Catches a type change refused, or fills moved, for a
/// recipe the engine never reads. The names of the other output are a file's, so any switch would be refused.
#[test]
fn a_type_change_beside_a_pre_packed_image_moves_no_recipe() {
    let types = [Subtype::SkinAlbedo, Subtype::PbrAlbedo];
    for (own, other, [was, new]) in [
        ("rfaos", "rmaos", types),
        ("rmaos", "rfaos", [types[1], types[0]]),
    ] {
        let d = tempfile::tempdir().unwrap();
        let pbr = d.path().join("textures/pbr");
        std::fs::create_dir_all(&pbr).unwrap();
        for s in [own, other] {
            RgbaImage::from_fn(16, 16, |x, _| Rgba([120, (x * 9) as u8, 200, 255]))
                .save(pbr.join(format!("zinc_{s}.png")))
                .unwrap();
        }
        let more = format!(
            "[files.\"pbr/zinc.png\"]\nsubtype = {}\n[inputs.\"pbr/zinc_{other}.png\"]\nas = \"pbr/copper_{other}.png\"\n",
            json!(was)
        );
        let mut m = zinc_of(d.path(), &["specular.png"], &more);
        let packed = format!("pbr/zinc_{own}");
        let is_packed = |m: &AppModel| {
            let job = m.item(&packed).and_then(|i| i.job.as_ref());
            job.is_some_and(|j| j.pack.is_some())
        };
        assert!(is_packed(&m), "premise: {own} from the image and the map");
        let before = text(&m);
        retype(&mut m, new);
        let want = before.replace(&json!(was).to_string(), &json!(new).to_string());
        assert_ne!(want, before);
        assert_eq!(planned(&m, ZINC, "subtype"), json!(new), "{own}");
        assert!(!text(&m).contains("packing"), "{}", text(&m));
        assert!(is_packed(&m));
    }
}

/// A table under another extension that no plan applies. Catches its fill taken for the landed one, which it sorts after,
/// and one left behind for a later first source.
#[test]
fn a_switch_moves_the_fill_that_landed() {
    let d = tempfile::tempdir().unwrap();
    let more = "[files.\"pbr/zinc_rmaos.png\"]\npacking.fill.ao = 40\n[files.\"pbr/zinc_rmaos.tga\"]\npacking.fill.ao = 99\n\
        [files.\"pbr/zinc_rfaos.tga\"]\npacking.recipe = \"rmaos\"\n";
    let mut m = zinc_of(d.path(), &["roughness.png"], more);
    landed(&m, RMAOS, "ao");
    assert_eq!(m.set_packing_recipe(RMAOS, PackRecipe::Rfaos), None);
    idle(&mut m);
    landed(&m, RFAOS, "ao");
    let one = "packing.fill.ao = 40\npacking.recipe = \"rfaos\"\n";
    assert_eq!(text(&m).matches("packing.").count(), 2, "{}", text(&m));
    let table = format!("[files.\"{RFAOS}\"]\n{one}");
    assert!(text(&m).ends_with(&table), "{}", text(&m));
}

/// A set with no packed output, and one whose diffuse is spelled in another case than its map. Catches the recipe of the
/// set whose name is the part before the dot read as theirs.
#[test]
fn a_recipe_is_never_read_from_the_name_before_the_dot() {
    let d = tempfile::tempdir().unwrap();
    let pbr = d.path().join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    let colour = RgbImage::from_pixel(16, 16, Rgb([120, 90, 90]));
    colour.save(pbr.join("lead_rfaos.v2.png")).unwrap();
    colour.save(pbr.join("Gold_rfaos.v2.png")).unwrap();
    grey(&pbr.join("gold_rfaos.v2_roughness.png"));
    let recipe = "packing.recipe = \"rfaos\"\n";
    let of = |k: &str| format!("[files.\"pbr/{k}\"]\n{recipe}");
    let more = of("lead_rfaos") + &of("gold_rfaos");
    let read = |m: &AppModel, k: &str| m.explicit_recipe(&format!("pbr/{k}.v2_rfaos"));
    let m = project(d.path(), &more);
    for k in ["lead_rfaos", "Gold_rfaos"] {
        assert_eq!(read(&m, k), PackRecipe::Auto, "{k}");
    }
    let own = of("lead_rfaos.v2_rfaos.png") + &of("gold_rfaos.v2_rfaos");
    let m = project(d.path(), &(more + &own));
    for k in ["lead_rfaos", "Gold_rfaos"] {
        assert_eq!(read(&m, k), PackRecipe::Rfaos, "{k}");
    }
}

/// The engine reads the recipe under the name of the first source `auto` packs (the metallic `.png`), and the fills under
/// that of the recipe that is packed (the AO `.tga`). Catches a recipe looked up under the landed output's name alone, and
/// fills moved by a switch that does not land.
#[test]
fn a_recipe_is_found_under_the_name_the_engine_reads_it_by() {
    let (rmaos, rfaos) = (RMAOS, RFAOS);
    let open = |dir: &Path, more: &str| zinc_of(dir, &["metallic.png", "ao.tga"], more);
    let shown = |m: &AppModel| [rmaos, rfaos].map(|k| m.item(k).is_some_and(|i| i.job.is_some()));
    let d = tempfile::tempdir().unwrap();
    let recipe = format!("[files.\"{rfaos}.png\"]\npacking.recipe = \"rfaos\"\n");
    let fills = format!("[files.\"{rfaos}.tga\"]\npacking.fill.roughness = 40\n");
    let more = recipe + &fills;
    let mut m = open(d.path(), &more);
    assert_eq!(shown(&m), [false, true], "premise: the .png recipe decides");
    assert!(
        !m.unmatched_keys.contains(&format!("{rfaos}.png")),
        "{:?}",
        m.unmatched_keys
    );
    let fill = |m: &AppModel, k: &str| planned(m, k, "packing.fill.roughness");
    assert_eq!(fill(&m, rfaos), json!(40), "premise: the .tga fill");
    assert_eq!(m.explicit_recipe(rfaos), PackRecipe::Rfaos);
    assert!(m.recipe_written(rfaos));
    let before = text(&m);
    assert_eq!(m.set_packing_recipe(rfaos, PackRecipe::Rmaos), None);
    idle(&mut m);
    assert_eq!(shown(&m), [true, false], "{}", text(&m));
    assert_eq!(fill(&m, rmaos), json!(40));
    assert!(!text(&m).contains(rfaos), "{}", text(&m));
    assert_eq!(m.set_packing_recipe(rmaos, PackRecipe::Rfaos), None);
    idle(&mut m);
    assert_eq!(shown(&m), [false, true], "{}", text(&m));
    assert_eq!(fill(&m, rfaos), json!(40));
    assert!(!text(&m).contains(rmaos), "{}", text(&m));
    m.undo();
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), before);
    m.clear_packing_recipe(rfaos);
    idle(&mut m);
    assert_eq!(shown(&m), [true, false], "{}", text(&m));
    // The set's own fast re-plan, before the full one.
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), &more);
    fast_only(&mut m, |m| m.set_field(ZINC, "resize", json!("half")));
    assert_eq!(planned(&m, ZINC, "resize"), json!("half"), "its set landed");
    assert_eq!(shown(&m), [false, true]);
    assert_eq!(fill(&m, rfaos), json!(40));
    assert_eq!(m.explicit_recipe(rfaos), PackRecipe::Rfaos);
    assert!(m.recipe_written(rfaos));
    assert_eq!(m.set_packing_recipe(rfaos, PackRecipe::Rmaos), None);
    m.hold_plan_results = false;
    m.replan();
    idle(&mut m);
    assert_eq!(shown(&m), [true, false], "{}", text(&m));
    assert_eq!(fill(&m, rmaos), json!(40));
}

/// Its recipe decides a packed output's type and its table's `subtype` is never read. Catches a stale one that refuses
/// a format the type allows.
#[test]
fn a_stale_subtype_in_a_packed_table_refuses_no_format() {
    let d = tempfile::tempdir().unwrap();
    let more = format!(
        "[files.\"{IRON}.png\"]\nsubtype = \"gray\"\nformat = \"bc1\"\ncolor.tag = \"unorm\"\n"
    );
    let mut m = project(d.path(), &more);
    assert_eq!(planned(&m, IRON, "format"), json!("bc1"), "premise");
    let mut failed = vec![];
    m.set_format(IRON, Format::Bc7, ColorTag::Unorm);
    idle(&mut m);
    if planned(&m, IRON, "format") != "bc7" {
        failed.push(format!("one pick:\n{}", text(&m)));
    }
    let keys = [IRON.to_string(), ROCK.to_string()];
    m.apply_bulk_edit(&keys, "format", BulkOp::Set(json!("rgba8")));
    idle(&mut m);
    let got = [IRON, ROCK].map(|k| planned(&m, k, "format"));
    if got != [json!("rgba8"), json!("rgba8")] {
        failed.push(format!("bulk: {got:?} {:?}", m.bulk.report));
    }
    none_failed(failed);
}

/// The settings of `tin_rmaos` are in the table of the file `tin_rmaos.png`. Catches a Reset all that says nothing, or
/// counts the texture as reset.
#[test]
fn reset_all_says_when_the_settings_are_in_a_shared_table() {
    const SHARED: &str = "A [files] table in sdc.toml that also matches another texture decides this setting. Change it there.";
    let d = tempfile::tempdir().unwrap();
    let more = format!(
        "[files.\"{TIN}.png\"]\nresize = \"half\"\n[files.\"{IRON}\"]\nresize = \"half\"\n"
    );
    let mut m = project(d.path(), &more);
    assert_eq!(planned(&m, TIN, "resize"), json!("half"), "premise");
    let before = text(&m);
    let steps = m.history.undo.len();
    m.reset_all_settings(&[TIN.to_string()]);
    assert_eq!((text(&m), m.history.undo.len()), (before.clone(), steps));
    let said = m.bulk.report.take().unwrap_or_default();
    let alone = said == format!("Reset all settings on 0 textures; locked on 1 of 1: {SHARED}");
    m.reset_all_settings(&[TIN, IRON, ROCK].map(String::from));
    idle(&mut m);
    let iron = format!("[files.\"{IRON}\"]\nresize = \"half\"\n");
    assert_eq!(text(&m), before.replace(&iron, ""));
    let mixed = m.bulk.report.clone().unwrap_or_default();
    // One with nothing to reset is no skipped one.
    let want = format!("Reset all settings on 2 textures; locked on 1 of 3: {SHARED}");
    assert!(alone && mixed == want, "{said}\n{mixed}");
}

/// The packed output of the set `rock_f.v2` has a key that reads as a file `rock_f`. Catches a PBR pick that takes it for
/// the set's own `_f` and leaves the fuzz map untyped.
#[test]
fn a_shader_pick_does_not_read_a_packed_key_as_an_f_map() {
    let d = tempfile::tempdir().unwrap();
    let pbr = d.path().join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    let colour = RgbImage::from_pixel(16, 16, Rgb([120, 90, 90]));
    colour.save(pbr.join("rock_f.v2.png")).unwrap();
    for end in ["roughness", "fuzz"] {
        grey(&pbr.join(format!("rock_f.v2_{end}.png")));
    }
    let mut m = project(
        d.path(),
        "[files.\"pbr/rock_f.v2.png\"]\nsubtype = \"pbr_albedo\"\n",
    );
    const FUZZ: &str = "pbr/rock_f.v2_fuzz.png";
    let set = {
        let views = sdc_gui::model::sets::views(&m);
        let v = views.iter().find(|v| {
            let packed = v.members.iter().any(|k| k.starts_with("pbr/rock_f.v2_r"));
            packed && v.members.iter().any(|k| k == FUZZ)
        });
        v.expect("premise: the packed output and the map")
            .id
            .clone()
    };
    // The recorder may have typed it already; the pick is what this test asks.
    m.clear_field(FUZZ, "subtype");
    m.set_shader(&set, Some(engine::shader::Shader::Pbr.into()));
    let own = m.project.as_ref().unwrap().file_value(FUZZ, "subtype");
    assert_eq!(own, Some(json!("pbr_fuzz")), "{}", text(&m));
}

/// `encoder.channel_guard.a` is another name of `alpha.exact_opaque`. Catches a copy that misses it, and one that takes
/// an earlier table's value because a later one spells the field the other way.
#[test]
fn the_guards_a_is_one_setting_under_both_names() {
    const A: &str = "alpha.exact_opaque";
    let alias = "encoder.channel_guard.a";
    let copied = |table: &str| {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), table);
        // The last clicked is the one copied from.
        m.click_item(DOTTED, false, false);
        m.click_item(IRON, true, false);
        let landed = planned(&m, IRON, A);
        m.open_copy_settings();
        let offered = matches!(&m.dialog, Some(Dialog::CopySettings { fields, .. })
            if fields.iter().any(|(f, _)| f == A));
        m.apply_copy_settings(IRON, &[DOTTED.into()], &[A.to_string()]);
        idle(&mut m);
        let p = m.project.as_ref().unwrap();
        let own = p.has_file_key(DOTTED).then(|| p.file_value(DOTTED, A));
        (landed, offered, own.flatten())
    };
    let on = (json!(true), true, Some(json!(true)));
    assert_eq!(
        copied(&format!("[files.\"{IRON}.png\"]\n{alias} = true\n")),
        on
    );
    for (first, last) in [(A, alias), (alias, A)] {
        let table =
            format!("[files.\"{IRON}\"]\n{first} = false\n[files.\"{IRON}.png\"]\n{last} = true\n");
        assert_eq!(copied(&table), on, "{last} last");
    }
    // A removal takes the spelling that is there.
    let d = tempfile::tempdir().unwrap();
    let before = text(&project(d.path(), ""));
    let d = tempfile::tempdir().unwrap();
    let mut m = project(
        d.path(),
        &format!("[files.\"{IRON}\"]\n{A} = false\n[files.\"{IRON}.png\"]\n{alias} = true\n"),
    );
    m.clear_field(IRON, A);
    idle(&mut m);
    assert_eq!(text(&m), before);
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
        lines: "allow = [\"LOSS-ALPHA-DATA\"]\n",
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

/// [`project`] with the loose `pbr/stone.png` and `pbr/stone.tga`, which don't write one output, and `tables`.
fn stones(dir: &Path, tables: &str) -> AppModel {
    let pbr = dir.join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    for key in ["stone.png", "stone.tga"] {
        RgbaImage::from_pixel(16, 16, Rgba([120, 0, 200, 90]))
            .save(pbr.join(key))
            .unwrap();
    }
    let alias = "[inputs.\"pbr/stone.tga\"]\nas = \"pbr/slate_rmaos.tga\"\n";
    project(dir, &format!("{alias}{tables}"))
}

/// The type is all that a loose texture has of its own beside a shared table. Catches a **Reset all settings** that says
/// there is nothing to reset, as for a packed output, whose recipe decides its type.
#[test]
fn reset_all_takes_a_loose_textures_own_type() {
    let d = tempfile::tempdir().unwrap();
    let shared = "[files.\"pbr/stone\"]\nmips.levels = 3\n";
    let own = "[files.\"pbr/stone.png\"]\nsubtype = \"landscape_diffuse\"\n";
    let mut m = stones(d.path(), &format!("{shared}{own}"));
    let (start, steps) = (text(&m), m.history.undo.len());
    m.reset_all_settings(&["pbr/stone.png".to_string()]);
    assert!(!text(&m).contains(own), "{:?}", m.bulk.report);
    assert!(text(&m).contains(shared), "{}", text(&m));
    let said = m.bulk.report.take().unwrap_or_default();
    assert_eq!(said, "Reset all settings on 1 texture");
    assert_eq!(m.history.undo.len(), steps + 1);
    idle(&mut m);
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), start);
}

/// Two loose textures that the table `pbr/stone` names. Catches an edit, a reset or an acknowledgement of one that changes
/// what the other gets, and a \u{21BA} on a row whose value only that table has.
#[test]
fn an_edit_of_a_loose_texture_leaves_the_other_one_of_a_shared_table_alone() {
    const PNG: &str = "pbr/stone.png";
    let table = format!("[files.\"pbr/stone\"]\nsubtype = \"rmaos\"\n{LINES}");
    let open = |dir: &Path| stones(dir, &table);
    let mut failed = vec![];
    // A fill is a packed output's alone.
    for r in rows().into_iter().filter(|r| r.name != "a fill") {
        let d = tempfile::tempdir().unwrap();
        let mut m = open(d.path());
        let both = |m: &AppModel| [PNG, "pbr/stone.tga"].map(|k| planned(m, k, r.field));
        let (start, first) = (text(&m), both(&m));
        assert!(
            first[0] == first[1] && first[0] != r.want,
            "premise: {}",
            r.name
        );
        let mut check = |m: &AppModel, what: &str, same: bool, want: &[Value; 2]| {
            let text = text(m);
            if !text.starts_with(&start) || same && text != start {
                failed.push(format!("{} {what}: sdc.toml is\n{text}", r.name));
            }
            if both(m) != *want {
                failed.push(format!("{} {what}: planned {:?}", r.name, both(m)));
            }
        };
        if let Some(reset) = r.reset {
            reset(&mut m, PNG);
            idle(&mut m);
            check(&m, "reset with nothing of its own", true, &first);
        }
        (r.edit)(&mut m, PNG);
        idle(&mut m);
        check(&m, "edit", false, &[r.want.clone(), first[1].clone()]);
        if let Some(reset) = r.reset {
            reset(&mut m, PNG);
            idle(&mut m);
            check(&m, "reset", true, &first);
        }
    }
    none_failed(failed);

    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path());
    let start = text(&m);
    m.decide(PNG, Answer::Acknowledge(ACK));
    idle(&mut m);
    let own = format!("{start}\n[files.\"{PNG}\"]\nallow = [\"LOSS-ALPHA-DATA\"]\n");
    assert_eq!(text(&m), own);
    m.undo();
    idle(&mut m);
    m.reset_all_settings(&[PNG.to_string()]);
    assert_eq!(text(&m), start);
    let said = m.bulk.report.take().unwrap_or_default();
    assert!(said.contains("also matches another texture"), "{said}");
    let edited = |m: &AppModel| {
        let rows = bulk_fields(m, &[PNG.to_string()]);
        rows.iter().map(|r| r.edited).sum::<usize>()
    };
    assert_eq!(edited(&m), 0);
    m.select_item(PNG);
    let mut h = harness(m);
    let arrows = |h: &App| {
        h.query_all_by_role_and_label(Role::Button, "Reset Effort")
            .count()
    };
    assert_eq!(arrows(&h), 0);
    h.state_mut().set_field(PNG, EFFORT, json!("fast"));
    idle(h.state_mut());
    h.run();
    assert_eq!((arrows(&h), edited(h.state())), (1, 1));
}

/// The file that feeds the landed channel `ch` of the packed output `key`.
fn source(m: &AppModel, key: &str, ch: usize) -> Option<String> {
    let job = m.item(key).and_then(|i| i.job.as_ref())?;
    match &job.pack.as_ref()?.channels[ch] {
        engine::pack::ChannelSource::Source { path, .. } => {
            Some(path.file_name()?.to_string_lossy().into_owned())
        }
        _ => None,
    }
}

const ROUGH: &str = "zinc_roughness.png";

/// Note PY: a roughness fixed under either name starts either recipe, so a type change takes the output and its AO value
/// along, from the row, in bulk and by Copy settings, and the list itself is not rewritten. Where the other output's name
/// is a file's too, the change is refused whole. Catches the recipe judged by the target's name.
#[test]
fn a_type_change_takes_a_roughness_fixed_under_either_name() {
    let copy: Retype = |m, _| {
        m.apply_copy_settings(WALL, &[ZINC.to_string()], &["subtype".to_string()]);
        idle(m);
    };
    let ways = || TYPE_PATHS.into_iter().chain([("copy", copy)]);
    let mut failed = vec![];
    for (st, to, key, new, recipe) in [
        (Subtype::PbrAlbedo, Subtype::SkinAlbedo, RMAOS, RFAOS, ""),
        (
            Subtype::SkinAlbedo,
            Subtype::PbrAlbedo,
            RFAOS,
            RMAOS,
            "packing.recipe = \"rfaos\"\n",
        ),
    ] {
        for list in ["rmaos.r", "rfaos.r"] {
            let more = typed(
                json!(st).as_str().unwrap(),
                &format!("[files.\"pbr/{ROUGH}\"]\nhelper.fills = [\"{list}\"]\n[files.\"{key}\"]\n{recipe}[files.\"{key}.png\"]\npacking.fill.ao = 40\n"),
            );
            let other = if key == RMAOS { "rfaos" } else { "rmaos" };
            let taken = format!(
                "[inputs.\"pbr/zinc_{other}.tga\"]\nas = \"pbr/copper_{other}.tga\"\n{more}"
            );
            for ((way, change), refused) in ways().flat_map(|w| [(w, false), (w, true)]) {
                let what = format!("{way}, {key}, {list}, refused {refused}");
                let d = tempfile::tempdir().unwrap();
                let file = format!("{other}.tga");
                let ends = [ROUGH.trim_start_matches("zinc_"), &file];
                if key == RFAOS {
                    followed_zinc(d.path());
                }
                let mut m = if refused {
                    zinc_of(d.path(), &ends, &taken)
                } else {
                    zinc_of(d.path(), &ends[..1], &more)
                };
                m.set_field(WALL, "subtype", json!(to));
                idle(&mut m);
                let held = |m: &AppModel, k: &str| (source(m, k, 0), code(m, k, 2));
                let want = (Some(ROUGH.to_string()), Some(40));
                assert_eq!(held(&m, key), want, "premise: {what}");
                let (before, steps) = (text(&m), m.history.undo.len());
                change(&mut m, to);
                let landed = if refused { key } else { new };
                let gone = if refused { new } else { key };
                if held(&m, landed) != want || m.item(gone).is_some() {
                    failed.push(format!("{what}:\n{}", text(&m)));
                }
                if refused {
                    let said = m.messages.entries().any(|e| e.text == NAME_TAKEN)
                        || (m.bulk.report.as_ref()).is_some_and(|r| r.contains(NAME_TAKEN));
                    if text(&m) != before || !said {
                        failed.push(format!("{what}: said {said}\n{}", text(&m)));
                    }
                    continue;
                }
                if !text(&m).contains(&format!("helper.fills = [\"{list}\"]")) {
                    failed.push(format!("{what}: the list\n{}", text(&m)));
                }
                if m.history.undo.len() != steps + 1 {
                    failed.push(format!("{what}: {} steps", m.history.undo.len() - steps));
                }
                m.undo();
                idle(&mut m);
                if text(&m) != before || held(&m, key) != want {
                    failed.push(format!("{what}: Undo\n{}", text(&m)));
                }
            }
        }
    }
    none_failed(failed);
}

/// Note PY: a shader pick from PBR to Advanced Skin and back keeps a fixed roughness in R at each step, read under the
/// packed name each time, and so does the fast re-plan of an edit made there. Catches a target dropped by the step that
/// changes the output, and one the fast re-plan drops.
#[test]
fn a_shader_pick_keeps_a_fixed_roughness_at_each_step() {
    use engine::shader::Shader;
    let rough = format!("pbr/{ROUGH}");
    let d = tempfile::tempdir().unwrap();
    let fills = format!("[files.\"{rough}\"]\nhelper.fills = [\"rmaos.r\"]\n");
    let more = typed("pbr_albedo", &fills);
    let mut m = zinc_of(d.path(), &["roughness.png", "ao.png"], &more);
    let set = {
        let views = sdc_gui::model::sets::views(&m);
        let v = views.iter().find(|v| v.members.iter().any(|k| k == ZINC));
        v.expect("premise: a set").id.clone()
    };
    let check = |m: &AppModel, key: &str, id: &str, what: &str| {
        let what = format!("{what}: {}", text(m));
        assert_eq!(source(m, key, 0).as_deref(), Some(ROUGH), "{what}");
        assert_eq!(source(m, key, 2).as_deref(), Some("zinc_ao.png"), "{what}");
        let h = m.item(&rough).and_then(|i| i.helper.clone()).unwrap();
        let shown = m.current_fills(&rough, &h);
        let shown: Vec<String> = shown.iter().map(|t| t.id()).collect();
        assert_eq!(shown, [id], "{what}");
    };
    for (n, (shader, key, id)) in [
        (Shader::Pbr, RMAOS, "rmaos.r"),
        (Shader::AdvancedSkin, RFAOS, "rfaos.r"),
        (Shader::Pbr, RMAOS, "rmaos.r"),
    ]
    .into_iter()
    .enumerate()
    {
        m.set_shader(&set, Some(shader.into()));
        idle(&mut m);
        check(&m, key, id, "the full plan");
        let invert = n % 2 == 0;
        fast_only(&mut m, |m| m.set_helper_invert(&rough, invert));
        let job = m.item(key).and_then(|i| i.job.as_ref()).unwrap();
        let r = &job.pack.as_ref().unwrap().channels[0];
        assert!(
            matches!(r, engine::pack::ChannelSource::Source { invert: i, .. } if *i == invert),
            "premise: the fast re-plan landed: {r:?}"
        );
        check(&m, key, id, "the fast re-plan");
        m.hold_plan_results = false;
        m.replan();
        idle(&mut m);
    }
    let list = (m.project.as_ref().unwrap()).file_value(&rough, "helper.fills");
    assert_eq!(list, Some(json!(["rmaos.r"])));
}

/// A copy that brings the Texture type to a texture whose own change is still planned brings its BC7 weighting too; one
/// whose type the copy can't write keeps both waiting (backlog L56).
#[test]
fn a_copied_type_brings_its_bc7_weighting_onto_a_texture_waiting_for_its_own() {
    use sdc_gui::model::fields::{PLAN_WAIT, WEIGHTING};
    let d = tempfile::tempdir().unwrap();
    // `iron`'s recipe has text that can't be used, so it can't take a skin albedo.
    let mut m = project(d.path(), "[files.\"pbr/iron_rmaos\"]\npacking.recipe = 5\n");
    m.set_field(WALL, "subtype", json!("skin_albedo"));
    idle(&mut m);
    m.set_field(WALL, WEIGHTING, json!("alpha4"));
    idle(&mut m);
    let own = |m: &AppModel, k: &str, f: &str| m.project.as_ref().unwrap().file_value(k, f);
    assert_eq!(own(&m, WALL, WEIGHTING), Some(json!("alpha4")), "premise");
    let (rock, iron) = ("pbr/rock.png", "pbr/iron.png");
    for k in [rock, iron] {
        m.set_field(k, "subtype", json!("diffuse"));
    }
    m.apply_copy_settings(
        WALL,
        &[rock.to_string(), iron.to_string()],
        &["subtype".to_string(), WEIGHTING.to_string()],
    );
    let report = m.bulk.report.clone().unwrap();
    assert_eq!(
        own(&m, rock, "subtype"),
        Some(json!("skin_albedo")),
        "{report}"
    );
    assert_eq!(own(&m, rock, WEIGHTING), Some(json!("alpha4")), "{report}");
    assert_eq!(own(&m, iron, WEIGHTING), None, "{report}");
    let line = report
        .lines()
        .find(|l| l.starts_with("BC7 weighting"))
        .unwrap();
    assert!(
        line.contains("written to 1 of 2") && line.contains(PLAN_WAIT),
        "{report}"
    );
}

/// The Texture type list's counts are the writes a bulk pick of each type makes (backlog L48).
#[test]
fn the_type_reach_is_what_a_pick_of_each_type_writes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), "[files.\"pbr/iron_rmaos\"]\npacking.recipe = 5\n");
    m.set_field("pbr/rock.png", "subtype", json!("skin_albedo"));
    idle(&mut m);
    let keys: Vec<String> = [
        "pbr/rock.png",
        "pbr/iron.png",
        "pbr/tin.png",
        WALL,
        ROCK,
        TIN,
        "pbr/gone.png",
    ]
    .map(String::from)
    .to_vec();
    let types: Vec<Subtype> = sdc_gui::ui::settings_panel::subtype_groups(|_| true)
        .into_iter()
        .flat_map(|(_, t)| t)
        .collect();
    let want: Vec<usize> = types
        .iter()
        .map(|st| {
            let pick = BulkOp::Set(json!(st));
            let plan = plan_bulk_edit(&m, &keys, "subtype", &pick);
            plan.iter().filter(|(_, c)| *c == Change::Write).count()
        })
        .collect();
    let reach = sdc_gui::model::bulk::type_reach(&m, &keys, &types);
    assert_eq!(reach, want, "{types:?}");
    let at = |st: Subtype| reach[types.iter().position(|t| *t == st).unwrap()];
    assert!(
        at(Subtype::SkinAlbedo) != at(Subtype::Diffuse),
        "premise: {reach:?}"
    );
}

fn unassigned_fuzz(dir: &Path) -> AppModel {
    let more = typed(
        "diffuse",
        "[files.\"pbr/zinc_rmaos\"]\npacking.fill.ao = 40\n",
    );
    let mut m = zinc_of(dir, &["metallic.png", "fuzz.png"], &more);
    m.accept = engine::policy::AcceptSuggestions::None;
    m.clear_field("pbr/zinc_fuzz.png", "subtype");
    m.replan();
    idle(&mut m);
    assert_eq!(code(&m, RMAOS, 2), Some(40));
    m
}

#[test]
fn undo_of_a_repeated_skin_pick_keeps_the_first_recipe_waiting() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    let start = text(&m);
    for st in [Subtype::SkinAlbedo, Subtype::Diffuse, Subtype::SkinAlbedo] {
        m.set_field(ZINC, "subtype", json!(st));
    }
    m.undo();
    m.undo();
    idle(&mut m);
    assert_eq!(code(&m, RFAOS, 2), Some(40));
    assert_eq!(m.explicit_recipe(RFAOS), PackRecipe::Rfaos);
    m.undo();
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), start);
}

#[test]
fn a_repeated_skin_pick_finishes_in_the_last_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    let pushes = m.history.pushes;
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    m.set_field(ZINC, "subtype", json!(Subtype::Diffuse));
    let plain = text(&m);
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    idle(&mut m);
    assert_eq!(code(&m, RFAOS, 2), Some(40));
    assert_eq!(m.history.pushes, pushes + 3);
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), plain);
}

#[test]
fn the_landed_fuzz_recipe_takes_its_fill_in_the_type_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    let before = text(&m);
    let steps = m.history.pushes;
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    assert!(text(&m).contains(RMAOS));
    idle(&mut m);
    assert!(m.item(RFAOS).is_some(), "premise: {}", text(&m));
    assert_eq!(code(&m, RFAOS, 2), Some(40), "{}", text(&m));
    assert_eq!(m.explicit_recipe(RFAOS), PackRecipe::Rfaos);
    assert!(m.sets_doc.as_ref().unwrap().text().contains("auto_recipe"));
    assert_eq!(m.history.pushes, steps + 1);
    let after = text(&m);
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), before);
    assert_eq!(code(&m, RMAOS, 2), Some(40));
    m.redo();
    idle(&mut m);
    assert_eq!(text(&m), after);
    assert_eq!(code(&m, RFAOS, 2), Some(40));
}

#[test]
fn the_landed_fuzz_recipe_waits_for_a_successful_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    m.hold_plan_results = true;
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    let pending = text(&m);
    m.handle_held(WorkerMsg::Planned {
        generation: m.generation(),
        result: Err(sdc_gui::worker::PlanFailure {
            exit_code: 2,
            message: "failed plan".into(),
        }),
    });
    m.dialog = None;
    m.hold_plan_results = false;
    m.replan();
    idle(&mut m);
    assert_eq!(text(&m), pending);
    assert!(text(&m).contains(RMAOS));
}

#[test]
fn the_landed_fuzz_recipe_allows_the_other_hand_target() {
    let d = tempfile::tempdir().unwrap();
    let more = typed(
        "skin_albedo",
        r#"
[files."pbr/zinc_fuzz.png"]
helper.fills = ["rfaos.g", "rmaos.r"]
[files."pbr/zinc_rfaos"]
packing.recipe = "rfaos"
packing.fill.ao = 40
"#,
    );
    let mut m = zinc_of(d.path(), &["fuzz.png"], &more);
    assert_eq!(code(&m, RFAOS, 2), Some(40), "{}", text(&m));
    let before = text(&m);
    assert_eq!(m.set_packing_recipe(RFAOS, PackRecipe::Rmaos), None);
    idle(&mut m);
    assert_eq!(code(&m, RMAOS, 2), Some(40), "{}", text(&m));
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), before);
    m.redo();
    idle(&mut m);
    assert_eq!(code(&m, RMAOS, 2), Some(40));
}

#[test]
fn the_landed_fuzz_recipe_follows_a_later_edit_in_its_own_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    let before = text(&m);
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    m.set_pack_fill(IRON, RawMap::Ao, Some(71));
    idle(&mut m);
    assert_eq!(code(&m, IRON, 2), Some(71));
    assert_eq!(m.undo_label(), Some("Packing recipe"));
    m.undo();
    idle(&mut m);
    assert_eq!(code(&m, IRON, 2), Some(71));
    assert!(!m.recipe_written(RFAOS));
    m.undo();
    idle(&mut m);
    assert_ne!(code(&m, IRON, 2), Some(71));
    assert!(!m.recipe_written(RFAOS));
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), before);
}

#[test]
fn the_landed_fuzz_recipe_survives_undo_of_a_later_edit_before_the_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    m.reset_all_settings(&[RMAOS.into()]);
    assert!(!text(&m).contains(RMAOS));
    m.undo();
    assert!(m.can_redo());
    idle(&mut m);
    assert_eq!(code(&m, RFAOS, 2), Some(40));
    assert!(!m.can_redo());
    assert_eq!(m.undo_label(), Some("Packing recipe"));
    m.undo();
    m.undo();
    idle(&mut m);
    assert_eq!(code(&m, RMAOS, 2), Some(40));
}

#[test]
fn the_landed_fuzz_recipe_is_cancelled_by_undo() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    let before = text(&m);
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), before);
    m.redo();
    idle(&mut m);
    assert!(!m.recipe_written(RFAOS));
    assert!(text(&m).contains(RMAOS));
}

#[test]
fn a_written_skin_recipe_survives_the_type_and_shader_round_trip() {
    use engine::shader::Shader;
    for shader in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let more = typed(
            "pbr_albedo",
            "[files.\"pbr/zinc_rfaos\"]\npacking.recipe = \"rfaos\"\npacking.fill.ao = 99\n",
        );
        let mut m = zinc_of(d.path(), &["roughness.png"], &more);
        let set = sdc_gui::model::sets::views(&m)
            .iter()
            .find(|v| v.members.iter().any(|k| k == ZINC))
            .unwrap()
            .id
            .clone();
        for (pick, st) in [
            (Some(Shader::AdvancedSkin), Subtype::SkinAlbedo),
            (None, Subtype::PbrAlbedo),
        ] {
            if shader {
                m.set_shader(&set, pick.map(Into::into));
                idle(&mut m);
            } else {
                retype(&mut m, st);
            }
            assert_eq!(
                m.explicit_recipe(RFAOS),
                PackRecipe::Rfaos,
                "{shader}: {}",
                text(&m)
            );
            assert_eq!(code(&m, RFAOS, 2), Some(99));
        }
    }
}

#[test]
fn a_followed_skin_recipe_is_owned_until_the_user_picks_it() {
    for user in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let more = typed(
            "pbr_albedo",
            "[files.\"pbr/zinc_rmaos\"]\npacking.fill.ao = 99\n",
        );
        let mut m = zinc_of(d.path(), &["roughness.png"], &more);
        retype(&mut m, Subtype::SkinAlbedo);
        assert_eq!(code(&m, RFAOS, 2), Some(99));
        m.undo();
        idle(&mut m);
        assert_eq!(code(&m, RMAOS, 2), Some(99));
        m.redo();
        idle(&mut m);
        if user {
            assert_eq!(m.set_packing_recipe(RFAOS, PackRecipe::Rfaos), None);
            idle(&mut m);
        }
        m.save().unwrap();
        let mut m = support::opened_as_the_app(d.path().join("textures"), d.path().join("export"));
        retype(&mut m, Subtype::PbrAlbedo);
        let output = if user { RFAOS } else { RMAOS };
        assert_eq!(code(&m, output, 2), Some(99), "{user}: {}", text(&m));
    }
}

#[test]
fn a_late_recipe_moves_the_latest_fill_without_changing_its_undo() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    let original = text(&m);
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    let typed = text(&m);
    m.set_pack_fill(RMAOS, RawMap::Ao, Some(99));
    let filled = text(&m);
    idle(&mut m);
    assert_eq!(code(&m, RFAOS, 2), Some(99));
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), filled);
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), typed);
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), original);
    for _ in 0..3 {
        m.redo();
        idle(&mut m);
    }
    assert_eq!(code(&m, RFAOS, 2), Some(99));
}

#[test]
fn a_late_recipe_does_not_rewrite_a_long_history() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    for ao in 1..=99 {
        m.set_pack_fill(IRON, RawMap::Ao, Some(ao));
    }
    let states = |m: &AppModel| {
        m.history
            .undo
            .iter()
            .map(|c| (c.before.clone(), c.after.clone()))
            .collect::<Vec<_>>()
    };
    let before = states(&m);
    assert!(before.len() >= 100);
    idle(&mut m);
    assert_eq!(code(&m, RFAOS, 2), Some(40));
    let changed = states(&m)
        .iter()
        .zip(&before)
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(changed, 0);
}

#[test]
fn a_project_reload_drops_the_waiting_recipe() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    let file = d.path().join("textures/sdc-project.toml");
    let current = m.sets_doc.as_ref().unwrap().text();
    std::fs::write(file, format!("{current}\n# external edit\n")).unwrap();
    m.resolve_external_change(sdc_gui::model::DocKind::Project, false);
    idle(&mut m);
    assert!(m.item(RFAOS).is_some(), "{}", text(&m));
    assert_eq!(m.undo_label(), None);
    assert!(!m.recipe_written(RFAOS));
    assert!(text(&m).contains(RMAOS));
}

#[test]
fn an_evicted_type_step_leaves_a_separate_recipe_edit() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    for ao in 1..=200 {
        m.set_pack_fill(IRON, RawMap::Ao, Some(ao));
    }
    idle(&mut m);
    assert_eq!(code(&m, RFAOS, 2), Some(40));
    assert_eq!(m.undo_label(), Some("Packing recipe"));
}

#[test]
fn a_later_type_or_recipe_pick_wins_while_the_plan_is_out() {
    for pick_type in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = unassigned_fuzz(d.path());
        m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
        if pick_type {
            m.set_field(ZINC, "subtype", json!(Subtype::Diffuse));
        } else {
            assert_eq!(m.set_packing_recipe(RMAOS, PackRecipe::Rmaos), None);
        }
        let chosen = text(&m);
        idle(&mut m);
        assert_eq!(text(&m), chosen);
        assert_eq!(code(&m, RMAOS, 2), Some(40));
    }
}

#[test]
fn a_saved_recipe_mark_survives_export_cleaning() {
    let d = tempfile::tempdir().unwrap();
    let mut m = zinc_of(d.path(), &["roughness.png"], &typed("pbr_albedo", ""));
    retype(&mut m, Subtype::SkinAlbedo);
    m.save().unwrap();
    let saved = std::fs::read_to_string(d.path().join("textures/sdc-project.toml")).unwrap();
    let mut doc = saved.parse::<toml_edit::DocumentMut>().unwrap();
    let cleaned = sdc_gui::project_clean::clean(&mut doc);
    assert!(cleaned.skipped.is_empty(), "{cleaned:?}");
    assert_eq!(doc["project"]["auto_recipe"][RFAOS].as_str(), Some("rfaos"));
}

#[test]
fn a_read_only_project_leaves_the_recipe_and_fills_alone() {
    for ends in [&["roughness.png"][..], &["metallic.png", "fuzz.png"]] {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("textures");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sdc-project.toml"), "[broken").unwrap();
        let more = typed(
            "diffuse",
            "[files.\"pbr/zinc_rmaos\"]\npacking.fill.ao = 58\n",
        );
        let mut m = zinc_of(d.path(), ends, &more);
        assert!(m.sets_doc.as_ref().unwrap().read_only());
        m.accept = engine::policy::AcceptSuggestions::None;
        if ends.len() > 1 {
            m.clear_field("pbr/zinc_fuzz.png", "subtype");
            idle(&mut m);
        }
        retype(&mut m, Subtype::SkinAlbedo);
        let p = m.project.as_ref().unwrap();
        assert_eq!(p.file_value(ZINC, "subtype"), Some(json!("skin_albedo")));
        assert_eq!(p.file_value(RFAOS, "packing.recipe"), None, "{ends:?}");
        assert_eq!(p.file_value(RMAOS, "packing.fill.ao"), Some(json!(58)));
    }
}

#[test]
fn remove_entry_drops_only_its_recipe_mark_in_the_same_step() {
    let d = tempfile::tempdir().unwrap();
    followed_zinc(d.path());
    let mut m = project(
        d.path(),
        "[files.\"PBR/Zinc_rfaos\"]\npacking.recipe = \"rfaos\"\n",
    );
    let marked = |m: &AppModel| m.sets_doc.as_ref().unwrap().text().contains(RFAOS);
    assert!(marked(&m));
    m.remove_unmatched_keys(&["PBR/Zinc_rfaos".into()]);
    assert!(!marked(&m));
    m.undo();
    idle(&mut m);
    assert!(marked(&m));
    m.redo();
    idle(&mut m);
    assert!(!marked(&m));
}

#[test]
fn a_hand_edit_retires_the_recipe_mark_before_the_value_returns() {
    let d = tempfile::tempdir().unwrap();
    followed_zinc(d.path());
    let mut m = zinc_of(
        d.path(),
        &["roughness.png"],
        &typed(
            "skin_albedo",
            "[files.\"pbr/zinc_rfaos\"]\npacking.recipe = \"rmaos\"\n",
        ),
    );
    assert!(!m.sets_doc.as_ref().unwrap().text().contains(RFAOS));
    m.save().unwrap();
    let file = d.path().join("textures/sdc.toml");
    let saved = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, saved.replace("\"rmaos\"", "\"rfaos\"")).unwrap();
    m.reload_documents();
    idle(&mut m);
    retype(&mut m, Subtype::PbrAlbedo);
    assert_eq!(m.explicit_recipe(RFAOS), PackRecipe::Rfaos);
}

/// A mark dropped on opening is no edit, so a preference saves at once.
#[test]
fn a_dead_recipe_mark_leaves_a_fresh_project_clean() {
    let d = tempfile::tempdir().unwrap();
    followed_zinc(d.path());
    let more = "[files.\"pbr/zinc_rfaos\"]\npacking.recipe = \"rmaos\"\n";
    let mut m = zinc_of(d.path(), &["roughness.png"], &typed("skin_albedo", more));
    m.save().unwrap();
    followed_zinc(d.path());
    m.reload_documents();
    assert!(!m.sets_doc.as_ref().unwrap().text().contains(RFAOS));
    assert!(!m.unsaved(), "premise");
    m.set_export_without_review(true);
    assert!(!m.unsaved());
}

#[test]
fn an_unwritable_recipe_mark_cannot_start_an_automatic_switch() {
    for project in [
        "project = 7\n",
        "[project]\nauto_recipe = 5\n",
        "[project.auto_recipe]\n\"pbr/zinc_rfaos\" = 7\n",
    ] {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("textures");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sdc-project.toml"), project).unwrap();
        let mut m = zinc_of(d.path(), &["roughness.png"], &typed("diffuse", ""));
        retype(&mut m, Subtype::SkinAlbedo);
        assert!(!m.recipe_written(RFAOS), "{project} {}", text(&m));
        assert!(m.sets_doc.as_ref().unwrap().text().contains(project.trim()));
    }
}

#[cfg(windows)]
#[test]
fn a_locked_project_defers_an_automatic_recipe() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let d = tempfile::tempdir().unwrap();
    let mut m = zinc_of(d.path(), &["roughness.png"], &typed("diffuse", ""));
    m.save().unwrap();
    let file = d.path().join("textures/sdc-project.toml");
    if !file.exists() {
        std::fs::write(&file, "[project]\n").unwrap();
    }
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&file)
        .unwrap();
    retype(&mut m, Subtype::SkinAlbedo);
    assert!(!m.recipe_written(RFAOS), "{}", text(&m));
    drop(lock);
    retype(&mut m, Subtype::Diffuse);
    retype(&mut m, Subtype::SkinAlbedo);
    assert_eq!(m.explicit_recipe(RFAOS), PackRecipe::Rfaos);
}

#[test]
fn an_extension_recipe_does_not_belong_to_a_stale_bare_mark() {
    let d = tempfile::tempdir().unwrap();
    followed_zinc(d.path());
    let more = typed(
        "skin_albedo",
        "[files.\"pbr/zinc_rfaos.png\"]\npacking.recipe = \"rfaos\"\npacking.fill.ao = 79\n",
    );
    let mut m = zinc_of(d.path(), &["roughness.png"], &more);
    assert_eq!(code(&m, RFAOS, 2), Some(79));
    retype(&mut m, Subtype::PbrAlbedo);
    assert_eq!(code(&m, RFAOS, 2), Some(79));
    assert_eq!(m.explicit_recipe(RFAOS), PackRecipe::Rfaos);
}

#[test]
fn a_recipe_switch_cannot_take_another_sets_packed_name() {
    let d = tempfile::tempdir().unwrap();
    let files = [
        "src/rock.png",
        "src/rock_roughness.png",
        "src/rock_fuzz.png",
        "src/other.png",
        "src/stone_roughness.png",
    ];
    let toml = r#"[inputs."src/other.png"]
as = "b/rock.png"
[files."src/rock_fuzz.png"]
helper.role = "fuzz"
[files."src/rock_rfaos"]
packing.fill.ao = 10
[files."src/rock_rmaos"]
packing.fill.ao = 40
"#;
    let mut m = support::textures_fixture(d.path(), &files, toml);
    m.edit_docs("t", None, true, |_, s| {
        s.add_member("b/rock", "src/stone_roughness.png");
    });
    idle(&mut m);
    assert_eq!(code(&m, "src/rock_rfaos", 2), Some(10));
    assert_eq!(code(&m, "src/rock_rmaos", 2), Some(40));
    let before = text(&m);
    let why = m.set_packing_recipe("src/rock_rmaos", PackRecipe::Rfaos);
    idle(&mut m);
    assert_eq!(text(&m), before);
    assert_eq!(why.as_deref(), Some(NAME_TAKEN));
}

#[test]
fn a_late_recipe_prefers_a_new_fill_to_a_dormant_extension() {
    let d = tempfile::tempdir().unwrap();
    let more = typed(
        "diffuse",
        "[files.\"pbr/zinc_rmaos.tga\"]\npacking.fill.ao = 10\n",
    );
    let mut m = zinc_of(d.path(), &["metallic.png", "fuzz.png"], &more);
    m.accept = engine::policy::AcceptSuggestions::None;
    m.clear_field("pbr/zinc_fuzz.png", "subtype");
    m.replan();
    idle(&mut m);
    assert_ne!(code(&m, RMAOS, 2), Some(10));
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    m.set_pack_fill(RMAOS, RawMap::Ao, Some(99));
    let filled = text(&m);
    idle(&mut m);
    assert_eq!(code(&m, RFAOS, 2), Some(99));
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), filled);
}

#[test]
fn a_late_switch_cannot_claim_a_refused_recipes_name() {
    for (diffuse, new_fuzz, old_fuzz, first, second) in [
        (
            "src/rock.png",
            "src/rock_fuzz.png",
            "src/stone_fuzz.png",
            "src/rock_metallic.png",
            "src/stone_roughness.png",
        ),
        (
            "src/other.png",
            "src/stone_fuzz.png",
            "src/rock_fuzz.png",
            "src/rock_roughness.png",
            "src/stone_metallic.png",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let files = [
            "src/rock.png",
            "src/other.png",
            new_fuzz,
            old_fuzz,
            first,
            second,
        ];
        let toml = format!(
            r#"[inputs."src/other.png"]
as = "b/rock.png"
[files."{diffuse}"]
subtype = "diffuse"
[files."{old_fuzz}"]
helper.role = "fuzz"
[files."src/rock_rfaos"]
packing.fill.ao = 10
[files."src/rock_rmaos"]
packing.fill.ao = 40
"#
        );
        let mut m = support::textures_fixture(d.path(), &files, &toml);
        m.accept = engine::policy::AcceptSuggestions::None;
        m.clear_field(new_fuzz, "subtype");
        m.edit_docs("t", None, true, |_, s| {
            s.add_member("b/rock", second);
            s.add_member("b/rock", "src/stone_fuzz.png");
        });
        idle(&mut m);
        let name = "src/rock_rfaos";
        assert_eq!(code(&m, name, 2), Some(10));
        assert_eq!(code(&m, "src/rock_rmaos", 2), Some(40));
        m.set_field(diffuse, "subtype", json!(Subtype::SkinAlbedo));
        let typed = text(&m);
        idle(&mut m);
        assert!(
            m.items.iter().any(|i| i
                .job
                .as_ref()
                .is_some_and(|j| engine::pack::plan::refused_name(j).is_some()
                    && j.output.ends_with("b/rock_rfaos.dds"))),
            "{diffuse}: {}",
            text(&m)
        );
        assert_eq!(text(&m), typed);
        assert!(
            m.messages.entries().any(|e| e.text == NAME_TAKEN),
            "{diffuse}"
        );
        for recipe in [PackRecipe::Rfaos, PackRecipe::Rmaos] {
            let direct = m.set_packing_recipe(name, recipe);
            assert_eq!(direct.as_deref(), Some(NAME_TAKEN));
            assert_eq!(text(&m), typed);
        }
    }
}

#[test]
fn a_late_recipe_with_mismatched_sources_has_no_rival() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unassigned_fuzz(d.path());
    GrayImage::from_fn(16, 8, |x, _| Luma([(x * 9) as u8]))
        .save(d.path().join("textures/pbr/zinc_roughness.png"))
        .unwrap();
    m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo));
    m.edit_docs("Recipe", None, true, |p, _| {
        p.restore(&format!(
            "[defaults]\npacking.recipe = \"rmaos\"\n{}",
            p.text()
        ));
    });
    idle(&mut m);
    assert!(
        m.items.iter().any(|i| i
            .job
            .as_ref()
            .is_some_and(|j| engine::pack::plan::refused_name(j).is_some()
                && j.output.ends_with("zinc_rmaos.dds")
                && j.warnings.iter().any(|w| w.code == Code::PackSizeMismatch))),
        "{}",
        text(&m)
    );
    assert!(!m.messages.entries().any(|e| e.text == NAME_TAKEN));
}
