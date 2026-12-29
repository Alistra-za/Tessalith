//! Note HQ: the export always has the `textures` folder. A request whose input root is at or inside a `textures`
//! folder plans under `<export>\<that textures folder down to the root>`; `rel` and set ids stay as they were.
//! Every test plans and reads where the jobs write.
use engine::api::*;
use engine::config::Target;
use engine::sets::OutputKey;
use image::{ImageBuffer, Rgb};
use std::path::{Path, PathBuf};

fn png(p: &Path) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |x, y| Rgb([x as u8 * 8, y as u8 * 8, 90]))
        .save(p)
        .unwrap();
}

fn request(root: &Path, export: &Path) -> BatchRequest {
    let mut req = BatchRequest::new(vec![root.to_path_buf()], export.to_path_buf(), Target::Cs);
    req.recursive = true;
    req.overrides = vec![engine::overrides::parse_set("file:**/*.png.subtype=diffuse").unwrap()];
    req
}

#[path = "common/plan_req.rs"]
mod plan_req;
use plan_req::plan_req as plan;

/// Where the planned jobs write, sorted.
fn outputs(req: BatchRequest) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = plan(req).jobs.into_iter().map(|j| j.output).collect();
    v.sort();
    v
}

/// HQ1: a root that is a `textures` folder, or lies inside one, writes under the export's own `textures\...`, and
/// discovery skips the whole export folder; a mod folder root keeps the export folder, as its `rel` has `textures`.
#[test]
fn a_textures_root_plans_under_the_exports_textures_folder() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    png(&d.path().join("Mod/textures/armor/x.png"));
    let want = vec![out.join("textures/armor/x.dds")];
    let tex = d.path().join("Mod/textures");
    assert_eq!(outputs(request(&tex, &out)), want);
    let armor = tex.join("armor");
    let r = request(&armor, &out);
    assert_eq!(r.skip_root.as_deref(), Some(out.as_path()));
    assert_eq!(outputs(r), want);
    assert_eq!(outputs(request(&d.path().join("Mod"), &out)), want);
}

/// HQ8: a `textures` root that holds a `textures` folder itself or one level down (a folder of mod folders) adds
/// nothing, as `rel` already has it.
#[test]
fn a_textures_root_that_holds_a_textures_folder_adds_no_prefix() {
    // One temp folder each: in a shared one the direct child would hide a break in the one-level-down check.
    for rel in ["textures/a/x", "MyMod/textures/a/x"] {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        let root = d.path().join("Textures");
        png(&root.join(rel).with_extension("png"));
        let r = request(&root, &out);
        assert_eq!((&r.output_root, &r.skip_root), (&out, &None), "{rel}");
        assert_eq!(
            outputs(r),
            vec![out.join(rel).with_extension("dds")],
            "{rel}"
        );
    }
}

/// HQ1: the folder names keep their case from disk, whatever case the root was given in.
#[test]
fn the_folder_case_comes_from_disk() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    png(&d.path().join("Mod/Textures/Armor/x.png"));
    let r = request(&d.path().join("Mod/textures/armor"), &out);
    assert_eq!(r.output_root, out.join("Textures").join("Armor"));
    let got = outputs(r);
    let comps: Vec<String> = got[0]
        .strip_prefix(&out)
        .unwrap()
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    assert_eq!(comps, ["Textures", "Armor", "x.dds"]);
}

/// HQ2: no `textures` folder anywhere: nothing is added, and nothing extra is skipped.
#[test]
fn a_root_without_textures_is_unchanged() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    png(&d.path().join("src/x.png"));
    let r = request(&d.path().join("src"), &out);
    assert_eq!((&r.output_root, &r.skip_root), (&out, &None));
    assert_eq!(outputs(r), vec![out.join("x.dds")]);
}

/// HQ3 and HQ5: in place, or with the export folder an ancestor of the root (inside its `textures` folders or above
/// them), a DDS lands beside its source, and discovery skips nothing (the export folder holds every input).
#[test]
fn in_place_writes_beside_the_source() {
    let d = tempfile::tempdir().unwrap();
    png(&d.path().join("Mod/textures/armor/x.png"));
    let armor = d.path().join("Mod/textures/armor");
    let beside = vec![armor.join("x.dds")];
    for export in [
        armor.clone(),
        d.path().join("Mod/textures"),
        d.path().join("Mod"),
    ] {
        let r = request(&armor, &export);
        assert_eq!(r.skip_root, None, "{export:?}");
        assert_eq!(outputs(r), beside, "{export:?}");
    }
    let tex = d.path().join("Mod/textures");
    assert_eq!(outputs(request(&tex, &tex)), vec![tex.join("armor/x.dds")]);
}

/// HQ1, HQ7: a planned texture lands at its game path under the export folder, and its set id is the same as before
/// (relative to the output root, without `textures`).
#[test]
fn outputs_move_and_set_ids_stay() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    let tex = d.path().join("Mod/textures");
    png(&tex.join("armor/iron.png"));
    let p = plan(request(&tex, &out));
    let outputs: Vec<&PathBuf> = p.jobs.iter().map(|j| &j.output).collect();
    assert_eq!(outputs, vec![&out.join("textures/armor/iron.dds")]);
    let ids: Vec<String> = p
        .shaders
        .keys()
        .map(|k| engine::sets::set_id(&p.request.output_root, k))
        .collect();
    assert_eq!(ids, vec!["armor/iron".to_string()]);
}

/// HQ6 (fix round 1): explicit output paths are under the export folder, so one may leave the moved output root
/// (a PGPatcher `textures\pbr\...` prefix for a root inside `textures`).
#[test]
fn explicit_paths_are_under_the_export_folder() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    let armor = d.path().join("Mod/textures/armor");
    png(&armor.join("iron.png"));
    let mut r = request(&armor, &out);
    assert_eq!(r.export_root.as_deref(), Some(out.as_path()));
    r.output_paths.insert(
        OutputKey::File("iron.png".into()),
        PathBuf::from("textures/pbr/armor/iron.dds"),
    );
    assert_eq!(outputs(r), vec![out.join("textures/pbr/armor/iron.dds")]);
}

/// HQ1: an `[inputs]` alias target under a `textures` root lands under the export's `textures` folder too.
#[test]
fn an_alias_target_under_a_textures_root_moves_with_it() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    let tex = d.path().join("Mod/textures");
    png(&tex.join("armor/ironnormal.png"));
    std::fs::write(
        tex.join("sdc.toml"),
        "[inputs.\"armor/ironnormal.png\"]\nas = \"armor/iron_n.png\"\n",
    )
    .unwrap();
    let mut r = request(&tex, &out);
    r.overrides.clear();
    let got = outputs(r);
    assert_eq!(got, vec![out.join("textures/armor/iron_n.dds")]);
}

/// Note HS4: an export folder inside the input root is not source layout. After one run its own `textures` folder
/// exists; `root_prefix` must not read it as HQ8's nested `textures` and flip the output root back to the export.
#[test]
fn an_export_folder_inside_the_root_does_not_flip_the_output_root() {
    let d = tempfile::tempdir().unwrap();
    png(&d.path().join("Mod/textures/armor/x.png"));
    let tex = d.path().join("Mod/textures");
    let out = tex.join("out");
    let want = vec![out.join("textures/armor/x.dds")];
    assert_eq!(outputs(request(&tex, &out)), want);
    std::fs::create_dir_all(out.join("textures/armor")).unwrap();
    let r = request(&tex, &out);
    assert_eq!(r.output_root, out.join("textures"));
    assert_eq!(r.skip_root.as_deref(), Some(out.as_path()));
    assert_eq!(outputs(r), want);
    // The first export folder is source layout to the second one.
    std::fs::remove_dir_all(&out).unwrap();
    let out2 = tex.join("armor2/textures");
    std::fs::create_dir_all(&out2).unwrap();
    assert_eq!(request(&tex, &out2).output_root, out2.join("textures"));
}

/// `-o <root>/textures/build`: the `textures` folder above the export is there for it alone, so the second export
/// writes where the first did. With anything else in it, it is source layout.
#[test]
fn a_textures_folder_that_holds_only_the_export_is_not_source_layout() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("Mod/textures/armor");
    png(&root.join("x.png"));
    let out = root.join("textures/build");
    let want = vec![out.join("textures/armor/x.dds")];
    assert_eq!(outputs(request(&root, &out)), want);
    std::fs::create_dir_all(want[0].parent().unwrap()).unwrap();
    std::fs::write(&want[0], b"DDS ").unwrap();
    assert_eq!(outputs(request(&root, &out)), want);

    std::fs::write(root.join("textures/readme.txt"), b"mine").unwrap();
    assert_eq!(request(&root, &out).output_root, out);
}

#[path = "common/plan_events.rs"]
mod plan_events;

#[test]
fn nested_textures_warns_only_for_the_missing_part_of_the_prefix() {
    use engine::{codes::Code, events::EventKind};
    let d = tempfile::tempdir().unwrap();
    let tex = d.path().join("Mod/textures");
    let root = tex.join("armor");
    png(&root.join("x.png"));
    std::fs::create_dir_all(root.join("textures")).unwrap();
    let warnings = |out: &Path| {
        let (_, events) = plan_events::plan_events(request(&root, out));
        events
            .into_iter()
            .filter_map(|e| match e.kind {
                EventKind::Warning(w) if w.code == Code::InNestedTextures => {
                    Some(w.message.replace('\\', "/"))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(warnings(&root).is_empty());
    for (out, missing) in [
        (&tex, "armor/"),
        (&d.path().join("elsewhere"), "textures/armor/"),
    ] {
        let got = warnings(out);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].ends_with(&format!("without {missing}.")), "{got:?}");
    }
}

#[test]
fn mixed_nested_textures_warns_once_on_the_project() {
    use engine::events::EventKind;
    for nested in ["Textures", "Mod/Textures"] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures/armor");
        let out = d.path().join("out");
        let inside = root.join(nested);
        png(&inside.join("x.png"));
        let check = || {
            let (p, events) = plan_events::plan_events(request(&root, &out));
            assert_eq!(p.request.output_root, out);
            events
                .into_iter()
                .filter_map(|e| match e.kind {
                    EventKind::Warning(w) if w.code == engine::codes::Code::InNestedTextures => {
                        assert!(w
                            .message
                            .replace('\\', "/")
                            .ends_with("without textures/armor/."));
                        assert!(e.set.is_none() && e.job.is_none() && e.path.is_none());
                        assert!(
                            w.message
                                .replace('\\', "/")
                                .contains(&format!("armor/{nested}")),
                            "{}",
                            w.message
                        );
                        Some(w)
                    }
                    _ => None,
                })
                .count()
        };
        assert_eq!(check(), 0);
        png(&root.join("a.png"));
        png(&root.join("sub/b.png"));
        assert_eq!(check(), 1);
    }
}
