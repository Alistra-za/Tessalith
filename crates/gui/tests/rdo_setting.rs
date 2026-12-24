use crate::support;

use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use engine::api::CancelToken;
use engine::config::{Format, Subtype};
use engine::events::{NullSink, Reporter};
use sdc_gui::model::panel_groups::{self, PanelGroup};
use sdc_gui::model::preview::{EncodedState, DEBOUNCE};
use sdc_gui::model::set_preview::{member_slots, EncState, Encoder, DEFAULT_CAP};
use sdc_gui::model::AppModel;
use std::path::Path;
use std::time::Duration;
use std::time::Instant;

const FIELD: &str = "encoder.rdo";
const NOTICE: &str = "Live encode leaves out Archive size. Encode now shows the exported bytes.";

fn settle(model: &mut AppModel) {
    assert!(model.wait_idle(Duration::from_secs(120)));
}

fn pick(h: &mut H, level: &str) {
    archive_size(h).click();
    h.run();
    h.get_by_role_and_label(Role::Button, level).click();
    h.step();
    settle(h.state_mut());
    h.run();
}

fn project_text(model: &AppModel) -> String {
    model.project.as_ref().unwrap().text()
}

fn default_value(model: &AppModel) -> Option<String> {
    let doc = project_text(model)
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    doc.get("defaults")?
        .get("encoder")?
        .get("rdo")?
        .as_str()
        .map(str::to_owned)
}

fn with_config(dir: &Path, project: &str) -> AppModel {
    let mut m = support::opened(dir);
    std::fs::write(dir.join("textures/sdc.toml"), project).unwrap();
    m.reload_documents();
    settle(&mut m);
    m
}

fn user_preset(m: &mut AppModel, dir: &Path) {
    let presets = dir.join("presets");
    std::fs::create_dir(&presets).unwrap();
    std::fs::write(
        presets.join("archive.toml"),
        "schema_version = 1\nid = \"archive\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
         [subtypes.normal]\nencoder.rdo = \"balanced\"\n",
    )
    .unwrap();
    m.user_presets = Some(presets);
}

fn user_config(m: &mut AppModel, dir: &Path, text: &str) {
    let path = dir.join("config.toml");
    std::fs::write(&path, text).unwrap();
    m.user_config = Some(path);
}

fn pick_off(m: AppModel, expected: Option<&str>) -> String {
    let mut h = settings(m);
    pick(&mut h, "Off");
    assert_eq!(default_value(h.state()).as_deref(), expected);
    project_text(h.state())
}

#[test]
fn off_removes_the_key_when_nothing_below_sets_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_config(dir.path(), "[defaults]\nencoder.rdo = \"strong\"\n");
    m.user_config = Some(dir.path().join("absent.toml"));
    let text = pick_off(m, None);
    let doc = text.parse::<toml_edit::DocumentMut>().unwrap();
    assert!(doc.get("defaults").is_none(), "empty defaults: {doc}");
}

fn assert_off_saves_header_comments(project: &str) {
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_config(dir.path(), project);
    m.user_config = Some(dir.path().join("absent.toml"));
    let mut h = settings(m);
    pick(&mut h, "Off");
    assert_eq!(default_value(h.state()), None);
    assert!(h.state().unsaved());
    h.get_by_role_and_label(Role::Button, "Save").click();
    h.run();

    let saved = std::fs::read_to_string(dir.path().join("textures/sdc.toml")).unwrap();
    assert!(
        !saved.contains("rdo"),
        "Off should remove the key: {saved:?}"
    );
    assert!(
        saved.contains("# Above the header"),
        "missing prefix: {saved:?}"
    );
    assert!(
        saved.contains("# On the header"),
        "missing suffix: {saved:?}"
    );
}

#[test]
fn off_saves_defaults_header_comments() {
    assert_off_saves_header_comments(
        "# Above the header\n[defaults] # On the header\nencoder.rdo = \"strong\"\n",
    );
}

#[test]
fn off_saves_encoder_header_comments() {
    assert_off_saves_header_comments(
        "# Above the header\n[defaults.encoder] # On the header\nrdo = \"strong\"\n",
    );
}

#[test]
fn inherited_archive_size_shows_its_source_and_off_disables_it_for_export() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, _) = fixture(dir.path(), "off", DIFFUSE);
    let off = export(&m, &dir.path().join("off"), None);

    std::fs::write(
        dir.path().join("textures/sdc.toml"),
        format!("target = \"cs\"\n[files.\"stone.png\"]\n{DIFFUSE}\n"),
    )
    .unwrap();
    user_config(
        &mut m,
        dir.path(),
        "[defaults]\nencoder.rdo = \"balanced\"\n",
    );
    m.reload_documents();
    settle(&mut m);
    assert_eq!(default_value(&m), None);
    let inherited = export(&m, &dir.path().join("inherited"), None);
    assert_ne!(exported_levels(&inherited), exported_levels(&off));

    let mut h = settings(m);
    assert_eq!(
        archive_size(&h).accesskit_node().value().as_deref(),
        Some("Balanced")
    );
    h.get_by_label("from user config");
    pick(&mut h, "Off");
    assert_eq!(default_value(h.state()).as_deref(), Some("off"));
    assert_eq!(
        archive_size(&h).accesskit_node().value().as_deref(),
        Some("Off")
    );
    let actual = export(h.state(), &dir.path().join("selected-off"), None);
    assert_eq!(exported_levels(&actual), exported_levels(&off));
}

#[test]
fn off_writes_off_when_user_config_metadata_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_config(dir.path(), "[defaults]\nencoder.rdo = \"strong\"\n");
    // An embedded NUL is rejected during path lookup, even with administrator permissions.
    let path = dir.path().join("config\0.toml");
    let err = path.try_exists().unwrap_err();
    assert_ne!(err.kind(), std::io::ErrorKind::NotFound);
    m.user_config = Some(path);
    pick_off(m, Some("off"));
}

#[test]
fn off_has_its_own_tooltip_without_measurement_rows() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = settings(support::opened(dir.path()));
    archive_size(&h).hover();
    h.run();
    h.get_by_label("Off writes the textures as before.");
    assert!(h.query_by_label_contains("no measured level").is_none());
}

#[test]
fn off_writes_off_over_a_user_config_that_sets_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_config(dir.path(), "[defaults]\nencoder.rdo = \"strong\"\n");
    user_config(
        &mut m,
        dir.path(),
        "[defaults]\nencoder.rdo = \"balanced\"\n",
    );
    pick_off(m, Some("off"));
}

#[test]
fn off_writes_off_over_a_user_preset_subtype_that_sets_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = support::opened(dir.path());
    user_preset(&mut m, dir.path());
    std::fs::write(
        dir.path().join("textures/sdc.toml"),
        "preset = \"archive\"\n[defaults]\nencoder.rdo = \"strong\"\n",
    )
    .unwrap();
    m.reload_documents();
    settle(&mut m);
    assert!(m.skipped_settings().is_empty());
    pick_off(m, Some("off"));
}

#[test]
fn off_writes_off_when_the_user_config_picks_a_preset_that_sets_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_config(dir.path(), "# Archive size is inherited\n");
    user_preset(&mut m, dir.path());
    user_config(&mut m, dir.path(), "preset = \"archive\"\n");
    m.replan();
    settle(&mut m);
    let mut h = settings(m);
    assert_eq!(
        archive_size(&h).accesskit_node().value().as_deref(),
        Some("Varies by texture type")
    );
    h.get_by_label("from preset");
    pick(&mut h, "Off");
    assert_eq!(default_value(h.state()).as_deref(), Some("off"));
}

/// Note PV: the project's preset is chosen first, and one that isn't there falls back to the default, not to the user
/// config's. Catches a row, and an **Off**, that go by the preset of a plan that never runs.
#[test]
fn the_user_configs_preset_does_not_stand_in_for_the_projects_missing_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_config(dir.path(), "preset = \"ghost\"\n");
    user_preset(&mut m, dir.path());
    user_config(&mut m, dir.path(), "preset = \"archive\"\n");
    m.replan();
    settle(&mut m);
    assert_eq!(m.batch_preset, "cs-quality", "guard");
    let mut h = settings(m);
    let shown = |h: &H| archive_size(h).accesskit_node().value();
    assert_eq!(shown(&h).as_deref(), Some("Off"));
    assert!(h.query_by_label("from preset").is_none());
    pick(&mut h, "Balanced");
    pick(&mut h, "Off");
    assert_eq!(default_value(h.state()), None);
}

/// Note PV: a preset with a setting that can't be used still says what the row inherits.
#[test]
fn the_row_inherits_from_a_user_preset_with_a_bad_setting() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_config(dir.path(), "# Archive size is inherited\n");
    user_preset(&mut m, dir.path());
    let file = dir.path().join("presets/archive.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text + "bogus = 1\n").unwrap();
    user_config(&mut m, dir.path(), "preset = \"archive\"\n");
    m.replan();
    settle(&mut m);
    let h = settings(m);
    assert_eq!(
        archive_size(&h).accesskit_node().value().as_deref(),
        Some("Varies by texture type")
    );
}

#[test]
fn off_removes_the_key_when_the_project_preset_overrides_that_user_config() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_config(
        dir.path(),
        "preset = \"cs-quality\"\n[defaults]\nencoder.rdo = \"strong\"\n",
    );
    user_preset(&mut m, dir.path());
    user_config(&mut m, dir.path(), "preset = \"archive\"\n");
    pick_off(m, None);
}

#[test]
fn the_row_is_greyed_when_sdc_toml_is_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let m = with_config(dir.path(), "this is = [not toml");
    assert!(m.project.as_ref().unwrap().read_only());
    let mut h = settings(m);
    let combo = archive_size(&h);
    assert!(combo.accesskit_node().is_disabled());
    combo.hover();
    h.run();
    h.get_by_label_contains("sdc.toml is read-only");
}

#[test]
fn one_pick_is_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let m = with_config(
        dir.path(),
        "[defaults.encoder]\n# Keep this comment.\neffort = \"fast\"\nrdo = \"light\" # Keep this too.\n",
    );
    let before = project_text(&m);
    let mut h = settings(m);
    assert!(h.state().undo_label().is_none());
    assert_eq!(
        archive_size(&h).accesskit_node().value().as_deref(),
        Some("Light")
    );
    pick(&mut h, "Strong");
    assert!(
        project_text(h.state()).contains("effort = \"fast\"\nrdo = \"strong\" # Keep this too.")
    );
    assert_eq!(h.state().undo_label(), Some("Archive size"));
    h.state_mut().undo();
    settle(h.state_mut());
    assert_eq!(project_text(h.state()), before);
    assert!(h.state().undo_label().is_none());
    h.state_mut().redo();
    settle(h.state_mut());
    assert_eq!(default_value(h.state()).as_deref(), Some("strong"));
}

type H = Harness<'static, AppModel>;

fn frame(model: AppModel) -> H {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(sdc_gui::ui::draw, model);
    h.run();
    h
}

fn settings(mut model: AppModel) -> H {
    model.open_settings_tab();
    frame(model)
}

fn archive_size(h: &H) -> egui_kittest::Node<'_> {
    h.get_by_role_and_label(Role::ComboBox, "Archive size")
}

#[test]
fn archive_size_row_writes_defaults_and_saves() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = settings(support::opened(dir.path()));
    pick(&mut h, "Balanced");
    assert!(h.state().unsaved());
    h.get_by_role_and_label(Role::Button, "Save").click();
    h.run();
    let path = dir.path().join("textures/sdc.toml");
    let saved = std::fs::read_to_string(path).unwrap();
    assert!(
        saved.contains("[defaults]\nencoder.rdo = \"balanced\""),
        "{saved}"
    );
}

fn fixture(dir: &Path, rdo: &str, file: &str) -> (AppModel, String) {
    let root = dir.join("textures");
    std::fs::create_dir_all(&root).unwrap();
    // Repeated tile shades with a little variation within and across blocks, so RDO has choices.
    let mut seed = 963_u32;
    image::RgbaImage::from_fn(256, 256, |x, y| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (seed >> 28) as u8;
        let shade = if (x / 4 + y / 4) % 4 < 2 { 65 } else { 164 };
        let tile = y / 4 * 64 + x / 4;
        image::Rgba([
            shade + noise,
            shade + 11 + (tile * 17 % 9) as u8,
            shade + 17 - noise,
            255,
        ])
    })
    .save(root.join("stone.png"))
    .unwrap();
    std::fs::write(
        root.join("sdc.toml"),
        format!(
            "target = \"cs\"\n[defaults]\nencoder.rdo = \"{rdo}\"\n[files.\"stone.png\"]\n{file}\n"
        ),
    )
    .unwrap();
    let m = support::opened_as_the_app(root, dir.join("export"));
    let item = m
        .items
        .iter()
        .find(|item| item.job.is_some())
        .expect("fixture job")
        .key
        .clone();
    (m, item)
}

const DIFFUSE: &str = "subtype = \"diffuse\"\nformat = \"bc7\"\nalpha.policy = \"remove\"";

#[test]
fn texture_row_shows_provenance_or_the_no_effect_reason() {
    let complex = "subtype = \"complex_material\"";
    let perceptual = format!("{DIFFUSE}\nencoder.perceptual = true");
    let weighted = format!("{DIFFUSE}\nencoder.bc7_weights = \"alpha4\"");
    for (file, why) in [
        (DIFFUSE, "from sdc.toml"),
        (complex, "no effect: not used for this texture type"),
        (perceptual.as_str(), "no effect: not used with Perceptual"),
        (weighted.as_str(), "no effect: not used with BC7 weighting"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (mut m, key) = fixture(dir.path(), "balanced", file);
        m.select_item(&key);
        panel_groups::set_open(&mut m.settings, PanelGroup::Compression, true);
        let h = frame(m);
        let combo = archive_size(&h);
        assert_eq!(
            combo.accesskit_node().value().as_deref(),
            Some("Balanced"),
            "{file}"
        );
        assert!(!combo.accesskit_node().is_disabled(), "{file}");
        let y = combo.rect().center().y;
        assert!(
            h.query_all_by_label(why)
                .any(|n| (n.rect().center().y - y).abs() < 8.0),
            "Archive size row should say {why} for {file}"
        );
    }
}

fn export(m: &AppModel, output: &Path, level: Option<&str>) -> Vec<u8> {
    let mut req = m.request().unwrap();
    req.output_root = output.to_path_buf();
    req.output_paths.clear();
    if let Some(level) = level {
        req.project_config_inline.as_mut().unwrap().defaults =
            serde_json::json!({"encoder": {"rdo": level}});
    }
    let session = m.session.as_ref().unwrap();
    let cancel = CancelToken::default();
    let reporter = Reporter::new(std::sync::Arc::new(NullSink), "archive size");
    let plan = session.plan(req, &reporter, &cancel).unwrap();
    let job = plan
        .jobs
        .iter()
        .find(|j| j.profile.subtype == Subtype::Diffuse)
        .unwrap();
    assert_eq!(job.profile.format, Format::Bc7);
    let path = job.output.clone();
    session.run(plan, &reporter, &cancel).unwrap();
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn exported_levels(bytes: &[u8]) -> Vec<Vec<u8>> {
    let dds = engine::dds::read_dds(bytes).unwrap();
    dds.levels
        .iter()
        .map(|(_, _, range)| dds.data[range.clone()].to_vec())
        .collect()
}

fn preview_fixture(dir: &Path) -> (AppModel, String, Vec<u8>, Vec<u8>) {
    let (m, key) = fixture(dir, "balanced", DIFFUSE);
    let off = export(&m, &dir.join("off"), Some("off"));
    let balanced = export(&m, &dir.join("balanced"), Some("balanced"));
    assert!(
        exported_levels(&off) != exported_levels(&balanced),
        "fixture must distinguish RDO"
    );
    (m, key, off, balanced)
}

fn live_tick(m: &mut AppModel) {
    let now = Instant::now();
    m.tick(now);
    m.tick(now + DEBOUNCE);
    settle(m);
}

fn shown_levels(m: &AppModel) -> &[Vec<u8>] {
    let EncodedState::Done(out) = &m.preview.encoded else {
        panic!("expected completed encode: {:?}", m.preview.encoded);
    };
    &out.result.levels
}

#[test]
fn live_encode_skips_rdo_and_encode_now_runs_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, key, off, balanced) = preview_fixture(dir.path());
    m.expand(&key);
    m.set_field(&key, FIELD, serde_json::json!("off"));
    settle(&mut m);
    m.encode_now();
    settle(&mut m);
    assert!(shown_levels(&m) == exported_levels(&off));
    m.set_live(true);
    m.set_field(&key, FIELD, serde_json::json!("balanced"));
    settle(&mut m);
    assert!(matches!(m.preview.encoded, EncodedState::Stale(_)));
    live_tick(&mut m);
    assert!(
        shown_levels(&m) == exported_levels(&off),
        "Live encode must omit RDO"
    );

    let mut h = frame(m);
    h.get_by_label(NOTICE);
    h.state_mut().encode_now();
    settle(h.state_mut());
    h.run();
    assert!(
        shown_levels(h.state()) == exported_levels(&balanced),
        "Encode now must run RDO"
    );
    assert!(h.query_by_label(NOTICE).is_none());

    h.state_mut()
        .set_field(&key, FIELD, serde_json::json!("off"));
    settle(h.state_mut());
    live_tick(h.state_mut());
    h.run();
    assert!(shown_levels(h.state()) == exported_levels(&off));
    assert!(h.query_by_label(NOTICE).is_none(), "RDO was already Off");
}

/// Note PV: an Encode now that a broken `sdc.toml` stopped runs again as one after the repair, Live encode on or not.
#[test]
fn a_stopped_encode_now_resumes_with_rdo() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, key, off, balanced) = preview_fixture(dir.path());
    let toml = m.root.clone().unwrap().join("sdc.toml");
    let good = std::fs::read_to_string(&toml).unwrap();
    m.expand(&key);
    settle(&mut m);
    m.set_live(true);
    live_tick(&mut m);
    assert!(shown_levels(&m) == exported_levels(&off), "premise");
    m.encode_now();
    for text in ["schema_version = 9\n", &good] {
        std::fs::write(&toml, text).unwrap();
        m.reload_documents();
        settle(&mut m);
    }
    live_tick(&mut m);
    assert!(shown_levels(&m) == exported_levels(&balanced));
}

#[test]
fn encode_after_export_runs_rdo() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, key, _, balanced) = preview_fixture(dir.path());
    m.expand(&key);
    m.set_field(&key, FIELD, serde_json::json!("off"));
    settle(&mut m);
    m.encode_now();
    settle(&mut m);
    m.set_live(true);
    m.set_field(&key, FIELD, serde_json::json!("balanced"));
    settle(&mut m);
    assert!(matches!(m.preview.encoded, EncodedState::Stale(_)));
    m.export.running = Some(Default::default());
    m.encode_now();
    let now = Instant::now();
    m.tick(now);
    m.tick(now + DEBOUNCE);
    assert!(matches!(m.preview.encoded, EncodedState::Stale(_)));
    m.export.running = None;
    m.tick(now + DEBOUNCE * 2);
    settle(&mut m);
    assert!(
        shown_levels(&m) == exported_levels(&balanced),
        "explicit encode wins over Live"
    );
    let h = frame(m);
    assert!(h.query_by_label(NOTICE).is_none());
}

#[test]
fn set_preview_skips_rdo_with_the_label() {
    let dir = tempfile::tempdir().unwrap();
    let (m, key, off, _) = preview_fixture(dir.path());
    let slots = sdc_gui::model::sets::views(&m)
        .iter()
        .map(|view| member_slots(&m, view, None))
        .find(|slots| slots.iter().any(|slot| slot.item == key))
        .expect("fixture set has the diffuse");
    let kind = slots.iter().find(|slot| slot.item == key).unwrap().kind;
    let mut encoder = Encoder::new(DEFAULT_CAP);
    encoder.sync(&m, slots, Instant::now(), true);
    let start = Instant::now();
    while !encoder.settled() && start.elapsed() < Duration::from_secs(120) {
        encoder.pump(m.session.as_ref(), Instant::now(), false);
        encoder.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    let state = &encoder.members[&kind].state;
    let EncState::Fresh(out) = state else {
        panic!("expected a finished set member: {state:?}");
    };
    assert!(
        *out.dds == off,
        "the set member must use the export's Off bytes"
    );
    assert_eq!(state.rdo_notice(), Some(NOTICE));
}

#[test]
fn a_texture_pick_updates_compression_in_the_fast_and_full_plans() {
    use sdc_gui::worker::WorkerMsg;

    for fast in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (mut m, key) = fixture(dir.path(), "off", DIFFUSE);
        m.select_item(&key);
        panel_groups::set_open(&mut m.settings, PanelGroup::Compression, true);
        m.hold_plan_results = true;
        let mut h = frame(m);
        archive_size(&h).click();
        h.run();
        h.get_by_role_and_label(Role::Button, "Light").click();
        h.step();
        let m = h.state_mut();
        let end = Instant::now() + Duration::from_secs(60);
        let result = loop {
            m.poll();
            if let Some(msg) = m.take_held().into_iter().find(|msg| {
                if fast {
                    matches!(msg, WorkerMsg::Partial { seq, result: Ok(_), .. } if *seq == m.edit_seq)
                } else {
                    matches!(msg, WorkerMsg::Planned { result: Ok(_), .. })
                }
            }) {
                break msg;
            }
            assert!(
                Instant::now() < end,
                "wanted a successful plan (fast={fast})"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        m.handle_held(result);
        assert_eq!(
            m.project.as_ref().unwrap().file_value("stone.png", FIELD),
            Some(serde_json::json!("light"))
        );
        assert_eq!(
            m.item(&key)
                .unwrap()
                .job
                .as_ref()
                .unwrap()
                .profile
                .encoder
                .rdo,
            engine::config::RdoLevel::Light
        );
        panel_groups::set_open(&mut m.settings, PanelGroup::Compression, false);
        sdc_gui::ui::motion::force_reduced(&h.ctx, true);
        h.run_steps(8);
        let name = h.get_by_label_contains("Compression, collapsed, changed:");
        assert!(name
            .accesskit_node()
            .label()
            .unwrap()
            .contains("Archive size: Light"));
    }
}
