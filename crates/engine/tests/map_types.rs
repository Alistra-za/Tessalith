//! Note XI. Each fixture is an installation with sibling types and targets folders.
use engine::api::*;
use engine::config::*;
use engine::events::*;
use engine::manifest::profile_sha256;
use engine::overrides::parse_set;
use engine::policy::JobStatus;
use engine::session::Session;
use engine::target_file::Targets;
use std::{fs, path::Path, sync::Arc};

const HEADER: &str = "schema_version=1\nname='Detail'\nlayout='values'\nformat='bc7'\n";
const VALUE: &str = "[a]\nkind='data'\nneutral=255\n";
const TARGET: &str = "schema_version=1\nname='Legacy'\nbased_on='vanilla'\nnewest_format='bc3'\n[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='_detailp',type='detail-pack',required=true}]\n";

fn install(dir: &Path, text: &str) {
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("types/detail-pack.toml"), text).unwrap();
}
fn snapshot(dir: &Path) -> Targets {
    Targets::load(Some(&dir.join("targets")))
}

#[test]
fn unresolved_type_round_trips_as_text() {
    let st: Subtype = serde_json::from_str(r#""detail-pack""#).unwrap();
    assert_eq!(st.id(), "detail-pack");
    assert_eq!(serde_json::to_string(&st).unwrap(), r#""detail-pack""#);
    assert!(!Subtype::ALL.contains(&st));
    assert_eq!(st.txst_slot(), None);
}

#[test]
fn file_errors_name_a_line_and_fix() {
    let d = tempfile::tempdir().unwrap();
    let valid = format!("{HEADER}{VALUE}");
    for key in ["schema_version", "name", "layout", "format"] {
        let missing = valid
            .lines()
            .filter(|s| !s.starts_with(key))
            .collect::<Vec<_>>()
            .join("\n");
        install(d.path(), &missing);
        let files = snapshot(d.path());
        let err = &files.types.broken[0];
        assert!(err.line.is_some() && err.reason.contains(key), "{err:?}");
    }
    for (old, new, line, fix) in [
        ("version=1", "version=2", 1, "1"),
        ("'Detail'", "'  '", 2, "name"),
        ("values", "packed", 3, "values"),
        ("bc7", "rgb8", 4, "bc3"),
        ("bc7", "oops", 4, "format"),
        ("bc7", "bc6h_uf16", 4, "format"),
        ("[a]", "[rg]", 5, "values"),
        ("data", "metal", 6, "metallic"),
        ("255", "256", 7, "255"),
        ("255", "-1", 7, "255"),
        ("255", "1.2", 7, "255"),
        ("neutral=255", "from='detail'", 7, "_"),
        ("neutral=255", "other=1", 7, "other"),
        ("[a]", "wrong=true\n[a]", 5, "wrong"),
        ("kind='data'", "", 5, "kind"),
        ("[a]", "weights=[1,2,3]\n[a]", 5, "four"),
        ("[a]", "weights=[0,1,1,1]\n[a]", 5, "65535"),
        ("[a]", "weights=[1,2,3,65536]\n[a]", 5, "65535"),
        ("[a]", "weights=[1,2,3,1.2]\n[a]", 5, "65535"),
        ("[a]", "variance_bake=true\n[a]", 5, "roughness"),
        (VALUE, "", 3, "[r]"),
        ("values", "normal_rgb", 3, "[normal]"),
        ("values", "normal_ag", 5, "[r]"),
        ("values", "two_vectors", 5, "[rg]"),
    ] {
        install(d.path(), &valid.replace(old, new));
        let s = snapshot(d.path());
        assert_eq!(s.types.broken.len(), 1, "{new}");
        let err = &s.types.broken[0];
        assert_eq!(err.line, Some(line), "{new}: {err:?}");
        assert!(err.reason.contains(fix), "{new}: {err:?}");
    }
    for (layout, lanes, fix) in [
        ("normal_ag", "[normal]\nkind='normal'", "kind"),
        ("normal_rgb", "[normal]\n[r]\nkind='data'", "[a]"),
        ("normal_ag", "[r]\nkind='opacity'", "[normal]"),
        ("two_vectors", "[rg]\nkind='normal'", "[ba]"),
        (
            "two_vectors",
            "[rg]\nkind='data'\n[ba]\nkind='normal'",
            "direction",
        ),
        (
            "two_vectors",
            "[rg]\nkind='normal'\n[ba]\nkind='direction'\nneutral=0",
            "neutral",
        ),
    ] {
        install(
            d.path(),
            &format!("{}{lanes}", HEADER.replace("values", layout)),
        );
        let s = snapshot(d.path());
        let err = &s.types.broken[0];
        assert!(err.line.is_some() && err.reason.contains(fix), "{err:?}");
    }
}

#[test]
fn all_layouts_obey_occupied_positions() {
    let d = tempfile::tempdir().unwrap();
    let roughness =
        "variance_bake=true\nweights=[1,2,3,65535]\n[a]\nkind='roughness'\nfrom='_d'\nneutral=0";
    let dual = "[rg]\nkind='normal'\nfrom='_n'\n[ba]\nkind='direction'";
    for (layout, lanes, ok, bad) in [
        ("values", "[r]\nkind='height'", "r8", "bc6h_uf16"),
        ("values", "[g]\nkind='metallic'", "rg8", "bc4"),
        ("values", "[b]\nkind='gloss'", "bc1", "bc5"),
        ("values", roughness, "bc3", "rgb8"),
        ("normal_rgb", "[normal]\nfrom='_d'", "rgb8", "bc5"),
        ("normal_rgb", "[normal]\n[a]\nkind='opacity'", "bc7", "bc1"),
        ("normal_ag", "[normal]\n[b]\nkind='data'", "rgba8", "rgb8"),
        ("two_vectors", dual, "bc3", "bc5"),
    ] {
        for f in [ok, bad] {
            let header = HEADER.replace("values", layout).replace("bc7", f);
            install(d.path(), &format!("\u{feff}{header}{lanes}"));
            let s = snapshot(d.path());
            assert_eq!(
                s.types.broken.is_empty(),
                f == ok,
                "{layout} {f}: {:?}",
                s.types.broken
            );
            if f == bad {
                assert_eq!(s.types.broken[0].line, Some(4));
                continue;
            }
            let st = s.types.resolve("detail-pack").unwrap();
            let def = st.definition().unwrap();
            assert_eq!(def.layout.id(), layout);
            assert_eq!(def.variance_bake, lanes == roughness);
            if def.variance_bake {
                assert_eq!(def.weights, Some([1, 2, 3, 65535]));
                assert_eq!(def.neutral[3], Some(0));
                assert_eq!(def.from[3].as_deref(), Some("_d"));
            }
            let why = engine::type_file::export_error(st).unwrap();
            assert!(why.contains(layout) && why.contains("none"), "{why}");
        }
    }
}

#[test]
fn name_rules_size_limit_and_dependent_target() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::create_dir(root.join("targets")).unwrap();
    fs::write(root.join("targets/game.toml"), TARGET).unwrap();
    for text in [None, Some("bad=1"), Some(&" ".repeat(1024 * 1024 + 1)[..])] {
        if let Some(t) = text {
            install(root, t);
        }
        let s = snapshot(root);
        let e = &s.broken[0];
        assert_eq!(e.line, Some(8));
        assert!(
            e.reason.contains("detail-pack") && e.reason.contains("diffuse"),
            "{e:?}"
        );
        if text.is_some() {
            assert!(e.reason.contains(&s.types.broken[0].reason));
        }
    }
    let valid = format!("{HEADER}{VALUE}");
    install(root, &valid);
    let s = snapshot(root);
    assert!(s.broken.is_empty(), "{:?}", s.broken);
    let st = s.rules.values().next().unwrap().groups[0].slots[0].st;
    assert_eq!(st.info().builtin_index(), None);
    assert_eq!(st.info().channel_of(ChannelKind::Data), Some(3));
    for id in [
        "a.b",
        "Upper",
        "1foo",
        "_",
        "normal",
        "pbr",
        "bc3",
        "alpha",
        "cutout",
        "rdo",
        "mips",
        "file",
        "set",
        "subtype",
        &"a".repeat(65),
    ] {
        let path = root.join("types").join(format!("{id}.toml"));
        fs::write(&path, &valid).unwrap();
        let s = snapshot(root);
        assert!(
            s.types
                .broken
                .iter()
                .any(|b| b.file == path && b.reason.contains("Rename")),
            "{id}"
        );
        fs::remove_file(path).unwrap();
    }
}

fn request(root: &Path) -> BatchRequest {
    fs::create_dir_all(root.join("in/textures")).unwrap();
    image::ImageBuffer::from_pixel(16, 16, image::Rgba([10u8, 40, 50, 255]))
        .save(root.join("in/textures/wall.png"))
        .unwrap();
    let mut r = BatchRequest::new(vec![root.join("in")], root.join("out"), Target::Cs);
    r.targets_dir = Some(root.join("targets"));
    r.recursive = true;
    r
}

fn rep() -> Reporter {
    Reporter::new(Arc::new(VecSink::default()), "test")
}

#[test]
fn each_reference_resolves_or_says_where_to_fix_it() {
    let engine = Engine::new().unwrap();
    for (source, place) in [
        (
            "[files.'textures/wall.png']\nsubtype='detail-pack'",
            "wall.png",
        ),
        ("[subtypes.detail-pack]\nformat='bc3'", "subtypes"),
        ("[[rules]]\nmatch={}\nsubtype='detail-pack'", "rules"),
        (
            "[[rules]]\nmatch={subtypes=['detail-pack']}\noverrides={format='bc3'}",
            "rules",
        ),
        ("preset", "trial"),
        ("subtype=detail-pack", "--set"),
        ("file:**/wall.png.subtype=detail-pack", "--set"),
        ("subtype:detail-pack.format=bc3", "--set"),
        ("property", "--property"),
        ("group", "game.toml"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let mut r = request(root);
        match source {
            "property" => {
                r.ev = engine::ev_scope::EvScope::matching(vec!["detail-pack".parse().unwrap()])
                    .unwrap()
            }
            "group" => {
                // A bare name alone cannot select a group (XG1).
                fs::rename(
                    root.join("in/textures/wall.png"),
                    root.join("in/textures/wall_detailp.png"),
                )
                .unwrap();
                fs::create_dir(root.join("targets")).unwrap();
                fs::write(root.join("targets/game.toml"), TARGET).unwrap();
                r.target = Some("game".parse().unwrap());
            }
            "preset" => {
                let p = root.join("trial.toml");
                fs::write(&p,"schema_version=1\nid='trial'\nversion='1.0.0'\nbase='cs-quality'\n[subtypes.detail-pack]\nformat='bc3'").unwrap();
                r.preset_files.push(p);
                r.preset = Some("trial".into());
            }
            s if s.starts_with('[') => {
                let p = root.join("in/sdc.toml");
                fs::write(&p, s).unwrap();
                r.project_config = Some(p);
            }
            _ => r.overrides.push(parse_set(source).unwrap()),
        }
        for broken in [false, true] {
            if broken {
                install(root, "bad=1");
            }
            let why = engine
                .preflight(&r)
                .err()
                .unwrap_or_else(|| panic!("{source}"))
                .to_string();
            assert!(
                why.contains(place) && why.contains("detail-pack") && why.contains("diffuse"),
                "{source}: {why}"
            );
            if broken {
                assert!(why.contains("bad"), "{why}");
            }
        }
        install(root, &format!("{HEADER}{VALUE}"));
        engine
            .preflight(&r)
            .unwrap_or_else(|e| panic!("{source}: {e}"));
        if source == "property" {
            continue;
        }
        // Even a table or a scoped override that cannot itself assign the type must reach its job.
        let setting = source == "preset" || source.contains("format");
        if setting {
            r.overrides.push(parse_set("subtype=detail-pack").unwrap());
        }
        let plan = engine.plan(r, &rep(), &CancelToken::default()).unwrap();
        let job = &plan.jobs[0];
        assert_eq!(job.profile.subtype.id(), "detail-pack", "{source}");
        assert!(job.profile.subtype.definition().is_some());
        assert_eq!(
            job.profile.format,
            if setting || source == "group" {
                Format::Bc3
            } else {
                Format::Bc7
            },
            "{source}"
        );
        assert_eq!(
            job.warnings
                .iter()
                .filter(|w| w.message.contains("can't be exported yet"))
                .count(),
            1,
            "{source}"
        );
    }
}

#[test]
fn only_this_types_jobs_change_and_nothing_is_written() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = request(root);
    fs::copy(
        root.join("in/textures/wall.png"),
        root.join("in/textures/other.png"),
    )
    .unwrap();
    fs::create_dir(root.join("targets")).unwrap();
    fs::write(root.join("targets/game.toml"), TARGET).unwrap();
    r.target = Some("game".parse().unwrap());
    r.overrides = vec![
        parse_set("file:**/wall.png.subtype=detail-pack").unwrap(),
        parse_set("file:**/other.png.subtype=diffuse").unwrap(),
    ];
    let eng = Engine::new().unwrap();
    let cancel = CancelToken::default();
    let plan = |tail: &str| {
        install(root, &format!("{HEADER}{VALUE}{tail}"));
        let sink = Arc::new(VecSink::default());
        let p = eng
            .plan(r.clone(), &Reporter::new(sink.clone(), "test"), &cancel)
            .unwrap();
        assert!(format!("{:?}", sink.take()).contains("detail-pack"));
        assert_eq!(p.jobs.len(), 2);
        p
    };
    let before = plan("");
    let after = plan("# edit\n");
    for j in &before.jobs {
        let p = &j.profile;
        let custom = p.subtype.id() == "detail-pack";
        let q = &after
            .jobs
            .iter()
            .find(|k| k.profile.subtype.id() == p.subtype.id())
            .unwrap()
            .profile;
        assert_eq!(
            profile_sha256(p).unwrap() != profile_sha256(q).unwrap(),
            custom
        );
        assert_eq!(p.subtype != q.subtype, custom);
        assert_eq!(
            serde_json::to_value(p)
                .unwrap()
                .get("type_sha256")
                .is_some(),
            custom
        );
        if custom {
            assert_eq!(p.format, Format::Bc3);
            assert!(matches!(j.status, JobStatus::Blocked { .. }));
        }
    }
    let why = eng.run(after, &rep(), &cancel).err().unwrap().to_string();
    assert!(why.contains("values") && why.contains("none"), "{why}");
    assert!(!root.join("out").exists());
}

#[test]
fn partial_plan_uses_the_same_definition() {
    let d = tempfile::tempdir().unwrap();
    let mut r = request(d.path());
    install(d.path(), &format!("{HEADER}{VALUE}"));
    let s = Session::new().unwrap();
    let cancel = CancelToken::default();
    r.project_config_inline = Some(Default::default());
    s.plan_and_keep(r.clone(), &rep(), &cancel).unwrap();
    let file = "textures/wall.png";
    let edit: toml::Table = toml::from_str("subtype='detail-pack'").unwrap();
    r.project_config_inline
        .as_mut()
        .unwrap()
        .files
        .insert(file.into(), serde_json::to_value(&edit).unwrap());
    let changed = [(file.into(), Some(edit))];
    let fast = s.replan_sets(&r, &changed, &rep(), &cancel).unwrap();
    let full = s.plan(r.clone(), &rep(), &cancel).unwrap();
    assert_eq!(
        serde_json::to_value(&fast.plan.jobs).unwrap(),
        serde_json::to_value(&full.jobs).unwrap()
    );
    install(d.path(), &format!("{HEADER}{VALUE}# changed"));
    assert!(s.replan_sets(&r, &changed, &rep(), &cancel).is_err());
}

#[test]
fn cleaning_unrelated_errors_preserves_all_references() {
    use engine::config_clean::{typed_config, typed_preset, Origin};
    let tables="bogus=1\n[subtypes.missing-map]\nformat='bc3'\n[[rules]]\nmatch={subtypes=['missing-map']}\nsubtype='other-map'\n";
    let project = format!("{tables}[files.'x.png']\nsubtype='missing-map'\n");
    let (config, skips) =
        typed_config(project.parse().unwrap(), Origin::Project, "sdc.toml").unwrap();
    assert_eq!(skips.len(), 1, "{skips:?}");
    assert_eq!(config.files["x.png"]["subtype"], "missing-map");
    let preset = format!("schema_version=1\nid='trial'\nversion='1'\nbase='cs-quality'\n{tables}");
    let (p, skips) = typed_preset(preset.parse().unwrap(), "trial.toml").unwrap();
    assert_eq!(skips.len(), 1, "{skips:?}");
    for (tables, rules) in [(&p.subtypes, &p.rules), (&config.subtypes, &config.rules)] {
        assert_eq!(tables.keys().next().unwrap().id(), "missing-map");
        assert_eq!(rules[0].subtype.unwrap().id(), "other-map");
        assert_eq!(rules[0].matcher.subtypes[0].id(), "missing-map");
    }
}

#[test]
fn file_bytes_and_spelling_both_belong_to_a_handle() {
    use std::collections::{BTreeSet, HashSet};
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let text = format!("{HEADER}{VALUE}");
    install(root, &text);
    let first = snapshot(root);
    let old = first.types.resolve("detail-pack").unwrap();
    let again = snapshot(root).types.resolve("detail-pack").unwrap();
    assert_eq!(old, again);
    install(root, &format!("\u{feff}{text}"));
    let edited = snapshot(root);
    let next = edited.types.resolve("detail-pack").unwrap();
    assert_eq!(
        old.definition().unwrap().sha256,
        engine::publish::sha256_hex(text.as_bytes())
    );
    assert_eq!(
        old.cmp(&next),
        old.definition()
            .unwrap()
            .sha256
            .cmp(&next.definition().unwrap().sha256)
    );
    assert!(first
        .types
        .changed(&edited.types, std::iter::once(old))
        .is_some());
    let from = root.join("types/detail-pack.toml");
    let to = root.join("types/new-name.toml");
    fs::rename(&from, &to).unwrap();
    let renamed = snapshot(root);
    assert_eq!(
        edited.types.changed(&renamed.types, std::iter::once(next)),
        Some(from)
    );
    let other = renamed.types.resolve("new-name").unwrap();
    assert_eq!(
        [old, again, next, other]
            .into_iter()
            .collect::<HashSet<_>>()
            .len(),
        3
    );
    assert_eq!(
        [old, again, next, other]
            .into_iter()
            .collect::<BTreeSet<_>>()
            .len(),
        3
    );
    fs::remove_file(&to).unwrap();
    assert_eq!(
        renamed
            .types
            .changed(&snapshot(root).types, std::iter::once(other)),
        Some(to)
    );
}
