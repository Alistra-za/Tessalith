//! Note NR5: a landscape diffuse may be BC1 when its alpha is removed or its source has none. The format list offers
//! BC1, and `fields::landscape_bc1_lock` greys it on the pickers while the alpha would be lost.
use crate::support;
use engine::codes::Code;
use engine::config::{AlphaPolicy, ColorTag, Format, Subtype, Target};
use engine::presets::AlphaContent;
use sdc_gui::model::fields::{
    landscape_bc1_lock, LANDSCAPE_BC1_LOCK, LANDSCAPE_BC1_SWIZZLE_LOCK, NO_SOURCE_FACTS,
};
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
    assert_eq!(job.profile.subtype, Subtype::LandscapeDiffuse);
    assert_eq!(job.profile.alpha.policy, AlphaPolicy::Data, "premise");

    let mut job = job.clone();
    let speck = item.analysis.as_deref().unwrap().clone();
    let with = |alpha, eq255: u64| {
        let mut a = speck.clone();
        a.alpha = alpha;
        a.alpha_hist.eq255 = eq255;
        a
    };
    let varying = with(AlphaContent::Varying, 0);
    let none = with(AlphaContent::None, 0);
    let lock = |j: &_, a: Option<&_>| landscape_bc1_lock(j, a, Format::Bc1);
    assert_eq!(lock(&job, Some(&varying)), Some(LANDSCAPE_BC1_LOCK));
    // The hover names the cause: an unread source, a swizzled alpha, and Cutout or Blend over any alpha.
    assert_eq!(lock(&job, None), Some(NO_SOURCE_FACTS));
    assert_eq!(lock(&job, Some(&none)), None);
    let mut swizzled = job.clone();
    swizzled.profile.channels.swizzle = Some("rgbr".into());
    assert_eq!(
        lock(&swizzled, Some(&varying)),
        Some(LANDSCAPE_BC1_SWIZZLE_LOCK)
    );
    for policy in [AlphaPolicy::Cutout, AlphaPolicy::Blend] {
        let mut j = job.clone();
        j.profile.alpha.policy = policy;
        assert_eq!(
            lock(&j, Some(&none)),
            Some(LANDSCAPE_BC1_LOCK),
            "{policy:?}"
        );
        assert_eq!(
            lock(&j, None),
            Some(LANDSCAPE_BC1_LOCK),
            "{policy:?} unread"
        );
    }
    // A speckled alpha is not empty: the lock and validation both refuse BC1.
    assert_eq!(
        lock(&job, item.analysis.as_deref()),
        Some(LANDSCAPE_BC1_LOCK)
    );
    assert!(
        job.warnings.iter().any(|w| w.code == Code::FmtLandscapeBc1),
        "{:?}",
        job.warnings
    );
    assert_eq!(landscape_bc1_lock(&job, None, Format::Bc7), None);
    job.profile.alpha.policy = AlphaPolicy::Remove;
    assert_eq!(lock(&job, Some(&varying)), None);
    assert_eq!(lock(&job, None), None);
    job.profile.subtype = Subtype::Diffuse;
    job.profile.alpha.policy = AlphaPolicy::Data;
    assert_eq!(lock(&job, None), None);
}

/// Note NR5: the lock and the engine agree. Every file asks for BC1 on a landscape diffuse; the engine's plan
/// raises FMT-LANDSCAPE-BC1 on exactly the files whose lock is on, over the alpha policy, the source's alpha, the
/// swizzle (also one that writes a red of 255), and a helper beside an alpha-less source (which never lands on a
/// landscape diffuse). A source not read yet stays locked unless the alpha is removed.
#[test]
fn the_landscape_bc1_lock_agrees_with_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let policies = ["remove", "data", "cutout", "blend"];
    let mut toml = String::new();
    let mut cases = Vec::new();
    let table = |name: &str, policy: &str, extra: &str| {
        format!("[files.\"{name}\"]\nformat = \"bc1\"\nalpha.policy = \"{policy}\"\n{extra}\n")
    };
    let landscape = "subtype = \"landscape_diffuse\"\n";
    for policy in policies {
        // None, 255 everywhere, varying; the red channel ramps, so `rgbr` writes a varying alpha.
        for (a, alpha) in [None, Some(false), Some(true)].into_iter().enumerate() {
            for swizzle in [None, Some("rgb1"), Some("rgbr")] {
                let name = format!("c{}.png", cases.len());
                let px = |x: u32, y: u32| [x as u8 * 4, y as u8 * 4, 70];
                match alpha {
                    None => image::ImageBuffer::from_fn(64, 64, |x, y| image::Rgb(px(x, y)))
                        .save(root.join(&name)),
                    Some(vary) => image::ImageBuffer::from_fn(64, 64, |x, y| {
                        let [r, g, b] = px(x, y);
                        image::Rgba([r, g, b, if vary { x as u8 * 4 } else { 255 }])
                    })
                    .save(root.join(&name)),
                }
                .unwrap();
                let sw = swizzle.map_or(String::new(), |s| format!("channels.swizzle = \"{s}\"\n"));
                toml.push_str(&table(&name, policy, &format!("{landscape}{sw}")));
                cases.push((name, format!("{policy} alpha#{a} {swizzle:?}"), policy));
            }
        }
        // A helper fills the alpha of an alpha-less source: all white, or varying.
        for white in [true, false] {
            let name = format!("c{}.png", cases.len());
            let set = name.trim_end_matches(".png");
            image::ImageBuffer::from_fn(64, 64, |x, y| image::Rgb([x as u8 * 4, y as u8 * 4, 70]))
                .save(root.join(&name))
                .unwrap();
            image::ImageBuffer::from_fn(64, 64, |x, _| {
                image::Luma([if white { 255 } else { x as u8 * 4 }])
            })
            .save(root.join(format!("{set}_opacity.png")))
            .unwrap();
            toml.push_str(&table(&name, policy, landscape));
            let helper = format!(
                "[files.\"{set}_opacity.png\"]\nhelper.role = \"opacity\"\nhelper.fills = [\"diffuse.a\"]\n\n"
            );
            toml.push_str(&helper);
            cases.push((name, format!("{policy} helper white={white}"), policy));
        }
        // `rgbr` over a red channel of 255 everywhere writes an alpha of 255, which the analysis of the source cannot say.
        let name = format!("c{}.png", cases.len());
        image::ImageBuffer::from_fn(64, 64, |x, y| image::Rgb([255u8, y as u8 * 4, x as u8 * 4]))
            .save(root.join(&name))
            .unwrap();
        let rgbr = format!("{landscape}channels.swizzle = \"rgbr\"\n");
        toml.push_str(&table(&name, policy, &rgbr));
        cases.push((name, format!("{policy} red 255 rgbr"), policy));
    }
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    let mut m = AppModel::new(
        GuiSettings {
            export_folder: Some(root.join("export")),
            ..GuiSettings::default()
        },
        None,
        session(),
    );
    m.accept = engine::policy::AcceptSuggestions::High;
    m.open_folder(root.to_path_buf());
    assert!(m.wait_idle(Duration::from_secs(120)));
    let (mut offered, mut locked, mut apart) = (0, 0, Vec::new());
    for (name, at, policy) in &cases {
        let item = m.item(name).unwrap_or_else(|| panic!("{at}: no item"));
        let job = item.job.as_ref().unwrap_or_else(|| panic!("{at}: no job"));
        assert_eq!(job.profile.subtype, Subtype::LandscapeDiffuse, "{at}");
        // A helper fills the alpha of a diffuse, albedo or skin albedo only (`helper::plan::accepts`), never of a
        // landscape diffuse, so a fill on this job cannot occur and `alpha_from_elsewhere` is not reached through it.
        assert!(job.fill.is_none(), "{at}: a helper landed");
        let raised = job.warnings.iter().any(|w| w.code == Code::FmtLandscapeBc1);
        let lock = landscape_bc1_lock(job, item.analysis.as_deref(), Format::Bc1);
        if lock.is_none() == raised {
            apart.push(format!("{at}: lock {lock:?}, engine raised {raised}"));
        }
        if at == "data red 255 rgbr" {
            // Pins the one difference (Note NZ2, intended): the own picker holds back a swizzled lane through
            // `alpha_is_gone`, though the lock is open and the engine takes BC1.
            let mut j = job.clone();
            j.profile.format = Format::Bc7;
            let all = sdc_gui::model::fields::texture_encodings(
                Target::Cs,
                &j,
                item.analysis.as_deref(),
                item.source.as_ref(),
                false,
            );
            assert!(lock.is_none() && !raised, "premise");
            assert!(!all.iter().any(|((f, _), _)| *f == Format::Bc1), "{all:?}");
        }
        let unread = landscape_bc1_lock(job, None, Format::Bc1);
        assert_eq!(unread.is_none(), *policy == "remove", "{at}: unread");
        if raised {
            locked += 1
        } else {
            offered += 1
        }
    }
    assert!(apart.is_empty(), "{apart:#?}");
    assert!(offered > 10 && locked > 10, "{offered} {locked}");
}
