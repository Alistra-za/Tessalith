use engine::api::*;
use engine::codes::{Code, Warning};
use engine::config::Target;
use engine::events::*;
use engine::manifest::Manifest;
use engine::overrides::parse_set;
use engine::policy::AcceptSuggestions;
use engine::session::Session;
use image::{ImageBuffer, Luma, Rgb, Rgba};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn fixtures(dir: &Path) {
    let t = dir.join("textures/armor");
    std::fs::create_dir_all(&t).unwrap();
    ImageBuffer::from_fn(64, 64, |x, y| {
        Rgba([128 + (x as u8 % 8), 128, 250, 100 + y as u8])
    })
    .save(t.join("iron_n.png"))
    .unwrap();
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([x as u8 * 4, y as u8 * 4, 90]))
        .save(t.join("iron.png"))
        .unwrap();
    ImageBuffer::from_fn(64, 64, |x, _| {
        Rgba([200u8, 30, 30, if x < 32 { 255 } else { 0 }])
    })
    .save(t.join("leaf.png"))
    .unwrap();
}

fn kind(e: &EngineEvent) -> String {
    serde_json::to_value(&e.kind).unwrap()["kind"]
        .as_str()
        .unwrap()
        .to_string()
}

fn kinds(ev: &[EngineEvent], name: &str) -> usize {
    ev.iter().filter(|e| kind(e) == name).count()
}

fn request(dir: &Path) -> BatchRequest {
    let mut r = BatchRequest::new(vec![dir.join("textures")], dir.join("out"), Target::Cs);
    r.validate = true;
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.overrides = vec![
        parse_set("file:**/iron.png.subtype=diffuse").unwrap(),
        parse_set("file:**/leaf.png.subtype=diffuse").unwrap(),
    ];
    r
}

/// Note PX26: an output folder at or below a file of the project would become a folder of that name, and one in its `_sdc`
/// folder would lie among the records. Every spelling Windows reads as that name is refused, by the check, a plan, the list
/// and each phase, before anything is made.
#[test]
fn an_output_folder_never_takes_a_project_files_place() {
    use engine::also::{run_also, AlsoSpec};
    use engine::presets::{AlsoTarget, ExportConfig};
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let root = d.path().join("textures");
    let verbatim = std::fs::canonicalize(&root).unwrap();
    let (file, records) = ("project file", "Tessalith's records (_sdc)");
    let mut refused = vec![
        (root.join("sdc.toml"), file),
        (root.join("sdc.toml/out"), file),
        (root.join("sdc-project.toml/a/b"), file),
        (root.join("armor/../sdc.toml/out"), file),
        (verbatim.join("sdc.toml").join("out"), file),
        (root.join("_sdc"), records),
        (root.join("_sdc/generated.json"), records),
        (root.join("armor/../_sdc/a/b"), records),
        (verbatim.join("_sdc").join("out"), records),
    ];
    if cfg!(windows) {
        let more = [
            ("SDC.toml/out", file),
            ("sdc.toml./out", file),
            ("sdc.toml /out", file),
            ("_SDC/out", records),
            ("_sdc. /out", records),
        ];
        refused.extend(more.map(|(n, why)| (root.join(n), why)));
        refused.push((verbatim.join("sdc.toml. ").join("out"), file));
    }
    let (engine, cache) = (Engine::new().unwrap(), Default::default());
    let cancel = CancelToken::default();
    let rep = || Reporter::new(Arc::new(NullSink), new_batch_id());
    let mut wrong = vec![];
    for (out, why) in &refused {
        for dry_run in [false, true] {
            let mut req = request(d.path());
            req.set_export(out.clone());
            req.dry_run = dry_run;
            let mut said = |by: &str, e: Option<EngineError>| {
                let e = e.map(|e| (e.exit_code(), e.to_string()));
                if !matches!(&e, Some((2, text)) if text.contains(*why)) {
                    wrong.push(format!("{by} {out:?} {dry_run}: {e:?}"));
                }
            };
            said("check", engine.check(req.clone()).err());
            let plan = engine.plan(req.clone(), &rep(), &cancel);
            said("plan", plan.err());
            let list = engine::inventory::inventory(&engine, &cache, req, None, &cancel);
            said("list", list.err().map(|s| s.error));
            let mut req = request(d.path());
            req.dry_run = dry_run;
            let spec = AlsoSpec {
                pbr_only: Default::default(),
                cfg: ExportConfig {
                    also: vec![AlsoTarget::Vanilla],
                    ..Default::default()
                },
                location: out.clone(),
                scanned: false,
            };
            let also = run_also(&engine, &cache, req, &spec, Arc::new(NullSink), &cancel);
            said("also", also.err());
        }
        let left: Vec<_> = std::fs::read_dir(&root).unwrap().flatten().collect();
        if left.len() != 1 {
            wrong.push(format!("{out:?} left {left:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    for out in [
        "sdc.toml.d/out",
        "sub/sdc.toml/out",
        "sdc-project",
        "_sdc2/out",
        "sub/_sdc/out",
    ] {
        let mut req = request(d.path());
        req.set_export(root.join(out));
        assert!(engine.check(req).is_ok(), "{out}");
    }
}

/// Note PX26: the project of an explicit config has its files where the config lies, whatever the inputs are.
#[test]
fn an_output_folder_never_takes_the_place_of_a_configs_project_files() {
    use engine::also::{run_also, AlsoSpec};
    use engine::presets::{AlsoTarget, ExportConfig, FolderNames};
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let project = d.path().join("Mod");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::copy(
        d.path().join("textures/armor/iron_n.png"),
        project.join("iron_n.png"),
    )
    .unwrap();
    std::fs::write(project.join("sdc.toml"), "").unwrap();
    let (engine, cache) = (Engine::new().unwrap(), Default::default());
    let cancel = CancelToken::default();
    let mut wrong = vec![];
    for input in [project.join("iron_n.png"), d.path().join("textures")] {
        for dry_run in [false, true] {
            let mut said = |by: &str, e: Option<EngineError>| {
                let e = e.map(|e| (e.exit_code(), e.to_string()));
                if !matches!(&e, Some((2, text)) if text.contains("project")) {
                    wrong.push(format!("{by} {input:?} {dry_run}: {e:?}"));
                }
            };
            let request = |out: &Path| {
                let mut req = request(d.path());
                req.inputs = vec![input.clone()];
                req.project_config = Some(project.join("sdc.toml"));
                req.dry_run = dry_run;
                req.set_export(out.to_path_buf());
                req
            };
            for out in ["sdc-project.toml/out", "_sdc"] {
                let req = request(&project.join(out));
                said(out, engine.check(req.clone()).err());
                let list = engine::inventory::inventory(&engine, &cache, req, None, &cancel);
                said(out, list.err().map(|s| s.error));
            }
            // The location is no project file; one of its folders is.
            let spec = AlsoSpec {
                pbr_only: Default::default(),
                cfg: ExportConfig {
                    also: vec![AlsoTarget::Vanilla],
                    names: FolderNames {
                        pbr: Some("sdc-project.toml".into()),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                location: project.clone(),
                scanned: false,
            };
            let req = request(&project);
            let also = run_also(&engine, &cache, req, &spec, Arc::new(NullSink), &cancel);
            said("also", also.err());
        }
    }
    let left: Vec<_> = std::fs::read_dir(&project).unwrap().flatten().collect();
    assert_eq!(left.len(), 2, "{left:?}\n{}", wrong.join("\n"));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn run(req: BatchRequest) -> (BatchSummary, Vec<EngineEvent>) {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    let s = e.run(plan, &rep, &CancelToken::default()).unwrap();
    (s, sink.take())
}

#[path = "currency/wire.rs"]
mod wire;

mod legacy_effort {
    use super::*;
    use engine::config::{Effort, Format, NormalMips, Profile, SearchRadius};
    use engine::manifest::profile_sha256;
    use serde_json::Value;

    fn records() -> Value {
        serde_json::from_str(include_str!("currency/legacy-effort.json")).unwrap()
    }

    struct Conversion {
        _dir: tempfile::TempDir,
        req: BatchRequest,
        engine: Engine,
        sink: Arc<VecSink>,
        reporter: Reporter,
        cancel: CancelToken,
        profile: Profile,
        manifest: Manifest,
        output: PathBuf,
        original: Value,
    }

    impl Conversion {
        fn seed(old: &Value) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let input = dir.path().join("swatch.png");
            let profile: Profile = serde_json::from_value(old["profile"].clone()).unwrap();
            if profile.format.is_hdr() {
                ImageBuffer::from_fn(32, 32, |x, y| {
                    let v = (x + y) as u16 * 600;
                    Rgb([v + 5000, v + 9000, v + 17000])
                })
                .save(&input)
                .unwrap();
            } else {
                ImageBuffer::from_fn(32, 32, |x, y| {
                    let v = (x + y) as u8 * 2;
                    Rgba([v + 25, v + 45, v + 80, if x < 17 { 255 } else { 0 }])
                })
                .save(&input)
                .unwrap();
            }
            let mut req = BatchRequest::new(vec![input], dir.path().join("out"), Target::Cs);
            req.overrides.push(parse_set("subtype=diffuse").unwrap());
            req.on_existing = OnExisting::IfChanged;
            req.validate = false;
            let engine = Engine::new().unwrap();
            let sink = Arc::new(VecSink::default());
            let reporter = Reporter::new(sink.clone(), "legacy-effort");
            let cancel = CancelToken::default();
            let mut plan = engine.plan(req.clone(), &reporter, &cancel).unwrap();
            assert_eq!(plan.jobs.len(), 1);
            let output = plan.jobs[0].output.clone();
            // The real writer supplied this profile. The synthetic source serves the
            // output and ownership paths independently of the project's policy.
            plan.jobs[0].profile = profile.clone();
            plan.jobs[0].status = engine::policy::JobStatus::Ready;
            let root = plan.request.output_root.clone();
            let summary = engine.run(plan, &reporter, &cancel).unwrap();
            assert_eq!(summary.converted, 1, "{summary:#?}");
            sink.take();
            let manifest = Manifest::at(&root);
            let entries = manifest.read().unwrap();
            assert_eq!(entries.len(), 1);
            let mut original = entries.into_values().next().unwrap().raw;
            for key in [
                "profile",
                "profile_sha256",
                "engine_version",
                "encode_version",
            ] {
                original[key] = old[key].clone();
            }
            // These tests isolate route and target changes. A colour record written at 3.3.0 stays on the arm
            // it had then, so follow the arm as it moves; records on an older arm keep it.
            if old["encode_version"] == "3.3.0" {
                original["encode_version"] =
                    engine::manifest::encode_version(profile.subtype).into();
            }
            if old["engine_version"] == "3.2.0" {
                let fields = original.as_object_mut().unwrap();
                fields.remove("output_sha256");
                fields.remove("spelling");
            }
            let conversion = Self {
                _dir: dir,
                req,
                engine,
                sink,
                reporter,
                cancel,
                profile,
                manifest,
                output,
                original,
            };
            conversion.write_record(&conversion.original);
            conversion
        }

        fn write_record(&self, record: &Value) {
            std::fs::write(self.manifest.path(), format!("{record}\n")).unwrap();
        }

        fn plan(&self, ev: EvScope, validate: bool) -> Plan {
            let mut req = self.req.clone();
            req.ev = ev;
            req.validate = validate;
            let mut plan = self.engine.plan(req, &self.reporter, &self.cancel).unwrap();
            plan.jobs[0].profile = self.profile.clone();
            plan.jobs[0].status = engine::policy::JobStatus::Ready;
            self.sink.take();
            plan
        }

        fn preview(&self, plan: &Plan) -> PreviewVerdict {
            let verdicts = self.engine.currency_preview(plan, &self.cancel).unwrap();
            assert_eq!(verdicts.len(), 1);
            *verdicts.values().next().unwrap()
        }

        fn run(&self, plan: Plan) -> (BatchSummary, Vec<EngineEvent>) {
            let summary = self.engine.run(plan, &self.reporter, &self.cancel).unwrap();
            (summary, self.sink.take())
        }
    }

    fn assert_counters(summary: &BatchSummary, events: &[EngineEvent], older: bool, lower: bool) {
        assert_eq!(summary.converted, 0, "{summary:#?}");
        assert_eq!(summary.up_to_date, 1, "{summary:#?}");
        assert_eq!(summary.kept_older_encode, u32::from(older), "{summary:#?}");
        assert_eq!(summary.kept_lower_target, u32::from(lower), "{summary:#?}");
        assert_eq!(
            warnings(events, Code::OutKeptOlderEncode).len(),
            usize::from(older)
        );
        assert_eq!(
            warnings(events, Code::OutKeptLowerTarget).len(),
            usize::from(lower)
        );
    }

    #[test]
    fn old_writer_profiles_keep_only_the_changed_routes_and_lower_targets() {
        for (name, record) in records()["records"].as_object().unwrap() {
            let mut conversion = Conversion::seed(record);
            // The 2.0.0 records (BC4, BC5) test the effort rules, not the arm move: only each format's `-default`
            // record stays on its old arm, so the move itself is covered once and the rest follow the arm.
            if record["encode_version"] == "2.0.0" && !name.ends_with("-default") {
                conversion.original["encode_version"] =
                    engine::manifest::encode_version(conversion.profile.subtype).into();
                let seeded = conversion.original.clone();
                conversion.write_record(&seeded);
            }
            let encoder = &record["profile"]["encoder"];
            let effort = encoder["effort"].as_str().unwrap();
            // A record on an arm that has since moved reads as an older encode: `normal` (3.2.0) in 3.5 (Note NR3b),
            // and every arm but the cubemap's (2.0.0, 3.2.0) in 3.5 (Note NS17).
            let moved = conversion.original["encode_version"]
                != engine::manifest::encode_version(conversion.profile.subtype);
            let (older, lower, property) = match conversion.profile.format {
                Format::Bc7 => (
                    matches!(effort, "veryfast" | "fast" | "slowest") || moved,
                    false,
                    "bc7",
                ),
                Format::Bc6hUf16 => (
                    matches!(effort, "veryfast" | "fast" | "veryslow") || moved,
                    false,
                    "bc6h_uf16",
                ),
                Format::Bc1 => (moved, false, "bc1"),
                Format::Bc3 => (moved, encoder["bc45_search_radius"] == "slowest", "bc3"),
                Format::Bc4 => (moved, encoder["bc45_search_radius"] == "slowest", "bc4"),
                Format::Bc5 => (moved, encoder["bc45_search_radius"] == "slowest", "bc5"),
                other => panic!("{name}: unexpected format {other:?}"),
            };
            if name.ends_with("fast-preview") {
                assert_eq!(
                    profile_sha256(&conversion.profile).unwrap(),
                    record["profile_sha256"]
                );
            }
            let same_target = if older || lower {
                PreviewVerdict::Kept {
                    older_encode: older,
                    lower_target: lower,
                }
            } else {
                PreviewVerdict::Current
            };
            let ordinary = conversion.plan(EvScope::Off, false);
            assert_eq!(conversion.preview(&ordinary), same_target, "{name}");
            let (summary, events) = conversion.run(ordinary);
            assert_counters(&summary, &events, older, lower);
            let scoped = conversion.plan(scope(&[property]), false);
            if older {
                assert_eq!(
                    conversion.preview(&scoped),
                    PreviewVerdict::WillWrite,
                    "{name}"
                );
                assert_eq!(conversion.run(scoped).0.converted, 1, "{name}");
                let repeat = conversion.plan(scope(&[property]), false);
                let (summary, events) = conversion.run(repeat);
                assert_counters(&summary, &events, false, false);
            } else {
                assert_eq!(conversion.preview(&scoped), same_target, "{name}");
                let (summary, events) = conversion.run(scoped);
                assert_counters(&summary, &events, false, lower);
            }
        }
    }

    /// Note PU: records the engine wrote while the switch was still `mips.normal`, with the hashes it stored then. A baked
    /// `_n`'s holds a raw `renormalize_bake` beside the hash of `renormalize`, and still authenticates for an effort drop.
    /// A `_cnr` that was opted out bakes again, or is kept when it is switched off first; an effort drop then writes it
    /// again, because its record reads as on. A type that kept `renormalize_bake` in its own hash is written once. No
    /// file is written twice. Catches a stored `normal` that decides anything.
    #[test]
    fn old_records_after_the_switch_moved() {
        const N: &str = "5af73c402f5e8709a1c484c1553fcc7091fce9ffad0b46295b9ca730e0fce187";
        const ROUGH: &str = "d59d84094d951ec714b33e35577df38aaffe50f49155748d080afdfcc2d2d539";
        const ROUGH_KEY: &str = "e4e0cde4fd6399b8cc6da5aea3ddf75249b935489bff62c6558ad13b3e256f59";
        const COAT: &str = "ae342b6abbb70a94e8d7514a346320cdf0c425a3ae44c8da777508c359544e33";
        const COAT_OFF: &str = "169e48b1d4843f40425c6549b2469ab5dad7424af485e4e501f72cc2985ad613";
        let (keep, bake) = ("renormalize", "renormalize_bake");
        // (sub-type, stored `mips.normal`, stored hash, the switch now, an effort drop, (written, kept lower))
        for (subtype, normal, hash, switch, drop, want) in [
            ("pbr_normal", bake, N, None, true, (0, 1)),
            ("pbr_normal", bake, N, None, false, (0, 0)),
            ("rmaos", keep, ROUGH, None, false, (0, 0)),
            ("rmaos", bake, ROUGH_KEY, None, false, (1, 0)),
            ("coat_normal", bake, COAT, None, false, (0, 0)),
            ("coat_normal", bake, COAT, None, true, (0, 1)),
            ("coat_normal", keep, COAT_OFF, None, false, (1, 0)),
            ("coat_normal", keep, COAT_OFF, Some(false), false, (0, 0)),
            ("coat_normal", keep, COAT_OFF, Some(false), true, (1, 0)),
        ] {
            let at = format!("{subtype} {normal} {switch:?} drop {drop}");
            let mut encoder = serde_json::json!({
                "effort": "default", "perceptual": false, "bc7_flat_tolerance": "data",
                "bc45_search_radius": "default"
            });
            if subtype == "rmaos" {
                encoder["channel_guard"] = serde_json::json!({ "g": true });
            }
            let coat = subtype == "coat_normal";
            let mut conversion = Conversion::seed(&serde_json::json!({
                "profile_sha256": hash,
                "engine_version": "3.7.0",
                "encode_version": if subtype == "pbr_normal" { "3.5.0" } else { "3.7.0" },
                "profile": {
                    "target": "cs",
                    "category": if subtype == "rmaos" { "mixed_packed" } else { "normal" },
                    "subtype": subtype,
                    "color": { "content": "linear", "tag": "unorm" },
                    "alpha": {
                        "policy": if coat { "data" } else { "remove" }, "threshold": 127,
                        "compare": "gt", "exact_opaque": false
                    },
                    "channels": {
                        "swizzle": null, "flip_green": false, "reconstruct_z": false,
                        "grayscale_source": "r"
                    },
                    "mips": {
                        "levels": "full", "filter": "box", "normal": normal,
                        "normal_base": "renormalize", "bake_clamp": 0.25, "coverage": "auto"
                    },
                    "format": "bc7",
                    "header": "auto",
                    "encoder": encoder,
                    "validation": {},
                    "packing": {
                        "enabled": true, "roughness_default": 0.5, "prefer": "prepacked", "fill": {}
                    }
                }
            }));
            // As the planner resolves it now.
            conversion.profile.mips.normal = NormalMips::Renormalize;
            conversion.profile.mips.variance_bake = switch;
            if drop {
                conversion.profile.encoder.effort = Effort::Fast;
            }
            let run = || {
                let s = conversion.run(conversion.plan(EvScope::Off, false)).0;
                (s.converted, s.kept_lower_target)
            };
            assert_eq!(run(), want, "{at}");
            assert_eq!(run().0, 0, "{at}: the second run");
        }
    }

    /// Note PV: a setting that is skipped changes nothing about whose file is whose: an output that 3.2.0 recorded, without
    /// a hash, is kept, and replaced when its settings change.
    #[test]
    fn a_skipped_setting_leaves_the_files_of_an_old_record_ours() {
        let old = &records()["records"]["bc7-normal-v320"];
        let mut conversion = Conversion::seed(old);
        assert!(conversion.original.get("output_sha256").is_none());
        let config = conversion.req.inputs[0].with_file_name("sdc.toml");
        std::fs::write(&config, "[defaults]\ndrop_top_mip = true\n").unwrap();
        conversion.req.project_config = Some(config);
        let run = |c: &Conversion| {
            let engine = &c.engine;
            let mut plan = engine.plan(c.req.clone(), &c.reporter, &c.cancel).unwrap();
            let events = c.sink.take();
            assert_eq!(warnings(&events, Code::CfgSkipped).len(), 1);
            plan.jobs[0].profile = c.profile.clone();
            plan.jobs[0].status = engine::policy::JobStatus::Ready;
            c.run(plan).0
        };
        let kept = run(&conversion);
        assert_eq!((kept.converted, kept.up_to_date), (0, 1), "{kept:?}");
        conversion.profile.mips.levels = engine::config::MipLevels::Count(2);
        let written = run(&conversion);
        assert_eq!((written.converted, written.failed), (1, 0), "{written:?}");
        assert!(written.not_written.is_empty(), "{written:?}");
    }
    #[test]
    fn same_hash_fast_preview_uses_the_writers_numeric_age_and_format_scope() {
        let old = records();
        for (name, property, other) in [
            ("bc7-fast-preview", "bc7", "bc6h_uf16"),
            ("bc6h-hdr-fast-preview", "bc6h_uf16", "bc7"),
        ] {
            let conversion = Conversion::seed(&old["records"][name]);
            for age in [None, Some("3.3.9"), Some("3.3.0-pre"), Some("3.4.0")] {
                let mut record = conversion.original.clone();
                if let Some(age) = age {
                    record["engine_version"] = age.into();
                } else {
                    record.as_object_mut().unwrap().remove("engine_version");
                }
                conversion.write_record(&record);
                let old = age != Some("3.4.0");
                let (summary, events) = conversion.run(conversion.plan(scope(&[other]), false));
                assert_counters(&summary, &events, old, false);
                let plan = conversion.plan(scope(&[property]), false);
                assert_eq!(
                    matches!(conversion.preview(&plan), PreviewVerdict::WillWrite),
                    old
                );
            }
        }
    }

    #[test]
    fn legacy_wire_hash_rejects_altered_tokens_fields_and_hashes() {
        let old = records();
        let conversion = Conversion::seed(&old["records"]["bc7-veryslow"]);
        assert!(!matches!(
            conversion.preview(&conversion.plan(EvScope::default(), false)),
            PreviewVerdict::WillWrite
        ));
        for edit in ["missing", "unknown", "altered", "unemitted", "hash"] {
            let mut record = conversion.original.clone();
            let encoder = record["profile"]["encoder"].as_object_mut().unwrap();
            match edit {
                "missing" => {
                    encoder.remove("effort");
                }
                "unknown" => {
                    encoder.insert("effort_typo".into(), "veryslow".into());
                }
                "altered" => {
                    encoder.insert("effort".into(), "slowest".into());
                }
                "unemitted" => {
                    encoder.insert("effort".into(), "slow".into());
                }
                "hash" => {
                    record["profile_sha256"] = "0".repeat(64).into();
                }
                _ => unreachable!(),
            }
            conversion.write_record(&record);
            let plan = conversion.plan(EvScope::default(), false);
            assert_eq!(
                conversion.preview(&plan),
                PreviewVerdict::WillWrite,
                "{edit}"
            );
        }
    }

    #[test]
    fn legacy_route_and_radius_ranks_keep_their_independent_flags() {
        let old = records();
        let mut bc7 = Conversion::seed(&old["records"]["bc7-slowest"]);
        bc7.profile.encoder.effort = Effort::Fast;
        let plan = bc7.plan(EvScope::default(), false);
        assert_eq!(
            bc7.preview(&plan),
            PreviewVerdict::Kept {
                older_encode: true,
                lower_target: true,
            }
        );
        let (summary, events) = bc7.run(plan);
        assert_counters(&summary, &events, true, true);
        assert_eq!(
            bc7.preview(&bc7.plan(scope(&["bc7"]), false)),
            PreviewVerdict::WillWrite
        );

        let mut bc4 = Conversion::seed(&old["records"]["bc4-slowest"]);
        bc4.profile.encoder.bc45_search_radius = SearchRadius::Max;
        assert_eq!(
            bc4.preview(&bc4.plan(scope(&["bc4"]), false)),
            PreviewVerdict::WillWrite
        );
    }

    #[test]
    fn validating_in_place_preserves_the_legacy_profile_and_hash() {
        let old = records();
        for (name, released) in [
            (
                "bc7-skipped",
                include_str!("currency/released-bc7-skipped.json"),
            ),
            (
                "bc6h-srgb-skipped",
                include_str!("currency/released-bc6h-srgb-skipped.json"),
            ),
        ] {
            let conversion = Conversion::seed(&old["records"][name]);
            std::fs::write(
                conversion.manifest.path(),
                wire::seed(&conversion.original, released),
            )
            .unwrap();
            let dds = std::fs::read(&conversion.output).unwrap();
            let stamp = engine::policy::SourceStamp::of(&conversion.output);
            let (summary, events) = conversion.run(conversion.plan(EvScope::All, true));
            assert_counters(&summary, &events, false, false);
            assert_eq!(summary.checked, 1, "{name}: {summary:#?}");
            let lines = std::fs::read_to_string(conversion.manifest.path()).unwrap();
            wire::assert_members(lines.lines().last().unwrap(), released);
            let latest = conversion
                .manifest
                .read()
                .unwrap()
                .into_values()
                .next()
                .unwrap()
                .raw;
            for key in ["profile", "profile_sha256"] {
                assert_eq!(latest[key], conversion.original[key], "{name}: {key}");
            }
            let mut prior = conversion.original.clone();
            prior["validation"] = latest["validation"].clone();
            prior["ts"] = latest["ts"].clone();
            assert_eq!(
                latest, prior,
                "{name}: only validation and timestamp may change"
            );
            assert_eq!(latest["validation"]["passed"], true, "{name}");
            assert!(latest["validation"].get("skipped").is_none(), "{name}");
            let (summary, events) = conversion.run(conversion.plan(EvScope::All, true));
            assert_counters(&summary, &events, false, false);
            assert_eq!(summary.checked, 0, "{name}: {summary:#?}");
            assert_eq!(engine::policy::SourceStamp::of(&conversion.output), stamp);
            assert!(std::fs::read(&conversion.output).unwrap() == dds);
        }
    }
}

fn files_with_ext(root: &Path, ext: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(|e| e.ok())
        .map(|e| e.into_path())
        .filter(|p| p.extension().is_some_and(|x| x == ext))
        .collect();
    v.sort();
    v
}

#[test]
fn converts_skips_unresolved_and_reruns_as_up_to_date() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let (s, ev) = run(request(d.path()));
    // leaf.png: diffuse with varying alpha -> alpha meaning unconfirmed -> skipped
    assert_eq!((s.converted, s.skipped, s.failed), (2, 1, 0), "{ev:#?}");
    assert_eq!(s.exit_code(), 1);
    assert!(d.path().join("out/textures/armor/iron_n.dds").exists());
    assert!(!d.path().join("out/textures/armor/leaf.dds").exists());
    assert_eq!(kinds(&ev, "file_done"), 2);
    assert_eq!(kinds(&ev, "batch_done"), 1);
    assert!(ev.windows(2).all(|w| w[0].seq < w[1].seq));
    let skipped: Vec<_> = ev.iter().filter(|e| kind(e) == "file_skipped").collect();
    assert_eq!(skipped.len(), 1);
    assert!(skipped[0].path.as_deref().unwrap().ends_with("leaf.png"));
    assert!(matches!(
        skipped[0].kind,
        EventKind::FileSkipped {
            code: Some(Code::SugLowConfidence),
            ..
        }
    ));
    let m = Manifest::at(&d.path().join("out/textures")).load().unwrap();
    assert_eq!(m.len(), 2);
    assert!(m.contains_key("armor/iron_n.dds"), "{:?}", m.keys());

    let mut req = request(d.path());
    req.overrides
        .push(parse_set("file:**/leaf.png.alpha.policy=cutout").unwrap());
    let (s, _) = run(req);
    assert_eq!((s.converted, s.up_to_date, s.skipped), (1, 2, 0));
    assert_eq!(s.exit_code(), 0);
}

#[test]
fn events_follow_the_documented_order() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let (_, ev) = run(request(d.path()));
    let names: Vec<String> = ev.iter().map(kind).collect();
    assert_eq!(names.first().map(String::as_str), Some("batch_started"));
    assert_eq!(names.last().map(String::as_str), Some("batch_done"));
    let first = |k: &str| names.iter().position(|n| n == k).unwrap();
    let last = |k: &str| names.iter().rposition(|n| n == k).unwrap();
    assert!(last("file_discovered") < first("set_resolved"));
    assert!(last("set_resolved") < first("file_planned"));
    assert!(last("file_planned") < first("file_started"));
    // Per file: started, progress, done.
    for path in ev
        .iter()
        .filter(|e| kind(e) == "file_done")
        .map(|e| e.path.clone())
    {
        let of: Vec<&str> = ev
            .iter()
            .filter(|e| e.path == path)
            .map(|e| match &e.kind {
                EventKind::FileStarted => "started",
                EventKind::Progress { .. } => "progress",
                EventKind::FileDone { .. } => "done",
                _ => "other",
            })
            .filter(|k| *k != "other")
            .collect();
        assert_eq!(of.first(), Some(&"started"), "{of:?}");
        assert_eq!(of.last(), Some(&"done"), "{of:?}");
        assert!(of.contains(&"progress"));
    }
}

#[test]
fn dry_run_writes_nothing_and_plans_every_file() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let mut req = request(d.path());
    req.dry_run = true;
    let (_, ev) = run(req);
    assert_eq!(kinds(&ev, "file_planned"), 3);
    assert_eq!(kinds(&ev, "file_started"), 0);
    assert!(!d.path().join("out").exists());
}

#[test]
fn bad_override_value_is_a_usage_error_and_cancel_cancels() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let mut req = request(d.path());
    req.overrides.push(parse_set("format=bc9").unwrap());
    let rep = Reporter::new(Arc::new(NullSink), "x");
    assert!(matches!(
        Engine::new()
            .unwrap()
            .plan(req, &rep, &CancelToken::default()),
        Err(EngineError::Usage(_))
    ));

    let e = Engine::new().unwrap();
    let plan = e
        .plan(request(d.path()), &rep, &CancelToken::default())
        .unwrap();
    let c = CancelToken::default();
    c.cancel();
    let s = e.run(plan, &rep, &c).unwrap();
    assert_eq!(s.cancelled.len(), 2);
    assert_eq!(s.exit_code(), 1);
    assert!(files_with_ext(&d.path().join("out"), "tmp").is_empty());
    assert!(files_with_ext(&d.path().join("out"), "dds").is_empty());
}

#[test]
fn duplicates_and_dds_inputs_are_skipped_with_codes() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let t = d.path().join("textures/armor");
    ImageBuffer::from_fn(4, 4, |_, _| Rgb([1u8, 2, 3]))
        .save(t.join("iron_n.tga"))
        .unwrap();
    std::fs::write(t.join("old.dds"), b"DDS ").unwrap();
    let rep = Reporter::new(Arc::new(NullSink), "x");
    let plan = Engine::new()
        .unwrap()
        .plan(request(d.path()), &rep, &CancelToken::default())
        .unwrap();
    let codes: Vec<_> = plan.skipped.iter().map(|s| s.code).collect();
    assert_eq!(
        codes
            .iter()
            .filter(|c| **c == Some(Code::InDuplicate))
            .count(),
        2
    );
    assert!(codes.contains(&Some(Code::InDdsSkipped)));
}

/// A 512x512 tangent-space normal (`_n`, BC5 under `cs`): 128 block rows, so the encode bands really run in
/// parallel.
fn big_normal(dir: &Path) {
    ImageBuffer::from_fn(512, 512, |x, y| {
        let (u, v) = ((x % 64) as f32 / 63.0 - 0.5, (y % 48) as f32 / 47.0 - 0.5);
        Rgb([(128.0 + 100.0 * u) as u8, (128.0 + 100.0 * v) as u8, 230])
    })
    .save(dir.join("textures/armor/plate_n.png"))
    .unwrap();
}

/// Same inputs with one worker and with every core: byte-identical outputs, all validated.
#[test]
fn output_bytes_do_not_depend_on_the_thread_count() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    big_normal(d.path());
    let mut req = request(d.path());
    req.overrides
        .push(parse_set("file:**/leaf.png.alpha.policy=cutout").unwrap());
    let outs = [1usize, 0].map(|jobs| {
        let mut r = req.clone();
        r.jobs = jobs;
        r.output_root = d.path().join(format!("out{jobs}"));
        let (s, ev) = run(r);
        assert_eq!(s.converted, 4, "{ev:#?}");
        assert_eq!(s.validation_failed, 0, "{ev:#?}");
        assert_eq!(s.exit_code(), 0, "{s:?}");
        files_with_ext(&d.path().join(format!("out{jobs}")), "dds")
    });
    assert_eq!(outs[0].len(), 4);
    for (a, b) in outs[0].iter().zip(&outs[1]) {
        assert_eq!(a.file_name(), b.file_name());
        assert_eq!(
            std::fs::read(a).unwrap(),
            std::fs::read(b).unwrap(),
            "{a:?}"
        );
    }
}

/// The most files between `file_started` and their `file_done`/`file_failed` at any point of the event stream.
fn peak_in_flight(ev: &[EngineEvent]) -> usize {
    let mut open = std::collections::BTreeSet::new();
    let mut peak = 0;
    for e in ev {
        match &e.kind {
            EventKind::FileStarted => {
                open.insert(e.path.clone());
                peak = peak.max(open.len());
            }
            EventKind::FileDone { .. } | EventKind::FileFailed { .. } => {
                open.remove(&e.path);
            }
            _ => {}
        }
    }
    peak
}

/// A budget smaller than one file admits files one at a time and still finishes.
#[test]
fn tiny_memory_budget_still_converts_everything() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let mut req = request(d.path());
    req.mem_budget = 1;
    req.jobs = 4;
    let (s, ev) = run(req);
    assert_eq!((s.converted, s.failed), (2, 0));
    assert_eq!(peak_in_flight(&ev), 1);
}

/// M1: a worker waiting inside a file's band-parallel encode may pick up another admitted file, so admission also
/// caps unfinished files at the pool size; nesting can then never go deeper than the thread count.
#[test]
fn files_in_flight_never_exceed_the_worker_count() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    big_normal(d.path());
    let t = d.path().join("textures/armor");
    for i in 0..12 {
        ImageBuffer::from_fn(128, 128, |x, y| {
            Rgb([(x * 2) as u8, (y * 2) as u8, (i * 20) as u8])
        })
        .save(t.join(format!("cloth{i}_n.png")))
        .unwrap();
    }
    let mut req = request(d.path());
    req.jobs = 2;
    let (s, ev) = run(req);
    assert_eq!((s.converted, s.failed), (15, 0), "{ev:#?}");
    assert!(peak_in_flight(&ev) <= 2, "peak {}", peak_in_flight(&ev));
}

/// Codex-B I1: planning loads and analyses through the same byte admission as conversion, in a plan and in a dry
/// run. Eight 256x256 inputs on four workers: a budget below one file admits them one at a time (the peak is one
/// file's estimate, not the sum), and a budget of 2.5 files never holds more than two.
#[test]
fn planning_admits_loads_through_the_memory_budget() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures/armor");
    std::fs::create_dir_all(&t).unwrap();
    for i in 0..8u32 {
        ImageBuffer::from_fn(256, 256, |x, y| Rgb([x as u8, y as u8, (i * 30) as u8]))
            .save(t.join(format!("wall{i}.png")))
            .unwrap();
    }
    // The conversion estimator: float RGBA base with its mip chain, counted three times.
    let one = 256u64 * 256 * 16 * 134 / 100 * 3;
    for dry_run in [false, true] {
        for (budget, max_files) in [(1, 1), (one * 5 / 2, 2)] {
            let mut req = request(d.path());
            req.jobs = 4;
            req.mem_budget = budget;
            req.dry_run = dry_run;
            let sink = Arc::new(VecSink::default());
            let rep = Reporter::new(sink.clone(), new_batch_id());
            let plan = Engine::new()
                .unwrap()
                .plan(req, &rep, &CancelToken::default())
                .unwrap();
            assert_eq!(plan.jobs.len(), 8, "{:#?}", sink.take());
            let peak = plan.peak_admitted_bytes;
            let what = format!("dry_run {dry_run}, budget {budget}: peak {peak}");
            assert!(peak >= one, "{what}");
            assert!(peak <= one * max_files, "{what}");
            if max_files == 1 {
                assert_eq!(peak, one, "{what}");
            }
        }
    }
}

/// I1: a failure after the DDS is written (here the manifest append) removes the output and fails the file, so
/// the next run does not keep an unrecorded output as OUT-UNKNOWN-EXISTING.
#[test]
fn a_failed_manifest_append_removes_the_output() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let manifest = Manifest::at(&d.path().join("out/textures"));
    std::fs::create_dir_all(manifest.path().parent().unwrap()).unwrap();
    std::fs::write(manifest.path(), b"").unwrap();
    let set_readonly = |ro: bool| {
        let mut perm = std::fs::metadata(manifest.path()).unwrap().permissions();
        perm.set_readonly(ro);
        std::fs::set_permissions(manifest.path(), perm).unwrap();
    };
    set_readonly(true);
    let (s, ev) = run(request(d.path()));
    set_readonly(false);
    assert_eq!((s.converted, s.failed), (0, 2), "{ev:#?}");
    assert_eq!(s.exit_code(), 1);
    assert!(
        files_with_ext(&d.path().join("out"), "dds").is_empty(),
        "{:?}",
        files_with_ext(&d.path().join("out"), "dds")
    );
    assert_eq!(kinds(&ev, "file_done"), 0);
    let failed: Vec<_> = ev
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::FileFailed { stage, error } => Some((*stage, error.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(failed.len(), 2);
    assert!(
        failed
            .iter()
            .all(|(st, err)| *st == Stage::Write && err.contains("manifest")),
        "{failed:?}"
    );

    // The rerun converts both instead of keeping unrecorded outputs.
    let (s, _) = run(request(d.path()));
    assert_eq!((s.converted, s.failed), (2, 0));
}

/// The two-output fixture: `iron.dds` and `iron_n.dds`, without `leaf.png` (whose low-confidence skip would add one
/// to every `skipped` count and make the exit code 1 on its own).
fn two_outputs(dir: &Path) {
    fixtures(dir);
    std::fs::remove_file(dir.join("textures/armor/leaf.png")).unwrap();
}

/// Spec C4: a failed manifest append after a replace keeps the new output, a complete DDS without a record (the old
/// one was Tessalith's and stale, and is already gone), and the failure says so.
#[test]
fn a_failed_append_after_a_replace_keeps_the_new_output() {
    let d = tempfile::tempdir().unwrap();
    two_outputs(d.path());
    let (s, ev) = run(request(d.path()));
    assert_eq!(s.converted, 2, "{ev:#?}");
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([y as u8 * 4, x as u8 * 4, 30]))
        .save(d.path().join("textures/armor/iron.png"))
        .unwrap();
    let manifest = Manifest::at(&d.path().join("out/textures"));
    let set_readonly = |ro: bool| {
        let mut perm = std::fs::metadata(manifest.path()).unwrap().permissions();
        perm.set_readonly(ro);
        std::fs::set_permissions(manifest.path(), perm).unwrap();
    };
    set_readonly(true);
    let (s, ev) = run(request(d.path()));
    set_readonly(false);
    assert_eq!((s.converted, s.failed), (0, 1), "{ev:#?}");
    let out = d.path().join("out/textures/armor/iron.dds");
    engine::dds::read_dds(&std::fs::read(&out).expect("the new output is kept"))
        .expect("a complete DDS");
    let failed: Vec<_> = ev
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::FileFailed { error, .. } => Some(error.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(
        failed[0].contains("manifest") && failed[0].ends_with("kept without a record"),
        "{failed:?}"
    );
}

/// Note LY: each record holds the SHA-256 of the bytes written, which is what makes the file on disk Tessalith's.
#[test]
fn a_record_holds_the_hash_of_the_written_bytes() {
    let d = tempfile::tempdir().unwrap();
    two_outputs(d.path());
    let (s, ev) = run(request(d.path()));
    assert_eq!(s.converted, 2, "{ev:#?}");
    let root = d.path().join("out/textures");
    let m = Manifest::at(&root).load().unwrap();
    assert_eq!(m.len(), 2, "{:?}", m.keys());
    for (key, e) in &m {
        let want = engine::publish::sha256_hex(&std::fs::read(root.join(key)).unwrap());
        assert_eq!(e.output_sha256.as_deref(), Some(want.as_str()), "{key}");
        assert_eq!(e.raw["output_sha256"], want.as_str(), "{key}: the raw line");
    }
}

/// Note LY (owner: refuse and warn): an output replaced by hand after it was recorded is not Tessalith's, so it is
/// kept and named, not re-encoded.
#[test]
fn a_hand_replaced_output_is_kept_and_named() {
    let d = tempfile::tempdir().unwrap();
    two_outputs(d.path());
    run(request(d.path()));
    let out = d.path().join("out/textures/armor/iron.dds");
    let good = std::fs::read(&out).unwrap();
    let half = &good[..good.len() / 2];
    std::fs::write(&out, half).unwrap();
    let (s, ev) = run(request(d.path()));
    // Two outputs: iron_n.dds is current, iron.dds is kept.
    assert_eq!((s.converted, s.up_to_date, s.skipped), (0, 1, 1), "{ev:#?}");
    assert_eq!(std::fs::read(&out).unwrap(), half);
    let w = warnings(&ev, Code::OutChangedExisting);
    assert_eq!(w.len(), 1, "{ev:#?}");
    assert!(
        w[0].message.contains("armor/iron.dds")
            && w[0].message.contains("changed since Tessalith wrote it"),
        "{}",
        w[0].message
    );
    assert!(ev.iter().any(|e| matches!(
        e.kind,
        EventKind::FileSkipped {
            kind: SkipKind::UnknownExisting,
            code: Some(Code::OutChangedExisting),
            ..
        }
    )));
    assert_eq!(s.exit_code(), 1);
}

/// Note LY: a stamp that moved over the same bytes is still Tessalith's output; it is written as stale.
#[test]
fn a_touched_output_with_the_same_bytes_is_still_ours() {
    let d = tempfile::tempdir().unwrap();
    two_outputs(d.path());
    run(request(d.path()));
    let out = d.path().join("out/textures/armor/iron.dds");
    let good = std::fs::read(&out).unwrap();
    let f = std::fs::File::options().write(true).open(&out).unwrap();
    let later = f.metadata().unwrap().modified().unwrap() + std::time::Duration::from_secs(10);
    f.set_modified(later).unwrap();
    drop(f);
    let (s, ev) = run(request(d.path()));
    assert_eq!((s.converted, s.up_to_date, s.skipped), (1, 1, 0), "{ev:#?}");
    assert!(warnings(&ev, Code::OutChangedExisting).is_empty());
    assert_eq!(std::fs::read(&out).unwrap(), good);
}

/// P1: a record from before the hash whose stamp still matches the file counts as ours, so a changed source
/// replaces it.
#[test]
fn a_hashless_record_with_a_matching_stamp_is_replaced() {
    let d = tempfile::tempdir().unwrap();
    two_outputs(d.path());
    run(request(d.path()));
    let root = d.path().join("out/textures");
    // `a_record_holds_the_hash_of_the_written_bytes` shows the hash is there.
    edit_records(&root, |_, v| {
        v.as_object_mut().unwrap().remove("output_sha256");
    });
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([y as u8 * 4, x as u8 * 4, 30]))
        .save(d.path().join("textures/armor/iron.png"))
        .unwrap();
    let (s, ev) = run(request(d.path()));
    assert_eq!((s.converted, s.up_to_date, s.skipped), (1, 1, 0), "{ev:#?}");
    assert!(warnings(&ev, Code::OutChangedExisting).is_empty());
}

/// P1: a record with neither a stamp nor a hash (written before Note Y1) cannot show the file is Tessalith's, so the
/// output is kept; `--on-existing overwrite` replaces it.
#[test]
fn a_record_without_a_stamp_or_hash_is_not_ours() {
    let d = tempfile::tempdir().unwrap();
    two_outputs(d.path());
    run(request(d.path()));
    let root = d.path().join("out/textures");
    edit_records(&root, |_, v| {
        let o = v.as_object_mut().unwrap();
        assert!(o.remove("output_stamp").is_some());
        // `a_record_holds_the_hash_of_the_written_bytes` shows the hash is there.
        o.remove("output_sha256");
    });
    let (s, ev) = run(request(d.path()));
    assert_eq!((s.converted, s.skipped), (0, 2), "{ev:#?}");
    // FS-C2: listed once each, as unproven rather than changed (nothing shows either file changed).
    let w = warnings(&ev, Code::OutChangedExisting);
    assert_eq!(w.len(), 2, "{ev:#?}");
    for w in &w {
        assert!(
            w.message
                .ends_with(": Tessalith has no record of this file's contents; kept"),
            "{}",
            w.message
        );
    }
    let mut req = request(d.path());
    req.on_existing = OnExisting::Overwrite;
    let (s, ev) = run(req);
    assert_eq!(s.converted, 2, "{ev:#?}");
}

/// Note LY (review minor 2): a same-length edit of one byte with a later mtime is not Tessalith's, whether the record
/// has the hash or (P1) only a stamp, which no longer matches. Each is listed once, as changed.
#[test]
fn a_same_length_edit_with_a_later_mtime_is_not_ours() {
    for keep_hash in [true, false] {
        let d = tempfile::tempdir().unwrap();
        two_outputs(d.path());
        run(request(d.path()));
        let root = d.path().join("out/textures");
        if !keep_hash {
            edit_records(&root, |_, v| {
                assert!(v.as_object_mut().unwrap().remove("output_sha256").is_some());
            });
        }
        let out = root.join("armor/iron.dds");
        let mut edited = std::fs::read(&out).unwrap();
        let mid = edited.len() / 2;
        edited[mid] ^= 0x10;
        let f = std::fs::File::options().write(true).open(&out).unwrap();
        let before = f.metadata().unwrap().modified().unwrap();
        std::io::Write::write_all(&mut &f, &edited).unwrap();
        f.set_modified(before + std::time::Duration::from_secs(10))
            .unwrap();
        drop(f);
        let (s, ev) = run(request(d.path()));
        assert_eq!(
            (s.converted, s.up_to_date, s.skipped),
            (0, 1, 1),
            "hash {keep_hash}: {ev:#?}"
        );
        assert_eq!(std::fs::read(&out).unwrap(), edited, "hash {keep_hash}");
        let w = warnings(&ev, Code::OutChangedExisting);
        assert_eq!(w.len(), 1, "hash {keep_hash}: {ev:#?}");
        assert!(
            w[0].message
                .ends_with("armor/iron.dds: changed since Tessalith wrote it; kept"),
            "hash {keep_hash}: {}",
            w[0].message
        );
    }
}

/// Note LY (review I1): only a missing file is absent. A recorded output whose metadata cannot be read is kept and
/// named as unreadable, never written over.
#[cfg(windows)]
#[test]
fn a_recorded_output_whose_metadata_cannot_be_read_is_kept() {
    let d = tempfile::tempdir().unwrap();
    two_outputs(d.path());
    run(request(d.path()));
    let out = d.path().join("out/textures/armor/iron.dds");
    let first = std::fs::read(&out).unwrap();
    let folder = out.parent().unwrap().to_path_buf();
    let icacls = |path: &Path, args: &[&str]| {
        std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    // Everyone is denied reading the file, and listing its folder (through which NTFS grants reading attributes, and
    // std falls back to a folder listing).
    let denied =
        icacls(&out, &["/deny", "*S-1-1-0:(R)"]) && icacls(&folder, &["/deny", "*S-1-1-0:(RD)"]);
    let looked = std::fs::metadata(&out).map(|_| ());
    // Review's verdict on iron.dds, recorded and (with the manifest gone) unrecorded.
    let preview = || {
        let e = Engine::new().unwrap();
        let rep = Reporter::new(Arc::new(VecSink::default()), new_batch_id());
        let cancel = CancelToken::default();
        let plan = e.plan(request(d.path()), &rep, &cancel).unwrap();
        let v = e.currency_preview(&plan, &cancel).unwrap();
        v.into_iter()
            .find(|(k, _)| k.ends_with("armor/iron.dds"))
            .map(|(_, v)| v)
    };
    let (recorded, (s, ev), unrecorded) = if denied {
        let recorded = preview();
        let ran = run(request(d.path()));
        std::fs::remove_file(Manifest::at(&d.path().join("out/textures")).path()).unwrap();
        (recorded, ran, preview())
    } else {
        Default::default()
    };
    // The folder first: icacls cannot change the file's list while its folder denies listing.
    icacls(&folder, &["/remove:d", "*S-1-1-0"]);
    icacls(&out, &["/remove:d", "*S-1-1-0"]);
    if !denied {
        eprintln!("skipped: icacls could not deny reading the output");
        return;
    }
    let e = looked.expect_err("the denied output's metadata cannot be read");
    assert_ne!(e.kind(), std::io::ErrorKind::NotFound, "{e}");
    assert_eq!(recorded, Some(PreviewVerdict::ChangedExisting));
    assert_eq!(unrecorded, Some(PreviewVerdict::UnknownExisting));
    assert_eq!((s.converted, s.up_to_date, s.skipped), (0, 1, 1), "{ev:#?}");
    assert_eq!(std::fs::read(&out).unwrap(), first);
    let w = warnings(&ev, Code::OutChangedExisting);
    assert_eq!(w.len(), 1, "{ev:#?}");
    assert!(
        w[0].message.contains("armor/iron.dds: could not be read ("),
        "{}",
        w[0].message
    );
}

/// Task 2 review r2: an unrecorded output whose metadata cannot be read is not known to be absent, so even
/// `--on-existing overwrite` never replaces it: it is published no-clobber, and a file that is really there is kept and
/// listed.
#[cfg(windows)]
#[test]
fn an_unrecorded_output_whose_metadata_cannot_be_read_is_never_replaced() {
    let d = tempfile::tempdir().unwrap();
    two_outputs(d.path());
    let out = d.path().join("out/textures/armor/iron.dds");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let theirs: &[u8] = b"a file Tessalith has no record of";
    std::fs::write(&out, theirs).unwrap();
    let folder = out.parent().unwrap().to_path_buf();
    let icacls = |path: &Path, args: &[&str]| {
        std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    // As in `a_recorded_output_whose_metadata_cannot_be_read_is_kept`.
    let denied =
        icacls(&out, &["/deny", "*S-1-1-0:(R)"]) && icacls(&folder, &["/deny", "*S-1-1-0:(RD)"]);
    let looked = std::fs::metadata(&out).map(|_| ());
    let ran = denied.then(|| {
        let mut req = request(d.path());
        req.on_existing = OnExisting::Overwrite;
        run(req)
    });
    icacls(&folder, &["/remove:d", "*S-1-1-0"]);
    icacls(&out, &["/remove:d", "*S-1-1-0"]);
    let Some((s, ev)) = ran else {
        eprintln!("skipped: icacls could not deny reading the output");
        return;
    };
    let e = looked.expect_err("the denied output's metadata cannot be read");
    assert_ne!(e.kind(), std::io::ErrorKind::NotFound, "{e}");
    assert!(
        std::fs::read(&out).unwrap() == theirs,
        "the file was replaced"
    );
    // iron_n.dds is written; iron.dds is kept and listed as an existing output without a record.
    assert_eq!((s.converted, s.skipped, s.failed), (1, 1, 0), "{ev:#?}");
    let w = warnings(&ev, Code::OutUnknownExisting);
    assert_eq!(w.len(), 1, "{ev:#?}");
    assert!(w[0].message.contains("armor/iron.dds"), "{}", w[0].message);
}

/// Puts other bytes over `path` right after Tessalith publishes it (one rename, as a mod manager deploys a file), and
/// keeps the bytes Tessalith had published there.
fn replace_after_publication(
    path: &Path,
    theirs: &'static [u8],
) -> (engine::publish::Hook, Arc<std::sync::Mutex<Vec<u8>>>) {
    let ours = Arc::new(std::sync::Mutex::new(vec![]));
    let (seen, p) = (ours.clone(), path.to_path_buf());
    let hook = engine::publish::on_after_publish(path, move || {
        *seen.lock().unwrap() = std::fs::read(&p).unwrap();
        let staged = p.with_extension("theirs");
        std::fs::write(&staged, theirs).unwrap();
        std::fs::rename(&staged, &p).unwrap();
    });
    (hook, ours)
}

/// After a file put over the output right after publication: the record holds the hash of the bytes Tessalith
/// published, and the next `if-changed` run keeps the other file and names it once.
fn assert_the_replacement_is_not_ours(d: &Path, ours: &[u8], theirs: &[u8]) {
    let root = d.join("out/textures");
    let out = root.join("armor/iron.dds");
    assert!(!ours.is_empty(), "the hook ran after publication");
    let m = Manifest::at(&root).load().unwrap();
    let recorded = m["armor/iron.dds"].output_sha256.clone();
    assert_eq!(recorded, Some(engine::publish::sha256_hex(ours)));
    let (s, ev) = run(request(d));
    assert_eq!((s.converted, s.up_to_date, s.skipped), (0, 1, 1), "{ev:#?}");
    assert_eq!(std::fs::read(&out).unwrap(), theirs);
    assert_eq!(warnings(&ev, Code::OutChangedExisting).len(), 1, "{ev:#?}");
}

/// Note LY (review I2): the record's stamp is the published file's own, so a file put over a new output right after
/// publication is not vouched for by it. Also pins review minor 1: the hash is of the buffer, not a reread of the
/// destination (which would give the replacement's hash).
#[test]
fn a_file_put_over_a_new_output_right_after_publication_is_not_ours() {
    let d = tempfile::tempdir().unwrap();
    two_outputs(d.path());
    let out = d.path().join("out/textures/armor/iron.dds");
    let theirs: &[u8] = b"put here right after publication";
    let (hook, ours) = replace_after_publication(&out, theirs);
    let (s, ev) = run(request(d.path()));
    drop(hook);
    assert_eq!(s.converted, 2, "{ev:#?}");
    let ours = ours.lock().unwrap().clone();
    assert_the_replacement_is_not_ours(d.path(), &ours, theirs);
}

/// Note LY (review I2): the same for a recorded output that a changed source replaces.
#[test]
fn a_file_put_over_a_replaced_output_right_after_publication_is_not_ours() {
    let d = tempfile::tempdir().unwrap();
    two_outputs(d.path());
    run(request(d.path()));
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([y as u8 * 4, x as u8 * 4, 30]))
        .save(d.path().join("textures/armor/iron.png"))
        .unwrap();
    let out = d.path().join("out/textures/armor/iron.dds");
    let theirs: &[u8] = b"put here right after the replacement";
    let (hook, ours) = replace_after_publication(&out, theirs);
    let (s, ev) = run(request(d.path()));
    drop(hook);
    assert_eq!((s.converted, s.up_to_date), (1, 1), "{ev:#?}");
    let ours = ours.lock().unwrap().clone();
    assert_the_replacement_is_not_ours(d.path(), &ours, theirs);
}

/// Note FM, narrowed by P1: a 1.x record (no `encode_version`, stamp or hash, older engine and schema) cannot show
/// the file is Tessalith's, so the output is kept as changed (`OUT-CHANGED-EXISTING`, not `OUT-UNKNOWN-EXISTING`),
/// and `--on-existing overwrite` replaces it. The record may still carry `encoders.nvtt` (and an `nvtt` backend)
/// from a 1.x NVTT run (FM14).
#[test]
fn a_1x_manifest_record_is_known_and_stale() {
    for (schema, engine) in [(1, "1.0.0"), (2, "1.1.0")] {
        let d = tempfile::tempdir().unwrap();
        two_outputs(d.path());
        run(request(d.path()));
        let out = d.path().join("out/textures/armor/iron.dds");
        let first = std::fs::read(&out).unwrap();
        let m = Manifest::at(&d.path().join("out/textures"));
        let old: String = std::fs::read_to_string(m.path())
            .unwrap()
            .lines()
            .map(|l| {
                let mut v: serde_json::Value = serde_json::from_str(l).unwrap();
                let o = v.as_object_mut().unwrap();
                assert!(o.remove("encode_version").is_some());
                // Fields 1.x never wrote (`a_record_holds_the_hash_of_the_written_bytes` shows the hash is there).
                assert!(o.remove("output_stamp").is_some());
                o.remove("output_sha256");
                o.insert("schema".into(), schema.into());
                o.insert("engine_version".into(), engine.into());
                o["bc1_model"] = "ideal".into();
                // What a 1.x NVTT run wrote: the version in `encoders` and, in schema 2, the backend in the profile.
                o["encoders"]["nvtt"] = "3.2.5".into();
                o["profile"]["encoder"]["backend"] =
                    if schema == 2 { "nvtt" } else { "bc7e" }.into();
                format!("{v}\n")
            })
            .collect();
        std::fs::write(m.path(), old).unwrap();
        // A same-length edit keeps the size; the record no longer has a stamp to compare it with.
        let mut edited = first.clone();
        *edited.last_mut().unwrap() ^= 1;
        std::fs::write(&out, &edited).unwrap();
        let (s, ev) = run(request(d.path()));
        assert_eq!(
            (s.converted, s.up_to_date, s.skipped),
            (0, 0, 2),
            "schema {schema} {ev:#?}"
        );
        assert_eq!(
            warnings(&ev, Code::OutChangedExisting).len(),
            2,
            "schema {schema}"
        );
        assert!(
            warnings(&ev, Code::OutUnknownExisting).is_empty(),
            "schema {schema}"
        );
        assert_eq!(std::fs::read(&out).unwrap(), edited);
        let mut req = request(d.path());
        req.on_existing = OnExisting::Overwrite;
        let (s, _) = run(req);
        assert_eq!((s.converted, s.up_to_date), (2, 0), "schema {schema}");
        assert_eq!(std::fs::read(&out).unwrap(), first);
        let (s, _) = run(request(d.path()));
        assert_eq!((s.converted, s.up_to_date), (0, 2), "schema {schema}");
    }
}

/// I2: every record carries the BC1 encode target.
#[test]
fn records_carry_the_bc1_target() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let mut req = request(d.path());
    req.overrides
        .push(parse_set("file:**/iron.png.format=bc1").unwrap());
    let (s, ev) = run(req);
    assert_eq!(s.converted, 2, "{ev:#?}");
    let m = Manifest::at(&d.path().join("out/textures")).load().unwrap();
    for key in ["armor/iron.dds", "armor/iron_n.dds"] {
        assert_eq!(m[key].raw["bc1_model"], "dual", "{key}");
    }
    assert_eq!(m["armor/iron.dds"].raw["profile"]["format"], "bc1");
}

/// Spec §10: an error-severity resolve code fails the file at Resolve (not a skip).
#[test]
fn a_resolve_error_fails_the_file_at_resolve() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let mut req = request(d.path());
    req.overrides
        .push(parse_set("file:**/iron_n.png.encoder.perceptual=true").unwrap());
    let (s, ev) = run(req);
    assert_eq!((s.converted, s.failed, s.skipped), (1, 1, 1), "{ev:#?}");
    assert_eq!(s.exit_code(), 1);
    let e = ev
        .iter()
        .find(|e| matches!(e.kind, EventKind::FileFailed { .. }))
        .unwrap();
    assert!(e.path.as_deref().unwrap().ends_with("iron_n.png"));
    assert!(e.set.is_some());
    match &e.kind {
        EventKind::FileFailed { stage, error } => {
            assert_eq!(*stage, Stage::Resolve);
            assert!(error.contains("FMT-PERCEPTUAL-DATA"), "{error}");
        }
        _ => unreachable!(),
    }
    assert!(!d.path().join("out/textures/armor/iron_n.dds").exists());
}

/// Note CP: `--set encoder.bc7_weights=…` reaches the profile; ENC-WEIGHTS-IGNORED when perceptual wins, on a
/// non-BC7 format; never when the field is unset.
#[test]
fn bc7_weights_set_resolves_and_warns_where_it_has_no_effect() {
    use engine::config::{Bc7Weights, Format};
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let try_plan = |sets: &[&str]| {
        let mut req = request(d.path());
        req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
        Engine::new().unwrap().plan(
            req,
            &Reporter::new(Arc::new(NullSink), "t"),
            &CancelToken::default(),
        )
    };
    let plan = |sets: &[&str]| try_plan(sets).unwrap();
    let iron = |p: &Plan| {
        p.jobs
            .iter()
            .find(|j| j.input.ends_with("iron.png"))
            .unwrap()
            .clone()
    };
    let ignored = |j: &engine::policy::ResolvedJob| {
        j.warnings.iter().any(|w| w.code == Code::EncWeightsIgnored)
    };
    let base = iron(&plan(&[]));
    assert_eq!(base.profile.format, Format::Bc7);
    assert_eq!(base.profile.encoder.bc7_weights, None);
    assert!(!ignored(&base));
    let set = iron(&plan(&["encoder.bc7_weights=alpha8"]));
    assert_eq!(set.profile.encoder.bc7_weights, Some(Bc7Weights::Alpha8));
    assert!(!ignored(&set), "{:?}", set.warnings);
    // Note LN: the weights added later resolve like the others, and bc7e is given `[1, 1, 1, w]`.
    for (name, want, w) in [
        ("alpha4", Bc7Weights::Alpha4, 4),
        ("alpha32", Bc7Weights::Alpha32, 32),
        ("alpha64", Bc7Weights::Alpha64, 64),
    ] {
        let j = iron(&plan(&[&format!("encoder.bc7_weights={name}")]));
        assert_eq!(j.profile.encoder.bc7_weights, Some(want), "{name}");
        assert!(!ignored(&j), "{name}: {:?}", j.warnings);
        assert_eq!(want.weights(), [1, 1, 1, w], "{name}");
    }
    for extra in [
        "file:**/iron.png.encoder.perceptual=true",
        "file:**/iron.png.format=bc1",
    ] {
        let j = iron(&plan(&["encoder.bc7_weights=alpha16", extra]));
        assert!(ignored(&j), "{extra}: {:?}", j.warnings);
    }
    // Fix round 1: `linear` overrides an inherited weighting and is never "ignored".
    for extra in ["", "file:**/iron.png.format=bc1"] {
        let sets: Vec<&str> = [
            "encoder.bc7_weights=alpha8",
            "file:**/iron.png.encoder.bc7_weights=linear",
            extra,
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
        let j = iron(&plan(&sets));
        assert_eq!(j.profile.encoder.bc7_weights, Some(Bc7Weights::Linear));
        assert!(!ignored(&j), "{extra}: {:?}", j.warnings);
    }
    // M3: an unknown value is refused, naming the key and the valid values. `rmaos` was dropped (Note CP12).
    for bad in ["alpha3", "rmaos"] {
        let text = match try_plan(&[&format!("encoder.bc7_weights={bad}")]) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("{bad} planned"),
        };
        let valid = "expected one of `linear`, `alpha2`, `alpha4`, `alpha8`, `alpha16`, `alpha32`, `alpha64`";
        for want in [bad, "encoder.bc7_weights", valid] {
            assert!(text.contains(want), "{want}: {text}");
        }
    }
}

/// Note NF2: `encoder.bc1_weights` resolves through the layers. A `[files]` entry's `linear` overrides the project's
/// `channel` for that file only, and a value in another case or spelling is refused, naming the key and the valid
/// values.
#[test]
fn bc1_weights_resolve_and_a_files_entry_overrides_an_inherited_channel() {
    use engine::config::Bc1Weights;
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let try_plan = |sets: &[&str], project: Option<&str>| {
        let mut req = request(d.path());
        req.overrides
            .extend(sets.iter().map(|s| parse_set(s).unwrap()));
        req.project_config_inline =
            project.map(|t| engine::presets::ConfigFile::parse(t, "test").unwrap());
        Engine::new().unwrap().plan(
            req,
            &Reporter::new(Arc::new(NullSink), "t"),
            &CancelToken::default(),
        )
    };
    let weights = |p: &Plan, name: &str| {
        p.jobs
            .iter()
            .find(|j| j.input.ends_with(name))
            .unwrap()
            .profile
            .encoder
            .bc1_weights
    };
    let p = try_plan(&[], None).unwrap();
    assert_eq!(weights(&p, "iron.png"), None);
    let inherited = "[defaults.encoder]\nbc1_weights = \"channel\"\n";
    let p = try_plan(&[], Some(inherited)).unwrap();
    assert_eq!(weights(&p, "iron.png"), Some(Bc1Weights::Channel));
    let scoped =
        format!("{inherited}\n[files.\"armor/iron.png\"]\nencoder.bc1_weights = \"linear\"\n");
    let p = try_plan(&[], Some(&scoped)).unwrap();
    assert_eq!(weights(&p, "iron.png"), Some(Bc1Weights::Linear));
    assert_eq!(weights(&p, "iron_n.png"), Some(Bc1Weights::Channel));
    for bad in ["Channel", "chanel"] {
        let text = match try_plan(&[&format!("encoder.bc1_weights={bad}")], None) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("{bad} planned"),
        };
        for want in [bad, "encoder.bc1_weights", "expected `linear` or `channel`"] {
            assert!(text.contains(want), "{want}: {text}");
        }
    }
}

/// Note NF2: `bc1_weights = "linear"` is the plain encode, so the DDS payload equals the unset one's; but the value is
/// written into the profile, so the hash differs and `if-changed` encodes such an output again, once.
#[test]
fn bc1_weights_linear_writes_the_unset_bytes_under_another_profile_hash() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let req = |extra: &[&str]| {
        let mut r = request(d.path());
        r.overrides
            .push(parse_set("file:**/iron.png.format=bc1").unwrap());
        r.overrides
            .extend(extra.iter().map(|s| parse_set(s).unwrap()));
        r
    };
    let payload = || {
        let b = std::fs::read(d.path().join("out/textures/armor/iron.dds")).unwrap();
        engine::dds::read_dds(&b).unwrap().data
    };
    let hash = || {
        Manifest::at(&d.path().join("out/textures")).load().unwrap()["armor/iron.dds"]
            .profile_sha256
            .clone()
    };
    let (s, ev) = run(req(&[]));
    assert_eq!(s.converted, 2, "{ev:#?}");
    let (unset, unset_hash) = (payload(), hash());
    let linear = ["file:**/iron.png.encoder.bc1_weights=linear"];
    let (s, _) = run(req(&linear));
    assert_eq!(
        (s.converted, s.up_to_date),
        (1, 1),
        "iron.png encodes again"
    );
    assert_eq!(payload(), unset);
    assert_ne!(hash(), unset_hash);
    let (s, _) = run(req(&linear));
    assert_eq!((s.converted, s.up_to_date), (0, 2), "once only");
}

/// `--on-existing skip` keeps an existing output untouched and reports it as skipped, with its set (M9).
#[test]
fn on_existing_skip_keeps_existing_outputs() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let out = d.path().join("out/textures/armor");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("iron.dds"), b"keep me").unwrap();
    let mut req = request(d.path());
    req.on_existing = OnExisting::Skip;
    let (s, ev) = run(req);
    assert_eq!((s.converted, s.skipped), (1, 2), "{ev:#?}");
    // iron.dds is kept on purpose; leaf.png is unresolved, which still makes the batch partial.
    assert_eq!(s.skipped_intentional, 1);
    assert_eq!(s.exit_code(), 1);
    assert_eq!(std::fs::read(out.join("iron.dds")).unwrap(), b"keep me");
    let skipped: Vec<_> = ev.iter().filter(|e| kind(e) == "file_skipped").collect();
    assert_eq!(skipped.len(), 2);
    for e in skipped {
        assert!(
            e.set
                .as_deref()
                .is_some_and(|s| s.ends_with("/iron") || s.ends_with("/leaf")),
            "{e:?}"
        );
    }
}

/// M9: every skip event carries the set key of its file.
#[test]
fn skip_events_carry_the_set_key() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let t = d.path().join("textures/armor");
    ImageBuffer::from_fn(4, 4, |_, _| Rgb([1u8, 2, 3]))
        .save(t.join("iron_n.tga"))
        .unwrap();
    std::fs::write(t.join("old.dds"), b"DDS ").unwrap();
    let out = d.path().join("out/textures/armor");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("iron.dds"), b"not ours").unwrap();
    let (_, ev) = run(request(d.path()));
    let skipped: Vec<_> = ev.iter().filter(|e| kind(e) == "file_skipped").collect();
    // iron_n.png + iron_n.tga (IN-DUPLICATE), old.dds, leaf.png (unresolved), iron.png (OUT-UNKNOWN-EXISTING)
    assert_eq!(skipped.len(), 5, "{skipped:#?}");
    for e in &skipped {
        assert!(e.set.is_some(), "{e:?}");
    }
    let unknown: Vec<_> = ev
        .iter()
        .filter(|e| matches!(&e.kind, EventKind::Warning(w) if w.code == Code::OutUnknownExisting))
        .collect();
    assert_eq!(unknown.len(), 1);
    assert!(unknown[0].set.is_some());
}

#[test]
fn existing_output_without_record_is_kept_unless_overwrite() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let out = d.path().join("out/textures/armor");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("iron.dds"), b"not ours").unwrap();
    let (s, ev) = run(request(d.path()));
    assert_eq!((s.converted, s.skipped), (1, 2));
    assert!(ev.iter().any(|e| matches!(
        e.kind,
        EventKind::FileSkipped {
            code: Some(Code::OutUnknownExisting),
            ..
        }
    )));
    assert_eq!(std::fs::read(out.join("iron.dds")).unwrap(), b"not ours");

    let mut req = request(d.path());
    req.on_existing = OnExisting::Overwrite;
    let (s, _) = run(req);
    assert_eq!(s.converted, 2);
    assert_ne!(std::fs::read(out.join("iron.dds")).unwrap(), b"not ours");
}

#[test]
fn changed_source_is_reencoded() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let req = request(d.path());
    run(req.clone());
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([y as u8 * 4, x as u8 * 4, 9]))
        .save(d.path().join("textures/armor/iron.png"))
        .unwrap();
    let (s, _) = run(req);
    assert_eq!((s.converted, s.up_to_date), (1, 1));
    assert_eq!(
        Manifest::at(&d.path().join("out/textures"))
            .load()
            .unwrap()
            .len(),
        2
    );
}

/// Spec §6.4 (M2.5): a lone raw roughness map packs into `_rmaos`; a raw map no recipe uses is reported but does
/// not make the batch partial (DECISIONS Note M4).
#[test]
fn raw_maps_pack_and_unused_ones_do_not_count_as_skipped() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    std::fs::remove_file(d.path().join("textures/armor/leaf.png")).unwrap();
    for name in ["stone_roughness.png", "stone_opacity.png"] {
        ImageBuffer::from_fn(64, 64, |x, _| Rgb([x as u8, x as u8, x as u8]))
            .save(d.path().join("textures/armor").join(name))
            .unwrap();
    }
    let (s, ev) = run(request(d.path()));
    assert_eq!((s.converted, s.skipped), (3, 0), "{ev:#?}");
    assert_eq!(s.exit_code(), 0);
    assert!(d.path().join("out/textures/armor/stone_rmaos.dds").exists());
    assert!(ev.iter().any(|e| matches!(
        e.kind,
        EventKind::FileSkipped {
            code: Some(Code::PackUnusedInput),
            ..
        }
    )));
}

/// Carry 2: without `--target`, the project config decides and is recorded as the target's origin.
#[test]
fn target_comes_from_the_project_config_when_not_given() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    std::fs::write(d.path().join("textures/sdc.toml"), "target = \"vanilla\"\n").unwrap();
    let mut req = request(d.path());
    req.target = None;
    let rep = Reporter::new(Arc::new(NullSink), "x");
    let plan = Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap();
    assert_eq!(plan.target, Target::Vanilla);
    assert_eq!(plan.preset_id, "vanilla-quality");
    for j in &plan.jobs {
        assert_eq!(j.profile.target, Target::Vanilla);
        assert_eq!(j.provenance["target"].to_string(), "project_config");
    }

    let plan = Engine::new()
        .unwrap()
        .plan(request(d.path()), &rep, &CancelToken::default())
        .unwrap();
    assert_eq!(plan.target, Target::Cs);
    assert!(plan
        .jobs
        .iter()
        .all(|j| j.provenance["target"].to_string() == "user"));
}

/// Carry 3: an invalid alias preset is a config error (exit 2); an aliased file records its alias preset.
#[test]
fn suffix_alias_preset_is_recorded_in_the_manifest() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures/armor");
    std::fs::create_dir_all(&t).unwrap();
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([200, x as u8 * 2, 40 + y as u8]))
        .save(t.join("iron_rmaosultrahigh.png"))
        .unwrap();
    let ultra = d.path().join("ultra.toml");
    std::fs::write(
        &ultra,
        "schema_version = 1\nid = \"ultra\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
         [suffix_aliases]\nrmaosultrahigh = \"rmaos\"\n[subtypes.rmaos]\nmips = { levels = 1 }\n",
    )
    .unwrap();
    let bad = d.path().join("bad.toml");
    std::fs::write(
        &bad,
        "schema_version = 1\nid = \"bad\"\nversion = \"1.0.0\"\nbase = \"nope\"\n[suffix_aliases]\nzz9 = \"rmaos\"\n",
    )
    .unwrap();
    let mut req = BatchRequest::new(
        vec![d.path().join("textures")],
        d.path().join("out"),
        Target::Cs,
    );
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.preset_files = vec![bad];
    let rep = Reporter::new(Arc::new(NullSink), "x");
    let err = Engine::new()
        .unwrap()
        .plan(req.clone(), &rep, &CancelToken::default())
        .err()
        .unwrap();
    assert!(matches!(err, EngineError::Config(_)), "{err:?}");
    assert_eq!(err.exit_code(), 2);

    req.preset_files = vec![ultra];
    let (s, ev) = run(req);
    assert_eq!(s.converted, 1, "{ev:#?}");
    assert!(t.exists());
    assert!(d.path().join("out/textures/armor/iron_rmaos.dds").exists());
    let m = Manifest::at(&d.path().join("out/textures")).load().unwrap();
    let e = &m["armor/iron_rmaos.dds"];
    let p = e.preset.as_ref().unwrap();
    assert_eq!(p.id, "ultra");
    assert_eq!(p.alias_chain, ["sdc-base", "cs-quality", "ultra"]);
    assert_eq!(e.raw["provenance"]["mips.levels"], "preset:ultra");
}

/// Cancels the batch when the first file starts: the file in flight stops at a band boundary and nothing is written.
struct CancelOnStart(CancelToken, VecSink);

impl EventSink for CancelOnStart {
    fn emit(&self, ev: &EngineEvent) {
        if matches!(ev.kind, EventKind::FileStarted) {
            self.0.cancel();
        }
        self.1.emit(ev);
    }
}

#[test]
fn cancel_during_a_file_leaves_no_output_and_lists_every_unfinished_file() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let mut req = request(d.path());
    req.jobs = 1;
    let cancel = CancelToken::default();
    let sink = Arc::new(CancelOnStart(cancel.clone(), VecSink::default()));
    let rep = Reporter::new(sink.clone(), "c");
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    let s = e.run(plan, &rep, &cancel).unwrap();
    assert_eq!(s.cancelled.len(), 2, "{s:?}");
    assert_eq!(s.converted, 0);
    assert_eq!(s.exit_code(), 1);
    let out = d.path().join("out");
    assert!(files_with_ext(&out, "dds").is_empty());
    assert!(files_with_ext(&out, "tmp").is_empty());
    let ev = sink.1.take();
    match &ev.last().unwrap().kind {
        EventKind::BatchDone { cancelled, .. } => assert_eq!(cancelled.len(), 2),
        k => panic!("{k:?}"),
    }
}

/// Sets an engine test-hook variable for one test and removes it when dropped, panic or not (review m2). Each hook
/// test uses its own variable and a file name no other test has, so tests running in parallel never see it.
struct HookVar(&'static str);

impl HookVar {
    fn set(name: &'static str, value: &str) -> HookVar {
        std::env::set_var(name, value);
        HookVar(name)
    }
}

impl Drop for HookVar {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

#[test]
fn a_panicking_file_fails_alone() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    std::fs::copy(
        d.path().join("textures/armor/iron.png"),
        d.path().join("textures/armor/boom_panic_hook.png"),
    )
    .unwrap();
    let _hook = HookVar::set("SDC_TEST_PANIC_ON", "boom_panic_hook.png");
    let mut req = request(d.path());
    req.overrides
        .push(parse_set("file:**/boom_panic_hook.png.subtype=diffuse").unwrap());
    let (s, ev) = run(req);
    assert_eq!((s.converted, s.failed), (2, 1), "{ev:#?}");
    // M10: the stage is the one the file had entered when it panicked (the hook fires before loading).
    assert!(
        ev.iter().any(|e| matches!(
            &e.kind,
            EventKind::FileFailed { error, stage: Stage::Load } if error.contains("test hook")
        )),
        "{ev:#?}"
    );
}

/// Final review I1: a panic while planning (Load, Analyse or Resolve) fails that file alone at the stage it had
/// entered; the other files are still planned and converted, and the batch is partial (exit 1).
#[test]
fn a_file_panicking_while_planning_fails_alone() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    std::fs::copy(
        d.path().join("textures/armor/iron.png"),
        d.path().join("textures/armor/boom_plan_hook.png"),
    )
    .unwrap();
    let _hook = HookVar::set("SDC_TEST_PANIC_ON_PLAN", "boom_plan_hook.png@analyse");
    let mut req = request(d.path());
    req.overrides
        .push(parse_set("file:**/boom_plan_hook.png.subtype=diffuse").unwrap());
    let (s, ev) = run(req);
    assert_eq!((s.converted, s.failed), (2, 1), "{ev:#?}");
    assert_eq!(s.exit_code(), 1);
    let failed: Vec<_> = ev
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::FileFailed { stage, error } => Some((e.path.clone(), *stage, error.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
    let (path, stage, error) = &failed[0];
    assert!(path.as_deref().unwrap().ends_with("boom_plan_hook.png"));
    // The stage is the one the file had entered: Analyse, not the Load it started with.
    assert_eq!(*stage, Stage::Analyse);
    assert!(
        error.contains("internal error") && error.contains("test hook"),
        "{error}"
    );
    assert_eq!(kinds(&ev, "batch_done"), 1);
}

/// Final review I7: decisions made at plan time apply only to the file that was analysed. A source rewritten
/// between `plan` and `run` fails at Load ("source changed since planning"); the other files still convert.
#[test]
fn a_source_changed_after_planning_fails_at_load() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "drift");
    let e = Engine::new().unwrap();
    let plan = e
        .plan(request(d.path()), &rep, &CancelToken::default())
        .unwrap();
    // Re-exported with real alpha and another size, so the byte size changes whatever the timestamp resolution.
    ImageBuffer::from_fn(32, 32, |x, _| Rgba([x as u8 * 8, 0, 0, x as u8 * 8]))
        .save(d.path().join("textures/armor/iron.png"))
        .unwrap();
    let s = e.run(plan, &rep, &CancelToken::default()).unwrap();
    let ev = sink.take();
    assert_eq!((s.converted, s.failed), (1, 1), "{ev:#?}");
    assert_eq!(s.exit_code(), 1);
    assert!(
        ev.iter().any(
            |e| e.path.as_deref().is_some_and(|p| p.ends_with("iron.png"))
                && matches!(
                    &e.kind,
                    EventKind::FileFailed { stage: Stage::Load, error }
                        if error.contains("source changed since planning; re-run")
                )
        ),
        "{ev:#?}"
    );
    assert!(!d.path().join("out/textures/armor/iron.dds").exists());
    assert!(d.path().join("out/textures/armor/iron_n.dds").exists());
}

#[test]
fn nonfinite_source_samples_raise_a_warning() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures");
    std::fs::create_dir_all(&t).unwrap();
    let img = ImageBuffer::from_fn(8, 8, |x, y| {
        Rgb([if x == 0 && y == 0 { f32::NAN } else { 0.5 }, 0.25, 0.75])
    });
    image::DynamicImage::ImageRgb32F(img)
        .save(t.join("hot.tif"))
        .unwrap();
    let mut req = BatchRequest::new(vec![t], d.path().join("out"), Target::Cs);
    req.overrides = vec![parse_set("subtype=diffuse").unwrap()];
    let (s, ev) = run(req);
    assert_eq!(s.converted, 1, "{ev:#?}");
    let w = ev
        .iter()
        .find_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code == Code::InNonfinite => Some(w.clone()),
            _ => None,
        })
        .expect("IN-NONFINITE warning");
    assert_eq!(w.data["samples"], 1);
    let n = ev
        .iter()
        .filter(|e| matches!(&e.kind, EventKind::Warning(w) if w.code == Code::InNonfinite))
        .count();
    assert_eq!(n, 1, "reported once, at plan time");
}

/// DECISIONS S9: `--dry-run` (plan only) reports IN-NONFINITE; alpha samples count only when alpha is kept.
#[test]
fn the_plan_reports_nonfinite_samples_before_any_output() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures");
    std::fs::create_dir_all(&t).unwrap();
    let img = ImageBuffer::from_fn(8, 8, |x, y| {
        let bad = x == 0 && y == 0;
        Rgba([
            if bad { f32::NAN } else { 0.5 },
            0.25,
            0.75,
            if bad { f32::NAN } else { 1.0 },
        ])
    });
    image::DynamicImage::ImageRgba32F(img)
        .save(t.join("hot.tif"))
        .unwrap();
    for (policy, want) in [("remove", 1u64), ("data", 2)] {
        let mut req = BatchRequest::new(vec![t.clone()], d.path().join("out"), Target::Cs);
        req.overrides = vec![
            parse_set("subtype=generic_data").unwrap(),
            parse_set(&format!("alpha.policy={policy}")).unwrap(),
        ];
        let plan = Engine::new()
            .unwrap()
            .plan(
                req,
                &Reporter::new(Arc::new(NullSink), "t"),
                &CancelToken::default(),
            )
            .unwrap();
        let w = plan.jobs[0]
            .warnings
            .iter()
            .find(|w| w.code == Code::InNonfinite)
            .expect("IN-NONFINITE at plan");
        assert_eq!(w.data["samples"], want, "{policy}");
        assert!(!d.path().join("out/textures/hot.dds").exists());
    }
}

#[test]
fn a_dds_next_to_a_same_stem_image_is_skipped_and_the_image_still_plans() {
    // Spec §2 (DDS input is secondary), DECISIONS Note I: a DDS has no output of its own, so it cannot
    // collide with the image that maps to the same path.
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let t = d.path().join("textures/armor");
    std::fs::write(t.join("iron.dds"), b"DDS ").unwrap();
    std::fs::write(t.join("IRON_N.DDS"), b"DDS ").unwrap();
    let rep = Reporter::new(Arc::new(NullSink), "x");
    let plan = Engine::new()
        .unwrap()
        .plan(request(d.path()), &rep, &CancelToken::default())
        .unwrap();
    let skipped: Vec<(String, Option<Code>)> = plan
        .skipped
        .iter()
        .map(|s| {
            (
                s.path.file_name().unwrap().to_string_lossy().to_lowercase(),
                s.code,
            )
        })
        .collect();
    assert!(
        !skipped.iter().any(|(_, c)| *c == Some(Code::InDuplicate)),
        "{skipped:?}"
    );
    for dds in ["iron.dds", "iron_n.dds"] {
        assert!(
            skipped.contains(&(dds.into(), Some(Code::InDdsSkipped))),
            "{skipped:?}"
        );
    }
    let planned: Vec<String> = plan
        .jobs
        .iter()
        .map(|j| j.input.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert!(
        planned.contains(&"iron.png".to_string()) && planned.contains(&"iron_n.png".to_string()),
        "{planned:?}"
    );
}

/// `request` with leaf.png given a cutout policy, so every file is ready and an exit 1 can only come from a cancel.
fn request_all_ready(dir: &Path) -> BatchRequest {
    let mut r = request(dir);
    r.overrides
        .push(parse_set("file:**/leaf.png.alpha.policy=cutout").unwrap());
    r
}

fn cancelled_names(s: &BatchSummary) -> Vec<String> {
    s.cancelled
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

/// Codex-CLI 4: a Ctrl-C that lands after planning is not reported as a successful dry run.
#[test]
fn a_cancelled_dry_run_lists_its_pending_files_and_exits_1() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let mut req = request_all_ready(d.path());
    req.dry_run = true;
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "c");
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    let cancel = CancelToken::default();
    cancel.cancel();
    let s = e.run(plan, &rep, &cancel).unwrap();
    assert_eq!(
        cancelled_names(&s),
        ["iron.png", "iron_n.png", "leaf.png"],
        "{s:?}"
    );
    assert_eq!(s.exit_code(), 1);
    match &sink.take().last().unwrap().kind {
        EventKind::BatchDone { cancelled, .. } => assert_eq!(cancelled.len(), 3),
        k => panic!("{k:?}"),
    }
}

/// Codex-CLI 4: when every ready file would be up to date, a cancel is still recorded (the files were pending
/// when it arrived).
#[test]
fn a_cancel_is_recorded_when_every_ready_file_is_up_to_date() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let (s, _) = run(request_all_ready(d.path()));
    assert_eq!((s.converted, s.exit_code()), (3, 0), "{s:?}");
    let (s, _) = run(request_all_ready(d.path()));
    assert_eq!((s.up_to_date, s.exit_code()), (3, 0), "{s:?}");

    let rep = Reporter::new(Arc::new(NullSink), "c");
    let e = Engine::new().unwrap();
    let plan = e
        .plan(request_all_ready(d.path()), &rep, &CancelToken::default())
        .unwrap();
    let cancel = CancelToken::default();
    cancel.cancel();
    let s = e.run(plan, &rep, &cancel).unwrap();
    assert_eq!(s.up_to_date, 0, "{s:?}");
    assert_eq!(cancelled_names(&s).len(), 3, "{s:?}");
    assert_eq!(s.exit_code(), 1);
}

/// Codex-CLI 4: a batch cancelled before or during planning loads nothing more, and a dry run of it lists every
/// file it did not plan as cancelled (exit 1) instead of reporting success.
#[test]
fn a_dry_run_cancelled_while_planning_lists_the_unplanned_files_and_exits_1() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let mut req = request_all_ready(d.path());
    req.dry_run = true;
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "c");
    let e = Engine::new().unwrap();
    let cancel = CancelToken::default();
    cancel.cancel();
    let plan = e.plan(req, &rep, &cancel).unwrap();
    assert!(plan.jobs.is_empty());
    assert_eq!(plan.cancelled.len(), 3);
    let s = e.run(plan, &rep, &cancel).unwrap();
    assert_eq!(
        cancelled_names(&s),
        ["iron.png", "iron_n.png", "leaf.png"],
        "{s:?}"
    );
    assert_eq!(s.exit_code(), 1);
    let ev = sink.take();
    assert_eq!(kinds(&ev, "file_planned"), 0);
    match &ev.last().unwrap().kind {
        EventKind::BatchDone { cancelled, .. } => assert_eq!(cancelled.len(), 3),
        k => panic!("{k:?}"),
    }
    // A real run of a plan cancelled while planning writes nothing and also exits 1.
    let plan = e.plan(request_all_ready(d.path()), &rep, &cancel).unwrap();
    let s = e.run(plan, &rep, &cancel).unwrap();
    assert_eq!((s.converted, s.cancelled.len(), s.exit_code()), (0, 3, 1));
    assert!(files_with_ext(&d.path().join("out"), "dds").is_empty());
}

/// F1 (Track C): Preprocess step 6 runs in the real convert path (`preprocess_with`), so a 48x40 diffuse is written
/// as a 32x16 DDS, its power-of-two size (Note FM29).
#[test]
fn a_real_convert_writes_a_power_of_two_dds() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures");
    std::fs::create_dir_all(&t).unwrap();
    ImageBuffer::from_fn(48, 40, |x, y| Rgb([x as u8 * 5, y as u8 * 6, 90]))
        .save(t.join("odd.png"))
        .unwrap();
    let mut req = BatchRequest::new(vec![t], d.path().join("out"), Target::Cs);
    req.overrides = vec![parse_set("file:**/odd.png.subtype=diffuse").unwrap()];
    let (s, ev) = run(req);
    assert_eq!((s.converted, s.failed), (1, 0), "{ev:#?}");
    let f = engine::dds::read_dds(&std::fs::read(d.path().join("out/textures/odd.dds")).unwrap())
        .unwrap();
    assert_eq!((f.width, f.height, f.mip_count), (32, 16, 6));
}

/// Trace-debug #22 (Note BQ): a dry run reads the manifest without compacting it, so a big stale manifest is left
/// as it is (a converting process on the same root may be appending to it).
#[test]
fn a_dry_run_in_place_does_not_rewrite_a_big_stale_manifest() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    // A DDS input makes the run read the manifest for its IN-DDS-SKIPPED summary.
    std::fs::write(d.path().join("textures/armor/old.dds"), b"DDS ").unwrap();
    let m = Manifest::at(&d.path().join("out/textures"));
    std::fs::create_dir_all(m.path().parent().unwrap()).unwrap();
    let line = b"{\"schema\":1,\"output\":\"a.dds\"}\n";
    let n = engine::manifest::COMPACT_MIN_BYTES as usize / line.len() + 1;
    std::fs::write(m.path(), line.repeat(n)).unwrap();
    let mut req = request(d.path());
    req.dry_run = true;
    run(req);
    assert_eq!(
        std::fs::metadata(m.path()).unwrap().len(),
        (line.len() * n) as u64,
        "the dry run rewrote the manifest"
    );
}

/// FM (supersedes BQ, BV3, BV4, BQ10): Tessalith neither writes nor deletes `.dds.json` files. One left by 1.x next to
/// a DDS survives a re-encode and a failed manifest append after a replace, which keeps the new DDS (spec C4).
#[test]
fn a_1x_dds_json_is_never_deleted() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    run(request(d.path()));
    let side = d.path().join("out/textures/armor/iron.dds.json");
    assert!(!side.exists(), "2.0 writes no sidecar");
    // What 1.x wrote: the record itself.
    let record = serde_json::to_string_pretty(
        &Manifest::at(&d.path().join("out/textures")).load().unwrap()["armor/iron.dds"].raw,
    )
    .unwrap();
    std::fs::write(&side, &record).unwrap();
    let change = |blue: u8| {
        ImageBuffer::from_fn(64, 64, |x, y| Rgb([y as u8 * 4, x as u8 * 4, blue]))
            .save(d.path().join("textures/armor/iron.png"))
            .unwrap();
    };
    change(9);
    let (s, _) = run(request(d.path()));
    assert_eq!(s.converted, 1);
    assert_eq!(std::fs::read_to_string(&side).unwrap(), record);

    change(99);
    let manifest = Manifest::at(&d.path().join("out/textures"));
    let set_readonly = |ro: bool| {
        let mut perm = std::fs::metadata(manifest.path()).unwrap().permissions();
        perm.set_readonly(ro);
        std::fs::set_permissions(manifest.path(), perm).unwrap();
    };
    set_readonly(true);
    let (s, ev) = run(request(d.path()));
    set_readonly(false);
    assert_eq!(s.failed, 1, "{ev:#?}");
    // Spec C4: a replaced output is kept after a failed append; the cleanup deletes neither it nor the sidecar.
    assert!(d.path().join("out/textures/armor/iron.dds").exists());
    assert_eq!(std::fs::read_to_string(&side).unwrap(), record);
}

/// A 64 px BC1 DDS at `path`, written by the engine's writer.
fn bc1_dds(path: &Path) {
    use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};
    let desc = DdsDesc {
        width: 64,
        height: 64,
        format: engine::config::Format::Bc1,
        srgb: false,
        header: ResolvedHeader::Legacy,
    };
    let data = vec![[0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0].repeat(256)];
    std::fs::write(path, dds_bytes(&desc, &data).unwrap()).unwrap();
}

/// Plans `textures/pbr/rock` holding `files` (`.dds` written as BC1, else a PNG) under CS, no overrides.
fn plan_rock(dir: &Path, files: &[&str]) -> (Plan, Vec<EngineEvent>) {
    let t = dir.join("textures/pbr/rock");
    std::fs::create_dir_all(&t).unwrap();
    for f in files {
        if f.ends_with(".dds") {
            bc1_dds(&t.join(f));
        } else {
            ImageBuffer::from_fn(64, 64, |x, y| Rgb([x as u8 * 4, y as u8 * 4, 90]))
                .save(t.join(f))
                .unwrap();
        }
    }
    let mut r = BatchRequest::new(vec![dir.join("textures")], dir.join("out"), Target::Cs);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let plan = Engine::new()
        .unwrap()
        .plan(r, &rep, &CancelToken::default())
        .unwrap();
    (plan, sink.take())
}

fn set_resolved(ev: &[EngineEvent]) -> Vec<&EngineEvent> {
    ev.iter()
        .filter(|e| matches!(e.kind, EventKind::SetResolved { .. }))
        .collect()
}

#[test]
fn an_all_dds_set_resolves() {
    // Note FI2: a set with no image member still resolves, so the GUI lists it.
    let d = tempfile::tempdir().unwrap();
    let (plan, ev) = plan_rock(d.path(), &["rock.dds", "rock_n.dds"]);
    let sets = set_resolved(&ev);
    assert_eq!(sets.len(), 1, "{sets:?}");
    let EventKind::SetResolved { members, .. } = &sets[0].kind else {
        unreachable!()
    };
    assert_eq!(members.len(), 2, "{members:?}");
    let key = sets[0].set.clone();
    assert!(key.is_some());
    for f in ["rock.dds", "rock_n.dds"] {
        assert!(
            plan.skipped
                .iter()
                .any(|s| s.path.ends_with(f) && s.code == Some(Code::InDdsSkipped) && s.set == key),
            "{f}: {:?}",
            plan.skipped
        );
    }
}

#[test]
fn a_mixed_set_resolves_once_as_before() {
    // Note FI2 guard (Review Focus 1): a set with an image member resolves once, its pbr flag and pick unchanged.
    let d = tempfile::tempdir().unwrap();
    let (_, ev) = plan_rock(d.path(), &["rock.png", "rock_n.dds"]);
    let sets = set_resolved(&ev);
    assert_eq!(sets.len(), 1, "{sets:?}");
    let EventKind::SetResolved { pbr, shader, .. } = &sets[0].kind else {
        unreachable!()
    };
    // Measured on main 8e41d853 before the fix.
    assert!(*pbr);
    assert_eq!(
        shader.as_ref().map(|p| p.shader.builtin().unwrap()),
        Some(engine::shader::Shader::Pbr)
    );
}

// ---- Note JA: if-changed keeps an output that only its encode version or a lower target separates. ----

/// Rewrites every manifest line through `f(output key, record)`.
fn edit_records(root: &Path, f: impl Fn(&str, &mut serde_json::Value)) {
    let m = Manifest::at(root);
    let text: String = std::fs::read_to_string(m.path())
        .unwrap()
        .lines()
        .map(|l| {
            let mut v: serde_json::Value = serde_json::from_str(l).unwrap();
            let key = v["output"].as_str().unwrap().to_string();
            f(&key, &mut v);
            format!("{v}\n")
        })
        .collect();
    std::fs::write(m.path(), text).unwrap();
}

/// The warnings with `code`.
fn warnings(ev: &[EngineEvent], code: Code) -> Vec<engine::codes::Warning> {
    ev.iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code == code => Some(w.clone()),
            _ => None,
        })
        .collect()
}

/// The file names a run wrote, sorted.
fn written(ev: &[EngineEvent]) -> Vec<String> {
    let mut v: Vec<String> = ev
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::FileDone { output, .. } => {
                Some(output.rsplit('/').next().unwrap().to_string())
            }
            _ => None,
        })
        .collect();
    v.sort();
    v
}

/// (file name, reason) of each up-to-date skip, sorted.
fn kept_reasons(ev: &[EngineEvent]) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = ev
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::FileSkipped {
                kind: SkipKind::UpToDate,
                reason,
                ..
            } => Some((
                e.job.as_deref()?.rsplit('/').next()?.to_string(),
                reason.clone(),
            )),
            _ => None,
        })
        .collect();
    v.sort();
    v
}

#[test]
fn a_lower_target_is_kept_and_raising_it_back_is_current() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let at = |effort: &str| {
        let mut r = request_all_ready(d.path());
        r.overrides
            .push(parse_set(&format!("file:**/iron.png.encoder.effort={effort}")).unwrap());
        r
    };
    let (s, _) = run(at("veryslow"));
    assert_eq!(s.converted, 3);
    let root = d.path().join("out/textures");
    let m = Manifest::at(&root);
    assert_eq!(
        m.load().unwrap()["armor/iron.dds"].raw["profile"]["format"],
        "bc7"
    );
    let (records, iron) = (
        std::fs::read(m.path()).unwrap(),
        std::fs::read(root.join("armor/iron.dds")).unwrap(),
    );
    let (s, ev) = run(at("fast"));
    assert_eq!(
        (
            s.converted,
            s.up_to_date,
            s.kept_lower_target,
            s.kept_older_encode
        ),
        (0, 3, 1, 0),
        "{ev:#?}"
    );
    assert_eq!(s.exit_code(), 0);
    assert_eq!(
        std::fs::read(m.path()).unwrap(),
        records,
        "a kept output's record is not touched"
    );
    assert_eq!(std::fs::read(root.join("armor/iron.dds")).unwrap(), iron);
    assert!(kept_reasons(&ev).contains(&(
        "iron.dds".into(),
        "kept: encoded at a higher quality target".into()
    )));
    let w = warnings(&ev, Code::OutKeptLowerTarget);
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(w[0].data, serde_json::json!({ "count": 1 }));
    assert_eq!(
        w[0].message,
        "1 output was encoded at a higher quality target than asked and kept; --on-existing overwrite re-encodes it"
    );
    assert!(warnings(&ev, Code::OutKeptOlderEncode).is_empty());
    // The run-level lines come before batch_done.
    assert_eq!(kind(ev.last().unwrap()), "batch_done");

    let (s, ev) = run(at("veryslow"));
    assert_eq!(
        (s.converted, s.up_to_date, s.kept_lower_target),
        (0, 3, 0),
        "{ev:#?}"
    );
    assert!(warnings(&ev, Code::OutKeptLowerTarget).is_empty());
}

#[test]
fn an_older_encode_version_is_kept_without_ev_and_re_encoded_with_it() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    run(request_all_ready(d.path()));
    let root = d.path().join("out/textures");
    edit_records(&root, |key, v| {
        if key == "armor/iron.dds" {
            v["encode_version"] = "0.9.0".into();
        }
    });
    let records = std::fs::read(Manifest::at(&root).path()).unwrap();
    let (s, ev) = run(request_all_ready(d.path()));
    assert_eq!(
        (
            s.converted,
            s.up_to_date,
            s.kept_older_encode,
            s.kept_lower_target
        ),
        (0, 3, 1, 0),
        "{ev:#?}"
    );
    assert_eq!(s.exit_code(), 0);
    assert_eq!(std::fs::read(Manifest::at(&root).path()).unwrap(), records);
    assert!(kept_reasons(&ev).contains(&(
        "iron.dds".into(),
        "kept: written by an older encode version (--ev re-encodes it)".into()
    )));
    let w = warnings(&ev, Code::OutKeptOlderEncode);
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(
        w[0].data,
        serde_json::json!({ "count": 1, "by_format": { "bc7": 1 }, "by_subtype": { "diffuse": 1 } })
    );
    assert_eq!(
        w[0].message,
        "1 output was written by an older encode version and kept (bc7 1); --ev re-encodes it, --ev --property <words> only the matching ones"
    );

    let mut req = request_all_ready(d.path());
    req.ev = EvScope::All;
    let (s, ev) = run(req);
    assert_eq!((s.converted, s.up_to_date, s.kept_older_encode), (1, 2, 0));
    assert_eq!(written(&ev), ["iron.dds"]);
    assert!(warnings(&ev, Code::OutKeptOlderEncode).is_empty());
}

/// Three diffuse outputs: `a` BC1 with mips, `b` BC7 cutout with mips, `c` BC7 cutout without mips.
fn property_fixtures(dir: &Path) -> BatchRequest {
    let t = dir.join("textures/props");
    std::fs::create_dir_all(&t).unwrap();
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([x as u8 * 4, y as u8 * 4, 90]))
        .save(t.join("a.png"))
        .unwrap();
    for name in ["b.png", "c.png"] {
        ImageBuffer::from_fn(64, 64, |x, y| {
            let a = if (x / 8 + y / 8) % 2 == 0 { 255 } else { 0 };
            Rgba([x as u8 * 4, 30, y as u8 * 4, a])
        })
        .save(t.join(name))
        .unwrap();
    }
    let mut r = BatchRequest::new(vec![dir.join("textures")], dir.join("out"), Target::Cs);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.overrides = [
        "file:**/*.png.subtype=diffuse",
        "file:**/a.png.format=bc1",
        "file:**/b.png.alpha.policy=cutout",
        "file:**/c.png.alpha.policy=cutout",
        "file:**/c.png.mips.levels=none",
    ]
    .iter()
    .map(|s| parse_set(s).unwrap())
    .collect();
    r
}

fn scope(groups: &[&str]) -> EvScope {
    EvScope::matching(groups.iter().map(|g| g.parse().unwrap()).collect()).unwrap()
}

#[test]
fn ev_property_reencodes_only_matching_outputs() {
    let d = tempfile::tempdir().unwrap();
    let base = property_fixtures(d.path());
    let (s, ev) = run(base.clone());
    assert_eq!(s.converted, 3, "{ev:#?}");
    let root = d.path().join("out/textures");
    let m = Manifest::at(&root).load().unwrap();
    assert_eq!(m["props/a.dds"].raw["profile"]["format"], "bc1");
    assert_eq!(m["props/b.dds"].raw["profile"]["format"], "bc7");
    assert_eq!(m["props/b.dds"].raw["validation"]["levels"], 7);
    assert_eq!(m["props/c.dds"].raw["validation"]["levels"], 1);
    let older = || edit_records(&root, |_, v| v["encode_version"] = "0.9.0".into());

    // AND within one value: only the cutout output with mips.
    older();
    let mut req = base.clone();
    req.ev = scope(&["cutout,mips"]);
    let (s, ev) = run(req);
    assert_eq!(written(&ev), ["b.dds"], "{s:#?}");
    assert_eq!((s.up_to_date, s.kept_older_encode), (2, 2));
    let w = warnings(&ev, Code::OutKeptOlderEncode);
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(
        w[0].data,
        serde_json::json!({
            "count": 2,
            "by_format": { "bc1": 1, "bc7": 1 },
            "by_subtype": { "diffuse": 2 }
        })
    );
    assert_eq!(
        w[0].message,
        "2 outputs were written by an older encode version and kept (bc1 1, bc7 1); they are outside the --property scope"
    );
    assert!(!w[0].message.contains("--ev"));
    assert!(kept_reasons(&ev).contains(&(
        "a.dds".into(),
        "kept: written by an older encode version (outside the --property scope)".into()
    )));

    // OR across values: the BC1 output and the cutout output with mips.
    older();
    let mut req = base.clone();
    req.ev = scope(&["bc1", "cutout,mips"]);
    let (s, ev) = run(req);
    assert_eq!(written(&ev), ["a.dds", "b.dds"], "{s:#?}");
    assert_eq!((s.up_to_date, s.kept_older_encode), (1, 1));
    let w = warnings(&ev, Code::OutKeptOlderEncode);
    assert_eq!(
        w[0].data,
        serde_json::json!({ "count": 1, "by_format": { "bc7": 1 }, "by_subtype": { "diffuse": 1 } })
    );
    assert!(w[0].message.contains("outside the --property scope"));
}

/// `mips` reads `validation.levels` of a record in the v3.0.0 shape (only the fields v3.0.0's `ManifestRecord`
/// declares): at 1 level the output is outside `--property mips`, at 10 inside.
#[test]
fn mips_reads_a_record_in_the_3_0_0_shape() {
    const V300: [&str; 20] = [
        "schema",
        "ts",
        "engine_version",
        "encode_version",
        "engine_commit",
        "encoders",
        "isa",
        "preset",
        "profile",
        "profile_sha256",
        "provenance",
        "source",
        "source_sha256",
        "sources",
        "output",
        "validation",
        "bc1_model",
        "shader",
        "output_stamp",
        "copied_from",
    ];
    let d = tempfile::tempdir().unwrap();
    let base = property_fixtures(d.path());
    run(base.clone());
    let root = d.path().join("out/textures");
    for (levels, want) in [(1, vec![]), (10, vec!["b.dds"])] {
        edit_records(&root, |key, v| {
            if key == "props/b.dds" {
                let mut line = serde_json::Map::new();
                for k in V300 {
                    if let Some(x) = v.get(k) {
                        line.insert(k.into(), x.clone());
                    }
                }
                line.insert("encode_version".into(), "0.9.0".into());
                line["validation"]["levels"] = levels.into();
                *v = line.into();
            }
        });
        let mut req = base.clone();
        req.ev = scope(&["mips"]);
        let (s, ev) = run(req);
        assert_eq!(written(&ev), want, "levels {levels}: {s:#?}");
    }
}

#[test]
fn reencode_rewrites_recorded_outputs_and_keeps_unknown_ones() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    run(request_all_ready(d.path()));
    let root = d.path().join("out/textures");
    // iron.dds loses its record and is replaced: Tessalith did not write this file.
    let m = Manifest::at(&root);
    let text: String = std::fs::read_to_string(m.path())
        .unwrap()
        .lines()
        .filter(|l| !l.contains("\"armor/iron.dds\""))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(m.path(), text).unwrap();
    std::fs::write(root.join("armor/iron.dds"), b"not ours").unwrap();
    let mut req = request_all_ready(d.path());
    req.on_existing = OnExisting::Reencode;
    let (s, ev) = run(req);
    assert_eq!(written(&ev), ["iron_n.dds", "leaf.dds"], "{s:#?}");
    assert_eq!((s.converted, s.up_to_date, s.skipped), (2, 0, 1));
    assert_eq!(warnings(&ev, Code::OutUnknownExisting).len(), 1);
    assert_eq!(
        std::fs::read(root.join("armor/iron.dds")).unwrap(),
        b"not ours"
    );
    assert_eq!(s.exit_code(), 1);
}

/// A 3.0.0 record has no `encoder.bc1_search`: a `fast-preview` output it recorded is kept on BC1 (the search was
/// `default` then, a higher target) and current on BC7 (BC7 does not read the field).
#[test]
fn a_fast_preview_output_from_3_0_0_is_kept() {
    let d = tempfile::tempdir().unwrap();
    fixtures(d.path());
    let req = || {
        let mut r = request_all_ready(d.path());
        r.preset = Some("fast-preview".into());
        r.overrides
            .push(parse_set("file:**/iron.png.format=bc1").unwrap());
        r
    };
    let (s, _) = run(req());
    assert_eq!(s.converted, 3);
    let root = d.path().join("out/textures");
    // As 3.0.0 wrote it: the profile without the field, and the hash of that profile.
    edit_records(&root, |_, v| {
        let p = &mut v["profile"];
        assert_eq!(p["encoder"]["bc1_search"], "fast");
        p["encoder"].as_object_mut().unwrap().remove("bc1_search");
        let was: engine::config::Profile = serde_json::from_value(p.clone()).unwrap();
        v["profile_sha256"] = engine::manifest::profile_sha256(&was).unwrap().into();
    });
    let m = Manifest::at(&root).load().unwrap();
    assert_eq!(m["armor/iron.dds"].raw["profile"]["format"], "bc1");
    assert_eq!(m["armor/leaf.dds"].raw["profile"]["format"], "bc7");
    let (s, ev) = run(req());
    assert_eq!(
        (
            s.converted,
            s.up_to_date,
            s.kept_lower_target,
            s.kept_older_encode
        ),
        (0, 3, 1, 0),
        "{ev:#?}"
    );
    let kept: Vec<String> = kept_reasons(&ev)
        .into_iter()
        .filter(|(_, r)| r.starts_with("kept"))
        .map(|(f, _)| f)
        .collect();
    assert_eq!(kept, ["iron.dds"]);
}

/// Plan and convert every file under `input` into `out` as `glow` BC6H with the unscoped `mips.filter=<filter>`
/// (the form a project's `defaults` takes): the one job as planned, every event, and its DDS bytes.
fn hdr_kaiser_convert(
    input: &Path,
    out: &Path,
    filter: &str,
) -> (engine::policy::ResolvedJob, Vec<EngineEvent>, Vec<u8>) {
    let mut req = BatchRequest::new(vec![input.to_path_buf()], out.to_path_buf(), Target::Cs);
    req.recursive = true;
    req.overrides = [
        "subtype=glow",
        "format=bc6h_uf16",
        "color.tag=n/a",
        "alpha.policy=remove",
        &format!("mips.filter={filter}"),
    ]
    .iter()
    .map(|s| parse_set(s).unwrap())
    .collect();
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    assert_eq!(plan.jobs.len(), 1);
    let job = plan.jobs[0].clone();
    let s = e.run(plan, &rep, &CancelToken::default()).unwrap();
    let ev = sink.take();
    assert_eq!(s.converted, 1, "{ev:#?}");
    let bytes = std::fs::read(&job.output).unwrap();
    (job, ev, bytes)
}

fn range_events(ev: &[EngineEvent]) -> usize {
    ev.iter()
        .filter(|e| matches!(&e.kind, EventKind::Warning(w) if w.code == Code::CfgFilterRange))
        .count()
}

/// The bytes of mip `level` of a DDS file.
fn dds_level(bytes: &[u8], level: usize) -> Vec<u8> {
    let f = engine::dds::read_dds(bytes).unwrap();
    f.data[f.levels[level].2.clone()].to_vec()
}

/// Note LZ2 (owner, 2026-11-28): a 16-bit source within [0, 1] (a hard step at the middle column) as `glow` BC6H with
/// an unscoped Kaiser resolves Kaiser with no note, and level 1 differs from the tent conversion (the path is live).
/// Catches Kaiser still barred on BC6H (the unscoped filter fell back to box with CFG-FILTER-IGNORED) and a range rule
/// that rejects an integer source.
#[test]
fn hdr_kaiser_converts_an_in_range_16_bit_png_as_bc6h() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures/fx");
    std::fs::create_dir_all(&t).unwrap();
    ImageBuffer::from_fn(64, 64, |x, y| {
        let v = if x < 32 { 2000u16 } else { 63000 };
        Rgb([v, (y * 900) as u16, 65535 - v])
    })
    .save(t.join("lamp.png"))
    .unwrap();
    let input = d.path().join("textures");
    let (kaiser, ev, kb) = hdr_kaiser_convert(&input, &d.path().join("k"), "kaiser");
    assert_eq!(
        kaiser.profile.mips.filter,
        engine::config::MipFilter::Kaiser,
        "{:?}",
        kaiser.warnings
    );
    assert_eq!(range_events(&ev), 0, "{ev:#?}");
    let (tent, _, tb) = hdr_kaiser_convert(&input, &d.path().join("t"), "tent");
    assert_eq!(tent.profile.mips.filter, engine::config::MipFilter::Tent);
    assert_ne!(
        dds_level(&kb, 1),
        dds_level(&tb, 1),
        "Kaiser must change level 1"
    );
}

/// Above 1 (an `.hdr` peaking at 4) the same conversion falls back to tent: one CFG-FILTER-RANGE event, and the DDS
/// bytes equal the tent conversion's. Catches a range rule that keeps Kaiser on an above-one image, and a note
/// reported twice (plan and run).
#[test]
fn hdr_kaiser_above_one_writes_the_tent_bytes() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures/fx");
    std::fs::create_dir_all(&t).unwrap();
    image::DynamicImage::ImageRgb32F(ImageBuffer::from_fn(64, 64, |x, y| {
        Rgb([4.0 * x as f32 / 63.0, 2.0 * y as f32 / 63.0, 0.25])
    }))
    .save(t.join("lamp.hdr"))
    .unwrap();
    let input = d.path().join("textures");
    let (kaiser, ev, kb) = hdr_kaiser_convert(&input, &d.path().join("k"), "kaiser");
    assert_eq!(range_events(&ev), 1, "{ev:#?}");
    assert_eq!(kaiser.profile.mips.filter, engine::config::MipFilter::Tent);
    let (_, _, tb) = hdr_kaiser_convert(&input, &d.path().join("t"), "tent");
    assert_eq!(kb, tb);
}

/// An EXR with alpha planned twice from cached facts: un-premultiplied it peaks at 1.5 (tent and CFG-FILTER-RANGE),
/// straight at 0.9 (Kaiser, no note). The second session decodes nothing, so both settings read the entry the first
/// session wrote. Catches a cache entry that loses the stored maxima and a straight-alpha job judged by the
/// un-premultiplied image.
#[test]
fn hdr_kaiser_range_reads_both_exr_interpretations_from_the_cache() {
    use engine::session::Session;
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures/fx");
    std::fs::create_dir_all(&t).unwrap();
    let px = [[0.75f32, 0.2, 0.1, 0.5], [0.9, 0.3, 0.05, 0.0]];
    image::DynamicImage::ImageRgba32F(ImageBuffer::from_fn(2, 1, |x, _| Rgba(px[x as usize])))
        .save(t.join("lamp.exr"))
        .unwrap();
    let cache = d.path().join("cache");
    let session = || {
        Session::new()
            .unwrap()
            .with_disk_cache(cache.clone(), u64::MAX)
    };
    let plan = |s: &Session, straight: bool| {
        let mut req = BatchRequest::new(
            vec![d.path().join("textures")],
            d.path().join("out"),
            Target::Cs,
        );
        req.recursive = true;
        req.overrides = [
            "subtype=glow",
            "format=rgba16f",
            "color.tag=n/a",
            "alpha.policy=remove",
            "file:**/lamp.exr.mips.filter=kaiser",
            &format!("alpha.exr_straight={straight}"),
        ]
        .iter()
        .map(|s| parse_set(s).unwrap())
        .collect();
        let rep = Reporter::new(Arc::new(NullSink), "t");
        let p = s.plan(req, &rep, &CancelToken::default()).unwrap();
        assert_eq!(p.jobs.len(), 1);
        p.jobs[0].clone()
    };
    drop(plan(&session(), false));
    let s = session();
    let premul = plan(&s, false);
    let straight = plan(&s, true);
    assert_eq!(s.cache().loads(), 0, "both plans read the cached entry");
    assert_eq!(
        premul.profile.mips.filter,
        engine::config::MipFilter::Tent,
        "{:?}",
        premul.warnings
    );
    let note = premul
        .warnings
        .iter()
        .find(|w| w.code == Code::CfgFilterRange)
        .expect("CFG-FILTER-RANGE");
    assert_eq!(note.data["peak"], 1.5);
    assert_eq!(
        straight.profile.mips.filter,
        engine::config::MipFilter::Kaiser,
        "{:?}",
        straight.warnings
    );
    assert!(straight
        .warnings
        .iter()
        .all(|w| w.code != Code::CfgFilterRange));
}

/// Converts a 64x32 opaque 0/255 step PNG (diffuse, RGBA8) under the project file `sdc_toml` and returns the DDS bytes.
fn convert_step_under(sdc_toml: &str) -> Vec<u8> {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures");
    std::fs::create_dir_all(&t).unwrap();
    ImageBuffer::from_fn(64, 32, |x, _| {
        let v = if x < 32 { 0u8 } else { 255 };
        Rgb([v, v, v])
    })
    .save(t.join("step.png"))
    .unwrap();
    std::fs::write(t.join("sdc.toml"), sdc_toml).unwrap();
    let mut req = BatchRequest::new(vec![t], d.path().join("out"), Target::Cs);
    req.recursive = true;
    req.overrides = vec![parse_set("subtype=diffuse").unwrap()];
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    assert_eq!(plan.jobs.len(), 1);
    let job = plan.jobs[0].clone();
    let s = e.run(plan, &rep, &CancelToken::default()).unwrap();
    assert_eq!(s.converted, 1, "{:#?}", sink.take());
    std::fs::read(&job.output).unwrap()
}

/// Note NQ3 (owner, 2026-12-10): an old project with `mips.anti_ringing = false` still loads and its Kaiser level 1 is
/// clamped to each texel's mip-0 footprint (within one 8-bit code). Catches a clamp that still reads the key.
#[test]
fn an_old_project_with_anti_ringing_false_gets_the_clamp() {
    let bytes = convert_step_under(
        "[defaults]\nformat = \"rgba8\"\nmips = { filter = \"kaiser\", anti_ringing = false }\n",
    );
    // Note NQ9: the reset changes no pixel.
    assert_eq!(
        bytes,
        convert_step_under("[defaults]\nformat = \"rgba8\"\nmips = { filter = \"kaiser\" }\n")
    );
    let f = engine::dds::read_dds(&bytes).unwrap();
    let ldr = |l: usize| {
        let (w, h, r) = f.levels[l].clone();
        match engine::decode::decode_level(f.format, w, h, &f.data[r]).unwrap() {
            engine::decode::Decoded::Ldr(px) => (w, px),
            _ => panic!("RGBA8 decodes to 8-bit"),
        }
    };
    let ((w0, base), (w1, level)) = (ldr(0), ldr(1));
    assert_eq!((w0, w1), (64, 32));
    for (i, px) in level.iter().enumerate() {
        let (x, y) = (i % 32, i / 32);
        for c in 0..3 {
            // The footprint of level-1 texel (x, y) is the 2x2 block at (2x, 2y) of mip 0.
            let src = [(0, 0), (1, 0), (0, 1), (1, 1)]
                .map(|(dx, dy)| base[(2 * y + dy) * 64 + 2 * x + dx][c]);
            let (lo, hi) = (
                src.into_iter().min().unwrap(),
                src.into_iter().max().unwrap(),
            );
            let (v, lo, hi) = (i32::from(px[c]), i32::from(lo), i32::from(hi));
            assert!(
                v + 1 >= lo && v <= hi + 1,
                "texel {x},{y} channel {c}: {v} outside [{lo}, {hi}]"
            );
        }
    }
}

/// Note NQ3: `mips.anti_ringing = true` no longer clamps Mitchell: the project's bytes equal the same project without
/// the key. Catches a clamp that still reads the key for Mitchell.
#[test]
fn an_old_project_with_mitchell_and_anti_ringing_true_is_unclamped() {
    let keyed = convert_step_under(
        "[defaults]\nformat = \"rgba8\"\nmips = { filter = \"mitchell\", anti_ringing = true }\n",
    );
    let plain =
        convert_step_under("[defaults]\nformat = \"rgba8\"\nmips = { filter = \"mitchell\" }\n");
    assert_eq!(keyed, plain);
}

/// Three 64x32 opaque diffuse step PNGs under `<dir>/in/a`, and a session request over them with `toml` as the project
/// file.
fn anti_ringing_project(dir: &Path, toml: &str) -> BatchRequest {
    let a = dir.join("in/a");
    std::fs::create_dir_all(&a).unwrap();
    for name in ["a", "b", "c"] {
        ImageBuffer::from_fn(64, 32, |x, _| {
            let v = if x < 32 { 0u8 } else { 255 };
            Rgb([v, v, v])
        })
        .save(a.join(format!("{name}.png")))
        .unwrap();
    }
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), Target::Cs);
    req.recursive = true;
    req.overrides = vec![parse_set("subtype=diffuse").unwrap()];
    req.project_config_inline = Some(engine::presets::ConfigFile::parse(toml, "t").unwrap());
    req
}

/// Note NQ9: an old project's `mips.anti_ringing` loads, is reset on every job, and is noted once per full plan, with
/// the layers that set it. Catches a key that still reaches the profile (c's hash would differ), a note per job, a
/// note on a partial plan, and a note for a project without the key.
#[test]
fn an_old_anti_ringing_key_loads_and_is_noted_once() {
    let with_key = "[defaults]\nmips = { filter = \"kaiser\", anti_ringing = false }\n\n[files.\"a/c.png\"]\nmips.anti_ringing = true\n";
    let without_key = "[defaults]\nmips = { filter = \"kaiser\" }\n";
    let notes = |ev: &[EngineEvent]| -> Vec<Warning> {
        ev.iter()
            .filter_map(|e| match &e.kind {
                EventKind::Warning(w) if w.code == Code::CfgKeyIgnored => {
                    assert_eq!(e.path, None, "a run-level note has no path");
                    Some(w.clone())
                }
                _ => None,
            })
            .collect()
    };
    let cancel = CancelToken::default();
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());

    let d = tempfile::tempdir().unwrap();
    let req = anti_ringing_project(d.path(), with_key);
    let session = Session::new().unwrap();
    let plan = session
        .plan_and_keep(req.clone(), &rep, &cancel)
        .expect("a full plan");
    assert_eq!(plan.jobs.len(), 3);
    let hash = |name: &str| {
        let j = plan
            .jobs
            .iter()
            .find(|j| j.input.ends_with(format!("{name}.png")))
            .unwrap();
        assert!(!j.profile.mips.anti_ringing, "{name}");
        engine::manifest::profile_sha256(&j.profile).unwrap()
    };
    assert_eq!(hash("c"), hash("a"));
    let found = notes(&sink.take());
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].data["key"], "mips.anti_ringing");
    let from: Vec<&str> = found[0].data["from"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(from, ["project_config", "project_file"], "{found:#?}");
    // The message names the layers as a modder knows them; `from` keeps the raw ids for machines.
    assert!(
        found[0]
            .message
            .ends_with("delete it from sdc.toml, the texture's own [files] entry"),
        "{found:#?}"
    );
    assert!(!found[0].message.contains("project_"), "{found:#?}");

    // A partial plan of a/c.png alone emits none (the GUI keeps the last full plan's note).
    let mut edited = req.clone();
    let entry = serde_json::json!({ "mips": { "anti_ringing": true, "kaiser_width": 4 } });
    edited
        .project_config_inline
        .as_mut()
        .unwrap()
        .files
        .insert("a/c.png".into(), entry);
    let changed = [(
        "a/c.png".to_string(),
        Some(
            toml::from_str::<toml::Table>("mips.anti_ringing = true\nmips.kaiser_width = 4")
                .unwrap(),
        ),
    )];
    let partial = session
        .replan_sets(&edited, &changed, &rep, &cancel)
        .expect("a partial plan");
    assert_eq!(partial.plan.jobs.len(), 1);
    assert!(!partial.plan.jobs[0].profile.mips.anti_ringing);
    assert!(notes(&sink.take()).is_empty());

    // Control: the same project with both keys deleted notes nothing.
    let d2 = tempfile::tempdir().unwrap();
    let req = anti_ringing_project(d2.path(), without_key);
    Session::new()
        .unwrap()
        .plan(req, &rep, &cancel)
        .expect("a full plan");
    assert!(notes(&sink.take()).is_empty());
}

/// Note NR2: with RDO on, a texture whose RDO has no level (here Perceptual BC7) is named once per full plan, with
/// the sorted reasons. The by-design exclusions (grayscale, complex material) never raise it, a partial plan emits
/// none, and neither does a plan with RDO off or with every texture classed.
#[test]
fn rdo_with_no_level_is_noted_once_per_full_plan() {
    let notes = |ev: &[EngineEvent]| -> Vec<Warning> {
        ev.iter()
            .filter_map(|e| match &e.kind {
                EventKind::Warning(w) if w.code == Code::RdoNoLevel => {
                    assert_eq!(e.path, None, "a run-level note has no path");
                    Some(w.clone())
                }
                _ => None,
            })
            .collect()
    };
    let project = |toml: &str| {
        let d = tempfile::tempdir().unwrap();
        let mut req = anti_ringing_project(d.path(), toml);
        req.overrides.clear();
        (d, req)
    };
    let perceptual = "[defaults]\nformat = \"bc7\"\nencoder = { rdo = \"balanced\", perceptual = true }\n[files.\"a/a.png\"]\nsubtype = \"diffuse\"\n[files.\"a/b.png\"]\nsubtype = \"diffuse\"\n[files.\"a/c.png\"]\nsubtype = \"diffuse\"\n";
    let cancel = CancelToken::default();
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let session = Session::new().unwrap();

    let (_d, req) = project(perceptual);
    let plan = session
        .plan_and_keep(req.clone(), &rep, &cancel)
        .expect("a full plan");
    assert_eq!(plan.jobs.len(), 3);
    let found = notes(&sink.take());
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(
        found[0].data["reasons"],
        serde_json::json!(["no effect: not used with Perceptual"])
    );
    assert!(found[0].message.contains("Perceptual"), "{found:#?}");

    // A partial plan of c alone emits none (the GUI discards this note when it ingests a plan).
    let mut edited = req.clone();
    let entry = serde_json::json!({ "subtype": "diffuse", "mips": { "kaiser_width": 4 } });
    edited
        .project_config_inline
        .as_mut()
        .unwrap()
        .files
        .insert("a/c.png".into(), entry);
    let changed = [(
        "a/c.png".to_string(),
        Some(
            toml::from_str::<toml::Table>("subtype = \"diffuse\"\nmips.kaiser_width = 4").unwrap(),
        ),
    )];
    let partial = session
        .replan_sets(&edited, &changed, &rep, &cancel)
        .expect("a partial plan");
    assert_eq!(partial.plan.jobs.len(), 1);
    assert!(notes(&sink.take()).is_empty());

    // Controls: RDO off; every texture classed; and only by-design types (grayscale, complex material).
    let silent = [
        perceptual.replace("rdo = \"balanced\"", "rdo = \"off\""),
        perceptual.replace("perceptual = true", "perceptual = false"),
        "[defaults]\nencoder = { rdo = \"balanced\" }\n[files.\"a/a.png\"]\nsubtype = \"gray\"\n[files.\"a/b.png\"]\nsubtype = \"complex_material\"\nformat = \"bc7\"\n[files.\"a/c.png\"]\nsubtype = \"gray\"\n".to_string(),
    ];
    for toml in &silent {
        let (_d, req) = project(toml);
        Session::new()
            .unwrap()
            .plan(req, &rep, &cancel)
            .expect("a full plan");
        assert!(notes(&sink.take()).is_empty(), "{toml}");
    }
}

// ---- Note NS19: a kept `.dds` colour member is the slot-1 size reference. ----

/// A BC1 DDS of `side` px at `path`.
fn bc1_dds_of(path: &Path, side: u32) {
    use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};
    let desc = DdsDesc {
        width: side,
        height: side,
        format: engine::config::Format::Bc1,
        srgb: false,
        header: ResolvedHeader::Legacy,
    };
    let data = vec![[0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0].repeat((side as usize / 4).pow(2))];
    std::fs::write(path, dds_bytes(&desc, &data).unwrap()).unwrap();
}

/// Plans `textures/<folder>` of `d` under `cs-compact` with a 256 floor (so a 512 normal halves once, not twice),
/// beside a 512 `foo_n.png` and the `colour` file (`.dds`: a BC1 file of that size); the plan and its events.
fn compact_set(d: &Path, folder: &str, colour: &str, colour_side: u32) -> (Plan, Vec<EngineEvent>) {
    let t = d.join("textures").join(folder);
    std::fs::create_dir_all(&t).unwrap();
    std::fs::write(
        d.join("textures/sdc.toml"),
        "[defaults]\nresize_floor = 256\n",
    )
    .unwrap();
    if colour.is_empty() {
    } else if colour.ends_with(".dds") {
        bc1_dds_of(&t.join(colour), colour_side);
    } else {
        ImageBuffer::from_fn(colour_side, colour_side, |x, y| Rgb([x as u8, y as u8, 90]))
            .save(t.join(colour))
            .unwrap();
    }
    ImageBuffer::from_fn(512, 512, |x, y| {
        Rgb([128 + (x % 8) as u8, 128, 250 - (y % 4) as u8])
    })
    .save(t.join("foo_n.png"))
    .unwrap();
    let mut r = BatchRequest::new(vec![d.join("textures")], d.join("out"), Target::Cs);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.preset = Some("cs-compact".into());
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let e = Engine::new().unwrap();
    let plan = e.plan(r, &rep, &CancelToken::default()).unwrap();
    let ev = sink.take();
    (plan, ev)
}

fn normal_side(d: &Path) -> u32 {
    let f =
        engine::dds::read_dds(&std::fs::read(d.join("out/textures/a/foo_n.dds")).unwrap()).unwrap();
    assert_eq!(f.width, f.height);
    f.width
}

#[test]
fn a_kept_dds_diffuse_is_the_compact_reference() {
    let png = tempfile::tempdir().unwrap();
    let (plan, _) = compact_set(png.path(), "a", "foo.png", 1024);
    let rep = Reporter::new(Arc::new(NullSink), "x");
    Engine::new()
        .unwrap()
        .run(plan, &rep, &CancelToken::default())
        .unwrap();
    let want = normal_side(png.path());

    let d = tempfile::tempdir().unwrap();
    let (plan, ev) = compact_set(d.path(), "a", "foo.dds", 1024);
    assert!(
        plan.skipped
            .iter()
            .any(|s| s.code == Some(Code::InDdsSkipped)),
        "{:?}",
        plan.skipped
    );
    assert!(warnings(&ev, Code::ResizeNoReference).is_empty(), "{ev:#?}");
    let j = plan
        .jobs
        .iter()
        .find(|j| j.input.ends_with("foo_n.png"))
        .unwrap();
    assert_eq!(j.profile.resize_reference, Some((1024, 1024)));
    Engine::new()
        .unwrap()
        .run(plan, &rep, &CancelToken::default())
        .unwrap();
    assert_eq!(normal_side(d.path()), want, "parity with a 1024 slot-1 PNG");
    assert_ne!(
        want, 256,
        "the fixture tells the reference from the normal's own size"
    );

    // A slot-1 job beside the kept DDS is the reference, and nothing is raised.
    let both = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(both.path().join("textures/a")).unwrap();
    bc1_dds_of(&both.path().join("textures/a/foo.dds"), 1024);
    let (plan, ev) = compact_set(both.path(), "a", "foo_d.png", 256);
    assert!(warnings(&ev, Code::ResizeNoReference).is_empty(), "{ev:#?}");
    let j = plan
        .jobs
        .iter()
        .find(|j| j.input.ends_with("foo_n.png"))
        .unwrap();
    assert_eq!(
        j.profile.resize_reference,
        Some((256, 256)),
        "{:?}",
        plan.skipped
    );
}

/// The reference the compact normal of `plan` was given.
fn normal_reference(plan: &Plan) -> Option<(u32, u32)> {
    plan.jobs
        .iter()
        .find(|j| j.input.ends_with("foo_n.png"))
        .unwrap()
        .profile
        .resize_reference
}

/// Note NS19: the kept file counts when the planner would type it into slot 1, whatever its spelling, and never when
/// it would not (a cube under `textures/cubemaps` is slot 5).
#[test]
fn a_kept_dds_counts_by_the_slot_the_planner_gives_it() {
    let d = tempfile::tempdir().unwrap();
    let (plan, ev) = compact_set(d.path(), "a", "foo_d.dds", 1024);
    assert_eq!(normal_reference(&plan), Some((1024, 1024)), "{ev:#?}");

    let d = tempfile::tempdir().unwrap();
    let (plan, ev) = compact_set(d.path(), "cubemaps", "foo.dds", 2048);
    assert_eq!(normal_reference(&plan), Some((0, 0)));
    assert_eq!(warnings(&ev, Code::ResizeNoReference).len(), 1, "{ev:#?}");
}

/// Note NS19: a kept DDS cut inside its header gives no size, whatever its first 20 bytes say.
#[test]
fn a_truncated_kept_dds_gives_no_reference() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("textures/a/foo.dds");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    bc1_dds_of(&p, 1024);
    let bytes = std::fs::read(&p).unwrap();
    std::fs::write(&p, &bytes[..20]).unwrap();
    let (plan, ev) = compact_set(d.path(), "a", "", 0);
    assert_eq!(normal_reference(&plan), Some((0, 0)));
    assert_eq!(warnings(&ev, Code::ResizeNoReference).len(), 1, "{ev:#?}");
}

/// Note NS19: the writer dedupe removes `z.png` (its output moved onto the one `a_fuzz.png` writes), so the kept
/// `z.dds` is the slot-1 map of set `z` again.
#[test]
fn a_job_the_writer_dedupe_removes_is_no_reference() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures");
    std::fs::create_dir_all(t.join("a")).unwrap();
    std::fs::create_dir_all(t.join("b")).unwrap();
    ImageBuffer::from_fn(64, 64, |x, _| Luma([x as u8]))
        .save(t.join("a/a_fuzz.png"))
        .unwrap();
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([x as u8, y as u8, 90]))
        .save(t.join("b/z.png"))
        .unwrap();
    bc1_dds_of(&t.join("b/z.dds"), 1024);
    ImageBuffer::from_fn(512, 512, |x, _| Rgb([128 + (x % 8) as u8, 128, 250]))
        .save(t.join("b/z_n.png"))
        .unwrap();
    let mut r = BatchRequest::new(vec![t.clone()], d.path().join("out"), Target::Cs);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.preset = Some("cs-compact".into());
    r.overrides = vec![parse_set("file:**/a_fuzz.png.subtype=pbr_fuzz").unwrap()];
    r.output_paths.insert(
        engine::sets::OutputKey::File("b/z.png".into()),
        "textures/a/a_f.dds".into(),
    );
    let plan = Engine::new()
        .unwrap()
        .plan(
            r,
            &Reporter::new(Arc::new(NullSink), "x"),
            &CancelToken::default(),
        )
        .unwrap();
    assert!(
        plan.skipped
            .iter()
            .any(|s| s.code == Some(Code::InDuplicate) && s.path.ends_with("z.png")),
        "{:?} {:?}",
        plan.skipped,
        plan.jobs
            .iter()
            .map(|j| (&j.input, &j.output))
            .collect::<Vec<_>>()
    );
    let n = plan
        .jobs
        .iter()
        .find(|j| j.input.ends_with("z_n.png"))
        .unwrap();
    assert_eq!(n.profile.resize_reference, Some((1024, 1024)));
}

/// A kept `side` px BC1 DDS at `path` that is not one 2D map: a `cube`, a DX10 file cut at byte 128 (`short`), a DX10
/// `array` of two slices (both present) or a DX10 `volume` (dimension 3D).
fn odd_dds(path: &Path, side: u32, kind: &str) {
    use engine::dds::{dds_bytes, dds_bytes_cube, DdsDesc, ResolvedHeader};
    let desc = DdsDesc {
        width: side,
        height: side,
        format: engine::config::Format::Bc1,
        srgb: false,
        header: if kind == "cube" {
            ResolvedHeader::Legacy
        } else {
            ResolvedHeader::Dx10
        },
    };
    let face = [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0].repeat((side as usize / 4).pow(2));
    let put = |b: &mut [u8], at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    let bytes = match kind {
        "cube" => dds_bytes_cube(&desc, &vec![face; 6]).unwrap(),
        "short" => dds_bytes(&desc, &[face]).unwrap()[..128].to_vec(),
        "array" => {
            let mut b = dds_bytes(&desc, std::slice::from_ref(&face)).unwrap();
            put(&mut b, 140, 2);
            b.extend_from_slice(&face);
            b
        }
        "volume" => {
            let mut b = dds_bytes(&desc, &[face]).unwrap();
            put(&mut b, 132, 4);
            b
        }
        other => panic!("{other}"),
    };
    std::fs::write(path, bytes).unwrap();
}

/// Note NS19: a kept DDS counts only when the DDS reader parses it as one 2D map, as decode does: a `_d` cube
/// (its 512 px faces would read as a 6-face strip), a DX10 file cut at byte 128, a DX10 array and a volume give no
/// reference.
#[test]
fn a_kept_dds_that_decode_would_not_read_as_one_map_gives_no_reference() {
    for kind in ["cube", "short", "array", "volume"] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("textures/a/foo_d.dds");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        odd_dds(&p, 512, kind);
        let (plan, ev) = compact_set(d.path(), "a", "", 0);
        assert_eq!(normal_reference(&plan), Some((0, 0)), "{kind}");
        assert_eq!(
            warnings(&ev, Code::ResizeNoReference).len(),
            1,
            "{kind}: {ev:#?}"
        );
    }
}

/// Note NS19: the bake reads the profiles of the jobs that survive the writer dedupe. `z.png`, removed there, is
/// not the slot-1 reference, so the gloss bake captures the exported normal's profile (reference 1024, from `z.dds`).
#[test]
fn a_gloss_bake_follows_the_reference_after_the_writer_dedupe() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures");
    std::fs::create_dir_all(t.join("a")).unwrap();
    std::fs::create_dir_all(t.join("b")).unwrap();
    std::fs::write(
        t.join("sdc.toml"),
        "[defaults]\nresize_floor = 256\nmips = { variance_bake = true }\n",
    )
    .unwrap();
    ImageBuffer::from_fn(64, 64, |x, _| Luma([x as u8]))
        .save(t.join("a/a_fuzz.png"))
        .unwrap();
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([x as u8, y as u8, 90]))
        .save(t.join("b/z.png"))
        .unwrap();
    bc1_dds_of(&t.join("b/z.dds"), 1024);
    ImageBuffer::from_fn(512, 512, |x, _| Rgb([128 + (x % 8) as u8, 128, 250]))
        .save(t.join("b/z_n.png"))
        .unwrap();
    ImageBuffer::from_fn(256, 256, |x, y| Rgba([x as u8, y as u8, 0, 200]))
        .save(t.join("b/z_m.png"))
        .unwrap();
    let mut r = BatchRequest::new(vec![t.clone()], d.path().join("out"), Target::Cs);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.preset = Some("cs-compact".into());
    r.overrides = vec![
        parse_set("file:**/a_fuzz.png.subtype=pbr_fuzz").unwrap(),
        parse_set("file:**/z_m.png.subtype=complex_material").unwrap(),
    ];
    r.output_paths.insert(
        engine::sets::OutputKey::File("b/z.png".into()),
        "textures/a/a_f.dds".into(),
    );
    let plan = Engine::new()
        .unwrap()
        .plan(
            r,
            &Reporter::new(Arc::new(NullSink), "x"),
            &CancelToken::default(),
        )
        .unwrap();
    let job = |n: &str| plan.jobs.iter().find(|j| j.input.ends_with(n)).unwrap();
    let (n, m) = (job("z_n.png"), job("z_m.png"));
    assert_eq!(n.profile.resize_reference, Some((1024, 1024)));
    let bake = m.bake.as_ref().expect("the gloss bake");
    assert_eq!(bake.normal_profile.resize_reference, Some((1024, 1024)));
}

/// Note HE7, branch review round 2: a raw packing input writes nothing at its own output, so a kept `foo.dds` that
/// the `helper.role=ao` placeholder job names as its output is still the slot-1 reference (1024, not a halved 512).
#[test]
fn a_packing_input_placeholder_does_not_hide_the_kept_reference() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures/a");
    std::fs::create_dir_all(&t).unwrap();
    bc1_dds_of(&t.join("foo.dds"), 2048);
    ImageBuffer::from_fn(1024, 1024, |x, y| Rgb([x as u8, y as u8, 90]))
        .save(t.join("foo.png"))
        .unwrap();
    ImageBuffer::from_fn(1024, 1024, |x, y| {
        Rgb([128 + (x % 8) as u8, 128, 250 - (y % 4) as u8])
    })
    .save(t.join("foo_n.png"))
    .unwrap();
    let mut r = BatchRequest::new(
        vec![d.path().join("textures")],
        d.path().to_path_buf(),
        Target::Vanilla,
    );
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.preset = Some("vanilla-compact".into());
    r.overrides = vec![parse_set("file:**/foo.png.helper.role=ao").unwrap()];
    let (_, ev) = run(r);
    let f = engine::dds::read_dds(&std::fs::read(t.join("foo_n.dds")).unwrap()).unwrap();
    assert_eq!((f.width, f.height), (1024, 1024), "{ev:#?}");
}

/// Note NS19, branch review C1: an in-place export's own earlier output is never the slot-1 reference. `foo.png` is
/// typed `normal` by a PNG-only override, so its `foo.dds` output would read as a suffixless diffuse; counted, it
/// would halve the normal again on each run.
#[test]
fn an_in_place_output_is_not_its_own_reference() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures/a");
    std::fs::create_dir_all(&t).unwrap();
    ImageBuffer::from_fn(2048, 2048, |x, y| {
        Rgb([128 + (x % 8) as u8, 128, 250 - (y % 4) as u8])
    })
    .save(t.join("foo.png"))
    .unwrap();
    let req = || {
        let mut r = BatchRequest::new(
            vec![d.path().join("textures")],
            d.path().to_path_buf(),
            Target::Cs,
        );
        r.recursive = true;
        r.accept = AcceptSuggestions::High;
        r.preset = Some("cs-compact".into());
        r.on_existing = OnExisting::IfChanged;
        r.overrides = vec![parse_set("file:**/foo.png.subtype=normal").unwrap()];
        r
    };
    let plan_of = || {
        Engine::new()
            .unwrap()
            .plan(
                req(),
                &Reporter::new(Arc::new(NullSink), "x"),
                &CancelToken::default(),
            )
            .unwrap()
    };
    let reference = |p: &Plan| {
        p.jobs
            .iter()
            .find(|j| j.input.ends_with("foo.png"))
            .unwrap()
            .profile
            .resize_reference
    };
    let side = || {
        engine::dds::read_dds(&std::fs::read(t.join("foo.dds")).unwrap())
            .unwrap()
            .width
    };
    let first = plan_of();
    let want = reference(&first);
    let (s, ev) = run(req());
    assert_eq!(s.converted, 1, "{ev:#?}");
    let written = side();
    assert!(written < 2048, "the fixture resizes: {written}");

    let second = plan_of();
    assert_eq!(reference(&second), want, "{:?}", second.skipped);
    let (s, ev) = run(req());
    assert_eq!(
        s.converted, 0,
        "the second if-changed run writes nothing: {ev:#?}"
    );
    assert_eq!(side(), written);
}

#[test]
fn chan_not_gray_uses_the_selected_exr_alpha_read_from_cache() {
    use engine::session::Session;
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("test_m.exr");
    image::DynamicImage::ImageRgba32F(ImageBuffer::from_fn(16, 16, |x, _| {
        let a = (x + 1) as f32 / 16.0;
        Rgba([a, a, 0.25, a])
    }))
    .save(&input)
    .unwrap();
    let session = Session::new().unwrap();
    let rep = Reporter::new(Arc::new(NullSink), "test");
    for straight in [false, true] {
        let mut req = BatchRequest::new(vec![input.clone()], d.path().join("out"), Target::Cs);
        req.overrides = [
            "subtype=envmask",
            "alpha.policy=data",
            "channels.swizzle=rga1",
            &format!("alpha.exr_straight={straight}"),
        ]
        .iter()
        .map(|s| parse_set(s).unwrap())
        .collect();
        let p = session.plan(req, &rep, &CancelToken::default()).unwrap();
        let j = &p.jobs[0];
        assert_eq!(
            j.warnings.iter().any(|w| w.code == Code::ChanNotGray),
            !straight,
            "{straight}: {:?}",
            j.warnings
        );
    }
    assert_eq!(session.cache().loads(), 1);
}
