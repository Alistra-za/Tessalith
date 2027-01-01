//! Note PV on a packed texture: its fills, its recipe and its channel sources take no text along that can't be used, and
//! write over none but their own.
use crate::kept_text::{keeps, noted, skipped_paths, spelled_in, twin};
use crate::packed_tables::{retype, typed, zinc_of, RFAOS, RMAOS, WALL, ZINC};
use crate::skipped_settings::text_of;
use engine::config::{PackRecipe, RawMap, Subtype};
use sdc_gui::model::bulk::BulkOp;
use sdc_gui::model::AppModel;
use serde_json::json;
use support::idle;

use crate::support;

const ROUGH: &str = "pbr/zinc_roughness.png";
const AO: &str = "pbr/zinc_ao.png";
const ENDS: [&str; 2] = ["roughness.png", "ao.png"];

type Edit = fn(&mut AppModel);

/// Both project files.
fn both(m: &AppModel) -> [String; 2] {
    [text_of(m), m.sets_doc.as_ref().unwrap().text()]
}

fn last_message(m: &AppModel) -> String {
    let last = m.messages.entries().last();
    last.map(|e| e.text.clone()).unwrap_or_default()
}

fn set_of(m: &AppModel) -> String {
    let views = sdc_gui::model::sets::views(m);
    let v = views.iter().find(|v| v.members.iter().any(|k| k == ZINC));
    v.expect("premise: a set").id.clone()
}

/// A type or a shader whose recipe would have to take unusable text along, or write over it. Catches the type without the
/// recipe, the recipe without its fills, and a refusal that doesn't say where.
#[test]
fn a_type_change_takes_no_unusable_text_along() {
    for (st, to, from, new, recipe) in [
        ("pbr_albedo", Subtype::SkinAlbedo, RMAOS, RFAOS, ""),
        (
            "skin_albedo",
            Subtype::PbrAlbedo,
            RFAOS,
            RMAOS,
            "packing.recipe = \"rfaos\"\n",
        ),
    ] {
        let good = format!("[files.\"{from}\"]\n{recipe}packing.fill.specular = 40\n");
        let cases = [
            (
                format!("{good}packing.fill.ao = \"x\" # mine\n"),
                format!("files.{from}.packing.fill.ao"),
            ),
            (
                format!("{good}[files.\"{from}.png\"]\npacking.fill.ao = \"x\"\n"),
                format!("files.{from}.png.packing.fill.ao"),
            ),
            (
                format!("{good}[files.\"{new}\"]\npacking.fill.glossiness = \"x\"\n"),
                format!("files.{new}.packing.fill.glossiness"),
            ),
            (
                format!("{good}[files.\"{new}\"]\npacking.recipe = \"rfoas\"\n"),
                format!("files.{new}.packing.recipe"),
            ),
            (
                format!("{good}[files.\"{new}\"]\npacking = 5\n"),
                format!("files.{new}.packing"),
            ),
            (
                format!("{good}[files]\n\"{new}\" = 5\n"),
                format!("files.{new}"),
            ),
        ];
        for (more, place) in cases {
            let d = tempfile::tempdir().unwrap();
            if from == RFAOS {
                crate::packed_tables::followed_zinc(d.path());
            }
            let mut m = zinc_of(d.path(), &ENDS, &typed(st, &more));
            assert!(m.item(from).is_some(), "premise: {from}: {more}");
            assert!(!skipped_paths(&m).is_empty(), "premise: {more}");
            let before = both(&m);
            retype(&mut m, to);
            assert_eq!(both(&m), before, "{more}");
            let said = last_message(&m);
            assert!(said.contains(&format!("\"{place}\"")), "{place}: {said}");
            m.apply_bulk_edit(&[ZINC.into()], "subtype", BulkOp::Set(json!(to)));
            assert_eq!(both(&m), before, "bulk: {more}");
            let said = m.bulk.report.clone().unwrap_or_default();
            assert!(said.contains(&place), "bulk, {place}: {said}");
            if to == Subtype::SkinAlbedo {
                m.set_field(WALL, "subtype", json!(to));
                idle(&mut m);
                let before = both(&m);
                m.apply_copy_settings(WALL, &[ZINC.into()], &["subtype".into()]);
                assert_eq!(both(&m), before, "copy: {more}");
                let said = m.bulk.report.clone().unwrap_or_default();
                assert!(said.contains(&place), "copy, {place}: {said}");
                m.set_shader(
                    &set_of(&m),
                    Some(engine::shader::Shader::AdvancedSkin.into()),
                );
                assert_eq!(both(&m), before, "shader: {more}");
                assert!(last_message(&m).contains(&place), "shader: {more}");
            }
        }
    }
}

/// The type itself has no place to go to. Catches a recipe that switches without it.
#[test]
fn a_type_that_cannot_be_written_switches_no_recipe() {
    let d = tempfile::tempdir().unwrap();
    let more = format!("[files.\"{RMAOS}\"]\npacking.fill.ao = 40\n[files]\n\"{ZINC}\" = 5\n");
    let mut m = zinc_of(d.path(), &["roughness.png"], &more);
    assert!(m.item(RMAOS).is_some(), "premise");
    let before = both(&m);
    let place = format!("\"files.{ZINC}\"");
    retype(&mut m, Subtype::SkinAlbedo);
    assert_eq!(both(&m), before);
    assert!(last_message(&m).contains(&place), "{}", last_message(&m));
    let skin = json!(Subtype::SkinAlbedo);
    m.apply_bulk_edit(&[ZINC.into()], "subtype", BulkOp::Set(skin.clone()));
    let said = m.bulk.report.clone().unwrap_or_default();
    assert!(said.contains(&place), "bulk: {said}");
    m.set_field(WALL, "subtype", skin);
    idle(&mut m);
    let before = both(&m);
    m.apply_copy_settings(WALL, &[ZINC.into()], &["subtype".into()]);
    assert_eq!(both(&m), before);
    let said = m.bulk.report.clone().unwrap_or_default();
    assert!(said.contains(&place), "copy: {said}");
}

/// The set `zinc` with its colour as `zinc.PNG` and its AO as `zinc_ao.PNG`, so that an entry in small letters is applied
/// after the one spelled as the file.
fn upper(dir: &std::path::Path, more: &str) -> AppModel {
    let pbr = dir.join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    image::RgbImage::from_pixel(16, 16, image::Rgb([120, 90, 90]))
        .save(pbr.join("zinc.PNG"))
        .unwrap();
    for end in ["roughness.png", "ao.PNG"] {
        image::GrayImage::from_fn(16, 16, |x, _| image::Luma([(x * 9) as u8]))
            .save(pbr.join(format!("zinc_{end}")))
            .unwrap();
    }
    crate::packed_tables::project(dir, more)
}

/// Two entries name the texture, and the engine takes the later one. Catches a type written where it loses, beside a recipe
/// that switches all the same.
#[test]
fn a_type_goes_to_the_entry_that_decides_it() {
    const KEY: &str = "pbr/zinc.PNG";
    let d = tempfile::tempdir().unwrap();
    let more = format!("[files.\"{KEY}\"]\nsubtype = \"pbr_albedo\"\n[files.\"{ZINC}\"]\nsubtype = \"pbr_albedo\"\n[files.\"{RMAOS}\"]\npacking.fill.specular = 40\n");
    let mut m = upper(d.path(), &more);
    assert!(m.item(RMAOS).is_some(), "premise");
    let before = both(&m);
    m.set_field(KEY, "subtype", json!(Subtype::SkinAlbedo));
    idle(&mut m);
    let planned = |m: &AppModel| m.item(KEY).unwrap().job.as_ref().unwrap().profile.subtype;
    assert_eq!(planned(&m), Subtype::SkinAlbedo, "{}", text_of(&m));
    assert!(m.item(RFAOS).is_some(), "{}", text_of(&m));
    m.undo();
    idle(&mut m);
    assert_eq!(both(&m), before);

    // The pick can be taken back where it was made.
    m.set_field(KEY, "encoder.effort", json!("max"));
    m.clear_field(KEY, "subtype");
    idle(&mut m);
    assert!(
        !text_of(&m).contains(&format!("[files.\"{ZINC}\"]")),
        "{}",
        text_of(&m)
    );
}

/// The same for a channel: the helper's list is read from one entry, so it is written to that one. Catches the old source
/// taken away while the new one has no effect.
#[test]
fn a_channel_source_goes_to_the_entry_that_decides_it() {
    const UPPER: &str = "pbr/zinc_ao.PNG";
    let d = tempfile::tempdir().unwrap();
    let more = typed("pbr_albedo", &format!("[files.\"{ROUGH}\"]\nhelper.fills = [\"rmaos.r\"]\n[files.\"{UPPER}\"]\nhelper.invert = false\n[files.\"{AO}\"]\nhelper.fills = [\"rmaos.b\"]\n"));
    let mut m = upper(d.path(), &more);
    assert!(m.item(RMAOS).is_some(), "premise");
    let source = |m: &AppModel| {
        let job = m.item(RMAOS).unwrap().job.as_ref().unwrap();
        match &job.pack.as_ref().unwrap().channels[0] {
            engine::pack::ChannelSource::Source { path, .. } => {
                Some(path.file_name().unwrap().to_string_lossy().into_owned())
            }
            _ => None,
        }
    };
    m.set_channel_helper(RMAOS, 0, Some(UPPER));
    idle(&mut m);
    assert_eq!(
        source(&m).as_deref(),
        Some("zinc_ao.PNG"),
        "{}",
        text_of(&m)
    );
    m.set_channel_helper(RMAOS, 0, None);
    idle(&mut m);
    assert_eq!(source(&m), None, "{}", text_of(&m));
}

/// The output's other name, with the extension of its first source, is the pick's own too. Catches an unusable recipe left
/// there, in both directions.
#[test]
fn a_recipe_pick_leaves_no_unusable_recipe_under_another_name() {
    for (st, from, new, own, to) in [
        ("pbr_albedo", RMAOS, RFAOS, "", PackRecipe::Rfaos),
        (
            "skin_albedo",
            RFAOS,
            RMAOS,
            "packing.recipe = \"rfaos\"\n",
            PackRecipe::Rmaos,
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let more = format!("[files.\"{from}\"]\n{own}packing.fill.ao = 40\n[files.\"{new}.png\"]\npacking.recipe = \"rfoas\" # mine\n");
        let mut m = zinc_of(d.path(), &ENDS[..1], &typed(st, &more));
        assert!(m.item(from).is_some(), "premise: {from}");
        assert_eq!(m.set_packing_recipe(from, to), None);
        idle(&mut m);
        let now = text_of(&m);
        assert!(!now.contains("rfoas") && now.contains("# mine"), "{now}");
        assert_eq!(m.explicit_recipe(from), to, "{now}");
        assert!(skipped_paths(&m).is_empty(), "{now}");
    }
}

/// The user's own pick of the recipe writes over an unusable recipe, under either name, and over nothing else.
#[test]
fn a_recipe_pick_writes_over_an_unusable_recipe_only() {
    let base = |t: &str| {
        typed(
            "pbr_albedo",
            &format!("[files.\"{RMAOS}\"]\npacking.fill.ao = 40\n[files.\"{RFAOS}\"]\n{t}"),
        )
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = zinc_of(
        d.path(),
        &ENDS[..1],
        &base("packing.recipe = \"rfoas\" # mine\n"),
    );
    assert_eq!(m.set_packing_recipe(RMAOS, PackRecipe::Rfaos), None);
    let now = text_of(&m);
    assert!(now.contains("packing.recipe = \"rfaos\" # mine"), "{now}");
    assert!(!now.contains(&format!("[files.\"{RMAOS}\"]")), "{now}");

    let d = tempfile::tempdir().unwrap();
    let mut m = zinc_of(d.path(), &ENDS[..1], &base("packing.fill.ao = \"x\"\n"));
    let before = text_of(&m);
    let why = m.set_packing_recipe(RMAOS, PackRecipe::Rfaos);
    let place = format!("\"files.{RFAOS}.packing.fill.ao\"");
    assert!(why.as_ref().is_some_and(|w| w.contains(&place)), "{why:?}");
    assert_eq!(text_of(&m), before);
}

/// Clear recipe is the reset of the recipe under both names, and a fill's reset is that of its own field in each table.
/// Catches a leftover that can't be used, and one of another field taken along.
#[test]
fn a_packing_reset_takes_its_own_text_whatever_it_is() {
    let d = tempfile::tempdir().unwrap();
    let more = format!(
        "[files.\"{RMAOS}\"]\npacking.recipe = \"rmaos\"\npacking.fill.ao = \"x\"\npacking.fill.glossiness = \"y\" # mine\n[files.\"{RMAOS}.png\"]\npacking.fill.ao = 40\n[files.\"{RFAOS}\"]\npacking.recipe = 7\n"
    );
    let mut m = zinc_of(d.path(), &ENDS[..1], &typed("pbr_albedo", &more));
    m.clear_packing_recipe(RMAOS);
    idle(&mut m);
    assert!(!text_of(&m).contains("packing.recipe"), "{}", text_of(&m));
    m.set_pack_fill(RMAOS, RawMap::Ao, None);
    idle(&mut m);
    assert!(!text_of(&m).contains("fill.ao"), "{}", text_of(&m));
    m.set_pack_fill(RMAOS, RawMap::Roughness, Some(9));
    m.set_pack_fill(RMAOS, RawMap::Roughness, None);
    let left = "packing.fill.glossiness = \"y\" # mine";
    assert!(text_of(&m).contains(left), "{}", text_of(&m));
}

/// A channel goes from one helper to another in one step. Catches an unusable list of the other helper written over, a
/// pick that lands on one of the two, and one that does nothing without a word.
#[test]
fn a_channel_source_writes_over_no_other_helpers_text() {
    let list = |key: &str, v: &str| format!("[files.\"{key}\"]\nhelper.fills = {v}\n");
    let good = list(ROUGH, "[\"rmaos.r\"]");
    let ao = "[\"rmaos.b\"]";
    let refused = [
        (
            list(ROUGH, "[\"rmaos.r\", \"nope\"]") + &list(AO, ao),
            format!("files.{ROUGH}.helper.fills"),
        ),
        (
            format!("{good}[files.\"{AO}\"]\nhelper = 5\n"),
            format!("files.{AO}.helper"),
        ),
    ];
    for (more, place) in refused {
        let d = tempfile::tempdir().unwrap();
        let mut m = zinc_of(d.path(), &ENDS, &typed("pbr_albedo", &more));
        assert!(m.item(RMAOS).is_some(), "premise: {more}");
        let before = both(&m);
        m.set_channel_helper(RMAOS, 0, Some(AO));
        assert_eq!(both(&m), before, "{more}");
        let said = last_message(&m);
        assert!(said.contains(&format!("\"{place}\"")), "{place}: {said}");
    }

    // The list of the helper that is picked is the pick's own.
    let d = tempfile::tempdir().unwrap();
    let more = good + &list(AO, "\"nope\"");
    let mut m = zinc_of(d.path(), &ENDS, &typed("pbr_albedo", &more));
    m.set_channel_helper(RMAOS, 0, Some(AO));
    let now = text_of(&m);
    assert!(!now.contains("nope"), "{now}");
    let p = m.project.as_ref().unwrap();
    let fills = p.file_value(AO, "helper.fills").unwrap();
    assert!(fills.to_string().contains("rmaos.r"), "{now}");
    assert_eq!(p.file_value(ROUGH, "helper.fills"), Some(json!([])));
}

/// `kept_text::every_edit_keeps_the_text_it_is_not_for` for the packing edits: every fault the engine's tests know,
/// and those of the packing and helper settings in each entry such an edit can reach.
#[test]
fn every_packing_edit_keeps_the_text_it_is_not_for() {
    /// The edit, the entries and the field that are its own, and the words its lines hold.
    type Case = (
        &'static str,
        Edit,
        &'static [&'static str],
        &'static str,
        &'static [&'static str],
    );
    let edits: [Case; 8] = [
        (
            "fill",
            |m| m.set_pack_fill(RMAOS, RawMap::Ao, Some(9)),
            &[RMAOS],
            "packing.fill.ao",
            &["ao", "fill"],
        ),
        (
            "fill reset",
            |m| m.set_pack_fill(RMAOS, RawMap::Ao, None),
            &[RMAOS],
            "packing.fill.ao",
            &["ao", "fill"],
        ),
        (
            "clear recipe",
            |m| m.clear_packing_recipe(RMAOS),
            &[RMAOS, RFAOS],
            "packing.recipe",
            &["recipe"],
        ),
        (
            "recipe",
            |m| {
                m.set_packing_recipe(RMAOS, PackRecipe::Rfaos);
            },
            &[RMAOS, RFAOS],
            "packing.recipe",
            &["packing", "recipe", "fill", "ao"],
        ),
        (
            "type",
            |m| m.set_field(ZINC, "subtype", json!(Subtype::SkinAlbedo)),
            &[ZINC],
            "subtype",
            &["packing", "recipe", "fill", "ao", "subtype"],
        ),
        (
            "shader",
            |m| {
                m.set_shader(
                    &set_of(m),
                    Some(engine::shader::Shader::AdvancedSkin.into()),
                )
            },
            &[ZINC],
            "subtype",
            &["packing", "recipe", "fill", "ao", "subtype"],
        ),
        (
            "source",
            |m| m.set_channel_helper(RMAOS, 0, Some(AO)),
            &[AO],
            "helper.fills",
            &["fills", "helper"],
        ),
        (
            "no source",
            |m| m.set_channel_helper(RMAOS, 0, None),
            &[],
            "",
            &["fills", "helper"],
        ),
    ];
    let mut faults: Vec<String> =
        serde_json::from_str(include_str!("../../engine/tests/config_faults.json")).unwrap();
    for key in [RMAOS, RFAOS, ROUGH, AO] {
        for fault in [
            "packing.recipe = [\"?\"]",
            "packing.fill.ao = [\"?\"]\npacking.fill.specular = 40",
            "packing.fill.glossiness = [\"?\"]\npacking.fill.roughness = 40",
            "packing.fill.fuzz = [\"?\"]",
            "packing.fil = 5",
            "packing = 5",
            "helper.fills = [\"rmaos.r\", \"?\"]",
            "helper.fills = 5",
            "helper.role = [\"?\"]",
            "helper = 5",
        ] {
            faults.push(format!("[files.\"{key}\"]\n{fault}\n"));
        }
    }

    let d = tempfile::tempdir().unwrap();
    let mut m = zinc_of(d.path(), &ENDS, &typed("pbr_albedo", ""));
    let toml = m.project.as_ref().unwrap().path().to_path_buf();
    // Something for each reset, in a table no fault has.
    let own =
        format!("[files.\"{RMAOS}.png\"]\npacking.recipe = \"rmaos\"\npacking.fill.ao = 40\n");
    let base = typed("pbr_albedo", &own);
    let (mut ran, mut changed) = (0, std::collections::BTreeMap::new());
    for fault in &faults {
        let text = noted(fault, RMAOS) + &base;
        if text.parse::<toml::Table>().is_err() {
            // The fault stands where the base has its own table.
            continue;
        }
        std::fs::write(&toml, &text).unwrap();
        m.reload_documents();
        idle(&mut m);
        let start = both(&m);
        let bad = skipped_paths(&m);
        // As in kept_text, the shared fault corpus includes malformed targets. They refuse the whole file.
        if fault.starts_with("target = {") {
            assert!(m.toml_unusable(), "{text}");
            assert_eq!(std::fs::read_to_string(&toml).unwrap(), text);
            continue;
        }
        assert!(!m.toml_unusable(), "guard: {text}");
        if bad.is_empty() || m.item(RMAOS).is_none() {
            continue;
        }
        ran += 1;
        for (what, edit, entries, field, names) in &edits {
            let steps = m.history.undo.len();
            edit(&mut m);
            let now = text_of(&m);
            if m.history.undo.len() == steps {
                assert_eq!(both(&m), start, "{what}: no step");
                continue;
            }
            *changed.entry(*what).or_insert(0) += 1;
            let own = |p: &[String]| {
                p.len() > 2
                    && entries.iter().any(|e| p[1].starts_with(e))
                    && p[2..].join(".").starts_with(field)
            };
            let left = skipped_paths(&m);
            for p in bad.iter().filter(|p| !own(p)) {
                let twin = twin(&start[0], p);
                assert!(
                    left.contains(p) || twin,
                    "{what} {p:?}\n{}\n{now}",
                    start[0]
                );
                let was = spelled_in(&start[0], p);
                assert_eq!(spelled_in(&now, p), was, "{what} {p:?}\n{now}");
            }
            assert!(keeps(&start[0], &now, names), "{what}\n{}\n{now}", start[0]);
            m.undo();
            assert_eq!(both(&m), start, "Undo of {what}");
            m.redo();
            assert_eq!(text_of(&m), now, "Redo of {what}");
            m.undo();
        }
    }
    let each = edits.iter().all(|e| changed.get(e.0) > Some(&9));
    assert!(ran > 150 && each, "{ran} of {}: {changed:?}", faults.len());
}

/// The set's own diffuse takes its type from a shader pick (Note PW). Catches a pick that writes over text of the type that
/// can't be used, or writes the shader alone beside it, and a refusal for text the pick has nothing to do with.
#[test]
fn a_shader_pick_takes_no_unusable_type_along() {
    use engine::shader::Shader;
    let other = "[files.\"pbr/ZINC.png\"]\nsubtype = 5 # mine\n";
    let good = typed("pbr_albedo", "");
    for (more, place) in [
        (
            format!("[files.\"{ZINC}\"]\nsubtype = \"albedo\" # mine\n"),
            format!("files.{ZINC}.subtype"),
        ),
        (
            format!("[files]\n\"{ZINC}\" = 5 # mine\n"),
            format!("files.{ZINC}"),
        ),
        (
            format!("{good}{other}"),
            "files.pbr/ZINC.png.subtype".into(),
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = zinc_of(d.path(), &ENDS, &more);
        let set = set_of(&m);
        let before = both(&m);
        for s in [Shader::AdvancedSkin, Shader::Glow] {
            m.set_shader(&set, Some(s.into()));
            assert_eq!(both(&m), before, "{s:?}: {more}");
            let said = last_message(&m);
            assert!(said.contains(&format!("\"{place}\"")), "{place}: {said}");
        }
    }

    // Auto takes the type back, so it asks too.
    let d = tempfile::tempdir().unwrap();
    let mut m = zinc_of(d.path(), &ENDS, &good);
    let set = set_of(&m);
    m.set_shader(&set, Some(Shader::Glow.into()));
    idle(&mut m);
    m.save().unwrap();
    let toml = d.path().join("textures/sdc.toml");
    std::fs::write(&toml, text_of(&m) + "\n" + other).unwrap();
    m.reload_documents();
    idle(&mut m);
    let before = both(&m);
    m.set_shader(&set, None);
    assert_eq!(both(&m), before);
    assert!(last_message(&m).contains("files.pbr/ZINC.png.subtype"));

    let d = tempfile::tempdir().unwrap();
    let beside = "formt = 1 # mine\n";
    let mut m = zinc_of(d.path(), &ENDS, &format!("{good}{beside}"));
    let set = set_of(&m);
    m.set_shader(&set, Some(Shader::AdvancedSkin.into()));
    idle(&mut m);
    let now = text_of(&m);
    assert!(
        now.contains("subtype = \"skin_albedo\"\n") && now.contains(beside),
        "{now}"
    );
}

/// `m/rock` decides the type of `M/ROCK.PNG`, since the engine applies it after the full name. Catches a type written where
/// it has no effect, over the old value there, by the Texture type row and by a shader pick, and an Auto that gives another
/// type back.
#[test]
fn a_type_and_a_shader_pick_beat_the_entry_that_decides() {
    use engine::shader::Shader;
    const KEY: &str = "M/ROCK.PNG";
    let full = format!("[files.\"{KEY}\"]\nsubtype = \"pbr_albedo\"\n");
    let stem = "[files.\"m/rock\"]\nsubtype = \"landscape_diffuse\"\n";
    for shader in [None, Some(Shader::Glow)] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        std::fs::create_dir_all(root.join("M")).unwrap();
        image::RgbImage::from_pixel(16, 16, image::Rgb([120, 90, 90]))
            .save(root.join(KEY))
            .unwrap();
        std::fs::write(root.join("sdc.toml"), format!("{full}{stem}")).unwrap();
        let mut m = support::opened_as_the_app(root, d.path().join("export"));
        let planned = |m: &AppModel| m.item(KEY).unwrap().job.as_ref().unwrap().profile.subtype;
        assert_eq!(planned(&m), Subtype::LandscapeDiffuse, "premise");
        let set = {
            let views = sdc_gui::model::sets::views(&m);
            let v = views.iter().find(|v| v.members.iter().any(|k| k == KEY));
            v.expect("premise: a set").id.clone()
        };
        match shader {
            Some(s) => m.set_shader(&set, Some(s.into())),
            None => m.set_field(KEY, "subtype", json!(Subtype::Diffuse)),
        }
        idle(&mut m);
        let now = text_of(&m);
        assert_eq!(planned(&m), Subtype::Diffuse, "{shader:?}\n{now}");
        assert!(
            now.contains(&full) && now.contains(stem),
            "{shader:?}\n{now}"
        );
        if shader.is_some() {
            m.set_shader(&set, None);
            idle(&mut m);
            let now = text_of(&m);
            assert_eq!(planned(&m), Subtype::LandscapeDiffuse, "{now}");
            assert!(now.contains(&full) && now.contains(stem), "{now}");
        }
    }
}

/// What a pick stores of the types from before, through Save. Catches the comments in the two tables written twice, or gone
/// with an entry that goes.
#[test]
fn the_types_from_before_keep_their_comments() {
    use engine::shader::Shader;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(&root).unwrap();
    let theirs = "  \"x/a.png\" = \"diffuse\", # theirs\n";
    let sets = format!(
        "[project]\nauto_skin = {{\n{theirs}  # about b\n  \"x/b.png\" = \"\", # b\n}}\nauto_type = {{\n  # why\n  \"{ZINC}\" = {{ now = \"skin_albedo\", before = \"pbr_albedo\" }}, # mine\n  \"x/c.png\" = {{ now = \"diffuse\", inferred = \"pbr_albedo\" }}, # c\n}}\n"
    );
    std::fs::write(root.join("sdc-project.toml"), &sets).unwrap();
    let mut m = zinc_of(d.path(), &ENDS, &typed("pbr_albedo", ""));
    let set = set_of(&m);
    let notes = ["# theirs", "# about b", "# b\n", "# why", "# mine", "# c\n"];
    for s in [Some(Shader::AdvancedSkin), Some(Shader::Glow), None] {
        m.set_shader(&set, s.map(Into::into));
        idle(&mut m);
        m.save().unwrap();
        let now = std::fs::read_to_string(root.join("sdc-project.toml")).unwrap();
        for note in notes {
            assert_eq!(now.matches(note).count(), 1, "{s:?} {note}: {now}");
        }
        assert!(now.contains(theirs), "{s:?}: {now}");
        let p = sdc_gui::sets_doc::SetsDoc::open(&root);
        assert_eq!(p.auto_skin().contains_key(ZINC), s.is_some(), "{now}");
        assert_eq!(p.auto_skin().len(), 3 + usize::from(s.is_some()), "{now}");
    }
}

/// Notes PV and PY7: two sets that hold each other's roughness, with unusable text under one of their packed names. It
/// refuses the switch of the set it is named after and stays; the other set's switch goes through and leaves it alone.
#[test]
fn unusable_text_under_a_swapped_sets_own_key_refuses_its_switch_alone() {
    const SETS: [&str; 2] = ["south/old_ear", "north/ear"];
    for (sfx, text, field) in [
        ("rmaos", "packing.fill.ao = \"x\" # mine", "packing.fill.ao"),
        ("rfaos", "packing.fill.ao = \"x\" # mine", "packing.fill.ao"),
        (
            "rfaos",
            "packing.recipe = \"rfoas\" # mine",
            "packing.recipe",
        ),
    ] {
        for (of, other) in [(0, 1), (1, 0)] {
            let (own, other) = (SETS[of], SETS[other]);
            let d = tempfile::tempdir().unwrap();
            let files: Vec<String> = (SETS.iter())
                .flat_map(|s| [format!("{s}.png"), format!("{s}_roughness.png")])
                .collect();
            let files: Vec<&str> = files.iter().map(String::as_str).collect();
            let typed = SETS.map(|s| format!("[files.\"{s}.png\"]\nsubtype = \"pbr_albedo\"\n"));
            let toml = format!("{}[files.\"{own}_{sfx}\"]\n{text}\n", typed.concat());
            let mut m = support::textures_fixture(d.path(), &files, &toml);
            m.edit_docs("t", None, true, |_, s| {
                s.add_member(SETS[0], "north/ear_roughness.png");
                s.add_member(SETS[1], "south/old_ear_roughness.png");
            });
            idle(&mut m);
            for s in SETS {
                assert!(m.item(&format!("{s}_rmaos")).is_some(), "premise: {s}");
            }
            let place = format!("files.{own}_{sfx}.{field}");
            let skipped = skipped_paths(&m);
            assert_eq!(skipped.len(), 1, "premise");
            assert_eq!(skipped[0].join("."), place, "premise");
            let before = both(&m);
            let skin = json!(Subtype::SkinAlbedo);
            m.set_field(&format!("{own}.png"), "subtype", skin.clone());
            assert_eq!(both(&m), before, "{place}");
            let said = last_message(&m);
            assert!(said.contains(&format!("\"{place}\"")), "{place}: {said}");
            if field != "packing.recipe" {
                let why = m.set_packing_recipe(&format!("{own}_rmaos"), PackRecipe::Rfaos);
                assert!(why.as_ref().is_some_and(|w| w.contains(&place)), "{why:?}");
                assert_eq!(both(&m), before, "{place}");
            }

            m.set_field(&format!("{other}.png"), "subtype", skin);
            idle(&mut m);
            assert!(m.item(&format!("{other}_rfaos")).is_some(), "{place}");
            assert!(m.item(&format!("{own}_rmaos")).is_some(), "{place}");
            assert!(text_of(&m).contains(text), "{}", text_of(&m));
        }
    }
}

/// A helper's list in the entry without its extension, beside an entry under its full name that holds another setting.
/// Catches the list read from one of them alone: a channel edit then drops the target that didn't land.
#[test]
fn a_channel_edit_keeps_the_list_of_a_helper_with_two_entries() {
    let d = tempfile::tempdir().unwrap();
    let stem = ROUGH.strip_suffix(".png").unwrap();
    let more = format!("[files.\"{stem}\"]\nhelper.fills = [\"rmaos.r\", \"cnr.a\"]\n[files.\"{ROUGH}\"]\nhelper.invert = true\n");
    let mut m = zinc_of(d.path(), &ENDS, &typed("pbr_albedo", &more));
    let before = both(&m);
    m.set_channel_helper(RMAOS, 0, None);
    idle(&mut m);
    let p = m.project.as_ref().unwrap();
    let list = p.effective_value(ROUGH, "helper.fills");
    assert_eq!(list, Some(json!(["cnr.a"])), "{}", text_of(&m));
    let invert = p.effective_value(ROUGH, "helper.invert");
    assert_eq!(invert, Some(json!(true)));
    m.undo();
    idle(&mut m);
    assert_eq!(both(&m), before);
}

/// The same where the map's own set was refused for its `[files]` key, so the map has no helper report (Note PY7).
#[test]
fn a_channel_edit_names_the_unusable_list_of_a_refused_packs_map() {
    const LENT: &str = "maps/stone_roughness.png";
    let d = tempfile::tempdir().unwrap();
    let toml = format!("[inputs.\"src/other.png\"]\nas = \"b/rock.png\"\n[files.\"{LENT}\"]\nhelper.fills = [\"rmaos.r\", \"?\"] # mine\n");
    let files = [
        "src/rock.png",
        "src/rock_roughness.png",
        "src/other.png",
        LENT,
        "c/slab.png",
        "c/slab_ao.png",
    ];
    let mut m = support::textures_fixture(d.path(), &files, &toml);
    m.edit_docs("t", None, true, |_, s| {
        s.add_member("b/rock", LENT);
        s.add_share("c/slab", LENT);
    });
    idle(&mut m);
    let lent = m.item(LENT).expect("the map");
    assert!(lent.helper.is_none(), "premise: {:?}", lent.status);
    let job = m.item("c/slab_rmaos").unwrap().job.as_ref().unwrap();
    let from = &job.pack.as_ref().unwrap().channels[0];
    assert!(
        matches!(from, engine::pack::ChannelSource::Source { path, .. } if path.ends_with(LENT)),
        "premise: {from:?}"
    );
    let before = both(&m);
    for pick in [Some("c/slab_ao.png"), None] {
        m.set_channel_helper("c/slab_rmaos", 0, pick);
        assert_eq!(both(&m), before, "{pick:?}");
        let said = last_message(&m);
        assert!(
            said.contains(&format!("files.{LENT}.helper.fills")),
            "{said}"
        );
    }
}

/// A borrowed map feeds a channel on its suggestion, because its own list can't be used and its own set packs nothing.
/// Catches another source, or none, picked over that list without a word.
#[test]
fn a_channel_edit_names_the_unusable_list_of_a_borrowed_map() {
    const LENT: &str = "a/rock_roughness.png";
    let d = tempfile::tempdir().unwrap();
    let toml = format!("[files.\"a/rock_rmaos\"]\npacking.enabled = false\n[files.\"{LENT}\"]\nhelper.fills = [\"rmaos.r\", \"?\"] # mine\n");
    let files = ["a/rock.png", LENT, "b/stone.png", "b/stone_ao.png"];
    let mut m = support::textures_fixture(d.path(), &files, &toml);
    m.edit_docs("t", None, true, |_, s| s.add_share("b/stone", LENT));
    idle(&mut m);
    let job = m.item("b/stone_rmaos").unwrap().job.as_ref().unwrap();
    let from = &job.pack.as_ref().unwrap().channels[0];
    assert!(
        matches!(from, engine::pack::ChannelSource::Source { path, .. } if path.ends_with(LENT)),
        "premise: {from:?}"
    );
    let before = both(&m);
    for pick in [Some("b/stone_ao.png"), None] {
        m.set_channel_helper("b/stone_rmaos", 0, pick);
        assert_eq!(both(&m), before, "{pick:?}");
        let said = last_message(&m);
        assert!(
            said.contains(&format!("files.{LENT}.helper.fills")),
            "{said}"
        );
    }
}
