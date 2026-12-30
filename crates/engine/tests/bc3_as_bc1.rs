use engine::api::{BatchRequest, CancelToken, Engine, OnExisting, Plan};
use engine::codes::{Code, Severity};
use engine::config::{AlphaPolicy, Format, Subtype, Target};
use engine::dds::{read_dds, DdsFile, DdsPixelFormat, HeaderKind};
use engine::events::{EventKind, Reporter, VecSink};
use engine::overrides::parse_set;
use engine::policy::{JobStatus, Provenance, ResolvedJob};
use image::{ImageBuffer, Rgb, Rgba};
use std::path::Path;
use std::sync::Arc;

const KEY: &str = "textures/test/rock.dds";

fn source(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("in/textures/test/rock.png");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    path
}

fn rgb(dir: &Path) {
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([x as u8 * 4, y as u8 * 4, 71]))
        .save(source(dir))
        .unwrap();
}

fn rgba(dir: &Path, alpha: impl Fn(u32) -> u8) {
    ImageBuffer::from_fn(64, 64, |x, y| {
        Rgba([x as u8 * 4, y as u8 * 4, 71, alpha(x)])
    })
    .save(source(dir))
    .unwrap();
}

fn request(dir: &Path, target: Target, settings: &[&str]) -> BatchRequest {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), target);
    req.recursive = true;
    req.overrides = settings.iter().map(|s| parse_set(s).unwrap()).collect();
    req
}

fn plan(engine: &Engine, req: BatchRequest, reporter: &Reporter) -> Plan {
    let p = engine.plan(req, reporter, &CancelToken::default()).unwrap();
    assert_eq!(p.jobs.len(), 1, "{:#?}", p.jobs);
    p
}

fn reporter() -> (Reporter, Arc<VecSink>) {
    let sink = Arc::new(VecSink::default());
    (Reporter::new(sink.clone(), "bc3-as-bc1"), sink)
}

fn assert_storage(job: &ResolvedJob, substituted: bool) {
    let (format, marker) = if substituted {
        (Format::Bc1, serde_json::json!("bc3"))
    } else {
        (Format::Bc3, serde_json::Value::Null)
    };
    assert_eq!(job.profile.format, format, "{job:#?}");
    assert_eq!(
        serde_json::to_value(&job.profile).unwrap()["format_requested"],
        marker
    );
    if substituted {
        assert!(!job.profile.encoder.bc1_alpha);
    }
    let infos: Vec<_> = job
        .warnings
        .iter()
        .filter(|w| w.code == Code::FmtBc3AsBc1)
        .map(|w| w.severity)
        .collect();
    assert_eq!(
        infos.as_slice(),
        if substituted {
            &[Severity::Info][..]
        } else {
            &[]
        }
    );
}

fn dds(dir: &Path) -> DdsFile {
    read_dds(&std::fs::read(dir.join("out").join(KEY)).unwrap()).unwrap()
}

#[test]
fn direct_landscape_bc1_with_remove_writes_bc1() {
    for format in ["bc1", "bc3"] {
        let dir = tempfile::tempdir().unwrap();
        rgb(dir.path());
        let engine = Engine::new().unwrap();
        let (rep, sink) = reporter();
        let req = request(
            dir.path(),
            Target::Vanilla,
            &[
                "subtype=landscape_diffuse",
                "alpha.policy=remove",
                &format!("format={format}"),
            ],
        );
        let p = plan(&engine, req, &rep);
        let job = &p.jobs[0];
        assert_eq!(job.status, JobStatus::Ready, "{format}: {:?}", job.warnings);
        assert!(job.warnings.iter().all(|w| w.code != Code::FmtLandscapeBc1));
        let marked = format == "bc3";
        if marked {
            assert_storage(job, true);
        } else {
            assert_eq!(job.profile.format, Format::Bc1);
        }
        let summary = engine.run(p, &rep, &CancelToken::default()).unwrap();
        assert_eq!(summary.converted, 1, "{format}");
        assert_eq!(dds(dir.path()).format, DdsPixelFormat::Bc1 { srgb: false });
        assert_eq!(
            sink.take()
                .iter()
                .filter(|e| {
                    matches!(&e.kind, EventKind::Warning(w) if w.code == Code::FmtBc3AsBc1)
                })
                .count(),
            usize::from(marked)
        );
    }
}

/// 256 blocks (a 64 x 64 image) of the three tones of rgbcx's three-colour mode: two endpoints, their midpoint and
/// black, which that mode keeps as the transparent index 3.
fn three_colour_blocks() -> Vec<[[u8; 4]; 16]> {
    let mut s = 0x2545_F491_u32;
    let mut next = || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 16) as u8
    };
    (0..256)
        .map(|_| {
            let (a, b) = ([next(), next(), next()], [next(), next(), next()]);
            let mid = [0, 1, 2].map(|i| ((u16::from(a[i]) + u16::from(b[i])) / 2) as u8);
            let tones = [a, mid, b, [0; 3]];
            std::array::from_fn(|_| {
                let t = tones[usize::from(next() & 3)];
                [t[0], t[1], t[2], 255]
            })
        })
        .collect()
}

/// Writes `three_colour_blocks` as the source; `alpha` false writes an RGB file.
fn three_colour_source(dir: &Path, alpha: bool) {
    let blocks = three_colour_blocks();
    let px = |x: u32, y: u32| blocks[(y / 4 * 16 + x / 4) as usize][(y % 4 * 4 + x % 4) as usize];
    if alpha {
        ImageBuffer::from_fn(64, 64, |x, y| Rgba(px(x, y)))
            .save(source(dir))
            .unwrap();
    } else {
        ImageBuffer::from_fn(64, 64, |x, y| {
            let p = px(x, y);
            Rgb([p[0], p[1], p[2]])
        })
        .save(source(dir))
        .unwrap();
    }
}

/// Plans and runs one landscape diffuse with `settings` over `three_colour_source`; asserts it is Ready and writes
/// no FMT-LANDSCAPE-BC1, and returns the DDS payload.
fn landscape_payload(alpha: bool, settings: &[&str]) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    three_colour_source(dir.path(), alpha);
    let engine = Engine::new().unwrap();
    let (rep, _) = reporter();
    let mut all = vec!["subtype=landscape_diffuse"];
    all.extend_from_slice(settings);
    let p = plan(&engine, request(dir.path(), Target::Vanilla, &all), &rep);
    let job = &p.jobs[0];
    assert_eq!(
        job.status,
        JobStatus::Ready,
        "{settings:?}: {:?}",
        job.warnings
    );
    assert!(job.warnings.iter().all(|w| w.code != Code::FmtLandscapeBc1));
    assert_eq!(
        engine
            .run(p, &rep, &CancelToken::default())
            .unwrap()
            .converted,
        1
    );
    dds(dir.path()).data
}

#[test]
fn direct_landscape_bc1_writes_four_colour_blocks() {
    // The fixture bites: rgbcx picks the three-colour mode (c0 <= c1) for some block when it may.
    let three = three_colour_blocks()
        .iter()
        .filter(|b| {
            let e = bcenc::bc1_encode_block_with(b, true, false, bcenc::Bc1Search::Default);
            u16::from_le_bytes([e[0], e[1]]) <= u16::from_le_bytes([e[2], e[3]])
        })
        .count();
    assert!(three > 0, "no three-colour block in the fixture");
    let direct = landscape_payload(false, &["alpha.policy=remove", "format=bc1"]);
    let stored = landscape_payload(false, &["alpha.policy=remove", "format=bc3"]);
    assert_eq!(direct, stored);
}

/// The guard: the alpha is the snow mask, and BC1 keeps none of it.
#[test]
fn direct_landscape_bc1_with_its_mask_is_still_blocked() {
    let dir = tempfile::tempdir().unwrap();
    rgba(dir.path(), |x| x as u8 * 4);
    let engine = Engine::new().unwrap();
    let (rep, _) = reporter();
    let req = request(
        dir.path(),
        Target::Vanilla,
        &["subtype=landscape_diffuse", "format=bc1"],
    );
    let p = plan(&engine, req, &rep);
    assert!(
        matches!(&p.jobs[0].status, JobStatus::Blocked { codes } if codes.contains(&Code::FmtLandscapeBc1)),
        "{:?}",
        p.jobs[0].status
    );
    assert_eq!(
        engine
            .run(p, &rep, &CancelToken::default())
            .unwrap()
            .converted,
        0
    );
    assert!(!dir.path().join("out").join(KEY).exists());
}

/// Q5: a source with no alpha, or alpha 255 everywhere, has no mask to lose, so the default `data` policy is enough.
#[test]
fn direct_landscape_bc1_from_a_source_without_alpha_writes_bc1() {
    let want = landscape_payload(false, &["alpha.policy=remove", "format=bc1"]);
    for alpha in [false, true] {
        assert_eq!(
            landscape_payload(alpha, &["format=bc1"]),
            want,
            "alpha channel {alpha}"
        );
    }
}
#[test]
fn bc3_substitution_respects_alpha_policy_even_on_varying_sources() {
    for policy in ["remove", "cutout", "blend", "cutout_blend", "data"] {
        let dir = tempfile::tempdir().unwrap();
        rgba(dir.path(), |x| {
            if policy == "cutout" {
                if x < 32 {
                    0
                } else {
                    255
                }
            } else {
                x as u8 * 4
            }
        });
        let engine = Engine::new().unwrap();
        let (rep, _) = reporter();
        let p = plan(
            &engine,
            request(
                dir.path(),
                Target::Cs,
                &[
                    "subtype=diffuse",
                    "format=bc3",
                    &format!("alpha.policy={policy}"),
                ],
            ),
            &rep,
        );
        assert_storage(&p.jobs[0], policy == "remove");
    }
}

#[test]
fn stored_bc1_uses_the_requested_tag_and_header_with_half_the_payload() {
    for (subtype, tag, header, want_header) in [
        ("diffuse", "unorm", "auto", HeaderKind::Legacy),
        ("diffuse", "unorm", "dx10", HeaderKind::Dx10),
        ("pbr_albedo", "srgb", "auto", HeaderKind::Dx10),
    ] {
        let dir = tempfile::tempdir().unwrap();
        rgb(dir.path());
        let engine = Engine::new().unwrap();
        let (rep, _) = reporter();
        let p = plan(
            &engine,
            request(
                dir.path(),
                Target::Cs,
                &[
                    &format!("subtype={subtype}"),
                    "format=bc3",
                    "alpha.policy=remove",
                    "mips.levels=full",
                    &format!("color.tag={tag}"),
                    &format!("header={header}"),
                ],
            ),
            &rep,
        );
        assert_storage(&p.jobs[0], true);
        let summary = engine.run(p, &rep, &CancelToken::default()).unwrap();
        assert_eq!(summary.converted, 1);
        let dds = dds(dir.path());
        assert_eq!(
            dds.format,
            DdsPixelFormat::Bc1 {
                srgb: tag == "srgb"
            }
        );
        assert_eq!(dds.header_kind, want_header);
        if want_header == HeaderKind::Legacy {
            assert_eq!(&dds.fourcc, b"DXT1");
        } else {
            assert_eq!(dds.dx10.unwrap().dxgi, if tag == "srgb" { 72 } else { 71 });
        }
        assert_eq!(dds.data.len(), 2744);
    }
}

#[test]
fn tag_allow_applies_to_the_marked_pbr_job() {
    let dir = tempfile::tempdir().unwrap();
    rgb(dir.path());
    let engine = Engine::new().unwrap();
    let (rep, _) = reporter();
    for allow in [false, true] {
        let mut req = request(
            dir.path(),
            Target::Cs,
            &[
                "subtype=pbr_albedo",
                "format=bc3",
                "alpha.policy=remove",
                "color.tag=unorm",
            ],
        );
        if allow {
            req.allow.insert(Code::TagUnormPbr);
        }
        let p = plan(&engine, req, &rep);
        let job = &p.jobs[0];
        assert_storage(job, true);
        let tags: Vec<_> = job
            .warnings
            .iter()
            .filter(|w| w.code == Code::TagUnormPbr)
            .map(|w| w.severity)
            .collect();
        if allow {
            assert_eq!(job.status, JobStatus::Ready);
            assert_eq!(tags, [Severity::Warning]);
        } else {
            assert_eq!(
                job.status,
                JobStatus::Blocked {
                    codes: vec![Code::TagUnormPbr]
                }
            );
            assert_eq!(tags, [Severity::Blocking]);
        }
        let summary = engine.run(p, &rep, &CancelToken::default()).unwrap();
        assert_eq!(summary.converted, u32::from(allow));
        if allow {
            assert_eq!(dds(dir.path()).format, DdsPixelFormat::Bc1 { srgb: false });
        } else {
            assert!(!dir.path().join("out").join(KEY).exists());
        }
    }
}

#[test]
fn forced_bc3_remove_stores_bc1_after_all_cli_layers() {
    let dir = tempfile::tempdir().unwrap();
    rgb(dir.path());
    let engine = Engine::new().unwrap();
    let (rep, _) = reporter();
    for format in [
        "format=bc3",
        "subtype:diffuse.format=bc3",
        "file:rock.png.format=bc3",
    ] {
        let p = plan(
            &engine,
            request(
                dir.path(),
                Target::Vanilla,
                &["subtype=diffuse", "encoder.bc1_alpha=true", format],
            ),
            &rep,
        );
        let job = &p.jobs[0];
        assert_eq!(job.status, JobStatus::Ready, "{:?}", job.warnings);
        assert_eq!(job.profile.alpha.policy, AlphaPolicy::Remove);
        assert_eq!(job.profile.format, Format::Bc1, "{format}");
        assert_storage(job, true);
        assert_eq!(job.provenance["format"], Provenance::User);
        assert_eq!(job.profile.subtype, Subtype::Diffuse);
    }
}

const PROJECT_PIN: &str = "[files.\"textures/test/rock.png\"]\n";
const PRESET: &str =
    "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";

#[test]
fn project_and_preset_layers_keep_their_format_provenance() {
    for (layer, config, provenance) in [
        (
            "defaults",
            "[defaults]\nformat = \"bc3\"\n",
            Provenance::ProjectConfig,
        ),
        (
            "subtype",
            "[subtypes.diffuse]\nformat = \"bc3\"\n",
            Provenance::ProjectConfig,
        ),
        (
            "rule",
            "[[rules]]\nmatch = { glob = \"rock.png\" }\noverrides = { format = \"bc3\" }\n",
            Provenance::Rule("project#0".into()),
        ),
        (
            "own pin",
            "[files.\"textures/test/rock.png\"]\nformat = \"bc3\"\n",
            Provenance::ProjectFile,
        ),
        ("preset", "", Provenance::Preset("mine".into())),
    ] {
        let dir = tempfile::tempdir().unwrap();
        rgb(dir.path());
        let mut req = request(
            dir.path(),
            Target::Cs,
            &["subtype=diffuse", "encoder.bc1_alpha=true"],
        );
        if layer == "preset" {
            let presets = dir.path().join("presets");
            std::fs::create_dir(&presets).unwrap();
            std::fs::write(
                presets.join("mine.toml"),
                format!("{PRESET}[subtypes.diffuse]\nformat = \"bc3\"\n"),
            )
            .unwrap();
            req.user_presets = Some(presets);
            req.preset = Some("mine".into());
        } else {
            std::fs::write(dir.path().join("in/sdc.toml"), config).unwrap();
        }
        let engine = Engine::new().unwrap();
        let (rep, _) = reporter();
        let p = plan(&engine, req, &rep);
        assert_eq!(
            p.jobs[0].status,
            JobStatus::Ready,
            "{layer}: {:?}",
            p.jobs[0].warnings
        );
        assert_storage(&p.jobs[0], true);
        assert_eq!(p.jobs[0].provenance["format"], provenance, "{layer}");
    }
}

#[test]
fn emissive_notice_attributes_the_format_request_to_its_own_layer() {
    for policy in ["remove", "blend"] {
        let dir = tempfile::tempdir().unwrap();
        rgb(dir.path());
        std::fs::write(
            dir.path().join("in/sdc.toml"),
            format!("{PROJECT_PIN}format = \"bc3\"\nalpha.policy = \"{policy}\"\n"),
        )
        .unwrap();
        let engine = Engine::new().unwrap();
        let (rep, _) = reporter();
        let p = plan(
            &engine,
            request(
                dir.path(),
                Target::Cs,
                &["subtype=pbr_emissive", "color.tag=srgb"],
            ),
            &rep,
        );
        let job = &p.jobs[0];
        assert_storage(job, policy == "remove");
        let notice = job
            .warnings
            .iter()
            .find(|w| w.code == Code::FmtHdrSource)
            .unwrap();
        assert!(
            notice
                .message
                .contains("format bc3 from project_file (the HDR check is skipped)"),
            "{notice:?}"
        );
        assert_eq!(notice.data["explicit"], true);
        if policy == "remove" {
            assert!(notice.message.contains("stored as BC1 sRGB"), "{notice:?}");
            assert_eq!(notice.data["format"], "bc1");
            assert_eq!(notice.data["format_requested"], "bc3");
        } else {
            assert_eq!(notice.data["format"], "bc3");
            assert!(notice.data.get("format_requested").is_none());
        }
    }
}

#[test]
fn complex_grass_and_gray_keep_their_format_errors() {
    for (subtype, error) in [
        ("complex_grass", "complex_grass is written as BC7 UNORM"),
        ("gray", "gray is written as BC4, R8 or L16"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        rgb(dir.path());
        let engine = Engine::new().unwrap();
        let (rep, _) = reporter();
        let p = plan(
            &engine,
            request(
                dir.path(),
                Target::Cs,
                &[
                    &format!("subtype={subtype}"),
                    "format=bc3",
                    "color.tag=unorm",
                    "alpha.policy=remove",
                ],
            ),
            &rep,
        );
        let job = &p.jobs[0];
        assert_storage(job, false);
        assert!(matches!(job.status, JobStatus::Error { .. }), "{job:?}");
        assert!(job
            .warnings
            .iter()
            .any(|w| w.code == Code::CfgInvalid && w.message.contains(error)));
    }
}

#[test]
fn authored_storage_markers_are_rejected() {
    assert!(parse_set("format_requested=bc3")
        .unwrap_err()
        .to_string()
        .contains("format_requested"));
    let dir = tempfile::tempdir().unwrap();
    rgb(dir.path());
    let engine = Engine::new().unwrap();
    let (rep, sink) = reporter();
    let config = dir.path().join("in/sdc.toml");
    for section in ["[defaults]\n", PROJECT_PIN] {
        std::fs::write(&config, format!("{section}format_requested = \"bc3\"\n")).unwrap();
        let plan = engine
            .plan(
                request(dir.path(), Target::Cs, &[]),
                &rep,
                &CancelToken::default(),
            )
            .unwrap();
        assert_eq!(plan.jobs[0].profile.format_requested, None);
        assert!(sink.take().iter().any(|e| matches!(
            &e.kind,
            EventKind::Warning(w) if w.code == Code::CfgSkipped
                && w.message.contains("format_requested")
        )));
    }
    std::fs::remove_file(&config).unwrap();
    let preset = dir.path().join("mine.toml");
    std::fs::write(
        &preset,
        format!("{PRESET}[defaults]\nformat_requested = \"bc3\"\n"),
    )
    .unwrap();
    let mut req = request(dir.path(), Target::Cs, &[]);
    req.preset_files.push(preset);
    req.preset = Some("mine".into());
    let plan = engine.plan(req, &rep, &CancelToken::default()).unwrap();
    assert_eq!(plan.preset_id, "mine");
    assert_eq!(plan.jobs[0].profile.format_requested, None);
    assert!(sink.take().iter().any(|e| matches!(
        &e.kind,
        EventKind::Warning(w) if w.code == Code::CfgSkipped
            && w.message.contains("format_requested")
    )));
}

#[test]
fn manifest_round_trip_and_if_changed_use_the_resolved_storage() {
    use engine::manifest::{Manifest, ManifestRecord};
    let dir = tempfile::tempdir().unwrap();
    rgb(dir.path());
    let engine = Engine::new().unwrap();
    let (rep, _) = reporter();
    let mut req = request(
        dir.path(),
        Target::Cs,
        &["subtype=diffuse", "format=bc3", "alpha.policy=remove"],
    );
    let mut old = plan(&engine, req.clone(), &rep);
    // The writer must generate the old BC3 payload and its matching identity.
    let old_job = &mut old.jobs[0];
    old_job.profile.format = Format::Bc3;
    old_job.profile.format_requested = None;
    old_job.warnings.retain(|w| w.code != Code::FmtBc3AsBc1);
    assert_eq!(
        engine
            .run(old, &rep, &CancelToken::default())
            .unwrap()
            .converted,
        1
    );
    let path = req.output_root.join(KEY);
    let original = std::fs::read(&path).unwrap();
    assert_eq!(
        read_dds(&original).unwrap().format,
        DdsPixelFormat::Bc3 { srgb: false }
    );
    let manifest = Manifest::at(&req.output_root);
    let record = || {
        let raw = manifest.load().unwrap().remove(KEY).unwrap().raw;
        let rec: ManifestRecord = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(serde_json::to_value(&rec).unwrap(), raw);
        assert_eq!(rec.schema, 2);
        assert_eq!(
            rec.encode_version.as_deref(),
            Some(engine::manifest::encode_version(Subtype::Diffuse))
        );
        rec
    };
    let before = record();
    assert_eq!(
        before.profile_sha256,
        engine::manifest::profile_sha256(&before.profile).unwrap()
    );
    assert_eq!(before.profile.format, Format::Bc3);
    assert_eq!(before.profile.alpha.policy, AlphaPolicy::Remove);
    assert_eq!(before.profile.format_requested, None);

    req.on_existing = OnExisting::Skip;
    let p = plan(&engine, req.clone(), &rep);
    assert_eq!(
        engine
            .run(p, &rep, &CancelToken::default())
            .unwrap()
            .converted,
        0
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    req.on_existing = OnExisting::IfChanged;
    let p = plan(&engine, req.clone(), &rep);
    assert_eq!(
        engine
            .run(p, &rep, &CancelToken::default())
            .unwrap()
            .converted,
        1
    );
    assert_eq!(dds(dir.path()).format, DdsPixelFormat::Bc1 { srgb: false });
    let after = record();
    assert_eq!(after.profile.format, Format::Bc1);
    assert_eq!(after.profile.format_requested, Some(Format::Bc3));
    assert_ne!(after.profile_sha256, before.profile_sha256);
    assert_eq!(after.source_sha256, before.source_sha256);
    let p = plan(&engine, req, &rep);
    assert_eq!(
        engine
            .run(p, &rep, &CancelToken::default())
            .unwrap()
            .up_to_date,
        1
    );
}

#[test]
fn mesh_alpha_evidence_can_select_remove() {
    let dir = tempfile::tempdir().unwrap();
    rgba(dir.path(), |x| x as u8 * 4);
    let mut req = request(dir.path(), Target::Cs, &["subtype=diffuse", "format=bc3"]);
    let key = engine::shader::colour_mesh_key(
        "textures/test/rock.png",
        Path::new(KEY),
        Some(Subtype::Diffuse),
    )
    .unwrap();
    req.mesh_alpha.insert(
        key,
        vec![engine::shader::MeshAlpha {
            blend: false,
            test: false,
            threshold: 0,
        }],
    );
    let engine = Engine::new().unwrap();
    let (rep, _) = reporter();
    let p = plan(&engine, req, &rep);
    assert_eq!(p.jobs[0].profile.alpha.policy, AlphaPolicy::Remove);
    assert_eq!(p.jobs[0].provenance["alpha.policy"], Provenance::MeshAlpha);
    assert_storage(&p.jobs[0], true);
}

#[test]
fn normal_and_mixed_packed_inputs_can_discard_alpha_into_bc1() {
    for subtype in ["normal", "rmaos", "envmask"] {
        let dir = tempfile::tempdir().unwrap();
        rgba(dir.path(), |x| x as u8 * 4);
        let engine = Engine::new().unwrap();
        let (rep, _) = reporter();
        let p = plan(
            &engine,
            request(
                dir.path(),
                Target::Cs,
                &[
                    &format!("subtype={subtype}"),
                    "format=bc3",
                    "alpha.policy=remove",
                ],
            ),
            &rep,
        );
        assert_storage(&p.jobs[0], true);
        let output = p.jobs[0].output.clone();
        assert_eq!(
            engine
                .run(p, &rep, &CancelToken::default())
                .unwrap()
                .converted,
            1
        );
        let dds = read_dds(&std::fs::read(output).unwrap()).unwrap();
        assert_eq!(dds.format, DdsPixelFormat::Bc1 { srgb: false });
    }
}
