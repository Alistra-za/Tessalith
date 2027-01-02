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
        (
            "two_vectors",
            "variance_bake=true\n[rg]\nkind='normal'\n[ba]\nkind='normal'",
            "roughness",
        ),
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
            assert_eq!(engine::type_file::export_error(st), None);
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
    }
}

#[test]
fn only_this_types_jobs_change_and_are_rewritten() {
    for definition in [
        format!("{HEADER}{VALUE}"),
        ag(),
        dual("direction", "normal"),
    ] {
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
            install(root, &format!("{definition}{tail}"));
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
                assert_eq!(
                    p.format,
                    if definition.contains("rgba8") {
                        Format::Rgba8
                    } else {
                        Format::Bc3
                    }
                );
                assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
            }
        }
        let run = |text| eng.run(plan(text), &rep(), &cancel).unwrap();
        assert_eq!(run("").converted, 2);
        assert_eq!(run("").up_to_date, 2);
        let sum = run("# edit\n");
        assert_eq!((sum.converted, sum.up_to_date), (1, 1));
    }
}

#[test]
fn partial_plan_uses_the_same_definition() {
    for definition in [
        format!("{HEADER}{VALUE}"),
        ag(),
        dual("direction", "normal"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut r = request(d.path());
        install(d.path(), &definition);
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

fn fixture(root: &Path, w: u32, h: u32, definition: &str) -> BatchRequest {
    let mut r = request(root);
    if w < 4 || h < 4 {
        r.allow.insert(engine::codes::Code::DimSmall);
    }
    install(root, definition);
    image::ImageBuffer::from_fn(w, h, |x, y| image::Rgba(sample(x, y)))
        .save(root.join("in/textures/wall.png"))
        .unwrap();
    r.overrides.push(parse_set("subtype=detail-pack").unwrap());
    r
}
fn sample(x: u32, y: u32) -> [u8; 4] {
    [
        x * 37 + y * 17,
        79 + x * 21 + y * 13,
        227 + x * 41 + y * 23,
        125 + x * 7 + y * 53,
    ]
    .map(|v| v as u8)
}
fn plan(r: BatchRequest) -> Plan {
    Engine::new()
        .unwrap()
        .plan(r, &rep(), &CancelToken::default())
        .unwrap()
}
fn export(r: BatchRequest) -> Vec<u8> {
    let p = plan(r);
    let j = &p.jobs[0];
    assert_eq!(
        j.status,
        JobStatus::Ready,
        "{} {:?}",
        j.profile.subtype.id(),
        j.warnings
    );
    let path = j.output.clone();
    let s = Engine::new()
        .unwrap()
        .run(p, &rep(), &CancelToken::default())
        .unwrap();
    assert_eq!(
        (s.converted, s.failed, s.validation_failed),
        (1, 0, 0),
        "{s:?}"
    );
    fs::read(path).unwrap()
}
fn levels(bytes: &[u8]) -> Vec<(u32, u32, Vec<[u8; 4]>)> {
    let d = engine::dds::read_dds(bytes).unwrap();
    d.levels
        .into_iter()
        .map(|(w, h, r)| {
            let engine::decode::Decoded::Ldr(p) =
                engine::decode::decode_level(d.format, w, h, &d.data[r]).unwrap()
            else {
                panic!()
            };
            (w, h, p)
        })
        .collect()
}
fn values(k: [&str; 4]) -> String {
    let mut text = HEADER.replace("bc7", "rgba8");
    for (lane, kind) in ["r", "g", "b", "a"].into_iter().zip(k) {
        if !kind.is_empty() {
            use std::fmt::Write;
            writeln!(text, "[{lane}]\nkind='{kind}'").unwrap();
        }
    }
    text
}

#[test]
fn hints_and_category_boundaries() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = request(root);
    r.overrides.push(parse_set("subtype=difuse").unwrap());
    let why = Engine::new()
        .unwrap()
        .preflight(&r)
        .err()
        .unwrap()
        .to_string();
    assert!(
        why.to_lowercase().contains("did you mean") && why.contains("diffuse"),
        "{why}"
    );
    let preset = root.join("trial.toml");
    let settings="format='bc5'\nalpha.policy='remove'\ncolor.content='srgb'\nencoder.effort='fast'\nmips.variance_bake=true\nencoder.channel_guard.g=true\nencoder.bc7_weights='alpha2'\n";
    fs::write(&preset,format!("schema_version=1\nid='trial'\nversion='1'\nbase='cs-quality'\n[categories.data]\n{settings}[categories.normal]\n{settings}")).unwrap();
    for def in [
        values(["metallic", "data", "data", "metallic"]),
        format!(
            "{}[normal]\n[a]\nkind='metallic'",
            HEADER
                .replace("values", "normal_rgb")
                .replace("bc7", "rgba8")
        ),
    ] {
        let mut r = fixture(root, 32, 32, &def);
        r.preset_files.push(preset.clone());
        r.preset = Some("trial".into());
        let p = plan(r.clone());
        let j = &p.jobs[0];
        let a = &j.profile;
        assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
        assert_eq!(
            (a.format, a.color.content, a.alpha.policy, a.encoder.effort),
            (
                Format::Rgba8,
                ColorContent::Linear,
                AlphaPolicy::Data,
                Effort::Fast
            )
        );
        assert_eq!(
            a.encoder.channel_guard.mask(),
            u8::from(def.contains("[r]"))
        );
        assert!(a.alpha.exact_opaque);
        assert!(j.suggestions.is_empty());
        assert_eq!(a.encoder.bc7_weights, None);
        r.overrides.push(parse_set("format=bc5").unwrap());
        let p = plan(r);
        assert!(
            matches!(p.jobs[0].status, JobStatus::Error { .. }),
            "{:?}",
            p.jobs[0].warnings
        );
    }
}

#[test]
fn files_and_presets_keep_the_near_name() {
    for preset in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let mut r = request(root);
        if preset {
            let path = root.join("trial.toml");
            fs::write(&path,"schema_version=1\nid='trial'\nversion='1'\nbase='cs-quality'\n[subtypes.difuse]\nformat='bc7'").unwrap();
            r.preset_files.push(path);
            r.preset = Some("trial".into());
        } else {
            let path = root.join("in/sdc.toml");
            fs::write(&path, "[files.'textures/wall.png']\nsubtype='difuse'").unwrap();
            r.project_config = Some(path);
        }
        let why = Engine::new()
            .unwrap()
            .preflight(&r)
            .err()
            .unwrap()
            .to_string();
        assert!(why.contains("did you mean 'diffuse'"), "{why}");
    }
}

#[test]
fn texture_specific_variance_and_no_rdo() {
    let d = tempfile::tempdir().unwrap();
    let mut r = fixture(
        d.path(),
        32,
        32,
        &values(["roughness", "data", "gloss", "data"]).replace("rgba8", "bc7"),
    );
    let preset = d.path().join("trial.toml");
    fs::write(&preset, "schema_version=1\nid='trial'\nversion='1'\nbase='cs-quality'\n[categories.data]\nmips.variance_bake=true\n").unwrap();
    r.preset_files.push(preset);
    r.preset = Some("trial".into());
    let p = plan(r.clone());
    assert!(!p.jobs[0].profile.bakes_variance());
    let plain = export(r.clone());
    r.overrides.push(parse_set("encoder.rdo=strong").unwrap());
    let p = plan(r.clone());
    let j = &p.jobs[0];
    assert!(
        j.warnings.iter().any(|w| w.message.contains("RDO")),
        "{:?}",
        j.warnings
    );
    assert_eq!(plain, export(r));
}

#[test]
fn undeclared_lanes_only_warn_when_data_changes() {
    let d = tempfile::tempdir().unwrap();
    let r = fixture(d.path(), 16, 16, &values(["", "opacity", "", ""]));
    let p = plan(r.clone());
    let notes = &p.jobs[0].warnings;
    assert_eq!(
        notes
            .iter()
            .filter(|w| w.message.contains("undeclared")
                && w.message.contains("255")
                && w.message.contains("var"))
            .count(),
        1,
        "{notes:?}"
    );
    for (color, loss) in [
        ([0u8, 17, 0, 255], false),
        ([1, 17, 0, 255], true),
        ([0, 17, 0, 254], true),
    ] {
        image::ImageBuffer::from_pixel(16, 16, image::Rgba(color))
            .save(d.path().join("in/textures/wall.png"))
            .unwrap();
        let p = plan(r.clone());
        assert_eq!(
            p.jobs[0]
                .warnings
                .iter()
                .any(|w| w.message.contains("undeclared")),
            loss,
            "{color:?}"
        );
    }
    for (_, _, pixels) in levels(&export(r)) {
        for [r, _, b, a] in pixels {
            assert_eq!((r, b, a), (0, 0, 255));
        }
    }
}

// Reference in f64. Pixel centres for enlargement and exact interval overlap for reduction.
// Never quantise the input of a later level. Rounding an f32 tie may move the nearest code by one.
fn taps(i: u32, n: u32, m: u32) -> Vec<(u32, f64)> {
    let scale = n as f64 / m as f64;
    if n < m {
        let x = ((i as f64 + 0.5) * scale - 0.5).clamp(0., (n - 1) as f64);
        vec![
            (x.floor() as u32, 1. - x.fract()),
            (x.ceil() as u32, x.fract()),
        ]
    } else {
        let (a, b) = (i as f64 * scale, (i + 1) as f64 * scale);
        (a.floor() as u32..b.ceil() as u32)
            .map(|j| (j, ((j as f64 + 1.).min(b) - (j as f64).max(a)) / scale))
            .collect()
    }
}
#[test]
fn scalar_reference_all_lanes_and_levels() {
    let kinds = [
        "data",
        "metallic",
        "roughness",
        "height",
        "gloss",
        "opacity",
    ];
    for k in (0..6)
        .map(|i| std::array::from_fn(|c| kinds[(c + i) % 6]))
        .chain([["gloss", "roughness", "roughness", "gloss"]])
    {
        for (w, h) in [(37, 21), (31, 31), (1, 8)] {
            let d = tempfile::tempdir().unwrap();
            let mut r = fixture(d.path(), w, h, &values(k));
            r.overrides.push(parse_set("mips.edge=clamp").unwrap());
            let chain = levels(&export(r));
            assert_eq!(chain.last().map(|(a, b, _)| (*a, *b)), Some((1, 1)));
            if w == 31 {
                assert_eq!(chain[0].0, 32);
            }
            for (c, kind) in k.into_iter().enumerate() {
                let mut prev = Vec::new();
                for y in 0..h {
                    for x in 0..w {
                        let a = sample(x, y)[c] as f64 / 255.;
                        prev.push(match kind {
                            "roughness" => a * a,
                            "gloss" => (1. - a) * (1. - a),
                            _ => a,
                        });
                    }
                }
                let (mut sw, mut sh) = (w, h);
                for &(tw, th, ref pixels) in &chain {
                    let mut next = Vec::new();
                    for y in 0..th {
                        for x in 0..tw {
                            let mut a = 0.;
                            for (j, v) in taps(y, sh, th) {
                                for (i, u) in taps(x, sw, tw) {
                                    a += prev[(j * sw + i) as usize] * u * v;
                                }
                            }
                            let out = match kind {
                                "roughness" => a.sqrt(),
                                "gloss" => 1. - a.sqrt(),
                                _ => a,
                            };
                            let expected = (out * 255.).round() as u8;
                            let got = pixels[next.len()][c];
                            assert!(
                                got.abs_diff(expected) <= 1,
                                "{w}x{h} {tw}x{th} {x},{y} lane {c} {kind}: {got} vs {expected}"
                            );
                            next.push(a);
                        }
                    }
                    prev = next;
                    (sw, sh) = (tw, th);
                }
            }
        }
    }
}

// Same storage, same switches. Reading the ladders through encode_level also exercises
// thin and odd-size sources without a game's dimension/slot checks at assignment.
#[test]
fn built_in_file_copies() {
    use engine::{encode, image::Rgba32F, mips, ops, quantize};
    let d = tempfile::tempdir().unwrap();
    let reg = engine::presets::PresetRegistry::builtin().unwrap();
    let one = values(["data", "", "", ""]).replace("rgba8", "r8");
    let normal = HEADER
        .replace("bc7", "rgba8")
        .replace("values", "normal_rgb")
        + "[normal]\n[a]\nkind='data'\n";
    for (id, file) in [
        ("hair_normal_flow", dual("normal", "direction")),
        ("generic_data", values(["data"; 4])),
        (
            "generic_two_channel",
            values(["data", "data", "", ""]).replace("rgba8", "rg8"),
        ),
        (
            "complex_material",
            values(["data", "gloss", "metallic", "height"]),
        ),
        ("rmaos", values(["roughness", "metallic", "data", "data"])),
        ("skin_rfaos", values(["roughness", "data", "data", "data"])),
        ("height", one.replace("data", "height")),
        ("gray", one.clone()),
        ("envmask", one.clone()),
        ("msn_specular", one.clone()),
        ("projected_noise", one.clone()),
        ("skin_sk", one),
        ("normal", normal.clone()),
        ("pbr_normal", normal.clone()),
        ("landscape_normal", normal.clone()),
        ("detail_normal", normal.clone()),
        ("skin_wet", normal.clone()),
        ("skin_detail", normal.clone()),
        ("coat_normal", normal.replace("data", "roughness")),
    ] {
        install(d.path(), &file);
        let copy = snapshot(d.path()).types.resolve("detail-pack").unwrap();
        let builtin = Subtype::from_id(id).unwrap();
        let mut base = reg.profile("cs-quality", Target::Cs, copy).unwrap();
        base.mips.variance_bake = Some(id == "coat_normal");
        if id == "complex_material" {
            base.alpha.parallax = Some(true);
        }
        let mut original = base.clone();
        original.subtype = builtin;
        original.category = builtin.category();
        original.type_sha256 = None;
        for (w, h) in [(64, 64), (37, 21), (1, 8)] {
            let mut src = Rgba32F::new(w, h, [0.; 4]);
            for y in 0..h {
                for x in 0..w {
                    *src.at_mut(x, y) = sample(x, y).map(|v| v as f32 / 255.);
                }
            }
            let chain = |p: &Profile| {
                let work = ops::preprocess(src.clone(), p);
                mips::build_chain(&work, p)
                    .iter()
                    .map(|level| {
                        let input = quantize::to_encoder_input(level, &work, p);
                        encode::encode_level(
                            &input,
                            level.width,
                            level.height,
                            p,
                            &Default::default(),
                        )
                        .unwrap()
                    })
                    .collect::<Vec<_>>()
            };
            let a = chain(&original);
            let b = chain(&base);
            assert_eq!(a.len(), b.len());
            // PS3 preserves the plain last gloss for the shader's classification.
            // Like coat A, it also resizes as stored.
            if id == "complex_material" {
                assert_ne!(a.last(), b.last());
                for (i, (l, r)) in a.iter().zip(&b).enumerate() {
                    if w != 37 && i + 1 < a.len() {
                        assert_eq!(l, r);
                    }
                    for (x, y) in l.as_chunks::<4>().0.iter().zip(r.as_chunks::<4>().0.iter()) {
                        assert_eq!((x[0], &x[2..]), (y[0], &y[2..]));
                    }
                }
                continue;
            }
            // PR7 deliberately resizes coat A as stored. All other sizes and all
            // other types must agree all the way down to the last level.
            if id == "coat_normal" && w == 37 {
                assert_ne!(a[0], b[0]);
                assert!(a.iter().zip(&b).all(|(l, r)| l
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(r.as_chunks::<4>().0.iter())
                    .all(|(x, y)| x[..3] == y[..3])));
                continue;
            }
            for (i, (x, y)) in a.iter().zip(&b).enumerate() {
                assert!(x == y, "{id} {w}x{h} mip {i}");
            }
        }
    }
}

#[test]
fn normal_green_and_variance_affect_only_the_right_channels() {
    let d = tempfile::tempdir().unwrap();
    for kind in ["gloss", "roughness"] {
        let def = format!(
            "{}[normal]\n[a]\nkind='{kind}'",
            HEADER
                .replace("bc7", "rgba8")
                .replace("values", "normal_rgb")
        );
        let mut r = fixture(d.path(), 32, 32, &def);
        r.overrides
            .push(parse_set("mips.normal_base=keep").unwrap());
        let raw = levels(&export(r.clone()));
        r.overrides
            .push(parse_set("channels.flip_green=true").unwrap());
        let flip = levels(&export(r.clone()));
        r.overrides
            .push(parse_set("mips.variance_bake=true").unwrap());
        let baked = levels(&export(r));
        let mut changed = false;
        for (i, (_, _, px)) in raw.iter().enumerate() {
            for (j, a) in px.iter().enumerate() {
                let b = flip[i].2[j];
                let c = baked[i].2[j];
                let len = a[..3]
                    .iter()
                    .map(|v| (*v as f64 / 127.5 - 1.).powi(2))
                    .sum::<f64>()
                    .sqrt();
                assert!((len - 1.).abs() < 0.008, "{a:?}");
                assert!(a[1].abs_diff(255 - b[1]) <= 1);
                assert_eq!(a[3], b[3]);
                assert_eq!(b[..3], c[..3]);
                if i == 0 {
                    assert_eq!(b, c);
                } else if b[3] != c[3] {
                    changed = true;
                    assert_eq!(c[3] > b[3], kind == "roughness");
                }
            }
        }
        assert!(changed, "{kind}");
    }
}

#[test]
fn unique_normal_bakes_all_declared_receivers() {
    let d = tempfile::tempdir().unwrap();
    let def = values(["roughness", "gloss", "opacity", "roughness"])
        .replace("[r]", "variance_bake=true\n[r]");
    let mut r = fixture(d.path(), 32, 32, &def);
    let missing = plan(r.clone());
    assert!(
        missing.jobs[0]
            .warnings
            .iter()
            .any(|w| w.message.contains("normal")),
        "{:?}",
        missing.jobs[0].warnings
    );
    r.overrides = vec![
        parse_set("file:**/wall.png.subtype=detail-pack").unwrap(),
        parse_set("file:**/wall_n.png.subtype=normal").unwrap(),
    ];
    let dir = d.path().join("in/textures");
    fs::copy(dir.join("wall.png"), dir.join("wall_n.png")).unwrap();
    let run = |r| {
        let p = plan(r);
        let j = p
            .jobs
            .iter()
            .find(|j| j.profile.subtype.is_custom())
            .unwrap();
        let path = j.output.clone();
        assert_eq!(
            j.bake.is_some(),
            j.profile.bakes_variance(),
            "{:?}",
            j.warnings
        );
        let s = Engine::new()
            .unwrap()
            .run(p, &rep(), &CancelToken::default())
            .unwrap();
        assert_eq!(s.failed, 0);
        levels(&fs::read(path).unwrap())
    };
    let on = run(r.clone());
    for normal in ["msn", "hair_normal_flow"] {
        let mut alt = r.clone();
        alt.overrides[1] = parse_set(&format!("file:**/wall_n.png.subtype={normal}")).unwrap();
        alt.allow.insert(engine::codes::Code::LossAlphaData);
        let p = plan(alt);
        let job = p
            .jobs
            .iter()
            .find(|j| j.profile.subtype.is_custom())
            .unwrap();
        assert!(
            job.bake.is_some(),
            "{normal}: {:?}",
            p.jobs.iter().map(|j| &j.warnings).collect::<Vec<_>>()
        );
        let lengths = job.bake.as_ref().unwrap().load_lengths().unwrap();
        assert!(lengths.levels.last().unwrap().len[0] < 1.);
    }
    for (source, skip) in [
        (ag(), None),
        (dual("normal", "direction"), None),
        (dual("direction", "normal"), None),
        (dual("normal", "normal"), Some("several normal maps")),
        (dual("direction", "direction"), Some("no normal map")),
    ] {
        fs::write(d.path().join("types/slope.toml"), source).unwrap();
        let mut alt = r.clone();
        alt.overrides[1] = parse_set("file:**/wall_n.png.subtype=slope").unwrap();
        let p = plan(alt);
        let receiver = p
            .jobs
            .iter()
            .find(|j| j.profile.subtype.id() == "detail-pack")
            .unwrap();
        if let Some(reason) = skip {
            assert!(
                receiver.bake.is_none()
                    && receiver.warnings.iter().any(|w| w.message.contains(reason)),
                "{:?}",
                receiver.warnings
            );
        } else {
            let lengths = receiver.bake.as_ref().unwrap().load_lengths().unwrap();
            assert!(lengths.levels.last().unwrap().len[0] < 1.);
        }
    }
    let mut off = r.clone();
    off.overrides
        .push(parse_set("file:**/wall.png.mips.variance_bake=false").unwrap());
    let plain = run(off);
    let (a, b) = (on.last().unwrap().2[0], plain.last().unwrap().2[0]);
    assert!(
        a[0] > b[0] && a[1] < b[1] && a[2] == b[2] && a[3] > b[3],
        "{a:?} {b:?}"
    );
    fs::copy(dir.join("wall.png"), dir.join("wall_s.png")).unwrap();
    r.overrides
        .push(parse_set("file:**/wall_s.png.subtype=detail_normal").unwrap());
    let p = plan(r);
    let j = p
        .jobs
        .iter()
        .find(|j| j.profile.subtype.is_custom())
        .unwrap();
    assert!(
        j.bake.is_none() && j.warnings.iter().any(|w| w.message.contains("normal")),
        "{:?}",
        j.warnings
    );
}

#[test]
fn group_uses_the_slots_for_storage_and_baking_even_on_vanilla() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = fixture(
        root,
        32,
        32,
        &values(["roughness", "gloss", "", "opacity"]).replace("[r]", "variance_bake=true\n[r]"),
    );
    r.overrides.clear();
    let dir = root.join("in/textures");
    fs::rename(dir.join("wall.png"), dir.join("wall_detailp.png")).unwrap();
    fs::copy(dir.join("wall_detailp.png"), dir.join("wall_ripple.png")).unwrap();
    fs::write(
        root.join("types/slope.toml"),
        format!("{}[normal]\n", HEADER.replace("values", "normal_rgb")),
    )
    .unwrap();
    fs::create_dir(root.join("targets")).unwrap();
    fs::write(
        root.join("targets/game.toml"),
        TARGET.replace(
            "true}]",
            "true},{suffix='_ripple',type='slope',required=true}]",
        ),
    )
    .unwrap();
    r.target = Some("game".parse().unwrap());
    let p = plan(r);
    assert_eq!(p.jobs.len(), 2);
    for j in &p.jobs {
        assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
        if j.profile.subtype.id() == "slope" {
            assert_eq!(j.profile.format, Format::Bc1);
        } else {
            assert_eq!(
                j.bake.as_ref().unwrap().normal_profile.subtype.id(),
                "slope"
            );
        }
    }
    let s = Engine::new()
        .unwrap()
        .run(p, &rep(), &CancelToken::default())
        .unwrap();
    assert_eq!(s.converted, 2);
}

#[test]
fn constant_alpha_survives_each_ceiling_and_weights_reach_bc7() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::create_dir(root.join("targets")).unwrap();
    let definition = values(["roughness", "metallic", "data", "metallic"])
        .replace("rgba8", "bc7")
        .replace("[r]", "weights=[4000,3,600,5]\n[r]");
    let mut r = fixture(root, 32, 32, &definition);
    image::ImageBuffer::from_fn(32, 32, |x, y| {
        let [r, _, b, _] = sample(x, y);
        image::Rgba([r, if x < 16 { 0 } else { 255 }, b, 255])
    })
    .save(root.join("in/textures/wall.png"))
    .unwrap();
    r.target = Some("game".parse().unwrap());
    for ceiling in ["bc3", "bc5", "bc7", "bc6h"] {
        install(root, &definition);
        r.output_root = root.join(ceiling);
        fs::write(
            root.join("targets/game.toml"),
            TARGET
                .split("[[group]]")
                .next()
                .unwrap()
                .replace("bc3", ceiling),
        )
        .unwrap();
        let p = plan(r.clone());
        let j = &p.jobs[0];
        assert!(j.profile.format.has_alpha(), "{:?}", j.profile.format);
        let bytes = export(r.clone());
        for [_, g, _, a] in &levels(&bytes)[0].2 {
            assert_eq!(*a, 255);
            if matches!(ceiling, "bc7" | "bc6h") {
                assert!([0, 255].contains(g), "{g}");
            }
        }
        if matches!(ceiling, "bc7" | "bc6h") {
            install(root, &definition.replace("4000,3,600,5", "1,1,1,1"));
            assert_ne!(bytes, export(r.clone()));
        } else {
            assert!(
                j.warnings.iter().any(|w| w.message.contains("weights")),
                "{:?}",
                j.warnings
            );
        }
    }
}

#[test]
fn every_bc7_route_uses_the_same_tuple() {
    use engine::{
        encode::{encode_level, Bc7Route, EncodeCtx},
        quantize::EncoderInput,
    };
    let d = tempfile::tempdir().unwrap();
    let input = EncoderInput::Ldr((0..256).map(|i| sample(i % 16, i / 16)).collect());
    let text = HEADER.replace("values", "normal_rgb");
    let encode = |weights: &str| {
        let def = format!("{text}{weights}\n[normal]\n[a]\nkind='data'");
        let p = plan(fixture(d.path(), 16, 16, &def));
        let profile = &p.jobs[0].profile;
        let call = |route| {
            encode_level(
                &input,
                16,
                16,
                profile,
                &EncodeCtx {
                    route,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let bytes = call(Bc7Route::Std);
        for route in [Bc7Route::Nm, Bc7Route::Pdm, Bc7Route::PdmSigned] {
            assert!(bytes == call(route), "{route:?}");
        }
        bytes
    };
    let equal = encode("");
    assert!(equal == encode("weights=[1,1,1,1]"));
    assert!(equal != encode("weights=[600,1,11,1550]"));
}

fn ag() -> String {
    format!(
        "{}[normal]\n[r]\nkind='roughness'\n[b]\nkind='gloss'\n",
        HEADER
            .replace("values", "normal_ag")
            .replace("bc7", "rgba8")
    )
}

fn dual(rg: &str, ba: &str) -> String {
    format!(
        "{}[rg]\nkind='{rg}'\n[ba]\nkind='{ba}'\n",
        HEADER
            .replace("values", "two_vectors")
            .replace("bc7", "rgba8")
    )
}

fn rebuilt_code(a: u8, g: u8) -> u8 {
    let x = f64::from(a) / 127.5 - 1.;
    let y = f64::from(g) / 127.5 - 1.;
    ((1. + (1. - x * x - y * y).max(0.).sqrt()) * 127.5).round() as u8
}

#[test]
fn ag_vectors_match_rgb_and_scalars_match_values() {
    for (w, h) in [(64, 64), (37, 21), (31, 31), (1, 8)] {
        for flip in [false, true] {
            let get = |def: &str, rgb: bool, bake: bool| {
                let d = tempfile::tempdir().unwrap();
                let mut r = fixture(d.path(), w, h, def);
                image::ImageBuffer::from_fn(w, h, |x, y| {
                    let [r, g, b, a] = sample(x, y);
                    // Author valid XY in the disk. Z is implicit in AG and explicit in RGB.
                    let (a, g) = (64 + a / 2, 64 + g / 2);
                    let z = rebuilt_code(a, g);
                    image::Rgba(if rgb { [a, g, z, b] } else { [r, g, b, a] })
                })
                .save(d.path().join("in/textures/wall.png"))
                .unwrap();
                if flip && !def.contains("values") {
                    r.overrides
                        .push(parse_set("channels.flip_green=true").unwrap());
                }
                if bake {
                    r.overrides
                        .push(parse_set("mips.variance_bake=true").unwrap());
                }
                let p = plan(r.clone());
                let j = &p.jobs[0];
                let bytes = levels(&export(r));
                if def.contains("normal_ag") {
                    let preview = Session::new()
                        .unwrap()
                        .preview(j, 128, &CancelToken::default())
                        .unwrap();
                    assert!(preview.normal_len.is_empty());
                    for (l, (_, _, pixels)) in preview.source.levels.iter().zip(&bytes) {
                        for (raw, q) in l.px.iter().zip(pixels) {
                            assert_eq!(raw.map(engine::quantize::unorm8), *q);
                        }
                    }
                }
                bytes
            };
            let vectors = get(
                &ag().replace("normal_ag", "normal_rgb").replace(
                    "[r]\nkind='roughness'\n[b]\nkind='gloss'",
                    "[a]\nkind='data'",
                ),
                true,
                false,
            );
            let scalars = get(&values(["roughness", "", "gloss", ""]), false, false);
            let plain = get(&ag(), false, false);
            let baked = get(&ag(), false, true);
            let mut widened = [false; 2];
            for (i, (_, _, pixels)) in plain.iter().enumerate() {
                for (j, &[r, g, b, a]) in pixels.iter().enumerate() {
                    let n = vectors[i].2[j];
                    let v = scalars[i].2[j];
                    assert!(
                        a.abs_diff(n[0]) <= 1
                            && g.abs_diff(n[1]) <= 1
                            && rebuilt_code(a, g).abs_diff(n[2]) <= 1,
                        "{w}x{h} mip {i} {j} {a},{g} vs {n:?}"
                    );
                    assert_eq!([r, b], [v[0], v[2]]);
                    let [br, bg, bb, ba] = baked[i].2[j];
                    assert_eq!([bg, ba], [g, a]);
                    assert!(br >= r && bb <= b);
                    widened[0] |= br > r;
                    widened[1] |= bb < b;
                }
            }
            assert_eq!(widened, [true; 2]);
        }
    }
}

// Independent f64 reference. Half vectors stay unnormalised in the box pyramid.
// Only resize and the emitted levels project them back to their unit sphere or circle.
fn vector_reference(
    src: &[[u8; 4]],
    size: (u32, u32),
    dims: &[(u32, u32)],
    pos: usize,
    normal: bool,
    flip: bool,
) -> Vec<Vec<[u8; 2]>> {
    let unit = |[x, y, z]: [f64; 3], emit: bool| {
        let len = (x * x + y * y + z * z).sqrt();
        if normal && len <= 1e-8 {
            [0., 0., 1.]
        } else if !normal && len < 0.02 {
            [0., f64::from(u8::from(emit)), 0.]
        } else {
            [x / len, y / len, z / len]
        }
    };
    let mut prev: Vec<_> = src
        .iter()
        .map(|p| {
            let x = f64::from(p[pos]) / 127.5 - 1.;
            let y = (f64::from(p[pos + 1]) / 127.5 - 1.) * if normal && flip { -1. } else { 1. };
            if normal {
                [x, y, (1. - x * x - y * y).max(0.).sqrt()]
            } else if x * x + y * y < 0.0004 {
                [0.; 3]
            } else {
                [x, y, 0.]
            }
        })
        .collect();
    let (mut w, mut h) = size;
    let mut result = Vec::new();
    for (i, &(tw, th)) in dims.iter().enumerate() {
        if (w, h) != (tw, th) {
            let mut next = Vec::new();
            for y in 0..th {
                for x in 0..tw {
                    let mut mean = [0.; 3];
                    for (j, v) in taps(y, h, th) {
                        for (k, u) in taps(x, w, tw) {
                            for (a, p) in mean.iter_mut().zip(prev[(j * w + k) as usize]) {
                                *a += p * u * v;
                            }
                        }
                    }
                    next.push(if i == 0 { unit(mean, false) } else { mean });
                }
            }
            prev = next;
            (w, h) = (tw, th);
        }
        result.push(
            prev.iter()
                .map(|&v| {
                    let [x, y, _] = unit(v, true);
                    [x, y].map(|a| ((a + 1.) * 127.5).round() as u8)
                })
                .collect(),
        );
    }
    result
}

#[test]
fn both_vector_halves_filter_in_their_own_domain() {
    for rg in ["direction", "normal"] {
        for ba in ["direction", "normal"] {
            for (w, h) in [(37, 21), (31, 31), (1, 8), (1, 1)] {
                for flip in [false, true] {
                    let d = tempfile::tempdir().unwrap();
                    let mut r = fixture(d.path(), w, h, &dual(rg, ba));
                    let img = image::ImageBuffer::from_fn(w, h, |x, y| {
                        image::Rgba(match (x, y) {
                            (0, 0) => [128, 128, 128, 128],
                            (0, 2) => [255, 0, 255, 255],
                            (0, 3) => [0, 255, 0, 0],
                            _ => sample(x, y),
                        })
                    });
                    let src: Vec<_> = img.pixels().map(|p| p.0).collect();
                    img.save(d.path().join("in/textures/wall.png")).unwrap();
                    r.overrides.push(parse_set("mips.edge=clamp").unwrap());
                    if flip {
                        r.overrides
                            .push(parse_set("channels.flip_green=true").unwrap());
                    }
                    let got = levels(&export(r));
                    let dims: Vec<_> = got.iter().map(|(w, h, _)| (*w, *h)).collect();
                    assert_eq!(dims.last(), Some(&(1, 1)));
                    for (pos, kind) in [(0, rg), (2, ba)] {
                        let expected =
                            vector_reference(&src, (w, h), &dims, pos, kind == "normal", flip);
                        for (i, (_, _, pixels)) in got.iter().enumerate() {
                            for (q, v) in pixels.iter().zip(&expected[i]) {
                                // One output code for f32 interpolation and rounding.
                                assert!(
                                    q[pos].abs_diff(v[0]) <= 1 && q[pos + 1].abs_diff(v[1]) <= 1,
                                    "{rg}/{ba} {w}x{h} flip {flip} mip {i} {pos}: {q:?} vs {v:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn four_lanes_survive_every_ceiling() {
    for def in [ag(), dual("normal", "normal")] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::create_dir(root.join("targets")).unwrap();
        let mut r = fixture(root, 16, 16, &def);
        let path = root.join("in/textures/wall.png");
        if def.contains("normal_ag") {
            r.overrides
                .push(parse_set("alpha.exact_opaque=true").unwrap());
        }
        image::ImageBuffer::from_fn(16, 16, |x, y| {
            let [r, g, b, _] = sample(x, y);
            image::Rgba([r, g, b, 255])
        })
        .save(path)
        .unwrap();
        r.target = Some("game".parse().unwrap());
        for ceiling in ["bc3", "bc5", "bc7", "bc6h"] {
            fs::write(
                root.join("targets/game.toml"),
                TARGET.replace("bc3", ceiling),
            )
            .unwrap();
            for format in ["bc7", "bc3", "rgba8"] {
                install(root, &def.replace("rgba8", format));
                r.output_root = root.join(format!("{ceiling}-{format}"));
                let p = plan(r.clone());
                let profile = &p.jobs[0].profile;
                assert!(!profile.alpha.exact_opaque);
                let expected = if format == "bc7" && matches!(ceiling, "bc3" | "bc5") {
                    "bc3"
                } else {
                    format
                };
                assert_eq!(profile.format.id(), expected);
                assert_eq!(levels(&export(r.clone())).len(), 5);
            }
        }
    }
}

#[test]
fn high_precision_and_exr_keep_straight_vector_inputs() {
    for def in [ag(), dual("direction", "normal")] {
        let d = tempfile::tempdir().unwrap();
        let r = fixture(d.path(), 16, 16, &def);
        let path = d.path().join("in/textures/wall.png");
        let expected = levels(&export(r.clone()));
        image::ImageBuffer::from_fn(16, 16, |x, y| {
            image::Rgba(sample(x, y).map(|c| u16::from(c) * 257))
        })
        .save(&path)
        .unwrap();
        assert_eq!(levels(&export(r.clone())), expected);
        fs::remove_file(&path).unwrap();
        image::DynamicImage::ImageRgba32F(image::ImageBuffer::from_fn(16, 16, |x, y| {
            image::Rgba(sample(x, y).map(|c| f32::from(c) / 255.))
        }))
        .save(path.with_extension("exr"))
        .unwrap();
        let got = levels(&export(r));
        for ((_, _, a), (_, _, b)) in got.iter().zip(&expected) {
            for (q, p) in a.iter().zip(b) {
                assert!(
                    q.iter().zip(p).all(|(i, j)| i.abs_diff(*j) <= 1),
                    "{q:?} {p:?}"
                );
            }
        }
    }
}

#[test]
fn ag_curl_uses_alpha_and_green() {
    let d = tempfile::tempdir().unwrap();
    let r = fixture(d.path(), 16, 16, &ag());
    let p = plan(r);
    let st = p.jobs[0].profile.subtype;
    let (mut src, info) = engine::load::load_image(&p.jobs[0].input).unwrap();
    let a = engine::analyse::analyse_with(&src, &info, engine::checks::hints_for_subtype(st, true));
    let curl = a.checks.unwrap().curl.unwrap();
    for px in &mut src.px {
        px.swap(0, 3);
    }
    let expected = engine::checks::curl(&src);
    assert_eq!(curl.as_stored, expected.as_stored);
    assert_eq!(curl.flipped, expected.flipped);
    assert!(p.jobs[0]
        .warnings
        .iter()
        .all(|w| w.code != engine::codes::Code::ChanNormalLength));
}

fn exr_clipping(def: &str, flip: bool) {
    for size in [16, 21] {
        let d = tempfile::tempdir().unwrap();
        let mut req = fixture(d.path(), size, size, def);
        if flip {
            req.overrides
                .push(parse_set("channels.flip_green=true").unwrap());
        }
        let png = d.path().join("in/textures/wall.png");
        fs::remove_file(&png).unwrap();
        let run = |clip: bool| {
            image::DynamicImage::ImageRgba32F(image::ImageBuffer::from_fn(size, size, |x, y| {
                let p: [f32; 4] = match (x + 3 * y) % 4 {
                    0 => [-0.5, 1.5, 0.0, 0.8],
                    1 => [1.2, 0.8, -0.7, 1.2],
                    2 => [0.4, -0.2, 1.7, -0.5],
                    _ => [0.1, 0.3, 0.6, 0.4],
                };
                image::Rgba(if clip { p.map(|v| v.clamp(0., 1.)) } else { p })
            }))
            .save(png.with_extension("exr"))
            .unwrap();
            levels(&export(req.clone()))
        };
        let expected = run(true);
        let got = run(false);
        assert_eq!(got.last().unwrap().0, 1);
        assert_eq!(got[0].0, 16);
        if size == 16 && flip && def.contains("normal_ag") {
            let [_, g, _, a] = got[0].2[0];
            assert_eq!((a, g), (193, 18));
        }
        for (i, ((_, _, a), (_, _, b))) in got.iter().zip(&expected).enumerate().rev() {
            assert!(
                a == b,
                "{def} {size} flip={flip} level={i} {:?} != {:?}",
                a[0],
                b[0]
            );
        }
    }
}

#[test]
fn ag_exr_clips_before_flipping_and_decoding() {
    for flip in [true, false] {
        for def in [
            ag(),
            ag().replace("roughness", "height").replace("gloss", "data"),
            ag().replace("roughness", "data").replace("gloss", "data"),
            dual("normal", "direction"),
            HEADER
                .replace("values", "normal_rgb")
                .replace("bc7", "rgba8")
                + "[normal]\n[a]\nkind='roughness'",
        ] {
            exr_clipping(&def, flip);
        }
    }
}

#[test]
fn scalar_exr_clips_before_squaring_and_resizing() {
    for kind in [
        "roughness",
        "gloss",
        "metallic",
        "opacity",
        "height",
        "data",
    ] {
        exr_clipping(&values([kind; 4]), false);
    }
}

#[test]
fn explicit_weights_reach_the_encoder() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let run = |weights: &str, setting: &str| {
        let def = format!("{HEADER}{weights}\n[r]\nkind='data'\n{VALUE}");
        let mut r = fixture(root, 16, 16, &def);
        if setting.starts_with('[') {
            let cfg = root.join("in/sdc.toml");
            fs::write(&cfg, setting).unwrap();
            r.project_config = Some(cfg);
        } else if !setting.is_empty() {
            r.overrides.push(parse_set(setting).unwrap());
        }
        export(r)
    };
    let alpha = run("weights=[1,1,1,4]", "");
    let linear = run("", "");
    assert!(alpha != linear);
    for setting in [
        "subtype:detail-pack.encoder.bc7_weights=alpha4",
        "[subtypes.detail-pack]\nencoder.bc7_weights='alpha4'",
        "[[rules]]\nmatch={}\noverrides={encoder.bc7_weights='alpha4'}",
        "[files.'textures/wall.png']\nencoder.bc7_weights='alpha4'",
    ] {
        for base in ["", "weights=[5,9,1,2]"] {
            assert!(run(base, setting) == alpha, "{setting} {base}");
            assert!(
                run(base, &setting.replace("alpha4", "linear")) == linear,
                "{setting} linear"
            );
        }
    }
}

#[test]
fn custom_tables_recover_bad_values_in_all_sources() {
    for kind in ["project", "user", "preset", "preset folder"] {
        let d = tempfile::tempdir().unwrap();
        let mut r = fixture(d.path(), 16, 16, &format!("{HEADER}{VALUE}"));
        let path = d.path().join("trial.toml");
        let table = "[subtypes.detail-pack]\nformat='bc9'\nencoder.effort='fast'\n";
        let pre = if kind.starts_with("preset") {
            "schema_version=1\nid='trial'\nversion='1'\nbase='cs-quality'\n"
        } else {
            ""
        };
        fs::write(&path, format!("{pre}{table}")).unwrap();
        match kind {
            "user" => r.user_config = Some(path),
            "project" => r.project_config = Some(path),
            "preset folder" => {
                r.user_presets = Some(d.path().to_path_buf());
                r.preset = Some("trial".into());
            }
            _ => {
                r.preset_files.push(path);
                r.preset = Some("trial".into());
            }
        }
        let checked = Engine::new().unwrap().preflight(&r).unwrap();
        assert!(
            checked.warnings.iter().any(|w| w.message.contains("bc9")),
            "{kind} {:?}",
            checked.warnings
        );
        let p = plan(r);
        assert_eq!(p.jobs[0].profile.encoder.effort, Effort::Fast);
    }
}

#[test]
fn window_reports_only_surviving_type_references() {
    for value in ["'Normal'", "5"] {
        let d = tempfile::tempdir().unwrap();
        let mut r = request(d.path());
        let path = d.path().join("in/sdc.toml");
        fs::write(
            &path,
            format!("[files.'textures/wall.png']\nsubtype={value}"),
        )
        .unwrap();
        r.project_config = Some(path);
        let targets = Arc::new(engine::target_file::CommandTargets::window());
        r.command_targets = Some(targets.clone());
        let checked = Engine::new().unwrap().preflight(&r).unwrap();
        assert!(!checked.warnings.is_empty());
        assert!(
            targets.type_problems().is_empty(),
            "{:?}",
            targets.type_problems()
        );
    }
}

#[test]
fn forbidden_format_names_the_custom_table() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = fixture(
        root,
        16,
        16,
        &format!("{HEADER}{VALUE}").replace("bc7", "bc3"),
    );
    fs::create_dir(root.join("targets")).unwrap();
    fs::write(root.join("targets/game.toml"), TARGET).unwrap();
    r.target = Some("game".parse().unwrap());
    let path = root.join("in/sdc.toml");
    fs::write(&path, "[subtypes.detail-pack]\nformat='bc7'").unwrap();
    r.project_config = Some(path);
    let p = plan(r);
    let w = &p.jobs[0].warnings;
    assert!(
        w.iter()
            .any(|w| w.message.contains("sdc.toml [subtypes.detail-pack]")),
        "{w:?}"
    );
}

#[test]
fn custom_rdo_has_only_one_type_reason() {
    use engine::codes::Code;
    for def in [
        dual("normal", "normal"),
        values(["data"; 4]),
        ag(),
        HEADER.replace("values", "normal_rgb") + "[normal]",
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut r = fixture(d.path(), 16, 16, &def.replace("rgba8", "bc7"));
        r.overrides.push(parse_set("encoder.rdo=strong").unwrap());
        let sink = Arc::new(VecSink::default());
        let p = Engine::new()
            .unwrap()
            .plan(
                r,
                &Reporter::new(sink.clone(), "rdo"),
                &CancelToken::default(),
            )
            .unwrap();
        let j = &p.jobs[0];
        assert_eq!(
            j.warnings
                .iter()
                .filter(|w| w.code == Code::RdoNoLevel)
                .count(),
            1
        );
        assert!(!sink.take().iter().any(|e|matches!(&e.kind,EventKind::Warning(w) if w.code==Code::RdoNoLevel && w.message.contains("some textures"))));
        assert_eq!(
            engine::rdo::no_level_reason(&j.profile),
            Some("no effect: not used for this texture type")
        );
    }
}

fn inspect_bake(normal: &str, member: &str, size: (u32, u32), expect: bool) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let def = values(["roughness", "height", "opacity", "data"])
        .replace("[r]", "variance_bake=true\n[r]");
    let mut r = fixture(root, 16, 16, &def);
    let dir = root.join("in/textures");
    let bytes = export(r.clone());
    fs::remove_file(dir.join("wall.png")).unwrap();
    r.overrides.clear();
    r.allow.clear();
    for (name, kind, w) in [
        (normal, "pbr_normal", size.0),
        (member, "detail-pack", size.1),
    ] {
        if name.ends_with(".dds") {
            fs::write(dir.join(name), &bytes).unwrap();
            r.overrides
                .push(parse_set(&format!("file:**/{name}.reencode=true")).unwrap());
        } else {
            image::ImageBuffer::from_fn(w, w, |x, y| image::Rgba(sample(x, y)))
                .save(dir.join(name))
                .unwrap();
        }
        r.overrides
            .push(parse_set(&format!("file:**/{name}.subtype={kind}")).unwrap());
    }
    let p = plan(r);
    let job = |name: &str| p.jobs.iter().find(|j| j.input.ends_with(name)).unwrap();
    let (n, m) = (job(normal), job(member));
    for (j, w) in [(n, size.0), (m, size.1)] {
        assert_eq!(
            matches!(j.status, JobStatus::Ready),
            w == 16,
            "{} {:?} {:?}",
            j.input.display(),
            j.status,
            j.warnings
        );
    }
    assert_eq!(
        m.bake.is_some(),
        expect,
        "{normal} {member} {size:?} {:?}",
        m.warnings
    );
    if expect {
        assert!(
            !n.warnings.iter().any(|w| w.message.contains("no _rmaos")),
            "{:?}",
            n.warnings
        );
    }
}

#[test]
fn a_custom_receiver_counts_as_a_companion() {
    inspect_bake("wall_n.png", "wall.png", (16, 16), true);
}
#[test]
fn blocked_bake_partners_are_still_decided() {
    inspect_bake("wall_n.png", "wall.png", (3, 16), true);
    inspect_bake("wall_n.png", "wall.png", (16, 3), true);
}
#[test]
fn reencoded_dds_neither_gives_nor_takes_variance() {
    inspect_bake("wall_n.dds", "wall.png", (16, 16), false);
    inspect_bake("wall_n.png", "wall.dds", (16, 16), false);
}

#[test]
fn a_custom_dds_cannot_bake_from_itself() {
    let d = tempfile::tempdir().unwrap();
    let mut r = fixture(d.path(), 16, 16, &ag());
    let bytes = export(r.clone());
    let dir = d.path().join("in/textures");
    fs::remove_file(dir.join("wall.png")).unwrap();
    fs::write(dir.join("copy.dds"), bytes).unwrap();
    r.overrides
        .push(parse_set("file:**/copy.dds.reencode=true").unwrap());
    r.overrides
        .push(parse_set("mips.variance_bake=true").unwrap());
    let p = plan(r);
    assert_eq!(p.jobs[0].status, JobStatus::Ready);
    assert!(!p.jobs[0].profile.bakes_variance());
}

#[test]
fn weights_note_follows_the_winning_choice() {
    let d = tempfile::tempdir().unwrap();
    let mut r = fixture(
        d.path(),
        16,
        16,
        &format!("{HEADER}weights=[2,4,1,8]\n{VALUE}").replace("bc7", "bc3"),
    );
    for (pick, count) in [("alpha4", 1), ("linear", 0)] {
        r.overrides.truncate(1);
        r.overrides
            .push(parse_set(&format!("encoder.bc7_weights={pick}")).unwrap());
        let p = plan(r.clone());
        assert_eq!(
            p.jobs[0]
                .warnings
                .iter()
                .filter(|w| w.code == engine::codes::Code::EncWeightsIgnored)
                .count(),
            count
        );
    }
}

const LOOSE: &str =
    "[r]\nkind='data'\nfrom='_grain'\n[g]\nkind='roughness'\nfrom='_grit'\nneutral=39\n";

fn loose(root: &Path, def: &str) -> BatchRequest {
    let mut r = request(root);
    fs::remove_file(root.join("in/textures/wall.png")).unwrap();
    fs::create_dir(root.join("targets")).unwrap();
    fs::write(root.join("targets/game.toml"), TARGET).unwrap();
    install(root, def);
    r.target = Some("game".parse().unwrap());
    r.project_config_inline = Some(Default::default());
    r
}

fn grain(root: &Path, stem: &str, w: u32, h: u32) {
    image::ImageBuffer::from_fn(w, h, |x, y| image::Rgba(sample(x, y)))
        .save(root.join(format!("in/textures/{stem}.png")))
        .unwrap();
}

fn loose_def() -> String {
    format!("{}{LOOSE}", HEADER.replace("bc7", "rgba8"))
}

#[test]
fn loose_layouts_match_painted_files() {
    let normal = "[normal]\nfrom='_grain'\n";
    let rgba = HEADER.replace("bc7", "rgba8");
    for (i, def) in [
        loose_def(),
        format!(
            "{}{normal}[a]\nkind='data'\nfrom='_grit'",
            rgba.replace("values", "normal_rgb")
        ),
        format!(
            "{}{normal}[r]\nkind='height'\nfrom='_grit'\n[b]\nkind='data'\nfrom='_grit'",
            rgba.replace("values", "normal_ag")
        ),
        format!(
            "{}[rg]\nkind='normal'\nfrom='_grain'\n[ba]\nkind='direction'\nfrom='_grit'",
            rgba.replace("values", "two_vectors")
        ),
    ]
    .iter()
    .enumerate()
    {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let mut r = loose(root, def);
        let path = |s: &str| root.join(format!("in/textures/Wall_{s}.png"));
        let a = |x, y| [100 + (x * 2) as u8, 110 + y as u8, 246, (x + y) as u8];
        let b = |x, y| sample(y, x);
        for (name, f) in [("GRAIN", a as fn(u32, u32) -> [u8; 4]), ("grit", b)] {
            image::ImageBuffer::from_fn(21, 13, |x, y| image::Rgba(f(x, y)))
                .save(path(name))
                .unwrap();
        }
        if i != 0 {
            r.overrides
                .push(parse_set("channels.flip_green=true").unwrap());
        }
        let p = plan(r.clone());
        assert_eq!(p.jobs.len(), 1, "{i}");
        let j = &p.jobs[0];
        assert!(j.output.ends_with("Wall_detailp.dds"), "{:?}", j.output);
        assert!(j.set_key.ends_with("/textures/wall"));
        assert_eq!(j.profile.subtype.id(), "detail-pack");
        assert_eq!(j.pack.as_ref().unwrap().sources.len(), 2);
        let notes = format!("{:?}", j.warnings).to_lowercase();
        assert!(
            notes.contains("alpha") && notes.contains("grain") && notes.contains("grit"),
            "{notes}"
        );
        assert_eq!(notes.contains("channotgray"), i != 3, "{notes}");
        let packed = export(r.clone());
        image::ImageBuffer::from_fn(21, 13, |x, y| {
            let [x1, y1, z, _] = a(x, y);
            let [u, v, ..] = b(x, y);
            image::Rgba(match i {
                0 => [x1, u, 0, 255],
                1 => [x1, y1, z, u],
                2 => [u, y1, u, x1],
                _ => [x1, y1, u, v],
            })
        })
        .save(path("detailp"))
        .unwrap();
        let sink = Arc::new(VecSink::default());
        let p = Engine::new()
            .unwrap()
            .plan(
                r.clone(),
                &Reporter::new(sink.clone(), "test"),
                &CancelToken::default(),
            )
            .unwrap();
        assert_eq!(p.jobs.len(), 1);
        assert!(p.jobs[0].pack.is_none());
        let notes = format!("{:?}", sink.take());
        assert!(
            notes
                .lines()
                .any(|n| n.contains("Wall_GRAIN.png") && n.contains("Wall_grit.png")),
            "{notes}"
        );
        assert!(packed == export(r), "{i}");
    }
}

#[test]
fn loose_only_in_the_selected_group() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = loose(root, &loose_def());
    grain(root, "wall_grain", 16, 16);
    grain(root, "wall", 16, 16);
    r.overrides
        .push(parse_set("file:**/wall_grain.png.subtype=height").unwrap());
    let ordinary = |r| {
        let p = plan(r);
        assert_eq!(p.jobs.len(), 2);
        assert!(p.jobs.iter().all(|j| j.pack.is_none()));
        assert!(p.jobs.iter().any(|j| j.profile.subtype.id() == "height"));
    };
    ordinary(r.clone());
    let mut vanilla = r.clone();
    vanilla.target = Some(Target::Vanilla.into());
    ordinary(vanilla);
    for _ in 0..2 {
        r.set_shaders
            .insert("textures/wall".into(), "stone".parse().unwrap());
        let p = plan(r.clone());
        assert_eq!(p.jobs.iter().filter(|j| j.pack.is_some()).count(), 1);
        r.set_shaders.clear();
        ordinary(r.clone());
    }
    r.overrides = vec![parse_set("file:**/wall.png.subtype=detail-pack").unwrap()];
    assert!(plan(r).jobs.iter().all(|j| j.pack.is_none()));
}

#[test]
fn loose_neutrals_sizes_and_missing_inputs() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let r = loose(root, &loose_def());
    grain(root, "wall_grain", 8, 8);
    let b = export(r.clone());
    let defaults = || {
        plan(r.clone())
            .jobs
            .remove(0)
            .warnings
            .into_iter()
            .filter(|w| w.code == engine::codes::Code::PackDefaulted)
            .map(|w| w.message)
            .collect::<Vec<_>>()
    };
    let notes = defaults();
    assert_eq!(notes.len(), 1);
    assert!(
        ["G", "39", "wall_grit.*"]
            .iter()
            .all(|s| notes[0].contains(s)),
        "{notes:?}"
    );
    assert!(levels(&b)[0].2.iter().all(|q| q[1..] == [39, 0, 255]));
    grain(root, "wall_grit", 16, 16);
    assert!(defaults().is_empty());
    assert_eq!(levels(&export(r.clone()))[0].0, 16);
    grain(root, "wall_grit", 16, 8);
    let check = |parts: &[&str]| {
        let p = plan(r.clone());
        assert_eq!(p.jobs.len(), 1);
        let j = &p.jobs[0];
        assert!(
            matches!(j.status, JobStatus::Error { .. }) && j.output.ends_with("wall_detailp.dds"),
            "{j:?}"
        );
        let why = format!("{:?}", j.warnings);
        assert!(parts.iter().all(|s| why.contains(s)), "{why}");
    };
    check(&["aspect"]);
    fs::remove_file(root.join("in/textures/wall_grain.png")).unwrap();
    check(&["R", "wall_grain"]);
    install(
        root,
        &ag()
            .replace("[normal]", "[normal]\nfrom='_slope'")
            .replace("[r]", "[r]\nfrom='_grit'"),
    );
    check(&["normal", "wall_slope"]);
    install(
        root,
        &dual("normal", "direction")
            .replace("[rg]", "[rg]\nfrom='_grit'")
            .replace("[ba]", "[ba]\nfrom='_wind'"),
    );
    check(&["ba", "wall_wind"]);
}

#[test]
fn loose_endings_are_group_local_and_order_free() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let r = loose(root, &loose_def());
    let target = root.join("targets/game.toml");
    let slot = "{suffix='_second',type='second-pack',required=true}";
    let first = "{suffix='_detailp',type='detail-pack',required=true}";
    fs::write(root.join("types/second-pack.toml"), loose_def()).unwrap();
    grain(root, "wall_grain", 16, 16);
    for slots in [format!("{first},{slot}"), format!("{slot},{first}")] {
        let text = TARGET.replace(first, &slots);
        fs::write(&target, &text).unwrap();
        let p = plan(r.clone());
        assert_eq!(p.jobs.len(), 2);
        assert!(p
            .jobs
            .iter()
            .all(|j| j.pack.as_ref().unwrap().sources.len() == 1));
        let other = text
            .split_once("[[group]]")
            .unwrap()
            .1
            .replace("stone", "other");
        fs::write(&target, format!("{text}[[group]]{other}")).unwrap();
        assert!(plan(r.clone()).jobs.iter().all(|j| j.pack.is_none()));
        fs::write(&target, text.replace("_second", "_GRain")).unwrap();
        let s = snapshot(root);
        assert_eq!(s.broken[0].line, Some(8));
        assert!(s.broken[0].reason.contains("from"));
    }
}

#[test]
fn loose_currency_and_partial_keys() {
    check_currency(false);
}

#[test]
fn extra_map_currency_and_partial_keys() {
    check_currency(true);
}

fn check_currency(extra: bool) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = loose(root, &loose_def());
    if extra {
        fs::write(root.join("targets/game.toml"), EXTRA).unwrap();
    }
    grain(root, "wall_grain", 16, 16);
    image::ImageBuffer::from_pixel(16, 16, image::Rgb([41u8; 3]))
        .save(root.join("in/textures/other.png"))
        .unwrap();
    r.overrides
        .push(parse_set("file:**/other.png.subtype=height").unwrap());
    let s = Session::new().unwrap();
    let cancel = CancelToken::default();
    let run = |r: &BatchRequest| {
        let p = s.plan_and_keep(r.clone(), &rep(), &cancel).unwrap();
        for j in &p.jobs {
            assert_eq!(
                j.status,
                JobStatus::Ready,
                "{:?} {:?}",
                j.output,
                j.warnings
            );
        }
        let n = s.run(p, &rep(), &cancel).unwrap();
        (n.converted, n.up_to_date)
    };
    assert_eq!(run(&r), (2, 0));
    let check = |r: &BatchRequest| {
        assert_eq!(run(r), (1, 1));
        assert_eq!(run(r), (0, 2));
        let mut edit = r.clone();
        let file = "textures/wall_detailp";
        let value: toml::Table = toml::from_str("format='bc3'").unwrap();
        edit.project_config_inline
            .as_mut()
            .unwrap()
            .files
            .insert(file.into(), serde_json::to_value(&value).unwrap());
        let fast = s
            .replan_sets(&edit, &[(file.into(), Some(value))], &rep(), &cancel)
            .unwrap();
        let full = plan(edit);
        let one = |p: &Plan| {
            let j = p.jobs.iter().find(|j| j.pack.is_some()).unwrap();
            assert_eq!(j.profile.format, Format::Bc3);
            serde_json::to_value(j).unwrap()
        };
        assert_eq!(one(&fast.plan), one(&full));
    };
    grain(root, "wall_grit", 16, 16);
    check(&r);
    grain(root, "wall_grit", 8, 8);
    check(&r);
    let grit = root.join("in/textures/wall_grit.png");
    let grit2 = grit.with_extension("bmp");
    image::open(&grit).unwrap().save(&grit2).unwrap();
    fs::remove_file(grit).unwrap();
    check(&r);
    fs::remove_file(grit2).unwrap();
    check(&r);
    install(root, &loose_def().replace("39", "40"));
    check(&r);
    install(root, &loose_def().replace("_grit", "_coarse"));
    check(&r);
}

#[test]
fn loose_bake_uses_the_normal_image_instead_of_the_first_source() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let r = loose(
        root,
        &ag()
            .replace("[r]", "[r]\nfrom='_grain'")
            .replace("[normal]", "[normal]\nfrom='_slope'")
            .replace("[b]", "[b]\nneutral=55"),
    );
    fs::write(
        root.join("types/receiver.toml"),
        format!(
            "{}variance_bake=true\n[r]\nkind='roughness'",
            HEADER.replace("bc7", "rgba8")
        ),
    )
    .unwrap();
    fs::write(
        root.join("targets/game.toml"),
        TARGET.replace("true}]", "true},{suffix='_wide',type='receiver'}]"),
    )
    .unwrap();
    for name in ["wall_grain", "wall_slope", "wall_wide"] {
        grain(root, name, 16, 16);
    }
    let p = plan(r);
    let j = p
        .jobs
        .iter()
        .find(|j| j.output.ends_with("wall_wide.dds"))
        .unwrap();
    assert!(j.bake.as_ref().unwrap().normal.ends_with("wall_slope.png"));
}

#[test]
fn loose_kept_dds_wins_and_empty_required_slot_only_warns() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = loose(root, &loose_def());
    grain(root, "wall_grain", 16, 16);
    let bytes = export(r.clone());
    let ready = root.join("in/textures/wall_detailp.dds");
    fs::write(&ready, bytes).unwrap();
    let events = |r: BatchRequest| {
        let sink = Arc::new(VecSink::default());
        let p = Engine::new()
            .unwrap()
            .plan(
                r,
                &Reporter::new(sink.clone(), "test"),
                &CancelToken::default(),
            )
            .unwrap();
        let notes = sink
            .take()
            .into_iter()
            .filter_map(|e| match e.kind {
                EventKind::SetResolved { warnings, .. } => Some(warnings),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();
        (p, notes)
    };
    let (p, notes) = events(r.clone());
    assert!(p.jobs.is_empty() && p.kept_dds.contains_key(&ready));
    assert_eq!(
        notes
            .iter()
            .filter(|w| w.message.contains("wall_grain.png"))
            .count(),
        1
    );
    fs::remove_file(ready).unwrap();
    fs::remove_file(root.join("in/textures/wall_grain.png")).unwrap();
    grain(root, "wall", 16, 16);
    r.set_shaders
        .insert("textures/wall".into(), "stone".parse().unwrap());
    let (p, notes) = events(r);
    assert!(p.jobs.iter().all(|j| j.pack.is_none()));
    assert_eq!(
        notes
            .iter()
            .filter(|w| w.code == engine::codes::Code::ShaderMissingMap)
            .count(),
        1
    );
}

#[test]
fn loose_high_depth_keeps_data_and_ignores_constant_alpha() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let r = loose(root, &loose_def());
    let dir = root.join("in/textures");
    image::ImageBuffer::from_pixel(8, 8, image::Rgba([48122u16, 48122, 48122, 171]))
        .save(dir.join("wall_grain.png"))
        .unwrap();
    image::ImageBuffer::from_pixel(8, 8, image::Rgba([0.21f32, 0.21, 0.21, 1.0]))
        .save(dir.join("wall_grit.exr"))
        .unwrap();
    let p = plan(r.clone());
    let j = &p.jobs[0];
    assert!(!j
        .warnings
        .iter()
        .any(|w| w.message.contains("alpha channel varies")
            || w.code == engine::codes::Code::ChanNotGray));
    assert!(levels(&export(r))[0]
        .2
        .iter()
        .all(|p| *p == [187, 54, 0, 255]));
}

#[test]
fn loose_green_is_the_vectors_own_and_applied_once() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let def = dual("direction", "normal")
        .replace("[rg]", "[rg]\nfrom='_wave'")
        .replace("[ba]", "[ba]\nfrom='_slope'");
    let mut r = loose(root, &def);
    for name in ["wall_wave", "wall_slope"] {
        grain(root, name, 16, 16);
    }
    r.overrides =
        vec![parse_set("file:**/wall_slope.png.channels.green_convention=opengl").unwrap()];
    let source = export(r.clone());
    r.output_root = root.join("both");
    r.overrides
        .push(parse_set("channels.green_convention=opengl").unwrap());
    assert!(source == export(r.clone()));
    r.overrides =
        vec![parse_set("file:**/wall_wave.png.channels.green_convention=opengl").unwrap()];
    assert!(source != export(r.clone()));
    install(root, &def.replace("_slope", "_normalgl"));
    fs::rename(
        root.join("in/textures/wall_slope.png"),
        root.join("in/textures/wall_normalgl.png"),
    )
    .unwrap();
    assert!(source == export(r));
}

#[test]
fn loose_index_and_scale() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let r = loose(root, &loose_def());
    for i in 0..64 {
        grain(root, &format!("rock{i}_grain"), 8, 8);
        install_unused(root, i);
    }
    #[cfg(feature = "test-hooks")]
    engine::visits::reset();
    let p = plan(r);
    #[cfg(feature = "test-hooks")]
    {
        use engine::visits::{get, Row};
        assert_eq!(get(Row::GroupIndexes), 1);
        assert_eq!(get(Row::GroupEndings), 64);
    }
    assert_eq!(p.jobs.len(), 64);
    assert!(p.jobs.iter().all(|j| j.pack.is_some()));
    fn install_unused(root: &Path, i: u32) {
        fs::write(
            root.join(format!("types/layer{i}.toml")),
            loose_def().replace("_grain", &format!("_loose{i}")),
        )
        .unwrap();
    }
}

#[test]
fn loose_output_owns_its_settings() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = loose(root, &loose_def());
    grain(root, "wall_grain", 16, 16);
    r.project_config_inline = None;
    let path = root.join("in/sdc.toml");
    r.project_config = Some(path.clone());
    for settings in [
        "[subtypes.detail-pack]\nformat='bc3'",
        "[[rules]]\nmatch={subtypes=['detail-pack']}\noverrides={format='bc3'}",
        "[files.'textures/wall_detailp']\nformat='bc3'",
    ] {
        fs::write(
            &path,
            format!(
                "{settings}\n[files.'textures/wall_grain.png']\nformat='rgba8'\nsubtype='diffuse'"
            ),
        )
        .unwrap();
        let p = plan(r.clone());
        assert_eq!(p.jobs.len(), 1);
        let j = &p.jobs[0];
        assert!(j.pack.is_some());
        assert_eq!(j.profile.format, Format::Bc3, "{settings} {:?}", j.warnings);
    }
}

#[test]
fn loose_helpers_and_shared_inputs_stay_separate() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = loose(root, &loose_def().replace("_grit", "_roughness"));
    fs::write(
        root.join("targets/game.toml"),
        TARGET.replace("true}]", "true},{suffix='',type='diffuse'}]"),
    )
    .unwrap();
    for name in ["wall_grain", "wall_roughness", "wall", "other"] {
        grain(root, name, 16, 16);
    }
    r.set_edits.push(engine::sets::SetEdit::Share {
        file: "textures/wall_roughness.png".into(),
        to: "textures/other".into(),
    });
    let p = plan(r.clone());
    let packs: Vec<_> = p.jobs.iter().filter(|j| j.pack.is_some()).collect();
    assert_eq!(packs.len(), 1);
    assert_eq!(packs[0].pack.as_ref().unwrap().sources.len(), 2);
    assert!(packs[0].output.ends_with("wall_detailp.dds"));
    r.set_shaders
        .insert("textures/wall".into(), "stone".parse().unwrap());
    for arg in [
        "file:**/wall_grain.png.helper.role=opacity",
        "file:**/wall_grain.png.helper.fills=[\"diffuse.a\"]",
        "file:**/wall.png.alpha.policy=blend",
    ] {
        r.overrides.push(parse_set(arg).unwrap());
    }
    let p = plan(r);
    let wall = p
        .jobs
        .iter()
        .find(|j| j.input.ends_with("wall.png"))
        .unwrap();
    assert!(wall
        .fill
        .as_ref()
        .is_some_and(|f| f.source.path.ends_with("wall_grain.png")));
    assert!(p.jobs.iter().filter_map(|j| j.pack.as_ref()).all(|p| p
        .sources
        .iter()
        .all(|s| !s.path.ends_with("wall_grain.png"))));
}

const EXTRA: &str = "schema_version=1\nname='Trial'\nbased_on='cs'\nnewest_format='bc7'\n[[extra]]\nsuffix='_detailp'\ntype='detail-pack'\n";

#[test]
fn extra_map_errors_name_the_line_and_remedy() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    loose(root, &loose_def());
    let check = |txt: String, line, need: &[&str]| {
        fs::write(root.join("targets/game.toml"), txt).unwrap();
        let s = snapshot(root);
        let e = &s.broken[0];
        assert_eq!(e.line, Some(line), "{e:?}");
        assert!(need.iter().all(|word| e.reason.contains(word)), "{e:?}");
    };
    for tail in [
        "_n",
        "_M",
        "_roughness",
        "_wet",
        "_detail",
        "_flow",
        "_foo_n",
    ] {
        check(
            EXTRA.replace("_detailp", tail),
            6,
            &[tail, "built-in", "Choose"],
        );
    }
    for tail in ["", "x", "_what?"] {
        check(EXTRA.replace("_detailp", tail), 6, &["suffix", "_"]);
    }
    check(
        EXTRA.replace("detail-pack", "difuse"),
        7,
        &["difuse", "diffuse"],
    );
    check(format!("{EXTRA}required=true\n"), 8, &["required"]);
    for tail in ["_DetailP", "_grain"] {
        check(
            format!("{EXTRA}[[extra]]\nsuffix='{tail}'\ntype='height'"),
            9,
            &["extra", "Choose"],
        );
    }
    check(
        format!("{EXTRA}[[extra]]\nsuffix='_more'\ntype='detail-pack'"),
        10,
        &["from", "_grain", "extra"],
    );
    install(root, &loose_def().replace("_grain", "_roughness"));
    check(
        EXTRA.into(),
        7,
        &["from", "_roughness", "built-in", "Change"],
    );
}

#[test]
fn extra_map_group_wins_and_release_restores_extra() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = loose(root, &loose_def());
    let group = "[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='',type='diffuse',required=true},{suffix='_layer',type='detail-pack'}]";
    fs::write(root.join("targets/game.toml"), format!("{EXTRA}{group}")).unwrap();
    grain(root, "wall", 16, 16);
    grain(root, "wall_grain", 16, 16);
    for (shader, ending) in [
        ("default", "detailp"),
        ("stone", "layer"),
        ("default", "detailp"),
    ] {
        r.set_shaders
            .insert("textures/wall".into(), shader.parse().unwrap());
        let p = plan(r.clone());
        assert_eq!(p.jobs.len(), 2);
        let j = p.jobs.iter().find(|j| j.pack.is_some()).unwrap();
        assert!(j.set_key.ends_with("/textures/wall"));
        assert!(j.output.ends_with(format!("wall_{ending}.dds")));
    }
    grain(root, "wall_detailp", 16, 16);
    let p = plan(r.clone());
    assert!(p.jobs.iter().all(|j| j.pack.is_none()));
    assert_eq!(p.jobs.len(), 2);
    assert!(
        p.jobs
            .iter()
            .any(|j| j.profile.subtype.id() == "detail-pack"
                && j.output.ends_with("wall_detailp.dds"))
    );
    assert_eq!(p.skipped.len(), 1);
    r.target = Some(Target::Cs.into());
    let ordinary = plan(r);
    assert_eq!(ordinary.jobs.len(), 3);
    assert!(ordinary
        .jobs
        .iter()
        .all(|j| j.profile.subtype.id() != "detail-pack"));
}

#[test]
fn extra_map_base_normal_and_builtin_isolation() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = loose(root, &loose_def().replace("[r]", "variance_bake=true\n[r]"));
    fs::write(
        root.join("targets/game.toml"),
        format!("{EXTRA}[[extra]]\nsuffix='_aux'\ntype='normal'\n"),
    )
    .unwrap();
    for stem in ["wall", "wall_n"] {
        grain(root, stem, 16, 16);
    }
    grain(root, "wall_grain", 16, 16);
    let undecided = plan(r.clone());
    r.edge_evidence.insert(
        "textures/wall_aux.dds".into(),
        engine::edge_evidence::EdgeEvidence {
            u_wrap: Some(false),
            v_wrap: Some(false),
        },
    );
    assert!(undecided
        .jobs
        .iter()
        .find(|j| j.pack.is_some())
        .unwrap()
        .bake
        .is_none());
    fs::remove_file(root.join("in/textures/wall_grain.png")).unwrap();
    r.overrides
        .push(parse_set("file:**/wall_n.png.subtype=normal").unwrap());
    for stem in ["wall_m", "wall_rmaos", "wall_p", "wall_flow"] {
        grain(root, stem, 16, 16);
        let plain = plan(r.clone());
        let builtins = |p: &Plan| {
            p.jobs
                .iter()
                .filter(|j| {
                    !j.output.ends_with("wall_detailp.dds") && !j.output.ends_with("wall_aux.dds")
                })
                .map(|j| serde_json::to_value(j).unwrap())
                .collect::<Vec<_>>()
        };
        for source in ["wall_grain", "wall_detailp"] {
            grain(root, source, 16, 16);
            grain(root, "wall_aux", 16, 16);
            let p = plan(r.clone());
            assert_eq!(p.shaders, plain.shaders);
            assert_eq!(builtins(&p), builtins(&plain), "{stem}");
            let aux = p
                .jobs
                .iter()
                .find(|j| j.output.ends_with("wall_aux.dds"))
                .unwrap();
            assert_eq!(aux.profile.subtype.id(), "normal");
            assert!(aux.profile.edge_evidence.is_none());
            let j = p
                .jobs
                .iter()
                .find(|j| j.output.ends_with("wall_detailp.dds"))
                .unwrap();
            assert!(j.set_key.ends_with("/textures/wall"));
            assert!(
                j.bake
                    .as_ref()
                    .is_some_and(|b| b.normal.ends_with("wall_n.png")),
                "{stem} {source}: {:?}",
                j.warnings
            );
            for s in [source, "wall_aux"] {
                fs::remove_file(root.join(format!("in/textures/{s}.png"))).unwrap();
            }
        }
        fs::remove_file(root.join(format!("in/textures/{stem}.png"))).unwrap();
    }
}

#[test]
fn extra_map_rejoins_after_an_edit_releases_an_automatic_group() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = loose(root, &loose_def());
    let group="[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='',type='diffuse',required=true},{suffix='_seal',type='height',required=true}]";
    fs::write(root.join("targets/game.toml"), format!("{EXTRA}{group}")).unwrap();
    for stem in ["wall", "wall_seal", "wall_grain", "other"] {
        grain(root, stem, 16, 16);
    }
    let p = plan(r.clone());
    assert!(p.shaders.values().any(|s| s.shader.id() == "stone"));
    assert!(!p.jobs.iter().any(|j| j.pack.is_some()));
    r.set_edits.push(engine::sets::SetEdit::Move {
        file: "textures/wall_seal.png".into(),
        to: "textures/other".into(),
    });
    let p = plan(r);
    assert!(p
        .jobs
        .iter()
        .any(|j| j.set_key.ends_with("/textures/wall") && j.output.ends_with("wall_detailp.dds")));
}

#[test]
fn extra_map_only_its_output_goes_stale() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut r = loose(root, &loose_def());
    r.overrides
        .push(parse_set("file:**/wall.png.subtype=height").unwrap());
    image::ImageBuffer::from_pixel(16, 16, image::Rgb([41u8; 3]))
        .save(root.join("in/textures/wall.png"))
        .unwrap();
    let run = |suffix: &str| {
        fs::write(
            root.join("targets/game.toml"),
            EXTRA.replace("_detailp", suffix),
        )
        .unwrap();
        let p = plan(r.clone());
        let n = Engine::new()
            .unwrap()
            .run(p, &rep(), &CancelToken::default())
            .unwrap();
        (n.converted, n.up_to_date)
    };
    assert_eq!(run("_detailp"), (1, 0));
    grain(root, "wall_grain", 16, 16);
    assert_eq!(run("_detailp"), (1, 1));
    assert_eq!(run("_more"), (1, 1));
    fs::remove_file(root.join("in/textures/wall_grain.png")).unwrap();
    assert_eq!(run("_more"), (0, 1));
}

fn trial(root: &Path, target: &str) -> BatchRequest {
    let r = loose(root, &loose_def());
    fs::write(root.join("targets/game.toml"), target).unwrap();
    r
}

#[test]
fn review56_extra_cube_layout() {
    let d = tempfile::tempdir().unwrap();
    let r = trial(
        d.path(),
        &EXTRA
            .replace("_detailp", "_skycube")
            .replace("detail-pack", "cubemap"),
    );
    for (w, h, cube) in [(64, 48, true), (16, 16, false)] {
        image::ImageBuffer::from_pixel(w, h, image::Rgb([20u8; 3]))
            .save(d.path().join("in/textures/wall_skycube.png"))
            .unwrap();
        let p = plan(r.clone());
        let j = &p.jobs[0];
        assert_eq!(j.cube.is_some(), cube);
        assert_eq!(j.status == JobStatus::Ready, cube, "{:?}", j.status);
        if cube {
            let dds = engine::dds::read_dds(&export(r.clone())).unwrap();
            assert!(dds.is_cubemap);
            assert_eq!(dds.surfaces().len(), 6 * dds.mip_count as usize);
        } else {
            assert!(
                matches!(&j.status,JobStatus::Unresolved{needs,..} if needs.contains(&engine::policy::Need::CubeLayout))
            );
        }
    }
}

fn in_place_slot(target: &str, stem: &str) {
    let d = tempfile::tempdir().unwrap();
    let mut r = trial(d.path(), target);
    r.output_root = d.path().join("in");
    let e = Engine::new().unwrap();
    for (size, current) in [(16, false), (16, true), (32, false)] {
        if !current {
            grain(d.path(), stem, size, size);
        }
        let p = e.plan(r.clone(), &rep(), &CancelToken::default()).unwrap();
        assert_eq!(p.jobs.len(), 1, "{stem} {size} {:?}", p.skipped);
        let path = r.output_root.join("textures/wall_detailp.dds");
        assert_eq!(p.jobs[0].output, path);
        let n = e.run(p, &rep(), &CancelToken::default()).unwrap();
        assert_eq!(
            (n.converted, n.up_to_date),
            if current { (0, 1) } else { (1, 0) }
        );
        assert_eq!(
            engine::dds::read_dds(&fs::read(path).unwrap())
                .unwrap()
                .width,
            size
        );
    }
}
#[test]
fn review56_in_place_extra() {
    in_place_slot(EXTRA, "wall_detailp");
}
#[test]
fn review56_in_place_group() {
    in_place_slot(TARGET, "wall_detailp");
}
#[test]
fn review56_in_place_extra_pack() {
    in_place_slot(EXTRA, "wall_grain");
}
#[test]
fn review56_in_place_group_pack() {
    in_place_slot(TARGET, "wall_grain");
}

#[test]
fn review56_extra_never_names_a_shared_pack() {
    let d = tempfile::tempdir().unwrap();
    let mut r = trial(d.path(), EXTRA);
    r.set_edits.push(engine::sets::SetEdit::Share {
        file: "textures/other_ao.png".into(),
        to: "textures/wall".into(),
    });
    for stem in ["wall_n", "wall_roughness", "other_ao", "wall_grain"] {
        grain(d.path(), stem, 16, 16);
        if stem.starts_with("wall_g") || stem == "other_ao" {
            let p = plan(r.clone());
            assert!(
                p.jobs.iter().any(|j| j.output.ends_with("wall_rmaos.dds")),
                "{:?}",
                p.jobs.iter().map(|j| &j.output).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn review56_extra_never_shadows_kept_slot_one() {
    let d = tempfile::tempdir().unwrap();
    let mut r = trial(
        d.path(),
        &EXTRA
            .replace("_detailp", "_alt")
            .replace("detail-pack", "diffuse"),
    );
    image::ImageBuffer::from_pixel(64, 64, image::Rgb([41u8; 3]))
        .save(d.path().join("in/textures/wall.png"))
        .unwrap();
    let mut colour = r.clone();
    colour
        .overrides
        .push(parse_set("file:**/wall.png.subtype=diffuse").unwrap());
    fs::write(d.path().join("in/textures/wall.dds"), export(colour)).unwrap();
    fs::remove_file(d.path().join("in/textures/wall.png")).unwrap();
    for k in [
        "subtype=normal",
        "resize=half",
        "resize_relative_to=slot1",
        "resize_floor=16",
    ] {
        r.overrides
            .push(parse_set(&format!("file:**/wall_n.png.{k}")).unwrap());
    }
    for stem in ["wall_n", "wall_alt"] {
        image::ImageBuffer::from_pixel(32, 32, image::Rgb([128u8, 128, 255]))
            .save(d.path().join(format!("in/textures/{stem}.png")))
            .unwrap();
        let p = plan(r.clone());
        let j = p
            .jobs
            .iter()
            .find(|j| j.input.ends_with("wall_n.png"))
            .unwrap();
        assert!(
            j.warnings
                .iter()
                .all(|w| w.code != engine::codes::Code::ResizeNoReference),
            "{:?}",
            j.warnings
        );
        assert_eq!(j.profile.resize_reference, Some((64, 64)));
        assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
        let path = j.output.clone();
        Engine::new()
            .unwrap()
            .run(p, &rep(), &CancelToken::default())
            .unwrap();
        assert_eq!(
            engine::dds::read_dds(&fs::read(path).unwrap())
                .unwrap()
                .width,
            32
        );
    }
}

#[test]
fn review56_packed_paths_fold_slot_suffix() {
    for target in [EXTRA, TARGET] {
        let d = tempfile::tempdir().unwrap();
        let mut r = trial(d.path(), &target.replace("_detailp", "_DetailP"));
        grain(d.path(), "wall_grain", 16, 16);
        r.output_paths.insert(
            engine::sets::OutputKey::Packed {
                set: "textures/wall".into(),
                suffix: "DetailP".into(),
            },
            "textures/custom/wall_DetailP.dds".into(),
        );
        let path = r.output_root.join("textures/custom/wall_DetailP.dds");
        assert_eq!(export(r), fs::read(path).unwrap());
    }
}

#[test]
fn review56_shared_skin_with_extra() {
    for extra in ["femalebody_grain", "femalebody_detailp"] {
        let d = tempfile::tempdir().unwrap();
        let mut r = trial(d.path(), EXTRA);
        r.set_shaders.insert(
            "textures/femalebody".into(),
            engine::shader::Shader::AdvancedSkin.into(),
        );
        for stem in ["femalebody_n", "femalebody_sk", extra] {
            grain(d.path(), stem, 16, 16);
        }
        let sink = Arc::new(VecSink::default());
        Engine::new()
            .unwrap()
            .plan(
                r,
                &Reporter::new(sink.clone(), "test"),
                &CancelToken::default(),
            )
            .unwrap();
        let events = sink.take();
        assert!(events.iter().any(|e| matches!(&e.kind,EventKind::SetResolved{warnings,..} if warnings.iter().all(|w|w.code!=engine::codes::Code::ShaderMissingMap))));
    }
}

#[test]
fn review56_failed_slot_accounts_for_both_sources() {
    for target in [EXTRA, TARGET] {
        let d = tempfile::tempdir().unwrap();
        let r = trial(d.path(), target);
        grain(d.path(), "wall_grain", 8, 8);
        grain(d.path(), "wall_grit", 16, 8);
        let p = plan(r);
        assert!(matches!(p.jobs[0].status, JobStatus::Error { .. }));
        assert!(p.skipped.iter().any(|s| s.path.ends_with("wall_grit.png")));
        assert!(p.jobs[0].pack.is_none());
        let sink = Arc::new(VecSink::default());
        let result = Engine::new()
            .unwrap()
            .run(
                p,
                &Reporter::new(sink.clone(), "test"),
                &CancelToken::default(),
            )
            .unwrap();
        assert!(result.unmade.iter().any(|s| s
            .input
            .as_ref()
            .is_some_and(|p| p.ends_with("wall_grit.png"))));
        assert!(!sink.take().iter().any(|e| matches!(
            e.kind,
            EventKind::FileSkipped {
                kind: SkipKind::PackedSource,
                ..
            }
        )));
    }
}

#[test]
fn review56_packed_checks_read_the_declared_normal() {
    for tail in ["_n", "_detailp"] {
        let d = tempfile::tempdir().unwrap();
        let r = trial(d.path(), &TARGET.replace("_detailp", tail));
        install(
            d.path(),
            &format!(
                "{}[normal]\nfrom='_slope'\n[r]\nkind='height'\nfrom='_grain'\n",
                HEADER.replace("values", "normal_ag")
            ),
        );
        grain(d.path(), "wall_slope", 16, 16);
        image::ImageBuffer::from_pixel(16, 16, image::Rgb([12u8; 3]))
            .save(d.path().join("in/textures/wall_grain.png"))
            .unwrap();
        let session = Session::new().unwrap();
        let p = session
            .plan_and_keep(r, &rep(), &CancelToken::default())
            .unwrap();
        let got = session
            .cache()
            .analysis(&p.jobs[0])
            .unwrap()
            .checks
            .unwrap()
            .curl
            .unwrap();
        let (src, _) =
            engine::load::load_image(&d.path().join("in/textures/wall_slope.png")).unwrap();
        let want = engine::checks::curl(&src);
        assert_eq!(got.as_stored, want.as_stored);
        assert_eq!(got.flipped, want.flipped);
    }
}
