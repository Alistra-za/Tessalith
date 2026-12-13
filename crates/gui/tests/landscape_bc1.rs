//! Note NR5: a landscape diffuse may be BC1 when its alpha is removed or its source has none. The format list offers
//! BC1, and `fields::landscape_bc1_lock` greys it on the pickers while the alpha would be lost.
mod support;
use engine::codes::Code;
use engine::config::{AlphaPolicy, ColorTag, Format, Subtype, Target};
use engine::presets::AlphaContent;
use sdc_gui::model::fields::{landscape_bc1_lock, LANDSCAPE_BC1_LOCK};
use sdc_gui::model::{format_rule, AppModel};
use sdc_gui::settings::GuiSettings;
use std::time::Duration;
use support::*;

const SPECK: &str = "a/speck.png";

/// One `a/speck.png`: alpha 255 but for one texel, which the analysis still classes `Constant255` (near-opaque), and
/// which FM39 does not call empty. The file is a landscape diffuse asking for BC1 with the default `data` alpha.
fn speckled_project(dir: &std::path::Path) -> AppModel {
    let root = dir.join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgba([
            x as u8 * 4,
            y as u8 * 4,
            70,
            if (x, y) == (7, 9) { 200 } else { 255 },
        ])
    })
    .save(root.join(SPECK))
    .unwrap();
    std::fs::write(
        root.join("sdc.toml"),
        "[files.\"a/speck.png\"]\nsubtype = \"landscape_diffuse\"\nformat = \"bc1\"\n",
    )
    .unwrap();
    let mut m = AppModel::new(
        GuiSettings {
            export_folder: Some(dir.join("export")),
            ..GuiSettings::default()
        },
        None,
        session(),
    );
    m.open_folder(root);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m
}

#[test]
fn landscape_bc1_is_offered_and_locked_by_alpha() {
    for target in [Target::Vanilla, Target::Cs] {
        let list = format_rule::allowed(Subtype::LandscapeDiffuse, target);
        assert!(list.contains(&(Format::Bc1, ColorTag::Unorm)), "{target:?}");
    }

    let dir = tempfile::tempdir().unwrap();
    let m = speckled_project(dir.path());
    let item = m.item(SPECK).unwrap();
    let job = item.job.as_ref().expect("planned");
    let alpha = item.analysis.as_ref().map(|a| a.alpha);
    assert_eq!(alpha, Some(AlphaContent::Constant255), "premise");
    let mut p = job.profile.clone();
    assert_eq!(p.subtype, Subtype::LandscapeDiffuse);
    assert_eq!(p.alpha.policy, AlphaPolicy::Data, "premise");

    let lock = |p: &_, a| landscape_bc1_lock(p, a, Format::Bc1);
    assert_eq!(
        lock(&p, Some(AlphaContent::Varying)),
        Some(LANDSCAPE_BC1_LOCK)
    );
    assert_eq!(lock(&p, None), Some(LANDSCAPE_BC1_LOCK));
    assert_eq!(lock(&p, Some(AlphaContent::None)), None);
    // A speckled alpha is not empty: the lock and validation both refuse BC1.
    assert_eq!(lock(&p, alpha), Some(LANDSCAPE_BC1_LOCK));
    assert!(
        job.warnings.iter().any(|w| w.code == Code::FmtLandscapeBc1),
        "{:?}",
        job.warnings
    );
    assert_eq!(landscape_bc1_lock(&p, None, Format::Bc7), None);
    p.alpha.policy = AlphaPolicy::Remove;
    assert_eq!(lock(&p, Some(AlphaContent::Varying)), None);
    assert_eq!(lock(&p, None), None);
    p.subtype = Subtype::Diffuse;
    p.alpha.policy = AlphaPolicy::Data;
    assert_eq!(lock(&p, None), None);
}
