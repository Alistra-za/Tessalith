//! Note FC13 (CL1/CL2): a sub-type a `[files]` entry gives a file with no suffix picks its analysis hints, so the file
//! is measured again for its new type.
use crate::support;
use engine::config::Subtype;
use sdc_gui::model::Answer;
use std::time::Duration;
use support::*;

#[test]
fn a_files_subtype_on_a_suffixless_file_measures_it_again() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let odd = m
        .items
        .iter()
        .find(|i| i.name == "odd.png")
        .unwrap()
        .key
        .clone();
    let curl = |m: &sdc_gui::model::AppModel| {
        m.item(&odd)
            .and_then(|i| i.analysis.as_ref())
            .and_then(|a| a.checks.as_ref())
            .map(|c| c.curl.is_some())
    };
    assert_eq!(curl(&m), Some(false), "a plain file: no curl measured");
    m.decide(&odd, Answer::Subtype(Subtype::Normal));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(curl(&m), Some(true), "typed as a normal: measured again");
    m.decide(&odd, Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(curl(&m), Some(false), "and back");
}

/// So does the image a helper filled the alpha of: the statistics shown for the file are the filled image's.
#[test]
fn a_typed_normal_with_a_filled_alpha_is_measured_as_a_normal() {
    let d = tempfile::tempdir().unwrap();
    let folder = d.path().join("textures/a");
    std::fs::create_dir_all(&folder).unwrap();
    image::RgbImage::from_fn(16, 16, |x, y| {
        image::Rgb([120 + x as u8, 120 + y as u8, 250])
    })
    .save(folder.join("odd.png"))
    .unwrap();
    image::GrayImage::from_fn(16, 16, |x, _| image::Luma([x as u8 * 9]))
        .save(folder.join("odd_specular.png"))
        .unwrap();
    let mut m = sdc_gui::model::AppModel::new(Default::default(), None, session());
    m.open_folder(d.path().join("textures"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let odd = m.items.iter().find(|i| i.name == "odd.png");
    let odd = odd.unwrap().key.clone();
    m.decide(&odd, Answer::Subtype(Subtype::Normal));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let item = m.item(&odd).unwrap();
    assert!(item.job.as_ref().unwrap().fill.is_some(), "premise");
    let checks = item.analysis.as_ref().unwrap().checks.as_ref().unwrap();
    assert!(checks.curl.is_some(), "the green check has its numbers");
}
