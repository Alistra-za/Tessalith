//! Note NC5: the GUI side of FMT-BC6H-SOURCE (Note NC2). Both Format pickers grey BC6H for a colour map whose source
//! cannot take it, with the engine's reason on hover; the write guard, Copy settings and bulk edits skip it with the same
//! reason; a project preset switch keeps a failing file on the format it had (P1), and a texture with no source facts
//! is not offered BC6H (P5).
use crate::support;
use eframe::egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::codes::{Code, Severity};
use engine::config::{ColorTag, Format, Subtype};
use sdc_gui::model::bottom::{problems, At, Fix, Level};
use sdc_gui::model::bulk::{plan_bulk_edit, BulkOp, Change, NO_SETTINGS};
use sdc_gui::model::fields::{format_label, format_name, format_option_lock, NO_SOURCE_FACTS};
use sdc_gui::model::items::ItemStatus;
use sdc_gui::model::panel_groups::fix_field;
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use sdc_gui::worker::WorkerMsg;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use support::idle;
use support::*;

const LO: &str = "a/lo.png";
const HI: &str = "a/hi.png";
const HI_ALPHA: &str = "a/hia.png";
const EIGHT_BIT: &str = "BC6H needs a 16-bit or deeper source without alpha (this source: 8-bit)";
const HAS_ALPHA: &str =
    "BC6H needs a 16-bit or deeper source without alpha (this source: has alpha)";

/// A user preset `hdr` (base cs-quality) whose diffuse is BC6H.
const HDR: &str = "schema_version = 1\nid = \"hdr\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
[subtypes.diffuse]\nformat = \"bc6h_uf16\"\ncolor = { tag = \"n/a\" }\n";

/// `dir/textures` opened as a project, with `sdc_toml` (if any) written first, `presets` (id, text) in `dir/presets`
/// (the user presets folder) and `files` writing the images into `dir/textures/a`.
pub(super) fn project_in(
    dir: &Path,
    sdc_toml: Option<&str>,
    presets: &[(&str, &str)],
    files: impl FnOnce(&Path),
    session: Arc<engine::session::Session>,
) -> AppModel {
    let root = dir.join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    files(&root.join("a"));
    if let Some(t) = sdc_toml {
        std::fs::write(root.join("sdc.toml"), t).unwrap();
    }
    let p = dir.join("presets");
    std::fs::create_dir_all(&p).unwrap();
    for (id, text) in presets {
        std::fs::write(p.join(format!("{id}.toml")), text).unwrap();
    }
    reopen(dir, session)
}

/// The project of `project_in` opened again in a new model (the same presets folder).
fn reopen(dir: &Path, session: Arc<engine::session::Session>) -> AppModel {
    let mut m = AppModel::new(
        GuiSettings {
            export_folder: Some(dir.join("export")),
            ..GuiSettings::default()
        },
        None,
        session,
    );
    m.user_presets = Some(dir.join("presets"));
    m.open_folder(dir.join("textures"));
    idle(&mut m);
    m
}

/// The 8-bit `lo.png` and the 16-bit opaque `hi.png` diffuses.
fn lo_hi(a: &Path) {
    colour(&a.join("lo.png"), 90);
    png16(a, "hi.png", [40000, 20000, 9000]);
}

fn project(dir: &Path, sdc_toml: Option<&str>, presets: &[(&str, &str)]) -> AppModel {
    project_in(dir, sdc_toml, presets, lo_hi, session())
}

fn job<'a>(m: &'a AppModel, key: &str) -> &'a engine::policy::ResolvedJob {
    m.item(key)
        .and_then(|i| i.job.as_ref())
        .unwrap_or_else(|| panic!("{key} planned"))
}

fn pair(m: &AppModel, key: &str) -> (Format, ColorTag) {
    let p = &job(m, key).profile;
    (p.format, p.color.tag)
}

fn own(m: &AppModel, key: &str, field: &str) -> Option<Value> {
    m.project.as_ref().unwrap().file_value(key, field)
}

/// The lock the texture panel draws on `pick` for `key`, from the item's facts.
fn lock_of(m: &AppModel, key: &str, pick: Format) -> Option<String> {
    let i = m.item(key).unwrap();
    format_option_lock(
        m.target,
        job(m, key).profile.subtype,
        i.source.as_ref(),
        i.analysis.as_ref().map(|a| a.alpha),
        pick,
    )
}

/// A blocking FMT-BC6H-SOURCE on `key`'s job.
fn blocked_by_source(m: &AppModel, key: &str) -> bool {
    job(m, key)
        .warnings
        .iter()
        .any(|w| w.code == Code::FmtBc6hSource && w.severity == Severity::Blocking)
}

pub(super) fn harness(mut m: AppModel) -> Harness<'static, AppModel> {
    open_texture_groups(&mut m); // groups default to closed; the Format row is inside Compression
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1600.0, 1000.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h
}

fn format_combos(h: &Harness<'static, AppModel>) -> usize {
    h.query_all_by_role(Role::ComboBox)
        .filter(|n| n.accesskit_node().label().as_deref() == Some("Format"))
        .count()
}

/// Opens the texture panel's Format combo of the selected texture.
pub(super) fn open_format(h: &mut Harness<'static, AppModel>) {
    assert_eq!(format_combos(h), 1, "one Format combo");
    h.get_by_role_and_label(Role::ComboBox, "Format").click();
    h.run();
}

/// The entry `label` of the open combo: whether it is disabled, and its hover text when it contains `want`.
fn entry(h: &mut Harness<'static, AppModel>, label: &str, want: &str) -> (bool, bool) {
    let e = h.get_by_label(label);
    let disabled = e.accesskit_node().is_disabled();
    e.hover();
    h.run();
    (disabled, h.query_by_label_contains(want).is_some())
}

/// The texture panel greys BC6H for an 8-bit diffuse, with the engine's reason on hover.
#[test]
fn the_format_picker_greys_bc6h_for_an_8_bit_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), None, &[]);
    m.select_item(LO);
    let mut h = harness(m);
    open_format(&mut h);
    assert_eq!(entry(&mut h, "BC6H 8 bpp", EIGHT_BIT), (true, true));
}

/// Control: a 16-bit opaque diffuse is offered BC6H.
#[test]
fn the_format_picker_offers_bc6h_for_a_16_bit_opaque_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), None, &[]);
    assert_eq!(lock_of(&m, HI, Format::Bc6hUf16), None);
    m.select_item(HI);
    let mut h = harness(m);
    open_format(&mut h);
    assert!(!h.get_by_label("BC6H 8 bpp").accesskit_node().is_disabled());
}

/// A 16-bit diffuse with varying alpha: BC6H is greyed and says "has alpha".
#[test]
fn the_picker_greys_bc6h_for_a_16_bit_diffuse_with_alpha() {
    let d = tempfile::tempdir().unwrap();
    let toml = format!("[files.\"{HI_ALPHA}\"]\nalpha.policy = \"blend\"\n");
    let mut m = project_in(
        d.path(),
        Some(&toml),
        &[],
        |a| png16_alpha(a, "hia.png", [40000, 20000, 9000]),
        session(),
    );
    m.select_item(HI_ALPHA);
    let mut h = harness(m);
    open_format(&mut h);
    assert_eq!(entry(&mut h, "BC6H 8 bpp", HAS_ALPHA), (true, true));
}

/// The set editor's slot-card Format combo shows the same lock and hover.
#[test]
fn the_slot_card_picker_greys_bc6h_too() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), None, &[]);
    let set = m
        .sets
        .iter()
        .find(|s| s.key.ends_with("a/lo"))
        .expect("lo's set")
        .key
        .clone();
    m.select_set(&set);
    let mut h = harness(m);
    {
        let combos: Vec<_> = h
            .query_all_by_role(Role::ComboBox)
            .filter(|n| {
                n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.ends_with(" format"))
            })
            .collect();
        assert_eq!(combos.len(), 1, "one slot format combo");
        combos[0].click();
    }
    h.run();
    let label = format_option(
        &format_label(Format::Bc6hUf16, ColorTag::NotApplicable),
        Format::Bc6hUf16,
    );
    assert_eq!(entry(&mut h, &label, EIGHT_BIT), (true, true));
}

#[test]
fn the_slot_card_picker_can_replace_marked_storage_with_direct_bc1() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(
        d.path(),
        Some("[files.\"a/lo.png\"]\nformat = \"bc3\"\ncolor.tag = \"unorm\"\nalpha.policy = \"blend\"\n"),
        &[],
    );
    assert_eq!(pair(&m, LO), (Format::Bc3, ColorTag::Unorm));
    let set = m
        .sets
        .iter()
        .find(|s| s.key.ends_with("a/lo"))
        .unwrap()
        .key
        .clone();
    m.select_set(&set);
    let mut h = harness(m);
    let picker = "Diffuse format";
    let bc3 = format_label(Format::Bc3, ColorTag::Unorm);
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, picker)
            .accesskit_node()
            .value()
            .as_deref(),
        Some(bc3.as_str())
    );
    h.state_mut().set_field(LO, "alpha.policy", json!("remove"));
    idle(h.state_mut());
    h.run();
    assert!(job(h.state(), LO).profile.stores_bc3_colour_as_bc1());
    let picker = h.get_by_role_and_label(Role::ComboBox, picker);
    assert_eq!(
        picker.accesskit_node().value().as_deref(),
        Some("BC1 (from BC3)")
    );
    picker.click();
    h.run();
    assert_eq!(
        // Alpha is removed, so BC3 is written as BC1: 4 bits (Note NZ7).
        h.get_by_label(&format_option(&bc3, Format::Bc1))
            .accesskit_node()
            .toggled(),
        Some(Toggled::True)
    );
    let bc1 = format_option(&format_label(Format::Bc1, ColorTag::Unorm), Format::Bc1);
    let direct = h.get_by_label(&bc1);
    assert_eq!(direct.accesskit_node().toggled(), Some(Toggled::False));
    assert!(!direct.accesskit_node().is_disabled());
    direct.click();
    h.step();
    idle(h.state_mut());
    h.run();
    pinned_bc1(h.state(), LO);
    assert_eq!(job(h.state(), LO).profile.format_requested, None);
    h.state_mut().save().unwrap();
    let path = d.path().join("textures/sdc.toml");
    let doc: toml::Value = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(doc["files"][LO]["format"].as_str(), Some("bc1"));
    assert_eq!(doc["files"][LO]["color"]["tag"].as_str(), Some("unorm"));
}

/// The uncompressed colour formats the open texture panel list, then the open set row list, show for `key`.
fn uncompressed_offers(m: &AppModel, dir: &Path, key: &str) -> [Vec<String>; 2] {
    let toml = m.project.as_ref().unwrap().text();
    let open = || {
        std::fs::write(dir.join("textures/sdc.toml"), &toml).unwrap();
        reopen(dir, session())
    };
    let listed = |h: &Harness<'static, AppModel>, part: &str| -> Vec<String> {
        h.query_all_by_label_contains(part)
            .filter(|n| n.accesskit_node().role() == Role::Button)
            .filter_map(|n| n.accesskit_node().label())
            .filter(|l| l.starts_with("RGBA8") || l.starts_with("RGB8"))
            .collect()
    };
    let both = |h: &Harness<'static, AppModel>| [listed(h, "RGBA8"), listed(h, "RGB8")].concat();
    let mut panel = open();
    panel.select_item(key);
    let mut panel = harness(panel);
    open_format(&mut panel);
    let mut card = open();
    let set = key.trim_end_matches(".png");
    let set = card
        .sets
        .iter()
        .find(|s| s.key.ends_with(set))
        .unwrap()
        .key
        .clone();
    card.select_set(&set);
    let mut card = harness(card);
    card.get_by_role_and_label(Role::ComboBox, "Diffuse format")
        .click();
    card.run();
    [both(&panel), both(&card)]
}

/// Note NZ2 (owner: "only show the relevant uncompressed format"): RGB8 while the alpha is gone, RGBA8 while it is
/// kept, never both; a stored RGBA8 stays listed, unmarked, and the write guard takes one the list leaves out.
#[test]
fn the_format_lists_offer_one_uncompressed_colour_format() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project_in(
        d.path(),
        None,
        &[],
        |a| half_alpha(&a.join("leaf.png")),
        session(),
    );
    const LEAF: &str = "a/leaf.png";
    let rgba = format_option(&format_label(Format::Rgba8, ColorTag::Unorm), Format::Rgba8);
    let rgb = format_option(&format_label(Format::Rgb8, ColorTag::Unorm), Format::Rgb8);
    let both = |panel: &str, card: &str| [vec![panel.to_string()], vec![card.to_string()]];
    m.set_field(LEAF, "alpha.policy", json!("blend"));
    idle(&mut m);
    assert_eq!(
        uncompressed_offers(&m, d.path(), LEAF),
        both("RGBA8 32 bpp", &rgba)
    );
    m.set_field(LEAF, "alpha.policy", json!("remove"));
    idle(&mut m);
    assert_eq!(
        uncompressed_offers(&m, d.path(), LEAF),
        both("RGB8 24 bpp", &rgb)
    );
    m.set_format(LEAF, Format::Rgba8, ColorTag::Unorm);
    idle(&mut m);
    assert_eq!(pair(&m, LEAF), (Format::Rgba8, ColorTag::Unorm));
    assert_eq!(
        uncompressed_offers(&m, d.path(), LEAF),
        [
            vec!["RGBA8 32 bpp".to_string(), "RGB8 24 bpp".into()],
            vec![rgba, rgb]
        ]
    );
}

/// Note NZ7 (owner: "only when the dropdown is open"): every option of the texture panel's and the set row's open list
/// ends with its bits per pixel; the closed combo's name and value have none.
#[test]
fn an_open_format_list_shows_the_bits_per_pixel() {
    let d = tempfile::tempdir().unwrap();
    for (picker, value) in [("Format", "BC7"), ("Diffuse format", "BC7 · linear")] {
        let mut m = project(d.path(), None, &[]);
        m.set_format(LO, Format::Bc7, ColorTag::Unorm);
        idle(&mut m);
        // An alpha type that lists BC1 and BC3 (Note PA1).
        m.set_field(LO, "alpha.policy", json!("blend"));
        idle(&mut m);
        if picker == "Format" {
            m.select_item(LO);
        } else {
            let set = m.sets.iter().find(|s| s.key.ends_with("a/lo")).unwrap();
            let set = set.key.clone();
            m.select_set(&set);
        }
        let mut h = harness(m);
        let closed = |h: &Harness<'static, AppModel>| {
            let c = h.get_by_role_and_label(Role::ComboBox, picker);
            c.accesskit_node().value().unwrap_or_default().to_string()
        };
        assert_eq!(closed(&h), value);
        assert_eq!(h.query_all_by_label_contains("bpp").count(), 0, "{picker}");
        h.get_by_role_and_label(Role::ComboBox, picker).click();
        h.run();
        let shown: Vec<String> = h
            .query_all_by_label_contains(" bpp")
            .filter_map(|n| n.accesskit_node().label())
            .collect();
        for f in [Format::Bc1, Format::Bc3, Format::Bc7, Format::Bc6hUf16] {
            let label = if picker == "Format" {
                format_name(f).to_string()
            } else {
                let tag = if f == Format::Bc6hUf16 {
                    ColorTag::NotApplicable
                } else {
                    ColorTag::Unorm
                };
                format_label(f, tag)
            };
            let want = format_option(&label, f);
            assert!(shown.contains(&want), "{picker}: {want} in {shown:?}");
        }
        assert_eq!(closed(&h), value, "open: the combo itself is unchanged");
    }
}

/// Note PA3: a texture's own open lists run from the lowest bits per pixel to the highest, formats of one size in the
/// engine's order. The engine lists RGBA8 and RGB8 before R8 and RG8.
#[test]
fn an_open_format_list_is_sorted_by_its_bits_per_pixel() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), None, &[]);
    m.set_format(LO, Format::Rgba8, ColorTag::Unorm);
    idle(&mut m);
    m.set_field(LO, "alpha.policy", json!("remove"));
    idle(&mut m);
    let pair = |f, t| format_option(&format_label(f, t), f);
    let want = |name: &dyn Fn(Format, ColorTag) -> String| {
        [
            (Format::Bc6hUf16, ColorTag::NotApplicable),
            (Format::Bc7, ColorTag::Unorm),
            (Format::Rgb8, ColorTag::Unorm),
            (Format::Rgba8, ColorTag::Unorm),
            (Format::Rgba16f, ColorTag::NotApplicable),
        ]
        .map(|(f, t)| name(f, t))
        .to_vec()
    };
    let over_4 = |mut all: Vec<String>| {
        all.retain(|l| !l.ends_with(" 4 bpp"));
        all
    };
    m.select_item(LO);
    let mut h = harness(m);
    open_format(&mut h);
    let bare = |f, _| format_option(format_name(f), f);
    assert_eq!(over_4(options_by_bpp(&h)), want(&bare));
    let set = h.state().sets.iter().find(|s| s.key.ends_with("a/lo"));
    let set = set.unwrap().key.clone();
    h.state_mut().select_set(&set);
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Diffuse format")
        .click();
    h.run();
    assert_eq!(over_4(options_by_bpp(&h)), want(&pair));
}

/// P5: a texture with no source facts (a derived job's: the cache gives none) is not offered BC6H, with the P5 reason;
/// an item with no job keeps `NO_SETTINGS` and draws no Format row.
#[test]
fn no_facts_means_no_bc6h() {
    let d = tempfile::tempdir().unwrap();
    let s = session();
    let mut m = project_in(
        d.path(),
        None,
        &[],
        |a| {
            lo_hi(a);
            bc1_dds(&a.join("kept.dds"));
        },
        s.clone(),
    );
    // The cache has the 16-bit facts for the plain job, and none for the same job derived.
    let plain = job(&m, HI).clone();
    assert_eq!(s.cache().source_info(&plain).map(|i| i.bit_depth), Some(16));
    let mut derived = plain.clone();
    derived.derive = Some(derive_of(&plain.input));
    assert_eq!(s.cache().source_info(&derived), None);
    assert_eq!(
        format_option_lock(m.target, Subtype::Diffuse, None, None, Format::Bc6hUf16).as_deref(),
        Some(NO_SOURCE_FACTS)
    );
    // No BC6H rule outside it: the lock never names BC7, and a normal map takes no BC6H anyway.
    assert_eq!(
        format_option_lock(m.target, Subtype::Diffuse, None, None, Format::Bc7),
        None
    );
    // The item without facts: its picker greys BC6H with the P5 reason (16-bit, so only the missing facts lock it).
    let n = m.items.iter().position(|i| i.key == HI).unwrap();
    m.items[n].source = None;
    m.items[n].analysis = None;
    let kept = m
        .items
        .iter()
        .find(|i| i.job.is_none() && i.key.ends_with("kept.dds"))
        .expect("the kept DDS has no job")
        .key
        .clone();
    let bc6h = json!([Format::Bc6hUf16, ColorTag::NotApplicable]);
    assert_eq!(
        plan_bulk_edit(
            &m,
            std::slice::from_ref(&kept),
            "format",
            &BulkOp::Set(bc6h.clone())
        ),
        [(kept.clone(), Change::Skip(NO_SETTINGS.into()))]
    );
    assert_eq!(
        plan_bulk_edit(&m, &[HI.to_string()], "format", &BulkOp::Set(bc6h)),
        [(HI.to_string(), Change::Skip(NO_SOURCE_FACTS.into()))]
    );
    m.select_item(HI);
    let mut h = harness(m);
    open_format(&mut h);
    assert_eq!(entry(&mut h, "BC6H 8 bpp", NO_SOURCE_FACTS), (true, true));
    h.state_mut().select_item(&kept);
    h.run();
    assert_eq!(format_combos(&h), 0, "no Format row without a job");
}

/// A vanilla-diffuse derive of `input` (only `derive.is_some()` matters to the cache).
fn derive_of(input: &Path) -> engine::derive::DeriveJob {
    use engine::derive::{DeriveJob, DeriveKind, DeriveSource};
    use engine::pack::ChannelSource;
    let d = |value| ChannelSource::Default { value };
    DeriveJob {
        kind: DeriveKind::VanillaDiffuse,
        landscape: false,
        albedo: Some(input.to_path_buf()),
        normal: None,
        rough: d(0.5),
        metal: d(0.0),
        ao: d(1.0),
        height: None,
        curves: None,
        cavity: None,
        gray: engine::config::GraySource::R,
        params: Default::default(),
        sources: vec![DeriveSource {
            path: input.to_path_buf(),
            role: "albedo".into(),
            stamp: None,
        }],
    }
}

fn is_partial(x: &WorkerMsg) -> bool {
    matches!(x, WorkerMsg::Partial { .. })
}

/// Parks plan messages until a partial and a full plan are out; returns (partials, the rest).
fn held(m: &mut AppModel) -> (Vec<WorkerMsg>, Vec<WorkerMsg>) {
    let end = Instant::now() + Duration::from_secs(60);
    let mut got = vec![];
    loop {
        m.poll();
        let floor = m.applied_seq;
        got.extend(m.take_held().into_iter().filter(|x| match x {
            WorkerMsg::Partial { seq, .. } => *seq > floor,
            _ => true,
        }));
        let p = got.iter().filter(|x| is_partial(x)).count();
        if p >= 1 && got.len() > p {
            return got.into_iter().partition(is_partial);
        }
        assert!(Instant::now() < end, "plan messages did not arrive");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// An 8-bit diffuse whose file is replaced by a 16-bit PNG is offered BC6H after the full plan; replaced by an 8-bit
/// one again, the fast re-plan's partial alone already greys it.
#[test]
fn replacing_the_source_updates_the_facts() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), None, &[]);
    assert_eq!(
        lock_of(&m, LO, Format::Bc6hUf16).as_deref(),
        Some(EIGHT_BIT)
    );
    let a = d.path().join("textures/a");
    png16(&a, "lo.png", [30000, 20000, 10000]);
    m.replan();
    idle(&mut m);
    assert_eq!(m.item(LO).unwrap().source.map(|s| s.bit_depth), Some(16));
    assert_eq!(lock_of(&m, LO, Format::Bc6hUf16), None, "the full plan");
    // The fast re-plan: an 8-bit file again, then a `[files]` edit of it; only the partial is delivered.
    colour(&a.join("lo.png"), 40);
    m.hold_plan_results = true;
    m.set_field(LO, "mips.levels", json!(4));
    let (partials, rest) = held(&mut m);
    for x in partials {
        m.handle_held(x);
    }
    m.poll();
    assert_eq!(own(&m, LO, "mips.levels"), Some(json!(4)));
    assert_eq!(
        lock_of(&m, LO, Format::Bc6hUf16).as_deref(),
        Some(EIGHT_BIT),
        "the partial"
    );
    m.hold_plan_results = false;
    for x in rest {
        m.sender().send(x).unwrap();
    }
    idle(&mut m);
}

/// Copy settings of Format (BC6H) and Levels from a 16-bit diffuse onto an 8-bit one: Format is skipped with the
/// reason, Levels is written, and the target keeps its format.
#[test]
fn copy_settings_skips_bc6h_onto_an_8_bit_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), None, &[]);
    let before = pair(&m, LO);
    m.set_format(HI, Format::Bc6hUf16, ColorTag::NotApplicable);
    m.set_field(HI, "mips.levels", json!(4));
    idle(&mut m);
    assert_eq!(pair(&m, HI).0, Format::Bc6hUf16, "premise");
    m.apply_copy_settings(
        HI,
        &[LO.to_string()],
        &["format".to_string(), "mips.levels".to_string()],
    );
    idle(&mut m);
    let report = m.bulk.report.clone().unwrap_or_default();
    let lines: Vec<&str> = report.lines().collect();
    assert!(
        lines.contains(
            &format!("Format: written to 0 of 1; locked on 1 of 1: {EIGHT_BIT}").as_str()
        ),
        "{report}"
    );
    assert!(lines.contains(&"Levels: written to 1 of 1"), "{report}");
    assert_eq!(own(&m, LO, "format"), None);
    assert_eq!(own(&m, LO, "mips.levels"), Some(json!(4)));
    assert_eq!(pair(&m, LO), before);
}

/// A Copy whose Texture type turns an 8-bit normal into a diffuse judges the copied BC6H by the diffuse rule: the
/// type is written, the format skipped with the source's reason (not "not valid for this map").
#[test]
fn copy_that_changes_the_type_is_judged_on_the_new_type() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project_in(
        d.path(),
        None,
        &[],
        |a| {
            lo_hi(a);
            flat(&a.join("lo_n.png"));
        },
        session(),
    );
    let lo_n = "a/lo_n.png";
    assert_eq!(job(&m, lo_n).profile.subtype, Subtype::Normal, "premise");
    m.project
        .as_mut()
        .unwrap()
        .set_file_value(HI, "subtype", &json!("diffuse"));
    m.set_format(HI, Format::Bc6hUf16, ColorTag::NotApplicable);
    idle(&mut m);
    assert_eq!(pair(&m, HI).0, Format::Bc6hUf16, "premise");
    m.apply_copy_settings(
        HI,
        &[lo_n.to_string()],
        &["subtype".to_string(), "format".to_string()],
    );
    idle(&mut m);
    let report = m.bulk.report.clone().unwrap_or_default();
    let lines: Vec<&str> = report.lines().collect();
    assert!(
        lines.contains(
            &format!("Format: written to 0 of 1; locked on 1 of 1: {EIGHT_BIT}").as_str()
        ),
        "{report}"
    );
    assert!(
        lines.contains(&"Texture type: written to 1 of 1"),
        "{report}"
    );
    assert_eq!(job(&m, lo_n).profile.subtype, Subtype::Diffuse);
    assert_eq!(own(&m, lo_n, "format"), None);
    assert_ne!(pair(&m, lo_n).0, Format::Bc6hUf16);
}

/// A bulk BC6H edit over a 16-bit and an 8-bit diffuse writes the 16-bit one and names the reason for the other.
#[test]
fn a_bulk_format_edit_skips_the_8_bit_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), None, &[]);
    m.apply_bulk_edit(
        &[HI.to_string(), LO.to_string()],
        "format",
        BulkOp::Set(json!([Format::Bc6hUf16, ColorTag::NotApplicable])),
    );
    idle(&mut m);
    assert_eq!(
        m.bulk.report.as_deref(),
        Some(format!("Format: written to 1 of 2; locked on 1 of 2: {EIGHT_BIT}").as_str())
    );
    assert_eq!(pair(&m, HI).0, Format::Bc6hUf16);
    assert_eq!(own(&m, LO, "format"), None);
}

/// The write guard: `set_format` writes no BC6H to an 8-bit diffuse.
#[test]
fn set_format_refuses_bc6h_on_an_8_bit_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), None, &[]);
    let before = pair(&m, LO);
    m.set_format(LO, Format::Bc6hUf16, ColorTag::NotApplicable);
    idle(&mut m);
    assert_eq!(own(&m, LO, "format"), None);
    assert_eq!(pair(&m, LO), before);
}

/// The project on cs-compact: both diffuses are BC1 from its opaque-colour rule, with no `[files]` format.
fn on_compact(dir: &Path, presets: &[(&str, &str)]) -> AppModel {
    let m = project(dir, Some("preset = \"cs-compact\"\n"), presets);
    for k in [LO, HI] {
        assert_eq!(pair(&m, k), (Format::Bc1, ColorTag::Unorm), "premise: {k}");
        assert_eq!(own(&m, k, "format"), None, "premise: {k}");
    }
    m
}

/// `key` is pinned to BC1 UNORM in its own `[files]` entry and Ready on it.
fn pinned_bc1(m: &AppModel, key: &str) {
    assert_eq!(own(m, key, "format"), Some(json!("bc1")), "{key}");
    assert_eq!(own(m, key, "color.tag"), Some(json!("unorm")), "{key}");
    assert_eq!(pair(m, key), (Format::Bc1, ColorTag::Unorm), "{key}");
    assert_eq!(m.item(key).unwrap().status, ItemStatus::Ready, "{key}");
}

/// The Problems note rows' (text, fix).
fn notes(m: &AppModel) -> Vec<(String, Option<Fix>)> {
    problems(m)
        .iter()
        .filter(|p| p.level == Level::Info && p.text.contains(" stays on "))
        .map(|p| (p.text.clone(), p.fix.clone()))
        .collect()
}

fn preset_of(m: &AppModel) -> Option<String> {
    m.project
        .as_ref()
        .unwrap()
        .text()
        .lines()
        .find_map(|l| l.strip_prefix("preset = "))
        .map(|v| v.trim_matches('"').to_string())
}

/// Note PV: a preset switch pins nothing in an entry with text that can't be used, and says nothing about it.
#[test]
fn a_preset_switch_pins_nothing_beside_unusable_text() {
    for (bad, pinned) in [("", true), ("formt = 1 # mine\n", false)] {
        let d = tempfile::tempdir().unwrap();
        let text = format!("preset = \"cs-compact\"\n\n[files.\"{LO}\"]\nsubtype = \"diffuse\"\n");
        let mut m = project(d.path(), Some(&format!("{text}{bad}")), &[("hdr", HDR)]);
        assert_eq!(pair(&m, LO), (Format::Bc1, ColorTag::Unorm), "premise");
        m.set_preset(Some("hdr".into()));
        idle(&mut m);
        assert_eq!(own(&m, LO, "format").is_some(), pinned, "{bad:?}");
        assert_eq!(!notes(&m).is_empty(), pinned, "{bad:?}: {:?}", notes(&m));
        assert!(m.project.as_ref().unwrap().text().contains(bad));
    }
}

/// Note NW8: a reload keeps the queued pin of a preset switch that was saved before it (the reloaded document holds
/// the switch), so the 8-bit file keeps its format under the new preset.
#[test]
fn a_reload_keeps_the_pin_of_a_saved_preset_switch() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_compact(d.path(), &[("hdr", HDR)]);
    m.hold_plan_results = true;
    m.set_preset(Some("hdr".into()));
    m.save().unwrap();
    m.reload_documents();
    assert_eq!(
        preset_of(&m).as_deref(),
        Some("hdr"),
        "guard: the switch survived"
    );
    let end = Instant::now() + Duration::from_secs(60);
    let mut held = vec![];
    while !held.iter().any(
        |x| matches!(x, WorkerMsg::Planned { generation, .. } if *generation == m.generation()),
    ) {
        m.poll();
        held.extend(m.take_held());
        assert!(Instant::now() < end, "the plan never arrived");
        std::thread::sleep(Duration::from_millis(10));
    }
    for x in held {
        m.handle_held(x);
    }
    m.hold_plan_results = false;
    idle(&mut m);
    assert_eq!(pair(&m, HI), (Format::Bc6hUf16, ColorTag::NotApplicable));
    pinned_bc1(&m, LO);
}

/// Note NW8: the saved switch's pin was set aside by a later, unsaved switch; the reload restores the saved preset and
/// its pin, and drops the unsaved switch's.
#[test]
fn a_reload_restores_the_held_pin_of_the_saved_preset() {
    let alt = HDR.replace("id = \"hdr\"", "id = \"alt\"");
    let d = tempfile::tempdir().unwrap();
    let mut m = on_compact(d.path(), &[("hdr", HDR), ("alt", alt.as_str())]);
    m.hold_plan_results = true;
    m.set_preset(Some("hdr".into()));
    m.save().unwrap();
    m.set_preset(Some("alt".into()));
    m.reload_documents();
    assert_eq!(
        preset_of(&m).as_deref(),
        Some("hdr"),
        "guard: the saved switch"
    );
    let end = Instant::now() + Duration::from_secs(60);
    let mut held = vec![];
    while !held.iter().any(
        |x| matches!(x, WorkerMsg::Planned { generation, .. } if *generation == m.generation()),
    ) {
        m.poll();
        held.extend(m.take_held());
        assert!(Instant::now() < end, "the plan never arrived");
        std::thread::sleep(Duration::from_millis(10));
    }
    for x in held {
        m.handle_held(x);
    }
    m.hold_plan_results = false;
    idle(&mut m);
    assert_eq!(pair(&m, HI), (Format::Bc6hUf16, ColorTag::NotApplicable));
    pinned_bc1(&m, LO);
}

/// P1: switching the project to a preset whose diffuse is BC6H moves the 16-bit diffuse to BC6H and keeps the 8-bit
/// one on its BC1, pinned in `[files]`, with a note. The switched project saves and reopens with the pin; one Undo
/// takes back the switch and the pin together.
#[test]
fn a_preset_switch_keeps_the_8_bit_file_on_its_format() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_compact(d.path(), &[("hdr", HDR)]);
    let steps = m.history.undo.len();
    m.set_preset(Some("hdr".into()));
    idle(&mut m);
    assert_eq!(pair(&m, HI), (Format::Bc6hUf16, ColorTag::NotApplicable));
    assert_eq!(m.item(HI).unwrap().status, ItemStatus::Ready);
    pinned_bc1(&m, LO);
    assert_eq!(
        notes(&m),
        [(
            format!("lo.png stays on BC1: {EIGHT_BIT}"),
            Some(Fix::UndoLast)
        )]
    );
    assert_eq!(
        m.history.undo.len(),
        steps + 1,
        "the pin folds into the switch"
    );
    // Persistence: saved and opened again, the 8-bit file still resolves to BC1.
    m.save().unwrap();
    let again = reopen(d.path(), session());
    assert_eq!(preset_of(&again).as_deref(), Some("hdr"));
    pinned_bc1(&again, LO);
    assert_eq!(pair(&again, HI).0, Format::Bc6hUf16);
    // One Undo: the old preset, no pin.
    m.undo();
    idle(&mut m);
    assert_eq!(preset_of(&m).as_deref(), Some("cs-compact"));
    assert_eq!(own(&m, LO, "format"), None);
    assert_eq!(own(&m, LO, "color.tag"), None);
    assert_eq!(pair(&m, LO), (Format::Bc1, ColorTag::Unorm));
    assert!(notes(&m).is_empty());
}

#[test]
fn a_preset_switch_keeps_the_8_bit_file_on_its_marked_bc3_request() {
    let d = tempfile::tempdir().unwrap();
    let bc3 = r#"
schema_version = 1
id = "ldr"
version = "1.0.0"
base = "cs-quality"

[subtypes.diffuse]
format = "bc3"
color.tag = "unorm"
alpha.policy = "remove"
"#;
    let mut m = project(
        d.path(),
        Some("preset = \"ldr\"\n"),
        &[("ldr", bc3), ("hdr", HDR)],
    );
    assert_eq!(own(&m, LO, "format"), None);
    assert_eq!(own(&m, LO, "color.tag"), None);
    assert!(job(&m, LO).profile.stores_bc3_colour_as_bc1());
    assert_eq!(pair(&m, LO), (Format::Bc1, ColorTag::Unorm));
    let rows = sdc_gui::model::bulk::bulk_fields(&m, &[LO.into()]);
    let format = rows.iter().find(|r| r.field == "format").unwrap();
    assert_eq!(
        format.value,
        Some(json!("bc3")),
        "the DDS tag row carries the tag"
    );

    m.set_preset(Some("hdr".into()));
    idle(&mut m);
    assert_eq!(pair(&m, HI), (Format::Bc6hUf16, ColorTag::NotApplicable));
    assert_eq!(own(&m, LO, "format"), Some(json!("bc3")));
    assert_eq!(own(&m, LO, "color.tag"), Some(json!("unorm")));
    assert!(job(&m, LO).profile.stores_bc3_colour_as_bc1());
    assert_eq!(pair(&m, LO), (Format::Bc1, ColorTag::Unorm));
    assert_eq!(m.item(LO).unwrap().status, ItemStatus::Ready);
    assert_eq!(
        notes(&m),
        [(
            format!("lo.png stays on BC3: {EIGHT_BIT}"),
            Some(Fix::UndoLast)
        )]
    );

    m.save().unwrap();
    let mut again = reopen(d.path(), session());
    assert_eq!(preset_of(&again).as_deref(), Some("hdr"));
    assert_eq!(own(&again, LO, "format"), Some(json!("bc3")));
    assert_eq!(own(&again, LO, "color.tag"), Some(json!("unorm")));
    assert!(job(&again, LO).profile.stores_bc3_colour_as_bc1());
    again.set_field(LO, "alpha.policy", json!("blend"));
    idle(&mut again);
    assert_eq!(pair(&again, LO), (Format::Bc3, ColorTag::Unorm));
    assert_eq!(job(&again, LO).profile.format_requested, None);
    assert_eq!(again.item(LO).unwrap().status, ItemStatus::Ready);
}

/// A preset's suffix branch (a rule of the preset) is the preset's choice too: the 8-bit `_d` file is pinned.
#[test]
fn a_preset_branch_rule_counts_as_the_preset() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project_in(
        d.path(),
        Some("preset = \"cs-compact\"\n"),
        &[],
        |a| {
            colour(&a.join("lo_d.png"), 90);
            png16(a, "hi_d.png", [40000, 20000, 9000]);
        },
        session(),
    );
    let (lo, hi) = ("a/lo_d.png", "a/hi_d.png");
    assert_eq!(pair(&m, lo), (Format::Bc1, ColorTag::Unorm), "premise");
    let pm = m.presets_model();
    pm.select("cs-quality");
    pm.duplicate();
    pm.set_id("branchy");
    pm.set_branch_field(
        Subtype::Diffuse,
        "d",
        "format",
        json!([Format::Bc6hUf16, ColorTag::NotApplicable]),
    );
    pm.save().unwrap();
    m.presets_saved();
    idle(&mut m);
    m.set_preset(Some("branchy".into()));
    idle(&mut m);
    assert_eq!(pair(&m, hi).0, Format::Bc6hUf16, "the branch applies");
    assert!(
        matches!(
            job(&m, hi).provenance.get("format"),
            Some(engine::policy::Provenance::Rule(r)) if r.starts_with("branchy#")
        ),
        "premise: a preset rule chose the format: {:?}",
        job(&m, hi).provenance.get("format")
    );
    pinned_bc1(&m, lo);
}

/// A project layer that sets BC6H is the user's own choice, never pinned over: after the switch the 8-bit file is
/// Blocked with the code and no `[files]` entry is written. First the project's `[subtypes.diffuse]` table, which the
/// old preset's own rule (BC1 UNORM) beats before the switch, so a pin that ignored the layer would show; then a
/// project `[[rules]]` entry, which gives BC6H before the switch too, so there the engine's flag is what tells.
#[test]
fn a_project_rule_is_not_pinned_over() {
    let d = tempfile::tempdir().unwrap();
    let old = "schema_version = 1\nid = \"old\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
[[rules]]\nmatch = { subtypes = [\"diffuse\"] }\noverrides = { format = \"bc1\", color = { tag = \"unorm\" } }\n";
    let toml =
        "preset = \"old\"\n[subtypes.diffuse]\nformat = \"bc6h_uf16\"\ncolor = { tag = \"n/a\" }\n";
    let mut m = project(d.path(), Some(toml), &[("old", old)]);
    assert_eq!(pair(&m, LO), (Format::Bc1, ColorTag::Unorm), "premise");
    m.set_preset(Some("cs-quality".into()));
    idle(&mut m);
    assert_eq!(
        pair(&m, HI).0,
        Format::Bc6hUf16,
        "premise: the project layer"
    );
    assert!(!job(&m, LO).format_from_preset);
    assert_eq!(pair(&m, LO).0, Format::Bc6hUf16);
    assert!(blocked_by_source(&m, LO));
    assert_eq!(m.item(LO).unwrap().status, ItemStatus::NeedsDecision);
    assert_eq!(own(&m, LO, "format"), None, "no pin");
    assert!(notes(&m).is_empty());
    // A project `[[rules]]` entry: its BC6H is never the preset's choice, whatever preset the project switches to.
    let d = tempfile::tempdir().unwrap();
    let toml = "preset = \"cs-compact\"\n[[rules]]\nmatch = { glob = \"lo.png\" }\n\
overrides = { format = \"bc6h_uf16\", color = { tag = \"n/a\" } }\n";
    let mut m = project(d.path(), Some(toml), &[("hdr", HDR)]);
    m.set_preset(Some("hdr".into()));
    idle(&mut m);
    assert_eq!(preset_of(&m).as_deref(), Some("hdr"));
    assert_eq!(pair(&m, LO).0, Format::Bc6hUf16);
    assert!(!job(&m, LO).format_from_preset, "a project rule");
    assert!(
        job(&m, HI).format_from_preset,
        "control: the preset's table"
    );
    assert!(blocked_by_source(&m, LO));
    assert_eq!(own(&m, LO, "format"), None, "no pin");
}

/// A switch made while another switch's plan is still out pins the last landed pair (BC1 from cs-compact), not the
/// BC7 the pending plan would bring.
#[test]
fn a_switch_during_a_plan_uses_the_landed_formats() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_compact(d.path(), &[("hdr", HDR)]);
    m.set_preset(Some("cs-quality".into()));
    assert!(m.full_plan_pending(), "premise: cs-quality's plan is out");
    m.set_preset(Some("hdr".into()));
    idle(&mut m);
    assert_eq!(preset_of(&m).as_deref(), Some("hdr"));
    pinned_bc1(&m, LO);
}

/// Final review finding 1 (Note NC12): two switches before either plan settles, then more distinct edits than history
/// keeps, so both switch steps leave Undo. The active switch's pin is still written, as a step of its own: history
/// eviction never drops it. Catches the settle that checks the active pin against the undo stack once an older pin is
/// held, and drops both.
#[test]
fn history_eviction_keeps_the_active_switchs_pin() {
    use sdc_gui::model::history::{Follow, History};
    let d = tempfile::tempdir().unwrap();
    let mut m = on_compact(d.path(), &[("hdr", HDR)]);
    m.set_preset(Some("cs-quality".into()));
    m.set_preset(Some("hdr".into()));
    // Distinct steps that start no plan, so the switches' plan is still the one out: 201 re-planning edits take minutes.
    for i in 0..=History::LIMIT {
        m.edit_docs("Change Mips", None, false, move |p, _| {
            p.set_file_value(HI, "mips.levels", &json!(1 + i % 3));
        });
    }
    assert!(m.full_plan_pending(), "premise: no plan settled yet");
    assert_eq!(m.history.undo.len(), History::LIMIT, "premise: no merge");
    assert!(
        m.history.undo.iter().all(|c| !c
            .follow
            .iter()
            .any(|f| matches!(f, Follow::PresetPin { .. }))),
        "premise: both switch steps left Undo"
    );
    idle(&mut m);
    assert_eq!(preset_of(&m).as_deref(), Some("hdr"));
    pinned_bc1(&m, LO);
    assert_eq!(m.history.undo.last().unwrap().label, "Keep format");
}

/// Final review finding 4 (Note NC13): a switch's "stays on BC1" row lasts while the file's own pair is the pinned one.
/// Another edit of the file keeps it; setting BC7 by hand drops it at once and after the plans land. Catches a row
/// built from the switch's note alone, which kept saying BC1 over a BC7 file, and a note cleared by any edit.
#[test]
fn a_hand_format_change_drops_the_pin_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_compact(d.path(), &[("hdr", HDR)]);
    m.set_preset(Some("hdr".into()));
    idle(&mut m);
    pinned_bc1(&m, LO);
    assert_eq!(notes(&m).len(), 1, "premise");
    m.set_field(LO, "mips.levels", json!(4));
    idle(&mut m);
    assert_eq!(notes(&m).len(), 1, "another field keeps the row");
    m.set_format(LO, Format::Bc7, ColorTag::Unorm);
    assert_eq!(
        own(&m, LO, "format"),
        Some(json!("bc7")),
        "premise: written"
    );
    assert!(notes(&m).is_empty(), "at once: {:?}", notes(&m));
    idle(&mut m);
    assert_eq!(pair(&m, LO), (Format::Bc7, ColorTag::Unorm));
    assert!(notes(&m).is_empty(), "after the plans: {:?}", notes(&m));
}

/// Saving a preset in the Presets editor writes no project step, so nothing is pinned: the 8-bit file is Blocked, its
/// Problems row shows the source's reason, and its Go to opens the Format row.
#[test]
fn saving_a_preset_blocks_without_a_pin() {
    let d = tempfile::tempdir().unwrap();
    let mine = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    let mut m = project(d.path(), Some("preset = \"mine\"\n"), &[("mine", mine)]);
    assert_ne!(pair(&m, LO).0, Format::Bc6hUf16, "premise");
    m.open_presets();
    let pm = m.presets_model();
    pm.select("mine");
    pm.set_field(
        Subtype::Diffuse,
        "format",
        json!([Format::Bc6hUf16, ColorTag::NotApplicable]),
    );
    pm.save().unwrap();
    m.presets_saved();
    idle(&mut m);
    assert_eq!(pair(&m, LO).0, Format::Bc6hUf16);
    assert!(blocked_by_source(&m, LO));
    assert_eq!(own(&m, LO, "format"), None, "no pin");
    let all = problems(&m);
    let row = all
        .iter()
        .find(|p| p.at == At::Texture(LO.to_string()) && p.level == Level::Decide)
        .unwrap_or_else(|| panic!("lo's row: {all:?}"));
    assert!(
        row.shown().contains("(this source: 8-bit)"),
        "{}",
        row.shown()
    );
    assert_eq!(
        row.code.and_then(|c| fix_field(c.as_str())),
        Some("format"),
        "Go to opens the Format row"
    );
    assert!(notes(&m).is_empty());
}

/// A user preset named `project` is still a preset: its rule's BC6H on the 8-bit file is pinned over.
#[test]
fn a_preset_named_project_is_still_a_preset() {
    let d = tempfile::tempdir().unwrap();
    let named = "schema_version = 1\nid = \"project\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
[[rules]]\nmatch = { subtypes = [\"diffuse\"] }\noverrides = { format = \"bc6h_uf16\", color = { tag = \"n/a\" } }\n";
    let mut m = on_compact(d.path(), &[("project", named)]);
    m.set_preset(Some("project".into()));
    idle(&mut m);
    assert_eq!(pair(&m, HI).0, Format::Bc6hUf16, "the rule applies");
    pinned_bc1(&m, LO);
}

/// An edit made before the switch's plan settles is on top when the pin is written, so the pin is its own step: the
/// first Undo removes it (the file is Blocked with the reason, not pinned again), the second the edit.
#[test]
fn an_edit_before_the_switch_settles_keeps_undo_order() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_compact(d.path(), &[("hdr", HDR)]);
    let steps = m.history.undo.len();
    m.set_preset(Some("hdr".into()));
    m.set_field(LO, "mips.levels", json!(4));
    idle(&mut m);
    pinned_bc1(&m, LO);
    assert_eq!(own(&m, LO, "mips.levels"), Some(json!(4)));
    assert_eq!(m.history.undo.len(), steps + 3, "switch, edit, pin");
    m.undo();
    idle(&mut m);
    assert_eq!(own(&m, LO, "format"), None, "the pin went first");
    assert_eq!(own(&m, LO, "mips.levels"), Some(json!(4)));
    assert_eq!(pair(&m, LO).0, Format::Bc6hUf16);
    assert!(blocked_by_source(&m, LO));
    m.undo();
    idle(&mut m);
    assert_eq!(own(&m, LO, "mips.levels"), None, "then the edit");
    assert_eq!(own(&m, LO, "format"), None);
    assert_eq!(preset_of(&m).as_deref(), Some("hdr"));
}

/// `key` is Blocked by FMT-BC6H-SOURCE with no `[files]` format, and its Problems row gives the 8-bit reason.
fn blocked_with_reason(m: &AppModel, key: &str) {
    assert_eq!(own(m, key, "format"), None, "{key}: no pin");
    assert!(blocked_by_source(m, key), "{key}");
    let all = problems(m);
    let row = all
        .iter()
        .find(|p| p.at == At::Texture(key.to_string()) && p.level == Level::Decide)
        .unwrap_or_else(|| panic!("{key}'s row: {all:?}"));
    assert!(
        row.shown().contains("(this source: 8-bit)"),
        "{}",
        row.shown()
    );
}

/// Ruling R-T5b: an edit made and undone before the switch's plan settles leaves Redo entries, so no pin is written
/// (no step's snapshot is changed): the file stays Blocked with its reason and the edit's Redo restores the edit as it
/// was. Once that Redo empties the stack, the next plan writes the pin as a step of its own.
#[test]
fn a_pin_waits_while_redo_entries_exist() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_compact(d.path(), &[("hdr", HDR)]);
    let steps = m.history.undo.len();
    m.set_preset(Some("hdr".into()));
    m.set_field(LO, "mips.levels", json!(4));
    m.undo();
    idle(&mut m);
    assert_eq!(preset_of(&m).as_deref(), Some("hdr"));
    assert_eq!(own(&m, LO, "mips.levels"), None, "the edit is undone");
    blocked_with_reason(&m, LO);
    assert_eq!(m.history.undo.len(), steps + 1, "the switch alone");
    assert!(m.can_redo(), "the edit's Redo stays");
    m.redo();
    assert_eq!(
        own(&m, LO, "mips.levels"),
        Some(json!(4)),
        "the edit as it was"
    );
    assert_eq!(own(&m, LO, "format"), None, "the edit as it was");
    idle(&mut m);
    assert!(!m.can_redo());
    pinned_bc1(&m, LO);
    assert_eq!(own(&m, LO, "mips.levels"), Some(json!(4)));
    assert_eq!(m.history.undo.len(), steps + 3, "switch, edit, pin");
}

/// Ruling R-T5b: a waiting pin is written once a new edit clears the Redo stack, as a step of its own after that edit.
#[test]
fn a_waiting_pin_is_written_after_a_new_edit() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_compact(d.path(), &[("hdr", HDR)]);
    let steps = m.history.undo.len();
    m.set_preset(Some("hdr".into()));
    m.set_field(LO, "mips.levels", json!(4));
    m.undo();
    idle(&mut m);
    blocked_with_reason(&m, LO);
    m.set_field(HI, "mips.levels", json!(2));
    idle(&mut m);
    assert!(!m.can_redo());
    pinned_bc1(&m, LO);
    assert_eq!(own(&m, HI, "mips.levels"), Some(json!(2)));
    assert_eq!(m.history.undo.len(), steps + 3, "switch, edit, pin");
}

/// Ruling R-T5b: two switches, Undo back to the first: its pin waits (the second switch is on the Redo stack), and
/// the second switch's Redo restores cs-quality with no `[files]` format on the 8-bit file.
#[test]
fn redo_of_a_second_switch_restores_it_as_it_was() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_compact(d.path(), &[("hdr", HDR)]);
    m.set_preset(Some("hdr".into()));
    m.set_preset(Some("cs-quality".into()));
    idle(&mut m);
    assert_eq!(preset_of(&m).as_deref(), Some("cs-quality"));
    assert_ne!(pair(&m, LO).0, Format::Bc6hUf16, "premise");
    assert_eq!(own(&m, LO, "format"), None, "premise: nothing to pin");
    m.undo();
    idle(&mut m);
    assert_eq!(preset_of(&m).as_deref(), Some("hdr"));
    blocked_with_reason(&m, LO);
    assert!(m.can_redo());
    m.redo();
    idle(&mut m);
    assert_eq!(preset_of(&m).as_deref(), Some("cs-quality"));
    assert_eq!(own(&m, LO, "format"), None, "no override on Redo");
    assert_eq!(own(&m, LO, "color.tag"), None, "no override on Redo");
    assert_ne!(pair(&m, LO).0, Format::Bc6hUf16);
}

/// Ruling R-T5a: before a newly opened folder's first plan lands (no facts), BC6H on a document-typed diffuse is refused
/// whatever target the folder names (CS, vanilla or none), opened after a vanilla project; the guard reads no target.
/// The lock gives the missing-facts reason there.
#[test]
fn no_plan_refuses_bc6h_on_a_typed_diffuse_on_any_target() {
    assert_eq!(
        format_option_lock(
            engine::config::Target::Cs,
            Subtype::Diffuse,
            None,
            None,
            Format::Bc6hUf16
        )
        .as_deref(),
        Some("Tessalith hasn't read this source yet")
    );
    let d = tempfile::tempdir().unwrap();
    for (name, target) in [
        ("cs", "target = \"cs\"\n"),
        ("vanilla", "target = \"vanilla\"\n"),
        ("none", ""),
    ] {
        let mut m = project(
            d.path().join(format!("old-{name}")).as_path(),
            Some("target = \"vanilla\"\n"),
            &[],
        );
        assert_eq!(m.target, engine::config::Target::Vanilla, "premise");
        let root = d.path().join(name).join("textures");
        std::fs::create_dir_all(root.join("a")).unwrap();
        lo_hi(&root.join("a"));
        let toml = format!("{target}[files.\"a/lo.png\"]\nsubtype = \"diffuse\"\n");
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
        m.open_folder(root);
        assert!(m.items.is_empty(), "premise: the first plan has not landed");
        m.set_format(LO, Format::Bc6hUf16, ColorTag::NotApplicable);
        assert_eq!(own(&m, LO, "format"), None, "{name}: refused");
        m.set_field(LO, "format", json!(Format::Bc6hUf16));
        assert_eq!(own(&m, LO, "format"), None, "{name}: a bare BC6H too");
        idle(&mut m);
    }
}

/// Fix round 1 (review finding 2): a Copy whose Texture type makes an 8-bit sky a diffuse judges the copied BC6H by the
/// diffuse rule although the sky allowed it: the format is skipped with the source's reason, not counted as written.
#[test]
fn copy_onto_a_sky_judges_bc6h_on_the_copied_type() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"a/lo.png\"]\nsubtype = \"hdr_sky\"\n";
    let mut m = project(d.path(), Some(toml), &[]);
    assert_eq!(job(&m, LO).profile.subtype, Subtype::HdrSky, "premise");
    m.project
        .as_mut()
        .unwrap()
        .set_file_value(HI, "subtype", &json!("diffuse"));
    m.set_format(HI, Format::Bc6hUf16, ColorTag::NotApplicable);
    idle(&mut m);
    assert_eq!(pair(&m, HI).0, Format::Bc6hUf16, "premise");
    let bc6h = json!([Format::Bc6hUf16, ColorTag::NotApplicable]);
    assert_eq!(
        plan_bulk_edit(&m, &[LO.to_string()], "format", &BulkOp::Set(bc6h)),
        [(LO.to_string(), Change::Write)],
        "premise: the sky takes BC6H"
    );
    m.apply_copy_settings(
        HI,
        &[LO.to_string()],
        &["subtype".to_string(), "format".to_string()],
    );
    idle(&mut m);
    let report = m.bulk.report.clone().unwrap_or_default();
    let lines: Vec<&str> = report.lines().collect();
    assert!(
        lines.contains(
            &format!("Format: written to 0 of 1; locked on 1 of 1: {EIGHT_BIT}").as_str()
        ),
        "{report}"
    );
    assert!(
        lines.contains(&"Texture type: written to 1 of 1"),
        "{report}"
    );
    assert_eq!(job(&m, LO).profile.subtype, Subtype::Diffuse);
    assert_eq!(own(&m, LO, "format"), None);
}

/// Fix round 1 (review finding 3): the pin writes the format and tag only; the rest of the texture's `[files]` entry (an
/// inactive BC7 weighting here) stays.
#[test]
fn a_pin_keeps_the_rest_of_the_entry() {
    let d = tempfile::tempdir().unwrap();
    let toml = "preset = \"cs-compact\"\n[files.\"a/lo.png\"]\nencoder.bc7_weights = \"alpha2\"\n";
    let mut m = project(d.path(), Some(toml), &[("hdr", HDR)]);
    assert_eq!(pair(&m, LO), (Format::Bc1, ColorTag::Unorm), "premise");
    assert_eq!(
        own(&m, LO, "encoder.bc7_weights"),
        Some(json!("alpha2")),
        "premise"
    );
    m.set_preset(Some("hdr".into()));
    idle(&mut m);
    pinned_bc1(&m, LO);
    assert_eq!(own(&m, LO, "encoder.bc7_weights"), Some(json!("alpha2")));
}

/// Fix round 1 (review finding 4): a texture whose document names a colour type but has no plan yet (so no facts) is
/// refused BC6H by the write guard (P5); BC7 and other fields still write.
#[test]
fn the_write_guard_refuses_bc6h_on_a_known_diffuse_before_its_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), None, &[]);
    m.project
        .as_mut()
        .unwrap()
        .set_file_value(HI, "subtype", &json!("diffuse"));
    let (f, t) = pair(&m, HI);
    assert_ne!(f, Format::Bc6hUf16, "premise");
    let n = m.items.iter().position(|i| i.key == HI).unwrap();
    m.items[n].job = None;
    m.items[n].source = None;
    m.items[n].analysis = None;
    m.set_format(HI, Format::Bc6hUf16, ColorTag::NotApplicable);
    assert_eq!(own(&m, HI, "format"), None, "P5: no facts yet");
    m.set_field(HI, "mips.levels", json!(4));
    assert_eq!(own(&m, HI, "mips.levels"), Some(json!(4)), "control");
    m.set_format(HI, f, t);
    assert_eq!(
        own(&m, HI, "format"),
        Some(json!(f)),
        "control: an allowed pair"
    );
    idle(&mut m);
}

/// Fix round 1 (review finding 4): a bare BC6H bulk edit pairs with each texture's own tag before the check, so the
/// 8-bit diffuse on RGBA16F (tag n/a) is skipped with the source's reason, not counted as written and then refused.
#[test]
fn a_bare_bulk_bc6h_is_judged_with_the_current_tag() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), None, &[]);
    m.set_format(LO, Format::Rgba16f, ColorTag::NotApplicable);
    idle(&mut m);
    assert_eq!(
        pair(&m, LO),
        (Format::Rgba16f, ColorTag::NotApplicable),
        "premise"
    );
    m.apply_bulk_edit(
        &[LO.to_string()],
        "format",
        BulkOp::Set(json!(Format::Bc6hUf16)),
    );
    idle(&mut m);
    assert_eq!(
        m.bulk.report.as_deref(),
        Some(format!("Format: written to 0 of 1; locked on 1 of 1: {EIGHT_BIT}").as_str())
    );
    assert_eq!(own(&m, LO, "format"), Some(json!(Format::Rgba16f)));
}

/// Note NS11 (review I1): a bulk bare Format pick that changes a 16-bit diffuse's format pins its tag as a single pick
/// does, so the override survives a preset switch whose rule supplies another tag, and a save and reopen.
#[test]
fn a_bulk_bare_pick_pins_its_tag_across_a_preset_switch() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), Some("preset = \"cs-quality\"\n"), &[]);
    let keys = [HI.to_string()];
    let rows = sdc_gui::model::bulk::bulk_fields(&m, &keys);
    let row = rows.iter().find(|r| r.field == "format").unwrap();
    let (_, bc3, _) = row.option_reach.iter().find(|o| o.0 == "BC3").unwrap();
    m.apply_bulk_edit(&keys, "format", BulkOp::Set(bc3.clone()));
    idle(&mut m);
    assert_eq!(own(&m, HI, "format"), Some(json!("bc3")));
    assert_eq!(own(&m, HI, "color.tag"), Some(json!("unorm")));
    m.set_preset(Some("cs-max".into()));
    idle(&mut m);
    assert_eq!(own(&m, HI, "format"), Some(json!("bc3")));
    assert_eq!(own(&m, HI, "color.tag"), Some(json!("unorm")));
    // An opaque BC3 request is stored as BC1 (the marked storage).
    assert!(job(&m, HI).profile.stores_bc3_colour_as_bc1());
    m.save().unwrap();
    let again = reopen(d.path(), session());
    assert!(job(&again, HI).profile.stores_bc3_colour_as_bc1());
    assert_eq!(own(&again, HI, "format"), Some(json!("bc3")));
}
