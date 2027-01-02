//! Note AP: per-suffix branches in the preset creator. Every test uses a temporary presets folder; the real %APPDATA%
//! is never read or written.
use engine::config::{Format, ResizeMode, Subtype, Target};
use sdc_gui::model::presets::PresetsModel;
use serde_json::json;
use std::path::Path;

fn copy_of_quality(dir: &Path) -> PresetsModel {
    let mut pm = PresetsModel::new(Some(dir.to_path_buf()), Target::Cs);
    pm.select("cs-quality");
    pm.duplicate();
    pm.set_id("branchy");
    pm
}

/// The `[format, tag]` pair of the first BC1 encoding `st` allows under CS.
fn bc1_of(st: Subtype) -> serde_json::Value {
    let (f, t) = engine::policy::allowed_encodings(st, Target::Cs)
        .into_iter()
        .find(|(f, _)| *f == Format::Bc1)
        .expect("a BC1 encoding");
    json!([f, t])
}

fn rules(pm: &PresetsModel) -> Vec<toml::Value> {
    let t: toml::Table = toml::from_str(&pm.toml_text()).unwrap();
    t.get("rules")
        .and_then(|r| r.as_array().cloned())
        .unwrap_or_default()
}

#[test]
fn a_built_in_suffix_branch_saves_one_suffix_rule() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    pm.set_branch_field(Subtype::Diffuse, "d", "format", bc1_of(Subtype::Diffuse));
    pm.set_branch_field(Subtype::Diffuse, "d", "resize", json!("half"));
    assert_eq!(pm.status(), &Ok(()));
    let r = rules(&pm);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0]["match"]["suffix"].as_str(), Some("d"));
    assert_eq!(r[0]["match"]["subtypes"][0].as_str(), Some("diffuse"));
    assert_eq!(r[0]["overrides"]["format"].as_str(), Some("bc1"));
    assert_eq!(r[0]["overrides"]["resize"].as_str(), Some("half"));
    // The sub-type's own table is untouched: the no-suffix default.
    assert_eq!(pm.field(Subtype::Diffuse, "format"), None);
    let row = pm.row(Subtype::Diffuse).unwrap();
    let b = row.branches.iter().find(|b| b.suffix == "d").unwrap();
    assert!(!b.alias);
    assert_eq!(b.overrides, 2, "format (with its tag) and resize");
    assert_eq!(b.profile.as_ref().unwrap().format, Format::Bc1);
    assert_eq!(row.profile.as_ref().unwrap().format, Format::Bc7);
}

#[test]
fn reset_on_a_branch_field_removes_it_and_an_emptied_branch_writes_no_rule() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    let before = pm.toml_text();
    pm.set_branch_field(Subtype::Diffuse, "d", "resize", json!("half"));
    pm.set_branch_field(Subtype::Diffuse, "d", "mips.levels", json!(5));
    pm.clear_branch_field(Subtype::Diffuse, "d", "resize");
    assert_eq!(pm.branch_field(Subtype::Diffuse, "d", "resize"), None);
    assert_eq!(
        pm.branch_field(Subtype::Diffuse, "d", "mips.levels"),
        Some(json!(5))
    );
    pm.clear_branch_field(Subtype::Diffuse, "d", "mips.levels");
    assert!(rules(&pm).is_empty());
    assert_eq!(pm.toml_text(), before);
}

#[test]
fn an_alias_branch_saves_a_glob_rule_after_the_suffix_rules_and_removing_the_alias_drops_it() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    pm.set_branch_field(Subtype::Diffuse, "d", "resize", json!("half"));
    pm.add_alias("foo", "d").unwrap();
    let row = pm.row(Subtype::Diffuse).unwrap();
    let b = row.branches.iter().find(|b| b.suffix == "foo").unwrap();
    assert!(
        b.alias && b.overrides == 0,
        "a new alias opens an empty branch"
    );
    pm.set_branch_field(Subtype::Diffuse, "foo", "mips.levels", json!(4));
    assert_eq!(pm.status(), &Ok(()));
    let r = rules(&pm);
    // Rules layer in file order (AP10): the alias rule comes after the `_d` rule, so it adds to it.
    assert_eq!(r[0]["match"]["suffix"].as_str(), Some("d"));
    assert_eq!(r[1]["match"]["glob"].as_str(), Some("*_foo.*"));
    assert_eq!(r[1]["match"]["subtypes"][0].as_str(), Some("diffuse"));
    pm.remove_alias("foo");
    let r = rules(&pm);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["match"]["suffix"].as_str(), Some("d"));
}

#[test]
fn a_hand_written_rule_survives_a_save_and_is_listed_read_only() {
    let d = tempfile::tempdir().unwrap();
    let text = "schema_version = 1\nid = \"hand\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n# Keep me.\n[[rules]]\nmatch = { glob = \"**/armor/**\" }\noverrides = { resize = \"half\" }\n";
    std::fs::write(d.path().join("hand.toml"), text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("hand");
    assert_eq!(pm.hand_rules().len(), 1);
    assert!(pm.hand_rules()[0].contains("**/armor/**"));
    pm.set_branch_field(Subtype::Normal, "n", "resize", json!("half"));
    pm.save().unwrap();
    let r = rules(&pm);
    assert_eq!(r.len(), 2);
    // A branch goes after the hand-written rules, so it layers on top of them.
    assert_eq!(r[0]["match"]["glob"].as_str(), Some("**/armor/**"));
    assert_eq!(r[1]["match"]["suffix"].as_str(), Some("n"));
    assert_eq!(pm.hand_rules().len(), 1);
    // A rule that names several sub-types is never taken for a branch.
    pm.select("cs-compact");
    pm.duplicate();
    assert_eq!(pm.hand_rules().len(), rules(&pm).len());
    assert!(pm
        .row(Subtype::Diffuse)
        .unwrap()
        .branches
        .iter()
        .all(|b| b.overrides == 0));
}

#[test]
fn branches_round_trip_through_save_and_reload() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    pm.add_alias("foo", "d").unwrap();
    pm.set_branch_field(Subtype::Diffuse, "foo", "resize", json!("half"));
    pm.set_branch_field(Subtype::Diffuse, "d", "format", bc1_of(Subtype::Diffuse));
    pm.add_alias("dmask", "m").unwrap();
    pm.set_branch_field(Subtype::Envmask, "dmask", "channels.swizzle", json!("bgr1"));
    let shown = |pm: &PresetsModel| -> Vec<(Subtype, String, usize, Option<Format>)> {
        pm.rows()
            .iter()
            .flat_map(|r| {
                r.branches.iter().map(move |b| {
                    (
                        r.subtype,
                        b.suffix.clone(),
                        b.overrides,
                        b.profile.as_ref().ok().map(|p| p.format),
                    )
                })
            })
            .collect()
    };
    let before = shown(&pm);
    pm.save().unwrap();
    let mut again = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    again.select("branchy");
    assert_eq!(shown(&again), before);
    assert_eq!(
        again.branch_field(Subtype::Envmask, "dmask", "channels.swizzle"),
        Some(json!("bgr1"))
    );
}

fn model_on(dir: &Path, files: &[&str]) -> sdc_gui::model::AppModel {
    let root = dir.join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    for f in files {
        image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgb([x as u8, 10, 200]))
            .save(root.join("a").join(f))
            .unwrap();
    }
    let mut m = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings {
            export_folder: Some(dir.join("export")),
            ..Default::default()
        },
        None,
        std::sync::Arc::new(engine::session::Session::new().unwrap()),
    );
    m.user_presets = Some(dir.join("presets"));
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m
}

fn profile(m: &sdc_gui::model::AppModel, key: &str) -> engine::config::Profile {
    m.item(key)
        .and_then(|i| i.job.as_ref())
        .unwrap_or_else(|| panic!("{key} planned"))
        .profile
        .clone()
}

#[test]
fn a_plan_uses_the_branch_for_its_suffix_and_files_beats_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model_on(d.path(), &["x_d.png", "x.png", "y_foo.png"]);
    assert_eq!(profile(&m, "a/x.png").subtype, Subtype::Diffuse);
    let pm = m.presets_model();
    pm.select("cs-quality");
    pm.duplicate();
    pm.set_id("branchy");
    pm.set_branch_field(Subtype::Diffuse, "d", "format", bc1_of(Subtype::Diffuse));
    pm.add_alias("foo", "d").unwrap();
    pm.set_branch_field(Subtype::Diffuse, "foo", "resize", json!("half"));
    pm.save().unwrap();
    m.set_preset(Some("branchy".into()));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(
        profile(&m, "a/x_d.png").format,
        Format::Bc1,
        "the _d branch"
    );
    assert_eq!(
        profile(&m, "a/x.png").format,
        Format::Bc7,
        "no suffix: the default"
    );
    let foo = profile(&m, "a/y_foo.png");
    assert_eq!(foo.subtype, Subtype::Diffuse);
    assert_eq!(foo.resize, ResizeMode::Half, "the _foo branch");
    assert_eq!(foo.format, Format::Bc1, "layered on the _d branch (AP10)");
    // An explicit [files] value beats the branch.
    m.set_field("a/x_d.png", "format", json!("bc7"));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(profile(&m, "a/x_d.png").format, Format::Bc7);
}

#[test]
fn a_branch_layers_on_a_duplicated_compacts_bc1_rule() {
    // AP10: cs-compact's opaque-colour rule (format bc1, resize none) still applies to `_d` files; the `_d` branch
    // after it changes only the field it sets.
    let d = tempfile::tempdir().unwrap();
    let mut m = model_on(d.path(), &["x_d.png", "x.png"]);
    let pm = m.presets_model();
    pm.select("cs-compact");
    pm.duplicate();
    pm.set_id("compact-branchy");
    pm.set_branch_field(Subtype::Diffuse, "d", "resize", json!("half"));
    let t: toml::Table = toml::from_str(&pm.toml_text()).unwrap();
    let r = t["rules"].as_array().unwrap();
    assert_eq!(r.last().unwrap()["match"]["suffix"].as_str(), Some("d"));
    pm.save().unwrap();
    m.set_preset(Some("compact-branchy".into()));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let xd = profile(&m, "a/x_d.png");
    assert_eq!((xd.format, xd.resize), (Format::Bc1, ResizeMode::Half));
    let x = profile(&m, "a/x.png");
    assert_eq!((x.format, x.resize), (Format::Bc1, ResizeMode::None));
}

#[test]
fn an_alias_branch_shows_what_its_files_get_on_top_of_the_canonical_branch() {
    // AP11: the `_foo` header and hints show the `_d` branch underneath.
    let d = tempfile::tempdir().unwrap();
    let mut pm = copy_of_quality(d.path());
    pm.set_branch_field(Subtype::Diffuse, "d", "format", bc1_of(Subtype::Diffuse));
    pm.add_alias("foo", "d").unwrap();
    pm.set_branch_field(Subtype::Diffuse, "foo", "resize", json!("half"));
    let row = pm.row(Subtype::Diffuse).unwrap();
    let foo = row.branches.iter().find(|b| b.suffix == "foo").unwrap();
    let p = foo.profile.as_ref().unwrap();
    assert_eq!((p.format, p.resize), (Format::Bc1, ResizeMode::Half));
    let i = foo.inherited.as_ref().unwrap();
    assert_eq!((i.format, i.resize), (Format::Bc1, ResizeMode::None));
    assert!(!foo.by_alpha);
    // A rule on alpha content is not guessed: the header says so.
    pm.select("cs-compact");
    pm.duplicate();
    let row = pm.row(Subtype::Diffuse).unwrap();
    let b = row.branches.iter().find(|b| b.suffix == "d").unwrap();
    assert!(b.by_alpha);
    assert_eq!(b.profile.as_ref().unwrap().format, Format::Bc7);
}

/// Note NC8: cs-standard's BC1 rules for RMAOS match on the source's own alpha, so the suffix preview shows them as
/// conditional on the source ("+ rules by alpha or bit depth"), not as applied: the `_rmaos` branch stays BC7 without
/// channel weights, at the preset's half size.
#[test]
fn a_standard_rmaos_branch_shows_its_bc1_rules_as_conditional() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("cs-standard");
    assert_eq!(pm.status(), &Ok(()));
    let row = pm.row(Subtype::Rmaos).unwrap();
    let b = row.branches.iter().find(|b| b.suffix == "rmaos").unwrap();
    assert!(b.by_alpha);
    let p = b.profile.as_ref().unwrap();
    assert_eq!(
        (p.format, p.encoder.bc1_weights, p.resize),
        (Format::Bc7, None, ResizeMode::Half)
    );
    // An editable copy loads as the built-in does.
    pm.duplicate();
    assert_eq!(pm.status(), &Ok(()));
}

/// Note NC9: a rule on the source's bit depth alone cannot be known for a suffix, so the preview shows it as
/// conditional, not as applied: the `_d` branch stays BC7, and the rule stays a hand-written one (AP4).
#[test]
fn a_depth_only_rule_shows_as_conditional() {
    let d = tempfile::tempdir().unwrap();
    let text = "schema_version = 1\nid = \"deep\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n[[rules]]\nmatch = { min_bit_depth = 16, subtypes = [\"diffuse\"] }\noverrides = { format = \"bc6h_uf16\", color = { tag = \"n/a\" } }\n";
    std::fs::write(d.path().join("deep.toml"), text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("deep");
    assert_eq!(pm.status(), &Ok(()));
    let row = pm.row(Subtype::Diffuse).unwrap();
    let b = row.branches.iter().find(|b| b.suffix == "d").unwrap();
    assert!(b.by_alpha);
    assert_eq!(b.profile.as_ref().unwrap().format, Format::Bc7);
    assert_eq!(pm.hand_rules().len(), 1);
}

/// Note NC9: `cs-max` opens in the Presets editor, every row and branch resolves, its BC6H rules show as conditional on
/// the `_d` branch (BC7 there), and an editable copy loads as the built-in does.
#[test]
fn max_opens_in_the_presets_editor() {
    let d = tempfile::tempdir().unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("cs-max");
    assert_eq!(pm.status(), &Ok(()));
    for st in Subtype::ALL {
        let Some(row) = pm.row(st) else { continue };
        assert!(
            row.profile.is_ok(),
            "{st:?}: {:?}",
            row.profile.as_ref().err()
        );
        for b in &row.branches {
            assert!(
                b.profile.is_ok(),
                "{st:?} _{}: {:?}",
                b.suffix,
                b.profile.as_ref().err()
            );
        }
    }
    let row = pm.row(Subtype::Diffuse).unwrap();
    let b = row.branches.iter().find(|b| b.suffix == "d").unwrap();
    assert!(b.by_alpha);
    let p = b.profile.as_ref().unwrap();
    assert_eq!(
        (p.format, p.encoder.effort),
        (Format::Bc7, engine::config::Effort::Max)
    );
    assert!(b.compares_colour);
    pm.duplicate();
    assert_eq!(pm.status(), &Ok(()));
}

/// The header's Preset menu offers both opt-in `cs` presets beside the default.
#[test]
fn the_preset_menu_offers_standard_and_max() {
    let mut m = sdc_gui::model::AppModel::placeholder(sdc_gui::settings::GuiSettings::default());
    let choices = m.preset_choices();
    for id in ["cs-quality", "cs-standard", "cs-max"] {
        assert!(choices.contains(&id.to_string()), "{id}: {choices:?}");
    }
}

#[test]
fn a_new_built_in_branch_goes_after_every_hand_written_rule() {
    let d = tempfile::tempdir().unwrap();
    let text = "schema_version = 1\nid = \"mixed\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n[suffix_aliases]\nfoo = \"d\"\n\n[[rules]]\nmatch = { glob = \"*_foo.*\", subtypes = [\"diffuse\"] }\noverrides = { resize = \"half\" }\n\n[[rules]]\nmatch = { glob = \"**/armor/**\" }\noverrides = { mips = { levels = 3 } }\n";
    std::fs::write(d.path().join("mixed.toml"), text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("mixed");
    pm.set_branch_field(Subtype::Diffuse, "d", "mips.levels", json!(5));
    let r = rules(&pm);
    assert_eq!(r[0]["match"]["glob"].as_str(), Some("*_foo.*"));
    assert_eq!(r[1]["match"]["glob"].as_str(), Some("**/armor/**"));
    assert_eq!(r[2]["match"]["suffix"].as_str(), Some("d"));
}

/// Note RC6: a branch inherits what a base preset's rule for the same suffix sets, and ↺ shows just that.
#[test]
fn a_branch_inherits_its_bases_rule_for_the_suffix() {
    use engine::config::MipFilter;
    let d = tempfile::tempdir().unwrap();
    let rule = |filter: &str| {
        format!("[[rules]]\nmatch = {{ suffix = \"d\", subtypes = [\"diffuse\"] }}\noverrides = {{ mips = {{ filter = \"{filter}\" }} }}\n")
    };
    for (id, base, rest) in [
        ("ground", "cs-quality", rule("tent")),
        (
            "mine",
            "ground",
            format!(
                "[categories.color]\nmips.filter = \"kaiser\"\n{}",
                rule("box")
            ),
        ),
    ] {
        let head =
            format!("schema_version = 1\nid = \"{id}\"\nversion = \"1\"\nbase = \"{base}\"\n");
        std::fs::write(d.path().join(format!("{id}.toml")), head + &rest).unwrap();
    }
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("mine");
    let filters = |pm: &PresetsModel| {
        let row = pm.row(Subtype::Diffuse).unwrap();
        let b = row.branches.iter().find(|b| b.suffix == "d").unwrap();
        [&b.profile, &b.inherited].map(|p| p.as_ref().unwrap().mips.filter)
    };
    assert_eq!(filters(&pm), [MipFilter::Box, MipFilter::Tent]);
    pm.clear_branch_field(Subtype::Diffuse, "d", "mips.filter");
    assert_eq!(filters(&pm), [MipFilter::Tent; 2]);
}

/// Of the rules for one branch the last that sets the DDS tag decides it, so a pick goes there. A rule the editor only shows
/// is left alone, and the editor says why nothing changed. Catches a pick written where it does nothing.
#[test]
fn a_tag_pick_goes_to_the_rule_that_decides_it() {
    use engine::config::ColorTag;
    let head = "schema_version = 1\nid = \"tags\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n[subtypes.pbr_albedo]\nformat = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\n\n";
    let on = |matcher: &str, overrides: &str| {
        format!("[[rules]]\nmatch = {{ {matcher} }}\noverrides = {{ {overrides} }}\n\n")
    };
    let own = "suffix = \"d\", subtypes = [\"pbr_albedo\"]";
    let first = on(own, "format = \"bc7\"");
    // It can't be used, so the rules are counted without it.
    let unusable = on(own, "bogus = 1");
    let (tag, by_hand) = (
        on(own, "color = { tag = \"n/a\" }"),
        on("suffix = \"d\"", "color = { tag = \"n/a\" }"),
    );
    let open = |text: &str| {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("tags.toml"), text).unwrap();
        let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
        pm.select("tags");
        assert_eq!((pm.status(), pm.dirty()), (&Ok(()), false), "{text}");
        pm.set_branch_field(Subtype::PbrAlbedo, "d", "color.tag", json!("srgb"));
        (d, pm)
    };
    for text in [
        format!("{head}{first}{tag}"),
        format!("{head}{unusable}{first}{tag}"),
    ] {
        let (d, mut pm) = open(&text);
        assert_eq!(pm.status(), &Ok(()));
        pm.save().unwrap();
        let saved = std::fs::read_to_string(d.path().join("tags.toml")).unwrap();
        let want = text.replace(&tag, &tag.replace("n/a", "srgb"));
        assert_eq!(saved, want);
        let row = pm.row(Subtype::PbrAlbedo).unwrap();
        let b = row.branches.iter().find(|b| b.suffix == "d").unwrap();
        let p = b.profile.as_ref().unwrap();
        assert_eq!((p.format, p.color.tag), (Format::Bc7, ColorTag::Srgb));
    }
    let text = format!("{head}{first}{by_hand}");
    let (_d, pm) = open(&text);
    assert_eq!((pm.dirty(), pm.toml_text()), (false, text));
    let said = pm.error.as_deref().unwrap_or_default();
    assert!(said.contains("a later rule"), "{said}");
}

/// A DDS tag alone in a branch goes with the branch's format, not the type's, both ways. Catches the type's format judged
/// for a branch: it refuses the first tag, which is right, and takes the second, which is not.
#[test]
fn a_tag_in_a_branch_is_judged_by_the_branchs_format() {
    let head = "schema_version = 1\nid = \"tags\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n";
    let hdr = "format = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\n";
    let rule = |overrides: &str| {
        format!("[[rules]]\nmatch = {{ suffix = \"d\", subtypes = [\"pbr_albedo\"] }}\noverrides = {{ {overrides} }}\n")
    };
    let own = rule("format = \"bc7\"");
    let texts = [
        (format!("{head}[subtypes.pbr_albedo]\n{hdr}\n{own}"), true),
        (
            head.to_string() + &rule("format = \"bc6h_uf16\", color = { tag = \"n/a\" }"),
            false,
        ),
    ];
    for (text, taken) in texts {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("tags.toml");
        std::fs::write(&file, &text).unwrap();
        let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
        pm.select("tags");
        assert_eq!((pm.status(), pm.dirty()), (&Ok(()), false), "{text}");
        pm.set_branch_field(Subtype::PbrAlbedo, "d", "color.tag", json!("srgb"));
        assert_eq!(pm.dirty(), taken, "{text}");
        pm.save().unwrap();
        let want = match taken {
            true => text.replace("\"bc7\" }", "\"bc7\" , color = { tag = \"srgb\" } }"),
            false => text,
        };
        assert_eq!(std::fs::read_to_string(&file).unwrap(), want);
    }
}

/// A preset of two `_d` entries of the albedo branch, then `rest`.
fn two_entries(first: &str, second: &str, rest: &str) -> String {
    let own = "match = { suffix = \"d\", subtypes = [\"pbr_albedo\"] }";
    let entry = |n: &str, o: &str| {
        format!("\n# {n}\n[[rules]]\n{own}\noverrides = {{ {o} }} # beside {n}\n")
    };
    format!(
        "schema_version = 1\nid = \"two\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n{}{}{rest}",
        entry("first", first),
        entry("second", second)
    )
}

const HDR: &str = "format = \"bc6h_uf16\", color = { tag = \"n/a\" }";

/// A project with a PBR set whose 16-bit `a/x_d.png` uses the preset `text`: with 8 bits BC6H is refused (Note NC2) and
/// the preset switch writes another format for the file.
fn open_two(text: &str) -> (tempfile::TempDir, sdc_gui::model::AppModel) {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("presets")).unwrap();
    std::fs::write(d.path().join("presets/two.toml"), text).unwrap();
    let mut m = model_on(d.path(), &["x_d.png", "x_rmaos.png"]);
    let root = d.path().join("textures");
    image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgb([x as u16 * 1000, 10, 200]))
        .save(root.join("a/x_d.png"))
        .unwrap();
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.set_preset(Some("two".into()));
    m.save().unwrap();
    m.presets_model().select("two");
    (d, m)
}

fn saved_two(d: &tempfile::TempDir) -> String {
    std::fs::read_to_string(d.path().join("presets/two.toml")).unwrap()
}

/// The `_d` branch as the editor shows it: its profile, the one without its entries, and the number of its settings.
fn d_branch(
    m: &mut sdc_gui::model::AppModel,
) -> (engine::config::Profile, engine::config::Profile, usize) {
    let pm = m.presets_model();
    let row = pm.row(Subtype::PbrAlbedo).unwrap();
    let b = row.branches.iter().find(|b| b.suffix == "d").unwrap();
    let [p, i] = [&b.profile, &b.inherited].map(|p| p.clone().unwrap());
    (p, i, b.overrides)
}

fn d_read(m: &mut sdc_gui::model::AppModel, field: &str) -> Option<serde_json::Value> {
    m.presets_model()
        .branch_field(Subtype::PbrAlbedo, "d", field)
}

/// The plan gives `a/x_d.png` what the editor shows for its branch.
fn plan_agrees(m: &mut sdc_gui::model::AppModel) {
    let shown = d_branch(m).0;
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let p = profile(m, "a/x_d.png");
    assert_eq!(
        (p.format, p.color.tag, p.resize, p.mips.levels),
        (
            shown.format,
            shown.color.tag,
            shown.resize,
            shown.mips.levels
        )
    );
}

/// Notes AP10, SE1: two entries of one branch layer in file order, so the editor reads a setting in the last one that
/// holds it, and shows what they give together. Catches a read that stops at the first entry.
#[test]
fn two_entries_of_one_branch_are_read_as_the_plan_reads_them() {
    let text = two_entries(
        "format = \"bc7\", resize = \"half\"",
        &format!("{HDR}, mips = {{ levels = 3 }}"),
        "",
    );
    let (_d, mut m) = open_two(&text);
    assert_eq!(d_read(&mut m, "format"), Some(json!("bc6h_uf16")));
    assert_eq!(d_read(&mut m, "color.tag"), Some(json!("n/a")));
    assert_eq!(d_read(&mut m, "resize"), Some(json!("half")));
    assert_eq!(d_read(&mut m, "mips.levels"), Some(json!(3)));
    let (p, inherited, n) = d_branch(&mut m);
    assert_eq!(
        (p.format, n),
        (Format::Bc6hUf16, 3),
        "format with its tag, resize, levels"
    );
    assert_eq!(inherited.resize, ResizeMode::None, "without both entries");
    plan_agrees(&mut m);
}

/// Note SE1: a Format pick writes the format and its tag into the last entry that holds either, and leaves the entries
/// before it. Catches a pick in the first entry, which the second overrides, and one written into every entry.
#[test]
fn a_format_pick_goes_into_the_last_entry_that_holds_the_format_or_its_tag() {
    for (first, second, saved) in [
        (
            "format = \"bc7\", resize = \"half\"".to_string(),
            format!("{HDR}, mips = {{ levels = 3 }}"),
            "format = \"bc7\", color = { tag = \"srgb\" }, mips = { levels = 3 } }",
        ),
        (
            format!("{HDR}, resize = \"half\""),
            "color = { tag = \"n/a\" }, mips = { levels = 3 }".to_string(),
            "color = { tag = \"srgb\" }, mips = { levels = 3 } , format = \"bc7\"}",
        ),
    ] {
        let text = two_entries(&first, &second, "");
        let (d, mut m) = open_two(&text);
        m.presets_model().set_branch_field(
            Subtype::PbrAlbedo,
            "d",
            "format",
            json!(["bc7", "srgb"]),
        );
        m.presets_model().save().unwrap();
        assert_eq!(saved_two(&d), text.replace(&format!("{second} }}"), saved));
        let p = d_branch(&mut m).0;
        assert_eq!(json!([p.format, p.color.tag]), json!(["bc7", "srgb"]));
        plan_agrees(&mut m);
    }
}

/// Note NC9: a rule's `n/a` goes with its HDR format only where one rule holds both, so a pick keeps the pair together.
/// Catches the two written into two entries, which a project rule that sets a format alone then leaves invalid.
#[test]
fn an_hdr_pick_keeps_the_tag_with_its_format() {
    let first = "format = \"bc7\", color = { tag = \"srgb\" }";
    let text = two_entries(first, "format = \"bc7\", resize = \"half\"", "");
    let (d, mut m) = open_two(&text);
    m.presets_model().set_branch_field(
        Subtype::PbrAlbedo,
        "d",
        "format",
        json!(["bc6h_uf16", "n/a"]),
    );
    m.presets_model().save().unwrap();
    let pair = "format = \"bc6h_uf16\", resize = \"half\" , color = { tag = \"n/a\" }";
    let want = text.replace("format = \"bc7\", resize = \"half\"", pair);
    assert_eq!(saved_two(&d), want);
    let project = d.path().join("textures/sdc.toml");
    let was = std::fs::read_to_string(&project).unwrap();
    let rule = "\n[[rules]]\nmatch = { glob = \"**/*_d.*\" }\noverrides = { format = \"bc7\" }\n";
    std::fs::write(&project, was + rule).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let p = profile(&m, "a/x_d.png");
    let project = std::fs::read_to_string(&project).unwrap();
    assert_eq!(
        json!([p.format, p.color.tag]),
        json!(["bc7", "srgb"]),
        "{project}"
    );
}

/// Note SE1: ↺ takes a setting out of every entry that holds it. Catches ↺ that stops at one entry.
#[test]
fn reset_takes_a_setting_out_of_every_entry_of_the_branch() {
    let text = two_entries(
        "format = \"bc7\", resize = \"half\"",
        &format!("{HDR}, mips = {{ levels = 3 }}"),
        "",
    );
    let (d, mut m) = open_two(&text);
    m.presets_model()
        .clear_branch_field(Subtype::PbrAlbedo, "d", "format");
    m.presets_model().save().unwrap();
    let want = two_entries("resize = \"half\"", "mips = { levels = 3 }", "");
    assert_eq!(saved_two(&d), want);
    assert_eq!(d_read(&mut m, "format"), None);
    let (p, inherited, n) = d_branch(&mut m);
    assert_eq!(n, 2, "resize and levels stay");
    assert_eq!(
        (p.format, p.color.tag),
        (inherited.format, inherited.color.tag)
    );
    plan_agrees(&mut m);
}

/// A later rule that isn't of the branch and gives another format or DDS tag would override what a Format pick writes, so
/// the whole pick is refused. One that gives the picked values stops nothing.
#[test]
fn a_format_pick_a_later_rule_would_override_is_refused() {
    let tag = "color = { tag = \"srgb\" }";
    for (own, overrides, pick, taken) in [
        (
            "format = \"bc7\", color = { tag = \"srgb\" }",
            tag,
            json!(["bc6h_uf16", "n/a"]),
            false,
        ),
        (HDR, tag, json!(["bc7", "srgb"]), true),
        (HDR, "format = \"bc6h_uf16\"", json!(["bc7", "srgb"]), false),
    ] {
        let later = format!(
            "\n[[rules]]\nmatch = {{ subtypes = [\"pbr_albedo\"] }}\noverrides = {{ {overrides} }}\n"
        );
        let text = two_entries("resize = \"half\"", own, &later);
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("two.toml"), &text).unwrap();
        let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
        pm.select("two");
        pm.set_branch_field(Subtype::PbrAlbedo, "d", "format", pick.clone());
        assert_eq!(pm.dirty(), taken, "{pick}");
        if !taken {
            assert_eq!(pm.toml_text(), text);
            let said = pm.error.as_deref().unwrap_or_default();
            assert!(said.contains("a later rule"), "{said}");
        }
    }
}

/// Note PV: a setting that couldn't be used when the preset was opened never disables Save, also once ↺ has left it
/// alone in its rule, which then goes whole. Catches the fault told by the place that was left out.
#[test]
fn reset_beside_an_unknown_setting_leaves_save_on() {
    let text = two_entries(
        "format = \"bc7\", resize = \"half\"",
        "color = { tag = \"srgb\" }, bogus = 1",
        "",
    );
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("two.toml"), &text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("two");
    assert_eq!(pm.status(), &Ok(()));
    pm.clear_branch_field(Subtype::PbrAlbedo, "d", "format");
    assert_eq!(pm.status(), &Ok(()));
    pm.save().unwrap();
    let saved = std::fs::read_to_string(d.path().join("two.toml")).unwrap();
    assert!(
        saved.contains("bogus = 1") && !saved.contains("color"),
        "{saved}"
    );
}

/// The engine compares a rule's suffix and glob without regard to case, so the editor does too: ↺ reaches every entry
/// and the file keeps the spelling. Catches an entry that the preview applies and the editor can't edit.
#[test]
fn a_matcher_in_another_case_is_the_same_branch() {
    let text = "schema_version = 1\nid = \"two\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n[suffix_aliases]\nfoo = \"d\"\n\n[[rules]]\nmatch = { suffix = \"d\", subtypes = [\"pbr_albedo\"] }\noverrides = { format = \"bc7\" }\n\n[[rules]]\nmatch = { suffix = \"D\", subtypes = [\"pbr_albedo\"] }\noverrides = { color = { tag = \"srgb\" }, resize = \"half\" }\n\n[[rules]]\nmatch = { glob = \"*_FOO.*\", subtypes = [\"pbr_albedo\"] }\noverrides = { mips = { levels = 3 } }\n";
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("two.toml"), text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("two");
    assert!(pm.hand_rules().is_empty(), "{:?}", pm.hand_rules());
    assert_eq!(
        pm.branch_field(Subtype::PbrAlbedo, "foo", "mips.levels"),
        Some(json!(3))
    );
    pm.clear_branch_field(Subtype::PbrAlbedo, "d", "format");
    pm.save().unwrap();
    let saved = std::fs::read_to_string(d.path().join("two.toml")).unwrap();
    assert!(
        !saved.contains("color") && !saved.contains("format ="),
        "{saved}"
    );
    assert!(
        saved.contains("suffix = \"D\"") && saved.contains("*_FOO.*"),
        "{saved}"
    );
    pm.remove_alias("foo");
    assert!(!pm.toml_text().contains("*_FOO.*"), "{}", pm.toml_text());
}

/// A glob is lower-cased as the engine lower-cases it, so one written with a Kelvin sign is its alias's branch. Catches
/// ASCII folding, which leaves it out of ↺.
#[test]
fn a_glob_is_lower_cased_as_the_engine_does() {
    let text = "schema_version = 1\nid = \"two\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n[suffix_aliases]\nmark = \"d\"\n\n[[rules]]\nmatch = { glob = \"*_MAR\u{212A}.*\", subtypes = [\"pbr_albedo\"] }\noverrides = { mips = { levels = 3 } }\n";
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("two.toml"), text).unwrap();
    let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
    pm.select("two");
    assert_eq!(
        pm.branch_field(Subtype::PbrAlbedo, "mark", "mips.levels"),
        Some(json!(3))
    );
}

#[test]
fn a_tagless_bc7_rule_drops_the_preceding_hdr_rules_tag() {
    use engine::config::{ColorTag, Format};
    let text = two_entries(HDR, "format = \"bc7\"", "");
    let (_d, mut m) = open_two(&text);
    let shown = d_branch(&mut m).0;
    assert_eq!(
        (shown.format, shown.color.tag),
        (Format::Bc7, ColorTag::Srgb)
    );
    plan_agrees(&mut m);
}

#[test]
fn a_dropped_hdr_tag_cannot_block_a_branch_tag_edit() {
    let text = r#"schema_version = 1
id = "two"
version = "1.0.0"
base = "cs-quality"

[[rules]]
match = { suffix = "d", subtypes = ["pbr_albedo"] }
overrides = { color = { tag = "unorm" } }

[[rules]]
match = { subtypes = ["pbr_albedo"] }
overrides = { format = "bc6h_uf16", color = { tag = "n/a" } }

[[rules]]
match = { subtypes = ["pbr_albedo"] }
overrides = { format = "bc7" }
"#;
    let (d, mut m) = open_two(text);
    assert_eq!(
        d_branch(&mut m).0.color.tag,
        engine::config::ColorTag::Unorm
    );
    let pm = m.presets_model();
    pm.set_branch_field(Subtype::PbrAlbedo, "d", "color.tag", json!("srgb"));
    assert!(pm.dirty(), "{:?}", pm.error);
    pm.save().unwrap();
    assert_eq!(saved_two(&d), text.replace("unorm", "srgb"));
    assert_eq!(d_branch(&mut m).0.color.tag, engine::config::ColorTag::Srgb);
    plan_agrees(&mut m);
}
