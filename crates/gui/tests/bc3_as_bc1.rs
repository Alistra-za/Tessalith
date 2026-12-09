mod support;
use super::bc6h_colour_gui::{harness, open_format};
use eframe::egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use engine::codes::Code;
use engine::config::{ColorTag, Format};
use engine::dds::{read_dds, DdsPixelFormat};
use engine::policy::{JobStatus, ResolvedJob};
use sdc_gui::model::bottom::{problems, At};
use sdc_gui::model::bulk::{bulk_encodings, bulk_fields, plan_bulk_edit, BulkOp, Change};
use sdc_gui::model::{AppModel, Dialog};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(super) const ROCK: &str = "landscape/rock.png";
const REMOVE: &str = "landscape/remove.png";
const BLEND: &str = "landscape/blend.png";
const DIRECT: &str = "direct.png";
const ONE_BIT: &str = "encoder.bc1_alpha";

fn idle(m: &mut AppModel) {
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not settle"
    );
}

pub(super) fn opened(dir: &Path, format: &str, alpha: &str) -> (AppModel, PathBuf) {
    let root = dir.join("textures");
    support::colour(&root.join(ROCK), 91);
    support::flat(&root.join("landscape/rock_n.png"));
    let path = root.join("sdc.toml");
    std::fs::write(
        &path,
        format!(
            r#"
target = "vanilla"

[files."{ROCK}"]
subtype = "landscape_diffuse"
format = "{format}"
color.tag = "unorm"
alpha.policy = "{alpha}"

[files."landscape/rock_n.png"]
subtype = "landscape_normal"
"#
        ),
    )
    .unwrap();
    let m = support::opened_as_the_app(root, dir.join("export"));
    (m, path)
}

fn edit_project(dir: &Path, target: &str) -> (AppModel, PathBuf) {
    let root = dir.join("textures");
    for key in [ROCK, REMOVE, BLEND, DIRECT] {
        support::colour(&root.join(key), 91);
    }
    let config = root.join("sdc.toml");
    std::fs::write(
        &config,
        format!(
            r#"
target = "{target}"

[subtypes.landscape_diffuse]
color.tag = "unorm"

[files."{ROCK}"]
subtype = "landscape_diffuse"
format = "bc3"
alpha.policy = "remove"
encoder.bc1_alpha = true

[files."{REMOVE}"]
subtype = "landscape_diffuse"
format = "bc7"
alpha.policy = "remove"

[files."{BLEND}"]
subtype = "landscape_diffuse"
format = "bc7"
alpha.policy = "blend"

[files."{DIRECT}"]
subtype = "diffuse"
format = "bc1"
color.tag = "unorm"
alpha.policy = "remove"
"#
        ),
    )
    .unwrap();
    (support::opened_as_the_app(root, dir.join("export")), config)
}

fn own(m: &AppModel, key: &str, field: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(key, field)
}

#[test]
fn bulk_and_copy_keep_the_bc3_request_for_either_alpha_policy() {
    for copy in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (mut m, config) = edit_project(dir.path(), "vanilla");
        assert!(job(&m).profile.stores_bc3_colour_as_bc1());
        let keys = [REMOVE.to_string(), BLEND.to_string()];
        let op = BulkOp::Set(json!(["bc3", "unorm"]));
        assert_eq!(
            plan_bulk_edit(&m, &keys, "format", &op),
            [
                (REMOVE.into(), Change::Write),
                (BLEND.into(), Change::Write)
            ]
        );
        assert!(bulk_encodings(&m, &keys)
            .iter()
            .any(|(e, _)| *e == (Format::Bc3, ColorTag::Unorm)));
        if copy {
            m.apply_copy_settings(ROCK, &keys, &["format".into()]);
        } else {
            m.apply_bulk_edit(&keys, "format", op);
        }
        idle(&mut m);
        let report = m.bulk.report.as_deref().unwrap();
        assert!(
            report.contains("written to 2 of 2") && !report.contains("not valid"),
            "{report}"
        );
        for (key, stored, requested) in [
            (REMOVE, Format::Bc1, Some(Format::Bc3)),
            (BLEND, Format::Bc3, None),
        ] {
            let j = m.item(key).unwrap().job.as_ref().unwrap();
            assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
            assert_eq!(
                (j.profile.format, j.profile.format_requested),
                (stored, requested)
            );
            assert_eq!(own(&m, key, "format"), Some(json!("bc3")));
            assert_eq!(own(&m, key, "color.tag"), Some(json!("unorm")));
        }
        m.set_format(REMOVE, Format::Bc1, ColorTag::Unorm);
        assert_eq!(own(&m, REMOVE, "format"), Some(json!("bc3")));
        m.save().unwrap();
        let doc: toml::Value = toml::from_str(&std::fs::read_to_string(config).unwrap()).unwrap();
        for key in &keys {
            assert_eq!(doc["files"][key.as_str()]["format"].as_str(), Some("bc3"));
            assert_eq!(
                doc["files"][key.as_str()]["color"]["tag"].as_str(),
                Some("unorm")
            );
        }
    }
}

#[test]
fn a_tag_only_edit_pairs_with_the_landscapes_bc3_request() {
    for bulk in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (mut m, _) = edit_project(dir.path(), "cs");
        assert!(job(&m).profile.stores_bc3_colour_as_bc1());
        assert_eq!(own(&m, ROCK, "color.tag"), None);
        let keys = [ROCK.to_string()];
        if bulk {
            let rows = bulk_fields(&m, &keys);
            let tag = rows.iter().find(|r| r.field == "color.tag").unwrap();
            assert!(tag
                .option_reach
                .iter()
                .any(|(_, v, n)| *v == json!("unorm") && *n == 1));
            assert!(bulk_encodings(&m, &keys)
                .iter()
                .all(|(e, _)| e.0 != Format::Bc1));
            m.apply_bulk_edit(&keys, "color.tag", BulkOp::Set(json!("unorm")));
            let report = m.bulk.report.as_deref().unwrap();
            assert!(
                report.contains("written to 1 of 1") && !report.contains("not valid"),
                "{report}"
            );
        } else {
            m.set_field(ROCK, "color.tag", json!("unorm"));
        }
        idle(&mut m);
        assert_bc3_pin(&m, true);
    }
}

#[test]
fn marked_bc3_hides_stale_one_bit_alpha_from_inspector_bulk_and_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, _) = edit_project(dir.path(), "vanilla");
    let keys = [ROCK.to_string()];
    assert!(job(&m).profile.stores_bc3_colour_as_bc1());
    assert!(!job(&m).profile.encoder.bc1_alpha);
    let reason = "alpha is removed from the BC3 request";
    let op = BulkOp::Set(json!(false));
    assert_eq!(
        plan_bulk_edit(&m, &keys, ONE_BIT, &op),
        [(ROCK.into(), Change::Skip(reason.into()))]
    );
    m.apply_bulk_edit(&keys, ONE_BIT, op);
    assert!(m.bulk.report.as_deref().unwrap().contains(reason));
    assert_eq!(own(&m, ROCK, ONE_BIT), Some(json!(true)));
    m.click_item(DIRECT, false, false);
    m.click_item(ROCK, true, false);
    m.open_copy_settings();
    assert!(
        matches!(&m.dialog, Some(Dialog::CopySettings { from, fields, .. })
        if from == ROCK && fields.iter().any(|(f, _)| f == "format")
             && fields.iter().all(|(f, _)| f != ONE_BIT))
    );
    m.apply_copy_settings(ROCK, &[DIRECT.into()], &[ONE_BIT.into()]);
    assert_eq!(own(&m, DIRECT, ONE_BIT), None);

    m.select_item(ROCK);
    let mut h = harness(m);
    assert!(h
        .query_by_role_and_label(Role::CheckBox, "1-bit alpha")
        .is_none());
    h.state_mut().select_item(DIRECT);
    h.run();
    let control = h.get_by_role_and_label(Role::CheckBox, "1-bit alpha");
    assert!(!control.accesskit_node().is_disabled());
    control.click();
    h.step();
    idle(h.state_mut());
    assert_eq!(own(h.state(), DIRECT, ONE_BIT), Some(json!(true)));
    assert!(h
        .state()
        .item(DIRECT)
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .profile
        .bc1_one_bit_alpha());
    assert_eq!(own(h.state(), ROCK, ONE_BIT), Some(json!(true)));
    assert!(!job(h.state()).profile.encoder.bc1_alpha);
}

#[test]
fn copying_texture_type_skips_one_bit_alpha_on_a_destination_that_becomes_marked_bc1() {
    use super::bc6h_colour_gui::project_in;
    use engine::config::Subtype;

    const SOURCE: &str = "a/source.png";
    const DEST: &str = "a/dest_g.png";
    let dir = tempfile::tempdir().unwrap();
    let mut m = project_in(
        dir.path(),
        Some(
            r#"
preset = "copy-types"

[files."a/source.png"]
subtype = "diffuse"
format = "bc1"
encoder.bc1_alpha = true

[files."a/dest_g.png"]
subtype = "glow"
"#,
        ),
        &[(
            "copy-types",
            r#"
schema_version = 1
id = "copy-types"
version = "1.0.0"
base = "cs-quality"

[subtypes.glow]
format = "bc1"
color.tag = "unorm"

[subtypes.diffuse]
format = "bc3"
color.tag = "unorm"
alpha.policy = "remove"
"#,
        )],
        |root| {
            support::colour(&root.join("source.png"), 91);
            support::colour(&root.join("dest_g.png"), 91);
        },
        support::session(),
    );
    let destination = |m: &AppModel| m.item(DEST).unwrap().job.as_ref().unwrap().profile.clone();
    let before = destination(&m);
    assert_eq!(before.subtype, Subtype::Glow);
    assert_eq!(before.format, Format::Bc1);
    assert!(!before.stores_bc3_colour_as_bc1());
    assert_eq!(own(&m, DEST, "format"), None);
    assert_eq!(own(&m, DEST, ONE_BIT), None);

    m.click_item(DEST, false, false);
    m.click_item(SOURCE, true, false);
    m.open_copy_settings();
    let mut h = harness(m);
    h.get_by_role_and_label(Role::Button, "Check none").click();
    h.run();
    for label in ["Texture type: diffuse", "1-bit alpha: true"] {
        h.get_by_role_and_label(Role::CheckBox, label).click();
        h.run();
    }
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.step();
    idle(h.state_mut());

    let m = h.state();
    assert_eq!(own(m, DEST, "subtype"), Some(json!("diffuse")));
    assert_eq!(own(m, DEST, "format"), None);
    assert!(destination(m).stores_bc3_colour_as_bc1());
    let report = m.bulk.report.as_deref().unwrap();
    assert_eq!(
        own(m, DEST, ONE_BIT),
        None,
        "Copy must leave the 1-bit alpha pin unset. Report: {report}"
    );
    assert!(report.contains("1-bit alpha: written to 0 of 1; locked on 1 of 1: Texture type is copied too; copy the 1-bit alpha setting again once the new type is applied"), "{report}");
}

/// Note NH6 as amended, t2 F2: a Copy whose alpha policy crosses `remove` does not trust a 1-bit alpha a rule
/// layered on the destination when it judges Channel, on a marked BC3 (`DEST`, fixture 1), an ordinary BC3 (`DEST`,
/// fixture 2) and a plain BC1 whose first plan locks Channel (`PLAIN`, through the HS8 retry), so Channel weighted is
/// written. The controls keep the lock for a destination's own 1-bit alpha (`OWN`), for a Copy that keeps the alpha
/// policy (`TWIN`, copied from `SAME`), for an explicit 1-bit alpha in the same Copy (`PIN`, from `PIN_SRC`; NH6) and
/// for a policy move that does not cross `remove` (`NOCROSS`, from `CUT_SRC`; fixture 2 only, as every move from
/// fixture 1's `remove` crosses it).
#[test]
fn copying_alpha_and_channel_onto_a_rule_layered_one_bit_destination_writes_channel() {
    use engine::presets::Provenance;
    use sdc_gui::model::fields::{BC1_CHANNEL_LOCK, BC1_WEIGHTING};

    const DEST: &str = "dest.png";
    const SRC: &str = "src.png";
    const OWN: &str = "own.png";
    const TWIN: &str = "twin.png";
    const SAME: &str = "same.png";
    const PLAIN: &str = "plain.png";
    const PIN: &str = "pin.png";
    const PIN_SRC: &str = "pin_src.png";
    const NOCROSS: &str = "nocross.png";
    const CUT_SRC: &str = "cut_src.png";
    // Collected, so one run shows both fixtures' results.
    let mut misses: Vec<String> = vec![];
    // (the rule's alpha match, the destinations' policy, `SRC`'s policy, whether `DEST` is marked, the policy
    // `CUT_SRC` lands on `NOCROSS` without crossing `remove`)
    for (matcher, dest_alpha, src_alpha, marked, nocross) in [
        ("none", "remove", "blend", true, None),
        ("varying", "blend", "remove", false, Some("cutout")),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("textures");
        for key in [
            DEST, SRC, OWN, TWIN, SAME, PLAIN, PIN, PIN_SRC, NOCROSS, CUT_SRC,
        ] {
            support::half_alpha(&root.join(key));
        }
        let entry = |key: &str, format: &str, alpha: &str, extra: &str| {
            format!(
                "\n[files.\"{key}\"]\nsubtype = \"diffuse\"\nformat = \"{format}\"\ncolor.tag = \"unorm\"\n\
                 alpha.policy = \"{alpha}\"\n{extra}"
            )
        };
        let channel = "encoder.bc1_weights = \"channel\"\n";
        let mut config = format!(
            "target = \"cs\"\n\n[[rules]]\nmatch = {{ alpha = \"{matcher}\" }}\n\
             overrides = {{ encoder = {{ bc1_alpha = true }} }}\n"
        );
        for e in [
            entry(DEST, "bc3", dest_alpha, ""),
            entry(TWIN, "bc3", dest_alpha, ""),
            entry(PIN, "bc3", dest_alpha, ""),
            entry(OWN, "bc3", dest_alpha, "encoder.bc1_alpha = true\n"),
            entry(PLAIN, "bc1", dest_alpha, ""),
            entry(SRC, "bc1", src_alpha, channel),
            entry(SAME, "bc1", dest_alpha, channel),
            entry(
                PIN_SRC,
                "bc1",
                src_alpha,
                &format!("encoder.bc1_alpha = true\n{channel}"),
            ),
        ] {
            config.push_str(&e);
        }
        if let Some(cut) = nocross {
            config.push_str(&entry(NOCROSS, "bc3", dest_alpha, ""));
            config.push_str(&entry(CUT_SRC, "bc1", cut, channel));
        }
        std::fs::write(root.join("sdc.toml"), config).unwrap();
        let mut m = support::opened_as_the_app(root, dir.path().join("export"));
        let job = |m: &AppModel, k: &str| m.item(k).unwrap().job.clone().unwrap();
        let bc3s = [DEST, TWIN, PIN, OWN]
            .into_iter()
            .chain(nocross.map(|_| NOCROSS));
        for k in bc3s {
            let j = job(&m, k);
            let ruled = matches!(j.provenance.get(ONE_BIT), Some(Provenance::Rule(_)));
            assert_eq!(ruled, k != OWN, "{matcher} {k}: {:?}", j.provenance);
            assert_eq!(
                j.profile.stores_bc3_colour_as_bc1(),
                marked,
                "{matcher} {k}"
            );
            if marked {
                assert_eq!(j.bc1_alpha_before_storage, Some(true), "{matcher} {k}");
            } else {
                assert_eq!(j.profile.format, Format::Bc3, "{matcher} {k}");
                assert_eq!(j.bc1_alpha_before_storage, None, "{matcher} {k}");
                assert!(j.profile.encoder.bc1_alpha, "{matcher} {k}");
            }
        }
        let j = job(&m, PLAIN);
        assert!(
            matches!(j.provenance.get(ONE_BIT), Some(Provenance::Rule(_)))
                && j.profile.format == Format::Bc1
                && j.bc1_alpha_before_storage.is_none()
                && j.profile.bc1_one_bit_alpha(),
            "{matcher} {PLAIN}: {:?}",
            j.provenance
        );
        // Channel reaches `PLAIN` only through the HS8 retry: its first plan locks it.
        assert_eq!(
            plan_bulk_edit(
                &m,
                &[PLAIN.to_string()],
                BC1_WEIGHTING,
                &BulkOp::Set(json!("channel"))
            ),
            [(PLAIN.into(), Change::Skip(BC1_CHANNEL_LOCK.into()))]
        );
        for k in [SRC, SAME, PIN_SRC]
            .into_iter()
            .chain(nocross.map(|_| CUT_SRC))
        {
            assert_eq!(own(&m, k, BC1_WEIGHTING), Some(json!("channel")), "{k}");
        }

        let copied = [
            "format".to_string(),
            "alpha.policy".into(),
            BC1_WEIGHTING.into(),
        ];
        let pinned = [
            "format".to_string(),
            "alpha.policy".into(),
            ONE_BIT.into(),
            BC1_WEIGHTING.into(),
        ];
        let mut copy = |from: &str, to: &str, fields: &[String]| {
            m.click_item(to, false, false);
            m.click_item(from, true, false);
            m.open_copy_settings();
            assert!(
                matches!(&m.dialog, Some(Dialog::CopySettings { fields: offered, .. })
                    if fields.iter().all(|f| offered.iter().any(|(o, _)| o == f))),
                "{matcher} {from}: {:?}",
                m.dialog
            );
            m.apply_copy_settings(from, &[to.into()], fields);
            idle(&mut m);
            let j = job(&m, to);
            (
                m.bulk.report.clone().unwrap(),
                j,
                own(&m, to, BC1_WEIGHTING),
                own(&m, to, ONE_BIT),
            )
        };

        for to in [DEST, PLAIN] {
            let (report, j, weights, _) = copy(SRC, to, &copied);
            assert_eq!(
                (
                    j.profile.format,
                    j.profile.stores_bc3_colour_as_bc1(),
                    j.profile.encoder.bc1_alpha
                ),
                (Format::Bc1, false, false),
                "{matcher} {to}: the settled destination allows Channel. Report: {report}"
            );
            if report.contains(BC1_CHANNEL_LOCK) || weights != Some(json!("channel")) {
                misses.push(format!("{matcher} {to}: {weights:?}; {report}"));
            }
        }

        let mut locked = vec![
            (SRC, OWN, &copied[..]),
            (SAME, TWIN, &copied[..]),
            (PIN_SRC, PIN, &pinned[..]),
        ];
        if nocross.is_some() {
            locked.push((CUT_SRC, NOCROSS, &copied[..]));
        }
        for (from, to, fields) in locked {
            let (report, j, weights, one_bit) = copy(from, to, fields);
            assert!(
                j.profile.bc1_one_bit_alpha(),
                "{matcher} {to}: the lock is right. Report: {report}"
            );
            if to == PIN {
                assert_eq!(one_bit, Some(json!(true)), "{matcher}: {report}");
            }
            if !report.contains(BC1_CHANNEL_LOCK) || weights.is_some() {
                misses.push(format!("{matcher} {to}: {weights:?}; {report}"));
            }
        }
    }
    assert!(misses.is_empty(), "{misses:#?}");
}

/// Note NH6 as amended, t2 F2: only the Channel verdict takes a rule's 1-bit alpha as dropped. A
/// `glob` rule still matches after the Copy, so the destination stays a 1-bit BC1 cutout under the copied `blend`, and
/// the coverage write the first plan skipped (the destination was `remove`) goes through the HS8 retry.
#[test]
fn copying_alpha_across_remove_still_writes_coverage_a_rules_one_bit_alpha_makes_a_cutout() {
    use engine::presets::Provenance;

    const DEST: &str = "rule/dest.png";
    const SRC: &str = "src.png";
    const COVERAGE: &str = "mips.coverage";
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("textures");
    support::half_alpha(&root.join(DEST));
    support::half_alpha(&root.join(SRC));
    std::fs::write(
        root.join("sdc.toml"),
        format!(
            r#"
target = "cs"

[[rules]]
match = {{ glob = "**/rule/**" }}
overrides = {{ encoder = {{ bc1_alpha = true }} }}

[files."{DEST}"]
subtype = "diffuse"
format = "bc1"
color.tag = "unorm"
alpha.policy = "remove"

[files."{SRC}"]
subtype = "diffuse"
format = "bc1"
color.tag = "unorm"
alpha.policy = "blend"
mips.coverage = "on"
"#
        ),
    )
    .unwrap();
    let mut m = support::opened_as_the_app(root, dir.path().join("export"));
    let j = m.item(DEST).unwrap().job.clone().unwrap();
    assert!(
        matches!(j.provenance.get(ONE_BIT), Some(Provenance::Rule(_)))
            && j.profile.bc1_one_bit_alpha(),
        "{:?}",
        j.provenance
    );
    let cutout_only = "used only by cutout and cutout + blend";
    assert_eq!(
        plan_bulk_edit(&m, &[DEST.to_string()], COVERAGE, &BulkOp::Set(json!("on"))),
        [(DEST.into(), Change::Skip(cutout_only.into()))]
    );

    m.apply_copy_settings(
        SRC,
        &[DEST.into()],
        &["alpha.policy".into(), COVERAGE.into()],
    );
    idle(&mut m);
    let report = m.bulk.report.clone().unwrap();
    let j = m.item(DEST).unwrap().job.as_ref().unwrap();
    assert!(
        j.profile.bc1_one_bit_alpha() && j.profile.coverage_enabled(),
        "the settled destination is a cutout. Report: {report}"
    );
    assert!(!report.contains(cutout_only), "{report}");
    assert_eq!(own(&m, DEST, COVERAGE), Some(json!("on")), "{report}");
}

fn job(m: &AppModel) -> &ResolvedJob {
    m.item(ROCK).unwrap().job.as_ref().unwrap()
}

fn assert_bc3_pin(m: &AppModel, marked: bool) {
    let j = job(m);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(
        j.profile.format,
        if marked { Format::Bc1 } else { Format::Bc3 }
    );
    assert_eq!(j.profile.format_requested, marked.then_some(Format::Bc3));
    assert_eq!(j.profile.color.tag, ColorTag::Unorm);
    let doc = m.project.as_ref().unwrap();
    assert_eq!(doc.file_value(ROCK, "format"), Some(json!("bc3")));
    assert_eq!(doc.file_value(ROCK, "color.tag"), Some(json!("unorm")));
    let rows = problems(m);
    let notes = rows
        .iter()
        .filter(|r| {
            r.code == Some(Code::FmtBc3AsBc1)
                && r.is_note()
                && matches!(&r.at, At::Texture(key) if key == ROCK)
        })
        .count();
    assert_eq!(notes, usize::from(marked), "{rows:#?}");
    if marked {
        assert!(rows.iter().any(|r| r.code == Some(Code::FmtBc3AsBc1)
            && r.text
                .contains("BC3 is stored as BC1 because alpha is removed.")));
    }
    assert!(!rows
        .iter()
        .any(|r| r.text.contains("format reset to the default")
            || r.text.contains("Encoding follows type")));
    assert!(m.encoding_note.is_none());
    assert!(!m
        .history
        .undo
        .iter()
        .any(|step| step.label == "Encoding follows type"));
}

fn assert_saved(path: &Path, alpha: &str) {
    let doc: toml::Value = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let entry = &doc["files"][ROCK];
    assert_eq!(entry["format"].as_str(), Some("bc3"));
    assert_eq!(entry["color"]["tag"].as_str(), Some("unorm"));
    assert_eq!(entry["alpha"]["policy"].as_str(), Some(alpha));
}

fn export(m: &mut AppModel, format: DdsPixelFormat) {
    let output = job(m).output.clone();
    m.export_clicked();
    if m.review.is_some() {
        m.export_from_review();
    }
    idle(m);
    assert_eq!(
        read_dds(&std::fs::read(output).unwrap()).unwrap().format,
        format
    );
}

#[test]
fn writable_landscape_keeps_the_bc3_pin_through_settle_reload_and_export() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, config) = opened(dir.path(), "bc3", "remove");
    assert_bc3_pin(&m, true);
    assert_saved(&config, "remove");
    m.save().unwrap();
    m.reload_documents();
    idle(&mut m);
    assert_bc3_pin(&m, true);
    assert_saved(&config, "remove");
    export(&mut m, DdsPixelFormat::Bc1 { srgb: false });

    m.set_field(ROCK, "alpha.policy", json!("blend"));
    idle(&mut m);
    assert_bc3_pin(&m, false);
    m.save().unwrap();
    assert_saved(&config, "blend");
    export(&mut m, DdsPixelFormat::Bc3 { srgb: false });
}

#[test]
fn the_texture_picker_shows_storage_and_offers_legal_requests() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, _) = opened(dir.path(), "bc3", "remove");
    m.select_item(ROCK);
    let mut h = harness(m);
    let picker = h.get_by_role_and_label(Role::ComboBox, "Format");
    assert_eq!(
        picker.accesskit_node().value().as_deref(),
        Some("BC1 (from BC3)")
    );
    picker.hover();
    h.run_steps(8);
    assert!(!support::shown_containing(
        &h,
        "BC3 is set. Alpha is removed, so this texture is stored as BC1."
    )
    .is_empty());
    open_format(&mut h);
    assert_eq!(
        h.get_by_label("BC3").accesskit_node().toggled(),
        Some(Toggled::True)
    );
    assert!(h.query_by_label("BC1").is_none());
    assert!(h
        .query_by_label_contains("not valid for this map")
        .is_none());
    h.get_by_label("BC7").click();
    h.step();
    idle(h.state_mut());
    h.run();
    let m = h.state();
    assert_eq!(
        m.project.as_ref().unwrap().file_value(ROCK, "format"),
        Some(json!("bc7"))
    );
    assert_eq!(job(m).profile.format, Format::Bc7);
    assert_eq!(job(m).profile.format_requested, None);
}

#[test]
fn a_direct_bc1_landscape_pin_still_clears() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, config) = opened(dir.path(), "bc1", "remove");
    let doc = m.project.as_ref().unwrap();
    assert_eq!(doc.file_value(ROCK, "format"), None);
    assert_eq!(doc.file_value(ROCK, "color.tag"), None);
    assert_eq!(job(&m).profile.format_requested, None);
    assert!(m.encoding_note.is_some());
    m.save().unwrap();
    let text = std::fs::read_to_string(config).unwrap();
    assert!(!text.contains("format = \"bc1\""), "{text}");
}

#[test]
fn a_cleared_landscape_bc1_pin_names_the_inherited_bc3_request() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("textures");
    support::colour(&root.join(ROCK), 91);
    std::fs::write(
        root.join("sdc.toml"),
        format!(
            r#"
target = "vanilla"

[subtypes.landscape_diffuse]
format = "bc3"
color.tag = "unorm"
alpha.policy = "remove"

[files."{ROCK}"]
subtype = "landscape_diffuse"
format = "bc1"
"#
        ),
    )
    .unwrap();
    let m = support::opened_as_the_app(root, dir.path().join("export"));
    assert_eq!(own(&m, ROCK, "format"), None);
    let p = &job(&m).profile;
    assert_eq!(
        (p.format, p.format_requested),
        (Format::Bc1, Some(Format::Bc3))
    );
    let (note, _) = m.encoding_note.as_ref().unwrap();
    assert!(
        note.contains("format reset to the default (BC3 · linear)"),
        "{note}"
    );
}
