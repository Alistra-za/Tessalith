use sdc_gui::model::panel_groups::{self, PanelGroup};
use sdc_gui::settings::*;

#[test]
fn defaults_follow_the_spec() {
    let s = GuiSettings::default();
    assert!(!s.live_encode, "preview encoding is off by default");
}

/// Note LG: a pin. Validate exported DDS is off on a fresh install and in a gui.toml without the key, and is saved.
#[test]
fn validate_exports_defaults_off_and_round_trips() {
    assert!(!GuiSettings::default().validate_exports);
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("gui.toml");
    std::fs::write(&p, "live_encode = true\n").unwrap();
    let (s, err) = GuiSettings::load(&p);
    assert_eq!(err, None);
    assert!(s.live_encode && !s.validate_exports);
    let s = GuiSettings {
        validate_exports: true,
        ..s
    };
    s.save(&p).unwrap();
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(text.contains("validate_exports = true"), "{text}");
    assert!(GuiSettings::load(&p).0.validate_exports);
}

#[test]
fn settings_round_trip_and_bad_files_fall_back_to_defaults() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    let (s, err) = GuiSettings::load(&p);
    assert_eq!((s, err), (GuiSettings::default(), None));
    let mut s = GuiSettings {
        live_encode: true,
        ..GuiSettings::default()
    };
    s.push_recent("C:/a".into());
    s.push_recent("C:/b".into());
    s.push_recent("C:/a".into());
    assert_eq!(
        s.recent,
        vec![std::path::PathBuf::from("C:/a"), "C:/b".into()]
    );
    s.save(&p).unwrap();
    assert_eq!(GuiSettings::load(&p).0, s);
    std::fs::write(&p, "live_encode = \"big\"").unwrap();
    let (s, err) = GuiSettings::load(&p);
    assert_eq!(s, GuiSettings::default());
    assert!(err.is_some());
}

/// Note HV2: the analysis cache limit is 500 MB until one is set, and an unset limit is not written to the file.
#[test]
fn the_analysis_cache_limit_is_500_mb_until_set() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("gui.toml");
    let mut s = GuiSettings::default();
    assert_eq!(s.analysis_cache_bytes(), 500 * 1024 * 1024);
    s.save(&p).unwrap();
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(!text.contains("analysis_cache_mb"), "{text}");
    s.analysis_cache_mb = Some(800);
    s.save(&p).unwrap();
    let back = GuiSettings::load(&p).0;
    assert_eq!(back.analysis_cache_mb, Some(800));
    assert_eq!(back.analysis_cache_bytes(), 800 * 1024 * 1024);
    // The largest value the file can hold does not overflow.
    s.analysis_cache_mb = Some(u32::MAX);
    assert_eq!(s.analysis_cache_bytes(), u64::from(u32::MAX) << 20);
}

#[test]
fn recent_keeps_ten() {
    let mut s = GuiSettings::default();
    for i in 0..12 {
        s.push_recent(format!("C:/f{i}").into());
    }
    assert_eq!(s.recent.len(), 10);
    assert_eq!(s.recent[0], std::path::PathBuf::from("C:/f11"));
}

/// 2.0 dropped these settings (Note FM25). A 1.x gui.toml that still has their keys loads, the settings that remain
/// keep their values, and the next save leaves the keys out.
#[test]
fn a_1x_gui_toml_still_loads() {
    let removed = [
        "jobs = 6",
        "mem_budget_mb = 2048",
        "bc1_decoder = \"nvidia\"",
        "nvtt_path = \"C:/nvtt/nvtt_export.exe\"",
        "reduce_motion = true",
        "allow_16k_preview = true",
        "preview_max = 16384",
    ];
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("gui.toml");
    std::fs::write(
        &p,
        format!(
            // Final review (GUI M9): the removed `[layout]` keys too.
            "{}\nrecent = [\"C:/mods/a\"]\nlive_encode = true\n[layout]\nmeshes_view = true\nfilter_encoder = \"nvtt\"\npreview_layout = \"split\"\n",
            removed.join("\n")
        ),
    )
    .unwrap();
    let (s, err) = GuiSettings::load(&p);
    assert_eq!(err, None);
    assert_eq!(s.recent, [std::path::PathBuf::from("C:/mods/a")]);
    assert!(s.live_encode);
    assert!(s.layout.meshes_view, "the rest of [layout] still loads");
    s.save(&p).unwrap();
    let saved = std::fs::read_to_string(&p).unwrap();
    for line in removed
        .into_iter()
        .chain(["filter_encoder =", "preview_layout ="])
    {
        let key = line.split(' ').next().unwrap();
        let kept = saved.lines().any(|l| l.starts_with(key));
        assert!(!kept, "{key} is dropped on save: {saved}");
    }
    assert_eq!(GuiSettings::load(&p), (s, None));
}

#[test]
fn saving_is_atomic_and_keeps_an_unreadable_file_as_gui_toml_bad() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, "live_encode = \"big\"\n# my hand-written notes\n").unwrap();
    let (s, err) = GuiSettings::load(&p);
    assert!(err.is_some());
    s.save(&p).unwrap();
    let bad = d.path().join("sdc/gui.toml.bad");
    assert_eq!(
        std::fs::read_to_string(&bad).unwrap(),
        "live_encode = \"big\"\n# my hand-written notes\n"
    );
    assert_eq!(GuiSettings::load(&p), (s.clone(), None));
    // Once: the next save finds a readable file and leaves the kept copy alone.
    let s2 = GuiSettings {
        live_encode: true,
        ..s
    };
    s2.save(&p).unwrap();
    assert_eq!(GuiSettings::load(&p).0, s2);
    assert!(std::fs::read_to_string(&bad)
        .unwrap()
        .contains("hand-written"));
    let leftovers: Vec<_> = std::fs::read_dir(p.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(leftovers.len(), 2, "no temporary file stays: {leftovers:?}");
}

use crate::support;

/// Audit 2026-10-15 item 15: a field edited by hand while the app runs survives the app's next save; a field the
/// app changed since its last write wins.
#[test]
fn a_hand_edit_made_while_running_survives_the_next_save() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    GuiSettings::default().save(&p).unwrap();
    let (s, _) = GuiSettings::load(&p);
    let mut m = sdc_gui::model::AppModel::new(s, Some(p.clone()), support::session());
    let mut hand = GuiSettings::load(&p).0;
    hand.export_folder = Some(d.path().join("hand"));
    hand.set_view_3d = true;
    hand.save(&p).unwrap();
    m.settings.live_encode = true;
    m.settings.export_folder = Some(d.path().join("app"));
    m.save_settings();
    let back = GuiSettings::load(&p).0;
    assert!(back.set_view_3d, "the hand edit is kept");
    assert!(back.live_encode, "the app's change is written");
    assert_eq!(
        back.export_folder,
        Some(d.path().join("app")),
        "both changed: the app wins"
    );
    assert_eq!(m.settings, back, "the app now holds what it wrote");
}

#[test]
fn texture_groups_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    let mut s = GuiSettings::default();
    panel_groups::set_open(&mut s, PanelGroup::Mipmaps, false);
    s.save(&p).unwrap();
    let back = GuiSettings::load(&p).0;
    assert!(!panel_groups::is_open(&back, PanelGroup::Mipmaps));
    assert_eq!(back.texture_groups.get("mipmaps"), Some(&false));
}

#[test]
fn a_hand_edited_texture_group_survives_a_toggle() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    let mut m = running(&p, GuiSettings::default());
    let mut text = std::fs::read_to_string(&p).unwrap();
    text = text.replace(
        "[texture_groups]\n",
        "[texture_groups]\nalpha = true\nfuture-group = false\n",
    );
    assert!(
        text.contains("future-group"),
        "the default file writes an empty [texture_groups] table"
    );
    std::fs::write(&p, text).unwrap();
    panel_groups::set_open(&mut m.settings, PanelGroup::Size, false);
    m.save_settings();
    let back = GuiSettings::load(&p).0;
    assert_eq!(
        back.texture_groups.get("alpha"),
        Some(&true),
        "the hand edit is kept"
    );
    assert_eq!(
        back.texture_groups.get("future-group"),
        Some(&false),
        "an unknown id is kept"
    );
    assert_eq!(
        back.texture_groups.get("size"),
        Some(&false),
        "the app's change is written"
    );
}

/// Note HV2: a cache limit typed into gui.toml while the app runs survives the app's next save, and a limit set in
/// the app replaces it.
#[test]
fn a_hand_edited_cache_limit_survives_the_next_save() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    GuiSettings::default().save(&p).unwrap();
    let (s, _) = GuiSettings::load(&p);
    let mut m = sdc_gui::model::AppModel::new(s, Some(p.clone()), support::session());
    let mut hand = GuiSettings::load(&p).0;
    hand.analysis_cache_mb = Some(1000);
    hand.save(&p).unwrap();
    m.settings.live_encode = true;
    m.save_settings();
    let back = GuiSettings::load(&p).0;
    assert_eq!(back.analysis_cache_mb, Some(1000), "the hand edit is kept");
    assert!(back.live_encode);
    m.set_analysis_cache_mb(800);
    assert_eq!(GuiSettings::load(&p).0.analysis_cache_mb, Some(800));
}

/// Audit 2026-10-15 item 9: a failed gui.toml write is a warning toast, once per distinct error.
#[test]
fn a_failed_settings_save_warns_once() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("file"), "x").unwrap();
    let mut m = sdc_gui::model::AppModel::placeholder(GuiSettings::default());
    m.settings_path = Some(d.path().join("file/gui.toml"));
    m.save_settings();
    m.save_settings();
    let n = m
        .messages
        .entries()
        .filter(|e| e.text.starts_with("gui.toml"))
        .count();
    assert_eq!(n, 1);
}

fn running(p: &std::path::Path, s: GuiSettings) -> sdc_gui::model::AppModel {
    s.save(p).unwrap();
    let (s, _) = GuiSettings::load(p);
    sdc_gui::model::AppModel::new(s, Some(p.to_path_buf()), support::session())
}

/// Item 15: a key removed by hand while the app runs stays removed (an optional field becomes unset).
#[test]
fn a_key_removed_by_hand_while_running_stays_removed() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    let mut m = running(
        &p,
        GuiSettings {
            export_folder: Some(d.path().join("out")),
            ..GuiSettings::default()
        },
    );
    let text = std::fs::read_to_string(&p).unwrap();
    let edited: String = text
        .lines()
        .filter(|l| !l.starts_with("export_folder"))
        .map(|l| format!("{l}\n"))
        .collect();
    assert_ne!(edited, text);
    std::fs::write(&p, edited).unwrap();
    m.settings.live_encode = true;
    m.save_settings();
    let back = GuiSettings::load(&p).0;
    assert_eq!(back.export_folder, None);
    assert!(back.live_encode);
    assert_eq!(m.settings.export_folder, None);
}

/// Item 15 and review minor 6: a gui.toml broken by hand while the app runs is kept as `.bad` (with a warning) and
/// the app's settings are written.
#[test]
fn a_file_broken_while_running_is_kept_and_warned_about() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    let mut m = running(&p, GuiSettings::default());
    std::fs::write(&p, "live_encode = [broken").unwrap();
    m.settings.live_encode = true;
    m.save_settings();
    assert_eq!(GuiSettings::load(&p), (m.settings.clone(), None));
    assert!(GuiSettings::load(&p).0.live_encode);
    assert_eq!(
        std::fs::read_to_string(p.with_extension("toml.bad")).unwrap(),
        "live_encode = [broken"
    );
    assert!(m
        .messages
        .entries()
        .any(|e| e.text.starts_with("gui.toml: it could not be read")));
}

/// Review minor 2: Recent merges per folder: the hand edit's removal and addition, and the app's addition.
#[test]
fn recent_folders_merge_per_folder() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    let f = |n: &str| std::path::PathBuf::from(format!("C:/m/{n}"));
    let mut m = running(
        &p,
        GuiSettings {
            recent: vec![f("a"), f("b")],
            ..GuiSettings::default()
        },
    );
    let mut hand = GuiSettings::load(&p).0;
    hand.recent = vec![f("a"), f("c")];
    hand.save(&p).unwrap();
    m.settings.push_recent(f("d"));
    m.save_settings();
    assert_eq!(GuiSettings::load(&p).0.recent, [f("d"), f("a"), f("c")]);
}

/// Trace-debug 2026-10-16 #45: a gui.toml that `load` could not read (not UTF-8) is kept as `.bad` by the first
/// save, as one that does not parse is.
#[test]
fn saving_keeps_a_non_utf8_gui_toml_as_bad() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let bytes = b"live_encode = true\n# caf\xe9\n".to_vec();
    std::fs::write(&p, &bytes).unwrap();
    let (s, err) = GuiSettings::load(&p);
    assert!(err.is_some());
    let kept = s.save(&p).unwrap();
    assert_eq!(kept, Some(p.with_extension("toml.bad")));
    assert_eq!(std::fs::read(p.with_extension("toml.bad")).unwrap(), bytes);
}

/// #45: a gui.toml locked at launch (load failed, defaults used) is merged by the first save, not replaced.
#[cfg(windows)]
#[test]
fn a_gui_toml_locked_at_launch_is_merged_by_the_first_save() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    GuiSettings {
        set_view_3d: true,
        ..GuiSettings::default()
    }
    .save(&p)
    .unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&p)
        .unwrap();
    let (s, err) = GuiSettings::load(&p);
    assert!(err.is_some(), "the lock makes load fail");
    let mut m = sdc_gui::model::AppModel::new(s, Some(p.clone()), support::session());
    drop(lock);
    m.settings.live_encode = true;
    m.save_settings();
    let back = GuiSettings::load(&p).0;
    assert!(back.set_view_3d, "the file's value is kept");
    assert!(back.live_encode, "the app's change is written");
}

/// Review M3 (#45, Note BR): when the broken gui.toml cannot be moved aside (held open by another program), the
/// earlier `gui.toml.bad` is not deleted; the save fails and both files stay.
#[cfg(windows)]
#[test]
fn a_locked_broken_gui_toml_keeps_the_earlier_bad_copy() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("gui.toml");
    let bad = p.with_extension("toml.bad");
    std::fs::write(&p, "live_encode = [").unwrap();
    std::fs::write(&bad, "earlier hand edit").unwrap();
    // FILE_SHARE_READ only: readable, but it cannot be renamed while this handle is open.
    let hold = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&p)
        .unwrap();
    assert!(GuiSettings::default().save(&p).is_err());
    drop(hold);
    assert_eq!(std::fs::read_to_string(&bad).unwrap(), "earlier hand edit");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "live_encode = [");
    // Unlocked, the next save replaces the earlier copy.
    assert_eq!(GuiSettings::default().save(&p).unwrap(), Some(bad.clone()));
    assert_eq!(std::fs::read_to_string(&bad).unwrap(), "live_encode = [");
}

/// Trace #31: a folder name that is not valid Unicode (a lone surrogate) cannot be written to TOML. It is left out of
/// the file; the rest of the settings still save.
#[cfg(windows)]
#[test]
fn a_non_unicode_path_does_not_stop_the_settings_saving() {
    use std::os::windows::ffi::OsStringExt;
    let bad = std::path::PathBuf::from(std::ffi::OsString::from_wide(&[0x43, 0x3a, 0x5c, 0xD800]));
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    let mut s = GuiSettings {
        live_encode: true,
        ..Default::default()
    };
    s.meshes.folder = Some(bad.clone());
    s.push_recent("C:/a".into());
    s.push_recent(bad);
    s.save(&p).unwrap();
    let (back, err) = GuiSettings::load(&p);
    assert_eq!(err, None);
    assert!(back.live_encode);
    assert_eq!(back.recent, [std::path::PathBuf::from("C:/a")]);
    assert!(back.meshes.folder.is_none());
}

/// Note GT4: a gui.toml written before the preview used the bundled shaders still has `[render3d] shaders`; it loads
/// without an error, the other settings survive, and the next save drops the key.
#[test]
fn an_old_shaders_key_is_ignored() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(
        &p,
        "live_encode = true\n[render3d.shaders]\nroot = 'C:\\CS\\Shaders'\nowner_mod = 'CS'\nhash = 'ab12'\n",
    )
    .unwrap();
    let (s, err) = GuiSettings::load(&p);
    assert_eq!(err, None);
    assert!(s.live_encode);
    s.save(&p).unwrap();
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(
        !text.contains("render3d") && !text.contains("shaders"),
        "{text}"
    );
}

/// Note GT4: the app's own save (`save_merged_promoting`) with the file changed since `base` runs the merge branch; the old
/// key is gone from the text and the hand-edited field survives.
#[test]
fn an_old_shaders_key_is_dropped_by_the_merging_save() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(
        &p,
        "live_encode = true\n[render3d.shaders]\nroot = 'C:\\CS'\n",
    )
    .unwrap();
    let (mut s, err) = GuiSettings::load(&p);
    assert_eq!(err, None);
    let mut base = Some((
        s.clone(),
        Some(engine::publish::sha256_hex(&std::fs::read(&p).unwrap())),
    ));
    // A hand edit while the app runs: still carries the old key.
    std::fs::write(
        &p,
        "live_encode = true\nset_view_3d = true\n[render3d.shaders]\nroot = 'C:\\CS\\Shaders'\nhash = 'ab12'\n",
    )
    .unwrap();
    s.live_encode = false;
    s.save_merged_promoting(&p, &mut base, None).unwrap();
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(
        !text.contains("render3d") && !text.contains("shaders"),
        "{text}"
    );
    let back = GuiSettings::load(&p).0;
    assert!(back.set_view_3d, "the hand-edited field survives: {text}");
    assert!(!back.live_encode, "the app's change is written: {text}");
}

/// Spec C12: the merging save publishes bound to the hash of the text it merged; a hand edit made before its swap is
/// refused, read again and merged once more, so it survives. Catches a merge, then `write_atomic`.
#[test]
fn gui_toml_merge_keeps_an_edit_made_during_the_save() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    GuiSettings::default().save(&p).unwrap();
    let (mut s, err) = GuiSettings::load(&p);
    assert_eq!(err, None);
    let mut base = Some((
        s.clone(),
        Some(engine::publish::sha256_hex(&std::fs::read(&p).unwrap())),
    ));
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(
        !text.contains("analysis_cache_mb"),
        "the key is not in the file yet: {text}"
    );
    // Top-level keys go before the first table; the hook runs once, so the save's second publish is not disturbed.
    let once = std::sync::atomic::AtomicBool::new(false);
    let q = p.clone();
    let _hook = engine::publish::on_before_swap(&p, move || {
        if !once.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let text = std::fs::read_to_string(&q).unwrap();
            std::fs::write(&q, format!("analysis_cache_mb = 1000\n{text}")).unwrap();
        }
    });
    s.live_encode = true;
    assert_eq!(
        s.save_merged_promoting(&p, &mut base, None).unwrap(),
        Saved::default(),
        "nothing kept as .bad, no temporary file left"
    );
    let (back, err) = GuiSettings::load(&p);
    assert_eq!(err, None);
    assert_eq!(
        back.analysis_cache_mb,
        Some(1000),
        "the edit made during the save is kept"
    );
    assert!(back.live_encode, "the app's change is written");
    assert_eq!(s, back, "the app now holds what it wrote");
}

/// FS-C93: the retry merges the second read into the app's own settings, never into the first merge. A hand edit
/// before the save makes the first attempt merge it (1000); an edit during that publish (2000) is what the file then
/// holds, and the first merge's 1000 must not come back as if the app had set it.
#[test]
fn gui_toml_retry_merges_from_the_apps_own_settings() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    GuiSettings::default().save(&p).unwrap();
    let (mut s, err) = GuiSettings::load(&p);
    assert_eq!(err, None);
    let mut base = Some((
        s.clone(),
        Some(engine::publish::sha256_hex(&std::fs::read(&p).unwrap())),
    ));
    let mut hand = GuiSettings::load(&p).0;
    hand.analysis_cache_mb = Some(1000);
    hand.save(&p).unwrap();
    let once = std::sync::atomic::AtomicBool::new(false);
    let q = p.clone();
    let _hook = engine::publish::on_before_swap(&p, move || {
        if !once.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let text = std::fs::read_to_string(&q).unwrap();
            assert!(text.contains("analysis_cache_mb = 1000"), "{text}");
            let edited = text.replace("analysis_cache_mb = 1000", "analysis_cache_mb = 2000");
            std::fs::write(&q, edited).unwrap();
        }
    });
    s.live_encode = true;
    assert_eq!(
        s.save_merged_promoting(&p, &mut base, None).unwrap(),
        Saved::default()
    );
    let (back, err) = GuiSettings::load(&p);
    assert_eq!(err, None);
    assert_eq!(
        back.analysis_cache_mb,
        Some(2000),
        "the edit made during the save wins over the first merge's value"
    );
    assert!(back.live_encode, "the app's change is written");
    assert_eq!(s, back, "the app now holds what it wrote");
}

/// Note NW7: a file that lists more than ten recent folders is cut by the next save, also when nothing else changed
/// the file and no merge runs.
#[test]
fn an_ordinary_save_cuts_an_over_long_recent_list() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("gui.toml");
    let folders: Vec<String> = (1..=11).map(|i| format!("\"C:/mods/f{i}\"")).collect();
    std::fs::write(&p, format!("recent = [{}]\n", folders.join(", "))).unwrap();
    let (mut s, err, sha) = GuiSettings::load_hashed(&p);
    assert_eq!((err, s.recent.len()), (None, 10), "the menu lists ten");
    // The file's own text: a read cuts the list too.
    let on_disk = || {
        let text = std::fs::read_to_string(&p).unwrap();
        (text.matches("C:/mods/f").count(), text)
    };
    let mut base = Some((s.clone(), sha));
    s.live_encode = true;
    s.save_merged_promoting(&p, &mut base, None).unwrap();
    let (n, text) = on_disk();
    assert!(text.contains("live_encode = true"));
    assert!(text.contains("C:/mods/f1\""));
    assert_eq!(n, 10);
    std::fs::write(&p, "").unwrap();
    s.recent = (1..=11).map(|i| format!("C:/mods/f{i}").into()).collect();
    s.save(&p).unwrap();
    assert_eq!(on_disk().0, 10);
}

/// FS-C97: the merge base is the read that supplied the settings. An edit made between that load and the model's
/// start is merged by the first save, not overwritten with the value loaded at startup. Catches a base hash taken by
/// a second read when the model starts.
#[test]
fn a_gui_toml_edit_made_while_the_app_starts_survives_the_first_save() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    GuiSettings {
        analysis_cache_mb: Some(1000),
        ..GuiSettings::default()
    }
    .save(&p)
    .unwrap();
    let (s, err, sha) = GuiSettings::load_hashed(&p);
    assert_eq!(err, None);
    // While the engine session starts, the user changes the file.
    let mut hand = GuiSettings::load(&p).0;
    hand.analysis_cache_mb = Some(2000);
    hand.save(&p).unwrap();
    let mut m =
        sdc_gui::model::AppModel::with_loaded_settings(s, Some(p.clone()), sha, support::session());
    m.settings.live_encode = true;
    m.save_settings();
    let back = GuiSettings::load(&p).0;
    assert_eq!(back.analysis_cache_mb, Some(2000), "the edit is merged");
    assert!(back.live_encode, "the app's change is written");
}

/// FS-C98: a save that merged a disk value and then failed changes nothing in memory. The next save merges again from
/// the app's own settings, so a hand edit made after the failure survives with the user's new value. Catches a merge
/// kept in the app's settings although its publish failed.
#[cfg(windows)]
#[test]
fn a_failed_gui_toml_save_changes_nothing_in_memory() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    GuiSettings::default().save(&p).unwrap();
    let (mut s, _, sha) = GuiSettings::load_hashed(&p);
    let mut base = Some((s.clone(), sha));
    let set_read_only = |on: bool| {
        let mut perms = std::fs::metadata(&p).unwrap().permissions();
        perms.set_readonly(on);
        std::fs::set_permissions(&p, perms).unwrap();
    };
    let mut hand = GuiSettings::load(&p).0;
    hand.analysis_cache_mb = Some(1000);
    hand.save(&p).unwrap();
    set_read_only(true);
    s.live_encode = true;
    let failed = s.save_merged_promoting(&p, &mut base, None);
    set_read_only(false);
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(
        s.analysis_cache_mb, None,
        "the failed save merged nothing in"
    );
    let mut hand = GuiSettings::load(&p).0;
    hand.analysis_cache_mb = Some(2000);
    hand.save(&p).unwrap();
    s.set_view_3d = true;
    s.save_merged_promoting(&p, &mut base, None).unwrap();
    let back = GuiSettings::load(&p).0;
    assert_eq!(
        back.analysis_cache_mb,
        Some(2000),
        "the later hand edit is kept"
    );
    assert!(
        back.live_encode && back.set_view_3d,
        "the user's values are written"
    );
}

/// Review Focus 2, spec 7.3 (Note JI7): a gui.toml from before the drawer went still loads, and its `advanced_open`
/// and `[layout.widths] advanced` are dropped on the next save.
#[test]
fn old_advanced_keys_load_and_are_dropped_on_save() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("gui.toml");
    std::fs::write(
        &p,
        "advanced_open = true\nlive_encode = true\n[layout.widths]\nadvanced = 420.0\ntextures = 300.0\n",
    )
    .unwrap();
    let (s, err) = GuiSettings::load(&p);
    assert!(err.is_none(), "{err:?}");
    assert!(s.live_encode);
    assert_eq!(s.layout.widths.get("textures"), Some(&300.0));
    assert!(!s.layout.widths.contains_key("advanced"));
    let mut m = sdc_gui::model::AppModel::placeholder(s);
    m.settings_path = Some(p.clone());
    m.save_settings();
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(!text.contains("advanced"), "{text}");
    assert!(text.contains("textures = 300"), "{text}");
}

#[test]
fn settings_save_refuses_a_directory() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("gui.toml");
    std::fs::create_dir(&p).unwrap();
    let sentinel = p.join("keep.txt");
    std::fs::write(&sentinel, b"keep").unwrap();

    let result = GuiSettings::default().save(&p);
    assert!(
        result.is_err(),
        "saving over a directory returned {result:?}"
    );
    assert_eq!(std::fs::read(sentinel).unwrap(), b"keep");
    assert!(!p.with_extension("toml.bad").exists());
}

#[cfg(windows)]
#[test]
fn settings_save_refuses_a_link() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("gui.toml");
    let target_dir = d.path().join("target");
    std::fs::create_dir(&target_dir).unwrap();
    let sentinel = target_dir.join("broken.toml");
    let bytes = b"broken = [";
    std::fs::write(&sentinel, bytes).unwrap();
    if let Err(e) = std::os::windows::fs::symlink_file(&sentinel, &p) {
        assert_eq!(
            e.raw_os_error(),
            Some(1314),
            "cannot create file symlink: {e}"
        );
        let junction = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&p)
            .arg(&target_dir)
            .output();
        assert!(
            junction.as_ref().is_ok_and(|o| o.status.success()),
            "mklink /J failed: {junction:?}"
        );
    }
    let linked_to = std::fs::read_link(&p).unwrap();

    let result = GuiSettings::default().save_merged_promoting(&p, &mut None, None);
    assert!(result.is_err(), "saving over a link returned {result:?}");
    assert_eq!(std::fs::read_link(&p).unwrap(), linked_to);
    assert_eq!(std::fs::read(sentinel).unwrap(), bytes);
    assert!(!p.with_extension("toml.bad").exists());
}

/// Note NS3: the light theme's disabled text and text-box edges in the Textures view, which Archives had since Note
/// IN20. Copies of `archives_view.rs`'s tests on the texture panel: a locked row and the input name box.
mod light_theme {
    use super::support::*;
    use eframe::egui::{self, accesskit::Role};
    use egui_kittest::kittest::{by, NodeT as _, Queryable};
    use egui_kittest::Harness;
    use sdc_gui::model::pbr_export::json_entries;
    use sdc_gui::model::AppModel;
    use sdc_gui::ui::State;

    type H = Harness<'static, (AppModel, State)>;

    const SET: &str = "landscape/rock01";
    /// A button the set editor turns off while the project file is read-only.
    const LOCKED: &str = "Slot commands…";

    fn texture_panel(theme: egui::Theme, read_only: bool) -> (tempfile::TempDir, H) {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        let key = json_entries(&m)
            .into_iter()
            .find(|(v, _)| v.id == SET)
            .unwrap()
            .0
            .key;
        m.select_set(&key);
        if read_only {
            std::fs::write(
                m.root.clone().unwrap().join("sdc-project.toml"),
                "[[sets]\nid = ",
            )
            .unwrap();
            m.reload_documents();
            assert!(m.wait_idle(std::time::Duration::from_secs(60)));
            assert!(m.sets_read_only_reason().is_some(), "premise");
        }
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(1600.0, 900.0))
            .build_ui_state(
                |ui, (m, s): &mut (AppModel, State)| sdc_gui::ui::draw_with(ui, m, s),
                (m, State::default()),
            );
        h.ctx.set_theme(theme);
        h.run_steps(4);
        (d, h)
    }

    fn flat<'a>(
        shape: &'a egui::Shape,
        clip: &'a egui::epaint::ClippedShape,
        out: &mut Vec<(&'a egui::epaint::ClippedShape, &'a egui::Shape)>,
    ) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| flat(s, clip, out)),
            s => out.push((clip, s)),
        }
    }

    fn over(src: egui::Color32, dst: egui::Color32) -> egui::Color32 {
        let k = 255 - u16::from(src.a());
        let mix = |s: u8, d: u8| (u16::from(s) + (u16::from(d) * k + 127) / 255).min(255) as u8;
        egui::Color32::from_rgb(
            mix(src.r(), dst.r()),
            mix(src.g(), dst.g()),
            mix(src.b(), dst.b()),
        )
    }

    fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
        let lum = |c: egui::Color32| {
            let lin = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    fn strongest(h: &H, clip: &egui::epaint::ClippedShape, shape: egui::Shape) -> egui::Color32 {
        h.ctx
            .tessellate(
                vec![egui::epaint::ClippedShape {
                    clip_rect: clip.clip_rect,
                    transform_after_tessellation: clip.transform_after_tessellation,
                    shape,
                }],
                h.ctx.pixels_per_point(),
            )
            .iter()
            .filter_map(|p| match &p.primitive {
                egui::epaint::Primitive::Mesh(m) => m
                    .vertices
                    .iter()
                    .map(|v| v.color)
                    .filter(|c| c.a() > 0)
                    .max_by_key(|c| c.a()),
                egui::epaint::Primitive::Callback(_) => None,
            })
            .max_by_key(|c| c.a())
            .expect("the shape tessellated to nothing")
    }

    fn near(a: egui::Rect, b: egui::Rect, by: f32) -> bool {
        a.expand(by).contains_rect(b) && b.expand(by).contains_rect(a)
    }

    /// The glyph of the node `role`/`label` over the fill of the frame painted around it.
    fn glyph_over_fill(
        h: &H,
        role: Role,
        label: &str,
        text: &str,
    ) -> (egui::Color32, egui::Color32) {
        let field = h.get_by_role_and_label(role, label).rect();
        let mut all = Vec::new();
        for c in &h.output().shapes {
            flat(&c.shape, c, &mut all);
        }
        let panel = h.ctx.global_style().visuals.panel_fill;
        let fill = all
            .iter()
            .rev()
            .find_map(|(_, s)| match s {
                egui::Shape::Rect(r) if r.fill.a() > 0 && near(r.rect, field, 4.0) => Some(r.fill),
                _ => None,
            })
            .map_or(panel, |f| over(f, panel));
        let (clip, t) = all
            .iter()
            .rev()
            .find_map(|(clip, s)| match s {
                egui::Shape::Text(t) if t.galley.job.text == text => Some((*clip, t)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{text:?} was not painted"));
        (
            over(strongest(h, clip, egui::Shape::Text(t.clone())), fill),
            fill,
        )
    }

    /// The strongest edge a rect around the input name box paints, over that box's fill.
    fn edge_contrast(h: &H) -> Option<f32> {
        let field = h
            .get(
                by().role(Role::TextInput)
                    .label(sdc_gui::ui::input_name::HINT),
            )
            .rect();
        let mut all = Vec::new();
        for c in &h.output().shapes {
            flat(&c.shape, c, &mut all);
        }
        let panel = h.ctx.global_style().visuals.panel_fill;
        let fill = all
            .iter()
            .rev()
            .find_map(|(_, s)| match s {
                egui::Shape::Rect(r) if r.fill.a() > 0 && near(r.rect, field, 5.0) => Some(r.fill),
                _ => None,
            })
            .map_or(panel, |f| over(f, panel));
        all.iter().rev().find_map(|(clip, s)| match s {
            egui::Shape::Rect(r)
                if r.stroke.width > 0.0 && r.stroke.color.a() > 0 && near(r.rect, field, 5.0) =>
            {
                let mut stroke_only = r.clone();
                stroke_only.fill = egui::Color32::TRANSPARENT;
                let edge = strongest(h, clip, egui::Shape::Rect(stroke_only));
                Some(contrast(over(edge, fill), fill))
            }
            _ => None,
        })
    }

    /// Before the change a locked button's text painted at about 2.7 (egui's 0.5 alpha) in this view.
    #[test]
    fn light_theme_disabled_text_has_more_contrast_in_textures() {
        let (_d, h) = texture_panel(egui::Theme::Light, true);
        assert!(
            h.get_by_role_and_label(Role::Button, LOCKED)
                .accesskit_node()
                .is_disabled(),
            "premise: the button is off"
        );
        let (glyph, fill) = glyph_over_fill(&h, Role::Button, LOCKED, LOCKED);
        let c = contrast(glyph, fill);
        assert!(c >= 3.0, "{LOCKED}: {glyph:?} over {fill:?} reads at {c}");
    }

    /// Before the change the input name box was framed with the light theme's stroke of width 0.
    #[test]
    fn light_theme_text_boxes_have_a_visible_border_in_textures() {
        let (_d, h) = texture_panel(egui::Theme::Light, false);
        let c = edge_contrast(&h);
        assert!(
            c.is_some_and(|c| c >= 1.5),
            "the input name box edge: {c:?}"
        );
    }

    /// The dark theme paints what egui's style gives: the disabled text is egui's own, and the box has the edge the
    /// style's frame stroke has (none).
    #[test]
    fn dark_theme_is_unchanged_in_textures() {
        let (_d, h) = texture_panel(egui::Theme::Dark, true);
        let (glyph, fill) = glyph_over_fill(&h, Role::Button, LOCKED, LOCKED);
        assert_eq!(
            h.ctx.style_of(egui::Theme::Dark).visuals.disabled_alpha,
            egui::Theme::Dark.default_style().visuals.disabled_alpha
        );
        assert_eq!((glyph, fill), DARK_LOCKED, "{glyph:?} over {fill:?}");
        assert_eq!(edge_contrast(&h), None);
    }

    /// Pinning light and then dark leaves egui's own alpha on the dark style (the light value is not sticky).
    #[test]
    fn switching_light_to_dark_restores_egui_disabled_alpha() {
        let mut style = egui::Theme::Light.default_style();
        sdc_gui::look::pin_036_style(&mut style);
        assert_eq!(style.visuals.disabled_alpha, 0.85);
        let mut dark = egui::Theme::Dark.default_style();
        sdc_gui::look::pin_036_style(&mut dark);
        assert_eq!(
            dark.visuals.disabled_alpha,
            egui::Theme::Dark.default_style().visuals.disabled_alpha
        );
        let mut again = style;
        again.visuals = egui::Visuals::dark();
        sdc_gui::look::pin_036_style(&mut again);
        assert_eq!(
            again.visuals.disabled_alpha,
            egui::Visuals::dark().disabled_alpha
        );
    }

    const DARK_LOCKED: (egui::Color32, egui::Color32) = (
        egui::Color32::from_rgb(0x6F, 0x6F, 0x6F),
        egui::Color32::from_rgb(0x2B, 0x2B, 0x2B),
    );
}
