use crate::support;
use engine::codes::Code;
use engine::config::{AlphaPolicy, GreenConvention, Subtype, Target};
use sdc_gui::model::items::*;
use sdc_gui::model::*;
use std::time::Duration;
use support::*;

fn status(m: &AppModel, key: &str) -> ItemStatus {
    m.item(key)
        .unwrap_or_else(|| panic!("no item {key}"))
        .status
        .clone()
}

#[test]
fn opening_a_folder_lists_items_sets_and_decisions() {
    let d = tempfile::tempdir().unwrap();
    let m = opened(d.path());
    let keys: Vec<&str> = m.items.iter().map(|i| i.key.as_str()).collect();
    for k in [
        "landscape/rock01.png",
        "landscape/leaf.png",
        "landscape/rock01_normal.png",
        "landscape/odd.png",
        "landscape/rock01_rmaos",
        "landscape/rock01_roughness.png",
        "landscape/rock01_ao.png",
    ] {
        assert!(keys.contains(&k), "missing {k} in {keys:?}");
    }
    assert!(
        matches!(status(&m, "landscape/rock01_roughness.png"), ItemStatus::PackedInto(j) if j == "landscape/rock01_rmaos.dds")
    );
    let leaf = m.item("landscape/leaf.png").unwrap();
    assert!(leaf
        .decisions
        .iter()
        .any(|d| matches!(d, Decision::Subtype { .. })));
    let n = m.item("landscape/rock01_normal.png").unwrap();
    // Note AW: only the sub-type is asked; the unstated green convention is an Info line.
    assert!(n
        .decisions
        .iter()
        .all(|d| matches!(d, Decision::Subtype { .. })));
    assert!(n
        .job
        .as_ref()
        .unwrap()
        .warnings
        .iter()
        .any(|w| w.code == Code::InGreenUnstated));
    assert!(n.thumb.is_some());
    assert!(m.undecided() >= 3);
    let set = m.sets.iter().find(|s| s.key.ends_with("rock01")).unwrap();
    assert!(set
        .recipes
        .iter()
        .any(|r| r.output.ends_with("rock01_rmaos.dds")));
    assert_eq!(m.target, Target::Cs);
}

/// Every way `PlanView::build` makes an item, each with the fields it leaves at their inert value.
#[test]
fn items_of_every_kind_keep_their_inert_fields() {
    use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let r = root.join("landscape");
    let desc = DdsDesc {
        width: 4,
        height: 4,
        format: engine::config::Format::Rgba8,
        srgb: false,
        header: ResolvedHeader::Legacy,
    };
    std::fs::write(
        r.join("stored.dds"),
        dds_bytes(&desc, &[[0u8, 0, 255, 255].repeat(16)]).unwrap(),
    )
    .unwrap();
    std::fs::write(r.join("broken.png"), b"not a png").unwrap();
    for (n, v) in [("x_roughness.png", 90u8), ("x_opacity.png", 200)] {
        image::GrayImage::from_fn(64, 64, |x, _| image::Luma([v.wrapping_add(x as u8)]))
            .save(r.join(n))
            .unwrap();
    }
    image::RgbImage::from_fn(64, 64, |x, y| {
        image::Rgb([(x * 4) as u8, (y * 4) as u8, 90])
    })
    .save(r.join("x.png"))
    .unwrap();
    // A pre-packed _rmaos with a flat alpha beside a separate specular: the engine consumes the image as a pack
    // source (Note HC1), and no helper report is made for it.
    image::RgbaImage::from_fn(16, 16, |_, _| image::Rgba([120, 30, 200, 255]))
        .save(r.join("rock_rmaos.png"))
        .unwrap();
    image::GrayImage::from_fn(16, 16, |x, y| image::Luma([(x * 8 + y * 4) as u8]))
        .save(r.join("rock_specular.png"))
        .unwrap();
    for n in ["dup.png", "dup.tga"] {
        image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 4) as u8, 40])
        })
        .save(r.join(n))
        .unwrap();
    }
    let m = opened(d.path());
    let label = |s: &ItemStatus| match s {
        ItemStatus::Failed(_) => "failed",
        ItemStatus::Skipped(_) => "skipped",
        ItemStatus::PackedInto(_) => "packed into",
        ItemStatus::Ready => "ready",
        ItemStatus::NeedsDecision => "needs decision",
        other => panic!("{other:?}"),
    };
    // (key, kind, status, set (its last path part), job key, has a job, stamp, helper report, warnings, decisions)
    #[rustfmt::skip]
    let want = [
        ("landscape/broken.png", ItemKind::Image, "failed", Some("broken"), "landscape/broken.dds", false, false, false, 0, 0),
        ("landscape/dup.png", ItemKind::Image, "skipped", Some("dup"), "landscape/dup.dds", false, false, false, 0, 0),
        ("landscape/dup.tga", ItemKind::Image, "skipped", Some("dup"), "landscape/dup.dds", false, false, false, 0, 0),
        ("landscape/stored.dds", ItemKind::Dds, "skipped", Some("stored"), "landscape/stored.dds", false, true, false, 0, 0),
        ("landscape/rock01_roughness.png", ItemKind::Helper, "packed into", Some("rock01"), "", false, false, true, 0, 0),
        ("landscape/x_opacity.png", ItemKind::Helper, "skipped", Some("x"), "", false, false, true, 1, 0),
        ("landscape/rock_rmaos.png", ItemKind::Image, "packed into", Some("rock"), "", false, false, false, 0, 0),
        ("landscape/rock01_rmaos", ItemKind::Packed, "ready", Some("rock01"), "landscape/rock01_rmaos.dds", true, false, false, 3, 0),
        ("landscape/rock01.png", ItemKind::Image, "needs decision", Some("rock01"), "landscape/rock01.dds", true, false, false, 1, 1),
        ("landscape/rock01_normal.png", ItemKind::Image, "needs decision", Some("rock01"), "landscape/rock01_n.dds", true, false, false, 2, 1),
    ];
    for (key, kind, status, set, job_key, has_job, stamp, helper, warnings, decisions) in want {
        let i = m.item(key).unwrap_or_else(|| panic!("no item {key}"));
        assert_eq!(i.kind, kind, "{key}");
        assert_eq!(label(&i.status), status, "{key}");
        // The key is the set's folder path, which varies with the temp folder; only its last part is exact.
        assert_eq!(
            i.set_key.as_deref().map(|k| k.rsplit('/').next().unwrap()),
            set,
            "{key}"
        );
        assert_eq!(i.job_key, job_key, "{key}");
        assert_eq!(i.job.is_some(), has_job, "{key}");
        assert!(!i.waiting, "{key}");
        assert_eq!(i.stamp.is_some(), stamp, "{key}");
        assert_eq!(i.helper.is_some(), helper, "{key}");
        assert_eq!(i.warnings.len(), warnings, "{key}");
        assert_eq!(i.decisions.len(), decisions, "{key}");
    }
}

#[test]
fn decisions_re_resolve_before_saving_and_save_writes_them() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.decide("landscape/rock01.png", Answer::Subtype(Subtype::Diffuse));
    m.decide("landscape/odd.png", Answer::Subtype(Subtype::Diffuse));
    m.decide("landscape/odd.png", Answer::Acknowledge(Code::DimSmall));
    m.decide("landscape/leaf.png", Answer::Subtype(Subtype::Diffuse));
    m.decide("landscape/leaf.png", Answer::Alpha(AlphaPolicy::Cutout));
    m.decide(
        "landscape/rock01_normal.png",
        Answer::Subtype(Subtype::Normal),
    );
    m.decide(
        "landscape/rock01_normal.png",
        Answer::Green(GreenConvention::Directx),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    for k in [
        "landscape/rock01.png",
        "landscape/odd.png",
        "landscape/leaf.png",
        "landscape/rock01_normal.png",
    ] {
        assert_eq!(status(&m, k), ItemStatus::Ready, "{k}");
    }
    let toml_path = m.root.clone().unwrap().join("sdc.toml");
    assert!(!toml_path.exists(), "nothing is written before a save");
    assert!(m.project.as_ref().unwrap().is_dirty());
    m.save().unwrap();
    let text = std::fs::read_to_string(&toml_path).unwrap();
    assert!(text.contains("landscape/odd.png") && text.contains("DIM-SMALL"));
    assert!(text.contains("green_convention"));
}

/// Note FK (review I4): answers on two textures, the second after the first one's plan landed, both stay in the
/// document and in the plan; no plan or follow-up drops an earlier answer.
#[test]
fn two_quick_answers_on_two_textures_both_stay() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.decide("landscape/leaf.png", Answer::Subtype(Subtype::Diffuse));
    m.decide("landscape/odd.png", Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.decide("landscape/leaf.png", Answer::Alpha(AlphaPolicy::Cutout));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.decide("landscape/odd.png", Answer::Acknowledge(Code::DimSmall));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let doc = m.project.as_ref().unwrap();
    assert_eq!(
        doc.file_value("landscape/leaf.png", "alpha.policy"),
        Some(serde_json::json!("cutout"))
    );
    assert!(doc.allow("landscape/odd.png").contains(&Code::DimSmall));
    for k in ["landscape/leaf.png", "landscape/odd.png"] {
        assert_eq!(status(&m, k), ItemStatus::Ready, "{k}");
    }
}

#[test]
fn filters_search_and_selection_survive_a_replan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.filter.needs_decision = true;
    let shown: Vec<String> = m
        .visible_items()
        .iter()
        .map(|&i| m.items[i].key.clone())
        .collect();
    assert!(shown.contains(&"landscape/leaf.png".to_string()));
    assert!(!shown.contains(&"landscape/rock01_roughness.png".to_string()));
    m.filter.needs_decision = false;
    m.search = "LEAF".into();
    assert_eq!(m.visible_items().len(), 1);
    m.search.clear();
    m.select_item("landscape/leaf.png");
    m.set_field(
        "landscape/leaf.png",
        "alpha.threshold",
        serde_json::json!(90),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.selection, Selection::Item("landscape/leaf.png".into()));
    let job = m.item("landscape/leaf.png").unwrap().job.as_ref().unwrap();
    assert_eq!(job.profile.alpha.threshold, 90);
    assert_eq!(
        job.provenance["alpha.threshold"].to_string(),
        "project_file"
    );
    m.clear_field("landscape/leaf.png", "alpha.threshold");
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_ne!(
        m.item("landscape/leaf.png")
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .alpha
            .threshold,
        90
    );
}

#[test]
fn the_mode_changes_target_and_recipes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_target(Target::Vanilla);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.target, Target::Vanilla);
    assert!(m.item("landscape/rock01_rmaos").is_none());
    // Roughness and AO make no env-mask `_m`; a complex-material set packs the complex `_m` (Note AZ).
    assert!(m.item("landscape/rock01_m").is_none());
    complex_material(&mut m, "landscape/rock01");
    assert!(m.item("landscape/rock01_m").is_some());
}

#[test]
fn an_invalid_sdc_toml_opens_read_only() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    std::fs::write(root.join("sdc.toml"), "target = [\n").unwrap();
    let mut m = sdc_gui::model::AppModel::new(Default::default(), None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root.clone());
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m.banner.as_deref().unwrap().contains("sdc.toml"));
    assert!(m.items.is_empty(), "nothing is planned without sdc.toml");
    m.set_field(
        "landscape/leaf.png",
        "alpha.threshold",
        serde_json::json!(90),
    );
    assert!(!m.project.as_ref().unwrap().is_dirty());
    assert_eq!(
        std::fs::read_to_string(root.join("sdc.toml")).unwrap(),
        "target = [\n"
    );
}

#[test]
fn closing_with_unsaved_edits_asks_first() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    assert!(m.request_close());
    m.set_target(Target::Vanilla);
    assert!(!m.request_close());
    assert_eq!(m.dialog, Some(Dialog::CloseUnsaved));
}

/// Trace-debug #10: the banner's Reload drops unsaved edits and undo; with edits it asks first.
#[test]
fn banner_reload_with_unsaved_edits_asks_first() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_target(Target::Vanilla);
    assert!(m.is_dirty());
    m.request_reload();
    assert_eq!(m.dialog, Some(Dialog::ReloadUnsaved));
    assert!(m.is_dirty(), "nothing dropped before the answer");
    assert!(m.can_undo());
    m.dialog = None; // Cancel
    assert!(m.is_dirty());
    m.request_reload();
    m.reload_documents(); // Discard and reload
    assert!(!m.is_dirty());
    assert_eq!(m.dialog, None);
}

#[test]
fn banner_reload_when_clean_reloads_at_once() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let p = m.root.clone().unwrap().join("sdc.toml");
    std::fs::write(&p, "target = \"vanilla\"\n").unwrap();
    m.request_reload();
    assert_eq!(m.dialog, None);
    assert_eq!(m.project.as_ref().unwrap().text(), "target = \"vanilla\"\n");
}

#[test]
fn an_external_edit_is_not_overwritten_silently() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_target(Target::Vanilla);
    let p = m.root.clone().unwrap().join("sdc.toml");
    std::fs::write(&p, "# written by hand meanwhile\n").unwrap();
    assert!(m.save().is_err());
    assert_eq!(m.dialog, Some(Dialog::ExternalChange(DocKind::SdcToml)));
    m.resolve_external_change(DocKind::SdcToml, false);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "# written by hand meanwhile\n"
    );
    assert_eq!(m.target, Target::Cs);
}

/// Audit 2026-10-14 finding 3: with no unsaved edits, a hand edit of `sdc.toml` is taken, never offered "Overwrite".
#[test]
fn a_hand_edit_of_a_clean_project_is_reloaded_and_never_overwritten() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let p = m.root.clone().unwrap().join("sdc.toml");
    std::fs::write(&p, "target = \"vanilla\"\n").unwrap();
    assert!(m.save().is_ok());
    assert_eq!(m.dialog, None);
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "target = \"vanilla\"\n"
    );
    assert_eq!(m.check_sources(), 1);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.target, Target::Vanilla);
    assert!(!m.project.as_ref().unwrap().is_dirty());
    assert_eq!(m.check_sources(), 0);
}

#[test]
fn a_normal_helper_edit_marks_the_baking_member_changed() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let pbr = root.join("pbr");
    let helper = pbr.join("iron_opacity.png");
    colour(&helper, 90);
    colour(&pbr.join("iron_rmaos.png"), 120);
    image::RgbImage::from_pixel(16, 16, image::Rgb([128, 128, 255]))
        .save(pbr.join("iron_n.png"))
        .unwrap();
    std::fs::write(
        root.join("sdc.toml"),
        "[files.\"pbr/iron_n.png\"]\nsubtype = \"normal\"\n\
         [files.\"pbr/iron_rmaos.png\"]\nsubtype = \"rmaos\"\n\
         [files.\"pbr/iron_opacity.png\"]\nhelper.fills = [\"n.a\"]\n",
    )
    .unwrap();
    let mut m = opened_as_the_app(root, d.path().join("export"));
    let member = "pbr/iron_rmaos.png";
    let job = m.item(member).unwrap().job.as_ref().unwrap();
    let fill = job.bake.as_ref().unwrap().fill.as_ref().unwrap();
    assert_eq!(fill.source.path, helper);
    assert_eq!(m.check_sources(), 0);
    flat_png(&pbr, "iron_opacity.png", [75, 60, 40]);
    let changed = m.check_sources();
    assert!(m.item("pbr/iron_n.png").unwrap().changed_on_disk);
    assert!(m.item(member).unwrap().changed_on_disk, "{changed} changed");
    assert_eq!(changed, 3);
}

#[test]
fn sets_list_their_members_and_unmatched_file_keys_are_reported() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let set = m.sets.iter().find(|s| s.key.ends_with("rock01")).unwrap();
    assert!(set.pbr);
    for k in [
        "landscape/rock01.png",
        "landscape/rock01_rmaos",
        "landscape/rock01_ao.png",
    ] {
        assert!(
            set.members.iter().any(|x| x == k),
            "{k} missing from {:?}",
            set.members
        );
    }
    assert!(m.unmatched_keys.is_empty());
    m.set_field(
        "landscape/gone.png",
        "alpha.threshold",
        serde_json::json!(10),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.unmatched_keys, vec!["landscape/gone.png".to_string()]);
}

#[test]
fn opening_another_folder_with_unsaved_edits_asks_first() {
    let d = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let other_root = mod_folder(other.path());
    let mut m = opened(d.path());
    let first = m.root.clone();
    // Clean: opens straight away.
    assert!(m.request_open(other_root.clone()));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.root, Some(other_root.clone()));

    let mut m = opened(d.path());
    m.set_target(Target::Vanilla);
    assert!(!m.request_open(other_root.clone()));
    assert_eq!(m.dialog, Some(Dialog::OpenUnsaved(other_root.clone())));
    assert_eq!(m.root, first);
    assert!(m.is_dirty());

    m.resolve_open_unsaved(other_root.clone(), false);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.root, Some(other_root));
    assert!(m.dialog.is_none());
    assert!(!m.is_dirty());
}

#[test]
fn saving_before_opening_writes_the_edit_first() {
    let d = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let other_root = mod_folder(other.path());
    let mut m = opened(d.path());
    m.set_target(Target::Vanilla);
    let toml = m.root.clone().unwrap().join("sdc.toml");
    assert!(!m.request_open(other_root.clone()));
    m.resolve_open_unsaved(other_root.clone(), true);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.root, Some(other_root));
    assert!(std::fs::read_to_string(toml).unwrap().contains("vanilla"));
}

#[test]
fn the_has_warnings_filter_ignores_info_like_the_badge() {
    use engine::codes::{Code, Warning};
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    for i in m.items.iter_mut() {
        i.warnings = vec![];
    }
    m.items[0].warnings = vec![Warning::new(Code::DimResized, "dropped")];
    m.items[1].warnings = vec![Warning::new(Code::LossReencode, "re-encoded")];
    m.invalidate_views();
    m.filter.warnings = true;
    assert_eq!(m.visible_items(), vec![1]);
}

/// Note FM29: an NPOT texture with mips is resized to its power of two and asks nothing; without mips it keeps its
/// size and DIM-NPOT is a warning, so it stays ready either way.
#[test]
fn an_npot_texture_is_resized_and_asks_no_question() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    image::RgbImage::from_pixel(48, 40, image::Rgb([90, 90, 90]))
        .save(d.path().join("textures/landscape/npot.png"))
        .unwrap();
    m.replan();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let k = "landscape/npot.png";
    m.decide(k, Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let it = m.item(k).unwrap();
    assert_eq!(it.status, ItemStatus::Ready, "{:?}", it.decisions);
    assert!(
        it.warnings
            .iter()
            .any(|w| w.code == Code::DimResized && w.message == "48x40 → 32x16"),
        "{:?}",
        it.warnings
    );
    m.set_field(k, "mips.levels", serde_json::json!("none"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let it = m.item(k).unwrap();
    assert_eq!(it.status, ItemStatus::Ready, "{:?}", it.decisions);
    assert!(
        it.warnings.iter().any(|w| w.code == Code::DimNpot),
        "{:?}",
        it.warnings
    );
}

/// M6 Track E spec §2, §6: the GUI accepts High suggestions. A PBR set's colour, `_n` and `_rmaos` members decide
/// themselves (no sub-type question; "(auto)" with the reason), and a Medium `_i` still asks.
/// Note FM25: the GUI sets no thread count and no memory budget, so the engine's defaults apply (jobs 0 is rayon's
/// one thread per core, mem_budget 0 is half of the RAM: pi::thread_pool, pi::budget_limit).
#[test]
fn the_request_leaves_jobs_and_the_memory_budget_at_the_engines_defaults() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("textures")).unwrap();
    let m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    let req = m.request().unwrap();
    let default =
        engine::api::BatchRequest::new(vec![], d.path().to_path_buf(), engine::config::Target::Cs);
    assert_eq!((req.jobs, req.mem_budget), (0, 0));
    assert_eq!(
        (req.jobs, req.mem_budget),
        (default.jobs, default.mem_budget)
    );
}

#[test]
fn the_gui_accepts_high_suggestions_and_still_asks_for_medium_ones() {
    use engine::policy::{AcceptSuggestions, Provenance};
    use sdc_gui::model::fields::auto_subtype_reason;
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures/a");
    std::fs::create_dir_all(&t).unwrap();
    for (name, px) in [
        ("iron.png", [120u8, 90, 60]),
        ("iron_n.png", [128, 128, 255]),
        ("iron_rmaos.png", [128, 0, 255]),
        ("wall_i.png", [90, 90, 90]),
    ] {
        image::ImageBuffer::from_fn(16, 16, |_, _| image::Rgb(px))
            .save(t.join(name))
            .unwrap();
    }
    let m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    assert_eq!(m.request().unwrap().accept, AcceptSuggestions::High);
    let asks_subtype = |key: &str| {
        m.item(key)
            .unwrap()
            .decisions
            .iter()
            .any(|x| matches!(x, Decision::Subtype { .. }))
    };
    // Note FC1 (R1): the accepted types are then recorded in `sdc.toml`, so they plan as the project's.
    for (key, want) in [
        ("a/iron.png", Subtype::PbrAlbedo),
        ("a/iron_n.png", Subtype::PbrNormal),
        ("a/iron_rmaos.png", Subtype::Rmaos),
    ] {
        let job = m.item(key).unwrap().job.clone().unwrap();
        assert_eq!(
            (job.profile.subtype, job.provenance["subtype"].clone()),
            (want, Provenance::ProjectFile),
            "{key}"
        );
        assert!(!asks_subtype(key), "{key}");
        assert_eq!(auto_subtype_reason(&job), None, "{key}");
    }
    assert!(asks_subtype("a/wall_i.png"));
    let wall = m.item("a/wall_i.png").unwrap().job.clone().unwrap();
    assert_eq!(auto_subtype_reason(&wall), None);
}

/// Spec Review Focus 3: a sub-type the user chose (`sdc.toml` `[files]`) beats the accepted suggestion and is not
/// "(auto)".
#[test]
fn a_users_choice_replaces_the_recorded_suggestion() {
    use sdc_gui::model::fields::auto_subtype_reason;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_as_the_app(mod_folder(d.path()), d.path().join("export"));
    // Note FC1 (R1): the accepted type was recorded on open; the user's choice replaces it.
    let recorded = m
        .project
        .as_ref()
        .unwrap()
        .file_value("landscape/rock01.png", "subtype");
    assert!(recorded.is_some());
    assert_ne!(recorded, Some(serde_json::json!("diffuse")));
    m.decide("landscape/rock01.png", Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let job = m.item("landscape/rock01.png").unwrap().job.clone().unwrap();
    assert_eq!(
        (job.profile.subtype, job.provenance["subtype"].to_string()),
        (Subtype::Diffuse, "project_file".to_string())
    );
    assert_eq!(auto_subtype_reason(&job), None);
}

#[test]
fn a_set_view_carries_its_recipes() {
    let d = tempfile::tempdir().unwrap();
    let m = opened(d.path());
    let set = m.sets.iter().find(|s| s.key.ends_with("rock01")).unwrap();
    let v = sets::set_views(&m)
        .into_iter()
        .find(|v| v.key == set.key)
        .unwrap();
    assert!(!v.recipes.is_empty());
    assert_eq!(v.recipes.len(), set.recipes.len());
}

/// Note ST1: the return to the window looks at the sources on a thread, and an answer from before a plan marks
/// nothing.
#[test]
fn a_look_at_the_sources_from_before_a_plan_marks_nothing() {
    use std::sync::{mpsc::channel, Mutex};
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let source = m.item("g/a.png").unwrap().input.clone();
    let (read, was_read) = channel::<()>();
    let (release, held) = channel::<()>();
    let held = Mutex::new(held);
    let edited = source.clone();
    m.source_looks.set_look(move |p| {
        if p == edited {
            let _ = read.send(());
            let _ = held.lock().unwrap().recv();
        }
    });
    let ctx = eframe::egui::Context::default();
    m.check_sources_on_focus(&ctx);
    was_read.recv().unwrap();
    let mut bytes = std::fs::read(&source).unwrap();
    bytes.push(0);
    std::fs::write(&source, bytes).unwrap();
    m.replan();
    idle(&mut m);
    // One answer only: the look that follows stays held, so its fresh one can't hide a mark from the old one.
    release.send(()).unwrap();
    m.source_looks.settle();
    m.poll();
    assert_eq!(
        m.changed_on_disk_count(),
        0,
        "the plan read the file after the look"
    );
}

#[test]
fn a_focus_look_that_answers_before_the_plan_lands_still_marks_the_change() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    m.hold_plan_results = true;
    m.replan();
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while !m.holds_plan() {
        assert!(std::time::Instant::now() < end, "no plan result");
        m.poll();
        std::thread::yield_now();
    }
    let path = &m.item("g/a.png").unwrap().input;
    let mut bytes = std::fs::read(path).unwrap();
    bytes.push(0);
    std::fs::write(path, bytes).unwrap();
    m.check_sources_on_focus(&eframe::egui::Context::default());
    m.source_looks.settle();
    m.poll();
    m.release_held();
    idle(&mut m);
    m.source_looks.settle();
    m.poll();
    assert_eq!(m.changed_on_disk_count(), 1);
    assert_eq!(m.source_looks.looks, 2);
}

/// Note ST1: a return while the last one's look is out is not lost: another look follows it.
#[test]
fn a_second_return_to_the_window_sees_what_changed_after_the_first_read_it() {
    use std::sync::{mpsc::channel, Mutex};
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let source = m.item("g/a.png").unwrap().input.clone();
    let (read, was_read) = channel::<()>();
    let (release, held) = channel::<()>();
    let held = Mutex::new(held);
    let edited = source.clone();
    m.source_looks.set_look(move |p| {
        if p == edited {
            let _ = read.send(());
            let _ = held.lock().unwrap().recv();
        }
    });
    let ctx = eframe::egui::Context::default();
    m.check_sources_on_focus(&ctx);
    was_read.recv().unwrap();
    let mut bytes = std::fs::read(&source).unwrap();
    bytes.push(0);
    std::fs::write(&source, bytes).unwrap();
    m.check_sources_on_focus(&ctx);
    assert_eq!(m.source_looks.looks, 1, "one look is out");
    drop(release);
    m.source_looks.settle();
    m.poll();
    m.source_looks.settle();
    m.poll();
    assert_eq!(m.changed_on_disk_count(), 1);
}

/// Note ST1: a plan that lands while the second return's look is out can have read a file before the change that look
/// saw, so the look is asked once more.
#[test]
fn a_plan_landing_under_a_repeated_look_does_not_swallow_the_return() {
    use std::sync::{mpsc::channel, Mutex};
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let source = m.item("g/a.png").unwrap().input.clone();
    let (read, was_read) = channel::<()>();
    let (release, held) = channel::<()>();
    let held = Mutex::new(held);
    let edited = source.clone();
    m.source_looks.set_look(move |p| {
        if p == edited {
            let _ = read.send(());
            let _ = held.lock().unwrap().recv();
        }
    });
    let ctx = eframe::egui::Context::default();
    m.check_sources_on_focus(&ctx);
    was_read.recv().unwrap();
    m.hold_plan_results = true;
    m.replan();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !m.holds_plan() {
        assert!(std::time::Instant::now() < end, "no plan result");
        m.poll();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let mut bytes = std::fs::read(&source).unwrap();
    bytes.push(0);
    std::fs::write(&source, bytes).unwrap();
    m.check_sources_on_focus(&ctx);
    release.send(()).unwrap();
    m.source_looks.settle();
    m.poll();
    was_read.recv().unwrap();
    m.release_held();
    idle(&mut m);
    drop(release);
    for _ in 0..2 {
        m.source_looks.settle();
        m.poll();
    }
    assert_eq!(m.changed_on_disk_count(), 1);
}
