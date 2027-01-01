use engine::codes::{Code, Warning};
use engine::config::*;
use engine::events::*;
use engine::manifest::*;
use engine::policy::{JobStatus, ResolvedJob};
use engine::presets::PresetRegistry;
use engine::shader::{Shader, ShaderOrigin, ShaderPick};
use std::sync::Arc;

fn record(
    output: &str,
    source_sha256: &str,
    profile: Profile,
    preset: PresetRef,
) -> ManifestRecord {
    ManifestRecord {
        schema: MANIFEST_SCHEMA,
        ts: now_rfc3339(),
        engine_version: ENGINE_VERSION.into(),
        encode_version: Some(encode_version(profile.subtype).into()),
        engine_commit: engine_commit().into(),
        encoders: EncoderVersions::current(engine::encode::Bc7Route::Std),
        isa: dispatched_isa().into(),
        preset,
        profile_sha256: sha256_json(&profile).unwrap(),
        profile,
        provenance: Default::default(),
        source: "in/x_n.png".into(),
        source_sha256: source_sha256.into(),
        sources: vec![],
        output: output.into(),
        spelling: None,
        validation: Default::default(),
        bc1_model: Some(engine::manifest::BC1_ENCODE_ID.into()),
        rdo: None,
        shader: Some(ShaderPick {
            shader: Shader::Default.into(),
            provenance: ShaderOrigin::Fallback,
            wanted: Some(Shader::Pbr.into()),
        }),
        output_stamp: None,
        output_sha256: None,
        copied_from: None,
    }
}

fn cs_quality() -> (Profile, PresetRef) {
    let reg = PresetRegistry::builtin().unwrap();
    let profile = reg
        .profile("cs-quality", Target::Cs, Subtype::Normal)
        .unwrap();
    let preset = PresetRef::for_preset(&reg, "cs-quality", None).unwrap();
    (profile, preset)
}

#[test]
fn events_serialise_as_flat_json_lines_with_seq() {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "b1");
    rep.emit(
        None,
        None,
        EventKind::BatchStarted {
            target: Target::Cs.into(),
            target_name: None,
            preset: "cs-quality".into(),
            inputs: 2,
        },
    );
    rep.emit(
        Some("set"),
        Some(std::path::Path::new("a/x.png")),
        EventKind::Warning(Warning::new(Code::DimNpot, "npot")),
    );
    rep.emit(None, None, EventKind::FileStarted);
    let ev = sink.take();
    assert_eq!(ev.iter().map(|e| e.seq).collect::<Vec<_>>(), [0, 1, 2]);
    let line = serde_json::to_string(&ev[1]).unwrap();
    assert!(
        line.contains("\"kind\":\"warning\"")
            && line.contains("\"code\":\"DIM-NPOT\"")
            && line.contains("\"schema\":2"),
        "{line}"
    );
    assert!(line.contains("\"path\":\"a/x.png\""));
    let back: EngineEvent = serde_json::from_str(&line).unwrap();
    assert_eq!(back, ev[1]);

    let mut buf = Vec::new();
    {
        let jl = JsonLinesSink::new(&mut buf);
        jl.emit(&ev[0]);
        jl.emit(&ev[2]);
    }
    let text = String::from_utf8(buf).unwrap();
    assert_eq!(text.lines().count(), 2);
    assert!(text
        .lines()
        .nth(1)
        .unwrap()
        .contains("\"kind\":\"file_started\""));
}

#[test]
fn timestamps_are_rfc3339_utc() {
    let sink = Arc::new(VecSink::default());
    Reporter::new(sink.clone(), "b").emit(None, None, EventKind::FileStarted);
    let ts = sink.take().remove(0).ts;
    // 2026-10-09T12:34:56.789Z
    let b = ts.as_bytes();
    assert_eq!(ts.len(), 24, "{ts}");
    assert!(
        ts.ends_with('Z') && b[4] == b'-' && b[10] == b'T' && b[19] == b'.',
        "{ts}"
    );
    assert!(humantime::parse_rfc3339(&ts).is_ok(), "{ts}");
    assert!(humantime::parse_rfc3339(&now_rfc3339()).is_ok());
}

#[test]
fn paths_use_forward_slashes_and_every_kind_round_trips() {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let kinds = vec![
        EventKind::FileDiscovered {
            output: "a.dds".into(),
        },
        EventKind::SetResolved {
            members: vec!["a_d.png".into()],
            pbr: true,
            bake: false,
            shader: None,
            shader_name: None,
            warnings: vec![],
            recipes: vec![],
        },
        EventKind::FilePlanned {
            job: Box::new(ResolvedJob {
                input: "a_d.png".into(),
                output: "a_d.dds".into(),
                game_path: "textures/a_d.dds".into(),
                set_key: "a".into(),
                profile: cs_quality().0,
                provenance: Default::default(),
                suggestions: vec![],
                warnings: vec![],
                status: JobStatus::Ready,
                suffix_alias: None,
                source: None,
                pack: None,
                bake: None,
                derive: None,
                shader: None,
                cube: None,
                fill: None,
                named: None,
                entries: vec![],
                unknown_suffix: false,
                format_from_preset: false,
                target_replacement: None,
                flip_green_forced: false,
                bc1_alpha_before_storage: None,
                read_by_non_pbr: false,
                keeps_blue: false,
                hdr_source: false,
                opaque_alpha: false,
                data_alpha: false,
                offer: Default::default(),
            }),
        },
        EventKind::Progress {
            stage: Stage::Compress,
            done: 1,
            total: 4,
        },
        EventKind::FileDone {
            output: "a.dds".into(),
            validation: Default::default(),
            copied_from: Some("b.dds".into()),
        },
        EventKind::FileSkipped {
            kind: SkipKind::Duplicate,
            code: Some(Code::DimNpot),
            reason: "r".into(),
            check_passed: None,
            not_written: None,
        },
        EventKind::FileFailed {
            stage: Stage::Write,
            error: "e".into(),
        },
        EventKind::BatchDone {
            dry_run: false,
            ready: None,
            converted: 1,
            copied: 1,
            up_to_date: 2,
            skipped: 3,
            skipped_intentional: 1,
            failed: 4,
            validation_failed: 5,
            checked: 2,
            checked_failed: 1,
            cancelled: vec!["z".into()],
            not_written: vec![NotWrittenEvent {
                path: "b.dds".into(),
                reason: "changed since Tessalith wrote it".into(),
            }],
        },
    ];
    for k in kinds {
        rep.emit(None, Some(std::path::Path::new("a\\b\\c.png")), k);
    }
    for e in sink.take() {
        assert_eq!(e.path.as_deref(), Some("a/b/c.png"));
        let line = serde_json::to_string(&e).unwrap();
        assert_eq!(
            serde_json::from_str::<EngineEvent>(&line).unwrap(),
            e,
            "{line}"
        );
    }
    let _ = schemars::schema_for!(EngineEvent);
}

#[test]
fn parallel_emits_keep_seq_in_delivery_order() {
    let sink = Arc::new(VecSink::default());
    let rep = Arc::new(Reporter::new(sink.clone(), "b"));
    std::thread::scope(|s| {
        for _ in 0..8 {
            let rep = rep.clone();
            s.spawn(move || {
                for _ in 0..100 {
                    rep.emit(None, None, EventKind::FileStarted);
                }
            });
        }
    });
    let seqs: Vec<u64> = sink.take().iter().map(|e| e.seq).collect();
    assert_eq!(seqs, (0..800).collect::<Vec<_>>());
}

#[test]
fn manifest_appends_and_last_record_wins() {
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    let (profile, preset) = cs_quality();
    let mut r = record("x_n.dds", "aa", profile, preset);
    m.append(&r).unwrap();
    r.source_sha256 = "bb".into();
    m.append(&r).unwrap();
    let mut bytes = std::fs::read(m.path()).unwrap();
    bytes.extend_from_slice(b"not json\n");
    std::fs::write(m.path(), bytes).unwrap();
    let all = m.load().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all["x_n.dds"].source_sha256, "bb");
    assert!(m.path().ends_with("_sdc/manifest.jsonl"));
    assert!(["sse2", "avx2", "avx512"].contains(&dispatched_isa()));
}

#[test]
fn load_of_a_missing_manifest_is_empty() {
    let d = tempfile::tempdir().unwrap();
    assert!(Manifest::at(d.path()).load().unwrap().is_empty());
}

#[test]
fn invalid_utf8_and_torn_lines_do_not_lose_later_records() {
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    let (profile, preset) = cs_quality();
    m.append(&record("a.dds", "1", profile.clone(), preset.clone()))
        .unwrap();
    // A crashed writer left raw non-UTF-8 bytes and a torn line without a final newline.
    let mut bytes = std::fs::read(m.path()).unwrap();
    bytes.extend_from_slice(b"\xff\xfe\n{\"schema\":1,\"ts\":");
    std::fs::write(m.path(), bytes).unwrap();
    m.append(&record("b.dds", "2", profile, preset)).unwrap();
    let all = m.load().unwrap();
    assert_eq!(
        all.keys().map(String::as_str).collect::<Vec<_>>(),
        ["a.dds", "b.dds"]
    );
}

#[test]
fn concurrent_appends_write_one_whole_line_each() {
    let d = tempfile::tempdir().unwrap();
    let m = Arc::new(Manifest::at(d.path()));
    let (profile, preset) = cs_quality();
    const THREADS: usize = 8;
    const EACH: usize = 40;
    std::thread::scope(|s| {
        for t in 0..THREADS {
            let (m, profile, preset) = (m.clone(), profile.clone(), preset.clone());
            s.spawn(move || {
                for i in 0..EACH {
                    let r = record(
                        &format!("t{t}_{i}.dds"),
                        "s",
                        profile.clone(),
                        preset.clone(),
                    );
                    m.append(&r).unwrap();
                }
            });
        }
    });
    let text = std::fs::read_to_string(m.path()).unwrap();
    assert_eq!(text.lines().count(), THREADS * EACH);
    for l in text.lines() {
        serde_json::from_str::<ManifestRecord>(l).expect(l);
    }
    assert_eq!(m.load().unwrap().len(), THREADS * EACH);

    // Two Manifest values on one root share the process-wide lock.
    let m2 = Arc::new(Manifest::at(d.path()));
    std::thread::scope(|s| {
        for (k, mm) in [m.clone(), m2].into_iter().enumerate() {
            let (profile, preset) = (profile.clone(), preset.clone());
            s.spawn(move || {
                for i in 0..EACH {
                    let r = record(
                        &format!("u{k}_{i}.dds"),
                        "s",
                        profile.clone(),
                        preset.clone(),
                    );
                    mm.append(&r).unwrap();
                }
            });
        }
    });
    assert_eq!(m.load().unwrap().len(), THREADS * EACH + 2 * EACH);
}

/// The `encoders` object an ordinary BC7 conversion writes, typed here as literals (Note NL4: bare names; the
/// `bc7e_fixes` route `std`).
fn frozen_encoders() -> serde_json::Value {
    serde_json::json!({
        "bc7enc_rdo": "b943862",
        "ispctc": "79ddbc9",
        "ispc": "1.32.0",
        "bc7e_patch": "0001-exact-opaque-alpha",
        "rgbcx_patch": "bc4-round-to-nearest+bc4-search+bc1-dual+bc4-guard-cut+bc1-alpha+bc1-perceptual",
        "bc7e_fixes": "bc7e-r1-std",
    })
}

/// The `encoders` object of the one record a CS conversion of `img`, saved as `textures/<name>` with the per-file
/// `fields`, wrote, and the format it was written in.
fn written_encoders(
    name: &str,
    img: image::DynamicImage,
    fields: &[&str],
) -> (serde_json::Value, Format) {
    let d = tempfile::tempdir().unwrap();
    let textures = d.path().join("textures");
    std::fs::create_dir_all(&textures).unwrap();
    img.save(textures.join(name)).unwrap();
    let mut req = engine::api::BatchRequest::new(vec![textures], d.path().join("out"), Target::Cs);
    req.accept = engine::policy::AcceptSuggestions::High;
    req.overrides = fields
        .iter()
        .map(|f| engine::overrides::parse_set(&format!("file:**/{name}.{f}")).unwrap())
        .collect();
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let engine = engine::api::Engine::new().unwrap();
    let cancel = engine::api::CancelToken::default();
    let plan = engine.plan(req, &rep, &cancel).unwrap();
    assert_eq!(plan.jobs.len(), 1, "{name}: {:#?}", sink.take());
    let format = plan.jobs[0].profile.format;
    let summary = engine.run(plan, &rep, &cancel).unwrap();
    assert_eq!(summary.converted, 1, "{name}: {:#?}", sink.take());

    let text = std::fs::read_to_string(d.path().join("out/textures/_sdc/manifest.jsonl")).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 1, "{text}");
    let written: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    (written["encoders"].clone(), format)
}

fn rgb64() -> image::DynamicImage {
    image::DynamicImage::ImageRgb8(image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgb([x as u8 * 4, y as u8 * 4, 90])
    }))
}

/// A complex grass texture: colour with a cutout over a normal half with specular 12 (as `encode_versions`' fixture).
fn grass64() -> image::DynamicImage {
    image::DynamicImage::ImageRgba8(image::ImageBuffer::from_fn(64, 128, |x, y| {
        if y < 64 {
            let a = if (x * 7 + y * 13) % 10 < 3 { 255 } else { 0 };
            image::Rgba([64, 128, 38, a])
        } else {
            let t = (x as f32 / 64.0 - 0.5) * 0.8;
            let c = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u8;
            image::Rgba([c(t.sin()), 128, c(t.cos()), 12])
        }
    }))
}

fn rgba64() -> image::DynamicImage {
    image::DynamicImage::ImageRgba8(image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgba([x as u8 * 4, y as u8 * 4, 90, (x * 2 + y * 2) as u8])
    }))
}

/// Tests go through what gets written: the `encoders` object read back from the `manifest.jsonl` a conversion wrote
/// holds every tag, so dropping one when the pipeline builds its record fails here.
#[test]
fn the_written_manifest_carries_the_encoder_names() {
    let (written, format) = written_encoders("iron.png", rgb64(), &["subtype=diffuse"]);
    assert_eq!(format, Format::Bc7);
    assert_eq!(written, frozen_encoders());
}

/// Note NL4: an admitted A1 route writes `bc7e-r1-nm`; each `pdm` sub-type (A1-C14) as BC7 writes `bc7e-r1-pdm`, and
/// a data map at Max whose alpha is opaque or holds data `bc7e-r2-pdm` (Notes PC4, PC6); a BC7 complex grass (data in alpha, not a member) and a BC1 `rmaos` write `bc7e-r1-std`.
#[test]
fn the_written_bc7e_fixes_name_follows_the_route() {
    let fixes = |name: &str, img, fields: &[&str], want_format: Format| {
        let (written, format) = written_encoders(name, img, fields);
        assert_eq!(format, want_format, "{name}");
        let mut rest = written.clone();
        rest["bc7e_fixes"] = frozen_encoders()["bc7e_fixes"].clone();
        assert_eq!(rest, frozen_encoders(), "{name}: the other tags");
        written["bc7e_fixes"].as_str().unwrap().to_owned()
    };
    assert_eq!(
        fixes(
            "rock_n.png",
            rgb64(),
            &["subtype=pbr_normal", "format=bc7"],
            Format::Bc7
        ),
        "bc7e-r1-nm"
    );
    assert_eq!(
        fixes(
            "rock_rmaos.png",
            rgba64(),
            &["subtype=rmaos", "format=bc7", "alpha.policy=data"],
            Format::Bc7
        ),
        "bc7e-r1-pdm"
    );
    assert_eq!(
        fixes(
            "skin_rfaos.png",
            rgba64(),
            &["subtype=skin_rfaos", "format=bc7", "alpha.policy=data"],
            Format::Bc7
        ),
        "bc7e-r1-pdm"
    );
    assert_eq!(
        fixes(
            "plate_m.png",
            rgba64(),
            &["subtype=complex_material", "format=bc7"],
            Format::Bc7
        ),
        "bc7e-r1-pdm"
    );
    assert_eq!(
        fixes(
            "data.png",
            rgb64(),
            &["subtype=generic_data", "encoder.effort=max"],
            Format::Bc7
        ),
        "bc7e-r2-pdm"
    );
    for (name, subtype) in [
        ("data_alpha.png", "subtype=generic_data"),
        ("skin_rfaos_max.png", "subtype=skin_rfaos"),
    ] {
        assert_eq!(
            fixes(
                name,
                rgba64(),
                &[
                    subtype,
                    "alpha.policy=data",
                    "encoder.effort=max",
                    "format=bc7"
                ],
                Format::Bc7
            ),
            "bc7e-r2-pdm",
            "{name}"
        );
    }
    assert_eq!(
        fixes(
            "grass.png",
            grass64(),
            &["subtype=complex_grass", "format=bc7"],
            Format::Bc7
        ),
        "bc7e-r1-std"
    );
    assert_eq!(
        fixes(
            "iron_rmaos.png",
            rgba64(),
            &["subtype=rmaos", "format=bc1", "alpha.policy=remove"],
            Format::Bc1
        ),
        "bc7e-r1-std"
    );
}

#[test]
fn encoder_versions_come_from_the_encoders_crate() {
    let v = encoders_sys::versions();
    let e = EncoderVersions::current(engine::encode::Bc7Route::Std);
    assert_eq!(
        (e.bc7enc_rdo.as_str(), e.ispctc.as_str(), e.ispc.as_str()),
        (v.bc7enc_rdo, v.ispctc, v.ispc)
    );
    // Note NL4: bare names, compared by name. A 3.3 record's `<name>@sha256:<digest>` still matches by name.
    assert_eq!(v.bc7e_patch, Some("0001-exact-opaque-alpha"));
    assert_eq!(
        v.bc7e_fixes,
        ["bc7e-r1-nm", "bc7e-r1-pdm", "bc7e-r1-std", "bc7e-r2-pdm"]
    );
    // Note NN5: each Max BC6H route's full name; the writer, not `current`, puts them on a record.
    assert_eq!(
        (v.bc6h_max_ir, v.bc6h_max_hdr),
        (Some("fork-bc6h-r1-ir"), Some("fork-bc6h-r1-hdr"))
    );
    assert_eq!(serde_json::to_value(&e).unwrap(), frozen_encoders());
    for (route, name) in [
        (engine::encode::Bc7Route::Nm, "bc7e-r1-nm"),
        (engine::encode::Bc7Route::Pdm, "bc7e-r1-pdm"),
        (engine::encode::Bc7Route::Std, "bc7e-r1-std"),
        (engine::encode::Bc7Route::PdmSigned, "bc7e-r2-pdm"),
    ] {
        assert_eq!(
            EncoderVersions::current(route).bc7e_fixes.as_deref(),
            Some(name)
        );
    }
    // A manifest from before the rgbcx BC4 round-to-nearest patch must not match, so its BC3/BC4/BC5 re-encode.
    assert_eq!(
        v.rgbcx_patch,
        Some("bc4-round-to-nearest+bc4-search+bc1-dual+bc4-guard-cut+bc1-alpha+bc1-perceptual")
    );
    assert_eq!(e.rgbcx_patch.as_deref(), v.rgbcx_patch);
}

#[test]
fn engine_identity_is_filled() {
    assert!(!ENGINE_VERSION.is_empty());
    let c = engine_commit();
    let hash = c.strip_suffix("-dirty").unwrap_or(c);
    assert!(
        c == "unknown" || (hash.len() == 12 && hash.chars().all(|ch| ch.is_ascii_hexdigit())),
        "{c}"
    );
}

#[test]
fn preset_ref_names_the_resolving_preset_and_alias_chain() {
    let mut reg = PresetRegistry::builtin().unwrap();
    reg.add_toml(
        r#"
schema_version = 1
id = "ultra"
version = "2.1.0"
base = "cs-quality"
target = "cs"

[suffix_aliases]
rmaosultrahigh = "rmaos"
"#,
    )
    .unwrap();
    let plain = PresetRef::for_preset(&reg, "cs-quality", None).unwrap();
    assert_eq!(plain.id, "cs-quality");
    assert!(plain.alias_chain.is_empty());
    assert_eq!(plain.sha256, reg.sha256("cs-quality").unwrap());

    let chain = reg.alias_chain("ultra", Target::Cs).unwrap();
    let r = PresetRef::for_preset(&reg, "ultra", Some(&chain)).unwrap();
    assert_eq!((r.id.as_str(), r.version.as_str()), ("ultra", "2.1.0"));
    assert_eq!(r.sha256, reg.sha256("ultra").unwrap());
    assert_eq!(r.alias_chain.last().map(String::as_str), Some("ultra"));
    assert_eq!(
        r.alias_chain,
        chain.iter().map(|p| p.id.clone()).collect::<Vec<_>>()
    );

    // Records written without the field still load, and an empty chain is not written.
    let mut v = serde_json::to_value(&plain).unwrap();
    assert!(v.get("alias_chain").is_none());
    v.as_object_mut().unwrap().remove("alias_chain");
    assert_eq!(serde_json::from_value::<PresetRef>(v).unwrap(), plain);
    assert!(PresetRef::for_preset(&reg, "nope", None).is_none());
}

#[test]
fn sha256_helpers() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("f");
    std::fs::write(&p, b"abc").unwrap();
    assert_eq!(
        sha256_file(&p).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_json(&serde_json::json!({"a": 1})).unwrap(),
        sha256_json(&serde_json::json!({"a": 1})).unwrap()
    );
    // A value that cannot be serialised is an error, not the hash of empty input.
    let mut bad = std::collections::HashMap::new();
    bad.insert((1, 2), 3);
    assert!(sha256_json(&bad).is_err());
    assert!(sha256_file(&d.path().join("missing")).is_err());
}

#[test]
fn output_key_is_root_relative_slashed_and_case_folded() {
    use std::path::Path;
    let k = |root: &str, out: &str| output_key(Path::new(root), Path::new(out));
    assert_eq!(k("out", "out/Armor/Iron_n.dds"), "armor/iron_n.dds");
    assert_eq!(k("out", "out\\Armor\\Iron_N.DDS"), "armor/iron_n.dds");
    assert_eq!(k(".\\out\\", "out/Armor/Iron_n.dds"), "armor/iron_n.dds");
    assert_eq!(k("out", ".\\out\\Armor\\Iron_n.dds"), "armor/iron_n.dds");
    assert_eq!(k("out/", "./out/./Armor//Iron_n.dds"), "armor/iron_n.dds");
    assert_eq!(k("C:\\Mods\\Out", "c:/mods/out/Tex/A.dds"), "tex/a.dds");
    // Unicode, not just ASCII, case folding.
    assert_eq!(
        k("out", "out/\u{c4}rmel/\u{d6}l.dds"),
        "\u{e4}rmel/\u{f6}l.dds"
    );
    // A sibling directory that merely shares the root's prefix is not under the root.
    assert_eq!(k("out", "outer/a.dds"), "outer/a.dds");
    // Already a key: unchanged.
    assert_eq!(k("out", "armor/iron_n.dds"), "armor/iron_n.dds");
}

#[test]
fn exact_manifest_case_variants_load_as_two_entries() {
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    let (profile, preset) = cs_quality();
    let exact = |output, sha| {
        let mut line =
            serde_json::to_value(record(output, sha, profile.clone(), preset.clone())).unwrap();
        line["spelling"] = serde_json::json!("exact");
        line
    };
    let old = exact("./Tex\\New.dds", "old");
    let other = exact("tex/new.dds", "other");
    let latest = exact("Tex//New.dds", "latest");
    std::fs::create_dir_all(m.path().parent().unwrap()).unwrap();
    std::fs::write(m.path(), format!("{old}\n{other}\n{latest}\n")).unwrap();

    let all = m.load().unwrap();
    assert_eq!(all.len(), 2, "keys: {:?}", all.keys());
    assert_eq!(all["Tex/New.dds"].source_sha256, "latest");
    assert_eq!(all["tex/new.dds"].source_sha256, "other");
}

#[test]
fn legacy_manifest_case_variants_load_as_one_entry() {
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    let (profile, preset) = cs_quality();
    m.append(&record(
        "Tex/New.dds",
        "old",
        profile.clone(),
        preset.clone(),
    ))
    .unwrap();
    m.append(&record("tex/new.dds", "new", profile, preset))
        .unwrap();
    let all = m.load().unwrap();
    assert_eq!(all.len(), 1, "keys: {:?}", all.keys());
    let latest = all.values().next().unwrap();
    assert_eq!(latest.source_sha256, "new");
    assert_eq!(latest.output, "tex/new.dds");
    assert!(latest.raw.get("spelling").is_none());
}

#[test]
fn records_survive_profile_and_summary_evolution() {
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    let (profile, preset) = cs_quality();
    let r = record("x_n.dds", "aa", profile, preset);
    let mut v = serde_json::to_value(&r).unwrap();
    // A later release added a Profile field (Profile is deny_unknown_fields) and a ValidationSummary field was
    // removed; old and new records must still load.
    v["profile"]["field_from_the_future"] = serde_json::json!(true);
    let summary = v["validation"].as_object_mut().unwrap();
    let dropped = summary.keys().next().cloned().expect("summary has fields");
    summary.remove(&dropped);
    assert!(serde_json::from_value::<ManifestRecord>(v.clone()).is_err());
    std::fs::create_dir_all(m.path().parent().unwrap()).unwrap();
    std::fs::write(m.path(), format!("{v}\n")).unwrap();
    let all = m.load().unwrap();
    let e = &all["x_n.dds"];
    assert_eq!(e.schema, MANIFEST_SCHEMA);
    assert!(!e.is_newer_schema());
    assert_eq!(e.source_sha256, "aa");
    assert_eq!(e.profile_sha256, r.profile_sha256);
    assert_eq!(e.engine_version, ENGINE_VERSION);
    assert_eq!(e.encoders.as_ref(), Some(&r.encoders));
    assert_eq!(e.preset.as_ref(), Some(&r.preset));
    assert_eq!(e.raw, v);
}

#[test]
fn newer_schema_records_are_kept_and_flagged() {
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    let line = serde_json::json!({
        "schema": MANIFEST_SCHEMA + 1,
        "output": "./Tex\\New.dds",
        "profile": {"a": "shape nobody here understands"},
        "something_new": [1, 2, 3],
    });
    std::fs::create_dir_all(m.path().parent().unwrap()).unwrap();
    std::fs::write(m.path(), format!("{line}\n{{\"unrelated\":1}}\n")).unwrap();
    let all = m.load().unwrap();
    assert_eq!(all.len(), 1);
    let e = &all["tex/new.dds"];
    assert_eq!(e.output, "Tex/New.dds");
    assert_eq!(e.raw["output"], "./Tex\\New.dds");
    assert!(e.is_newer_schema());
    assert_eq!(e.raw["something_new"], serde_json::json!([1, 2, 3]));
}

#[test]
fn multi_source_records_round_trip_and_single_source_omits_the_list() {
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    let (profile, preset) = cs_quality();
    let mut r = record("x_rmaos.dds", "aa", profile, preset);
    let line = serde_json::to_value(&r).unwrap();
    assert!(line.get("sources").is_none());
    r.sources = vec![
        SourceRef {
            path: "in/x_r.png".into(),
            sha256: "11".into(),
            role: Some(RawMap::Roughness),
            invert: true,
            bake: None,
            derive: None,
            derive_role: None,
            cube_face: None,
            fill: None,
        },
        SourceRef {
            path: "in/x_m.png".into(),
            sha256: "22".into(),
            role: None,
            invert: false,
            bake: None,
            derive: None,
            derive_role: None,
            cube_face: None,
            fill: None,
        },
    ];
    m.append(&r).unwrap();
    assert_eq!(m.load().unwrap()["x_rmaos.dds"].sources, r.sources);
    let text = std::fs::read_to_string(m.path()).unwrap();
    assert_eq!(
        serde_json::from_str::<ManifestRecord>(text.trim()).unwrap(),
        r
    );
}

#[test]
fn unit_and_newtype_events_have_an_exact_json_layout() {
    let ev = |kind| EngineEvent {
        schema: EVENT_SCHEMA,
        seq: 7,
        ts: "2026-10-09T12:34:56.789Z".into(),
        batch: "b1".into(),
        set: None,
        path: None,
        job: None,
        kind,
    };
    assert_eq!(
        serde_json::to_string(&ev(EventKind::FileStarted)).unwrap(),
        r#"{"schema":2,"seq":7,"ts":"2026-10-09T12:34:56.789Z","batch":"b1","kind":"file_started"}"#
    );
    let mut w = ev(EventKind::Warning(Warning::new(Code::DimNpot, "npot")));
    w.set = Some("s".into());
    w.path = Some("a/x.png".into());
    let sev = serde_json::to_string(&Warning::new(Code::DimNpot, "").severity).unwrap();
    assert_eq!(
        serde_json::to_string(&w).unwrap(),
        format!(
            r#"{{"schema":2,"seq":7,"ts":"2026-10-09T12:34:56.789Z","batch":"b1","set":"s","path":"a/x.png","kind":"warning","code":"DIM-NPOT","severity":{sev},"message":"npot","data":null}}"#
        )
    );
}

#[test]
fn batch_ids_are_unique_within_a_process() {
    let ids: std::collections::HashSet<String> = (0..1000).map(|_| new_batch_id()).collect();
    assert_eq!(ids.len(), 1000);
}

#[test]
fn a_check_in_place_round_trips_its_verdict_separately_from_the_reason() {
    for passed in [true, false] {
        let json = serde_json::json!({
            "kind":"file_skipped", "skip":"up_to_date", "code":null,
            "reason":"up to date", "check_passed":passed
        });
        let event: EventKind = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(event).unwrap(), json);
    }
}

#[test]
fn a_job_key_and_a_skip_kind_have_an_exact_json_layout() {
    let ev = EngineEvent {
        schema: EVENT_SCHEMA,
        seq: 1,
        ts: "2026-10-09T12:34:56.789Z".into(),
        batch: "b1".into(),
        set: None,
        path: Some("in/a_ao.png".into()),
        job: Some("a_rmaos.dds".into()),
        kind: EventKind::FileSkipped {
            kind: SkipKind::PackedSource,
            code: None,
            reason: "packed into a_rmaos.dds".into(),
            check_passed: None,
            not_written: None,
        },
    };
    let text = serde_json::to_string(&ev).unwrap();
    assert_eq!(
        text,
        r#"{"schema":2,"seq":1,"ts":"2026-10-09T12:34:56.789Z","batch":"b1","path":"in/a_ao.png","job_key":"a_rmaos.dds","kind":"file_skipped","skip":"packed_source","code":null,"reason":"packed into a_rmaos.dds"}"#
    );
    assert_eq!(serde_json::from_str::<EngineEvent>(&text).unwrap(), ev);
}

#[test]
fn the_shader_pick_round_trips_through_the_manifest_json() {
    let (profile, preset) = cs_quality();
    let r = record("x.dds", "ab", profile, preset);
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["shader"]["wanted"], "pbr");
    assert_eq!(serde_json::from_value::<ManifestRecord>(v).unwrap(), r);
    let none = ManifestRecord { shader: None, ..r };
    assert!(serde_json::to_value(&none).unwrap().get("shader").is_none());
}

/// Note FM9: a manifest record is read as it is (a 1.x schema stays 1, no upgrade step); a newer one is kept raw, a
/// line without a schema is not a record.
#[test]
fn manifest_records_load_as_they_are() {
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    std::fs::create_dir_all(m.path().parent().unwrap()).unwrap();
    std::fs::write(
        m.path(),
        "{\"schema\":1,\"output\":\"a.dds\"}\n{\"schema\":9,\"output\":\"b.dds\",\"x\":1}\n{\"output\":\"c.dds\"}\n",
    )
    .unwrap();
    let e = m.load().unwrap();
    assert_eq!(e["a.dds"].schema, 1);
    assert!(!e["a.dds"].is_newer_schema());
    assert!(e["b.dds"].is_newer_schema());
    assert_eq!(e["b.dds"].raw["x"], 1);
    assert!(!e.contains_key("c.dds"));
}

/// A manifest of at least `min_bytes` alternating two keys (`a.dds` with source "1", `b.dds` with "2").
fn stale_manifest(m: &Manifest, min_bytes: u64) {
    let (profile, preset) = cs_quality();
    let mut pair = vec![];
    for (out, sha) in [("a.dds", "1"), ("b.dds", "2")] {
        pair.extend(
            serde_json::to_vec(&record(out, sha, profile.clone(), preset.clone())).unwrap(),
        );
        pair.push(b'\n');
    }
    let n = min_bytes as usize / pair.len() + 1;
    std::fs::create_dir_all(m.path().parent().unwrap()).unwrap();
    std::fs::write(m.path(), pair.repeat(n)).unwrap();
}

/// Audit EC-5 (Note BJ): a manifest over 32 MB with more than 3 lines per entry is rewritten on load to one line per
/// entry, and loads the same records afterwards.
#[test]
fn a_big_stale_manifest_is_compacted_on_load() {
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    stale_manifest(&m, COMPACT_MIN_BYTES);
    let first = m.load().unwrap();
    assert_eq!(first.len(), 2);
    let text = std::fs::read_to_string(m.path()).unwrap();
    assert_eq!(text.lines().count(), 2, "compacted to one line per entry");
    assert_eq!(m.load().unwrap(), first);
}

/// A small manifest, however stale, is left as it is.
#[test]
fn a_small_stale_manifest_is_not_rewritten() {
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    stale_manifest(&m, 1 << 20);
    let before = std::fs::read(m.path()).unwrap();
    assert_eq!(m.load().unwrap().len(), 2);
    assert_eq!(std::fs::read(m.path()).unwrap(), before);
}

/// Compaction holds the append lock: a record appended while a big manifest is being loaded is never lost.
#[test]
fn an_append_during_compaction_is_kept() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    stale_manifest(&m, COMPACT_MIN_BYTES);
    let done = AtomicBool::new(false);
    let mut appended = 0;
    let (profile, preset) = cs_quality();
    std::thread::scope(|s| {
        let writer = s.spawn(|| {
            let w = Manifest::at(d.path());
            // Appends until the load has returned, so some land between its read and its rewrite.
            let mut n = 0;
            while n < 20 || !done.load(Ordering::Relaxed) {
                let r = record(&format!("c{n}.dds"), "3", profile.clone(), preset.clone());
                w.append(&r).unwrap();
                n += 1;
            }
            n
        });
        m.load().unwrap();
        done.store(true, Ordering::Relaxed);
        appended = writer.join().unwrap();
    });
    let all = m.load().unwrap();
    assert_eq!(all.len(), 2 + appended);
    assert_eq!(all["b.dds"].source_sha256, "2");
}

mod also_support;

#[test]
fn records_carry_the_encode_version_of_their_subtype() {
    use also_support::*;
    let (_d, m, loc) = project(cup);
    let sp = spec(&loc, &[engine::presets::AlsoTarget::Vanilla]);
    also(request(&m, &loc), &sp).0.unwrap();
    let e = record(&loc.join("Mod PBR"), "textures/clutter/cup.dds");
    let rec: ManifestRecord = serde_json::from_value(e.raw.clone()).unwrap();
    let want = encode_version(rec.profile.subtype);
    assert_eq!(e.encode_version.as_deref(), Some(want));
    assert!(e.raw["encode_version"].is_string());
}

#[test]
fn a_record_without_encode_version_loads_with_none() {
    let d = tempfile::tempdir().unwrap();
    let m = Manifest::at(d.path());
    let (profile, preset) = cs_quality();
    let r = record("x_n.dds", "aa", profile, preset);
    let line = |v: Option<serde_json::Value>| {
        let mut j = serde_json::to_value(&r).unwrap();
        let o = j.as_object_mut().unwrap();
        match v {
            Some(v) => o.insert("encode_version".into(), v),
            None => o.remove("encode_version"),
        };
        j
    };
    std::fs::create_dir_all(m.path().parent().unwrap()).unwrap();
    for (v, want) in [
        (None, None),
        (Some(serde_json::json!(7)), None),
        (Some(serde_json::json!("")), Some("")),
    ] {
        std::fs::write(m.path(), format!("{}\n", line(v))).unwrap();
        let all = m.load().unwrap();
        assert_eq!(all["x_n.dds"].encode_version.as_deref(), want);
    }
}

/// Note DY: a filled output records its helper with the fill identity; an output without a fill has no `fill` key.
#[test]
fn fill_source_is_recorded() {
    use image::{ImageBuffer, Luma, Rgb};
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    ImageBuffer::from_fn(32, 32, |x, y| Rgb([(x * 8) as u8, (y * 8) as u8, 90]))
        .save(dir.join("x.png"))
        .unwrap();
    let grey = |name: &str| {
        ImageBuffer::from_fn(32, 32, |x, _| Luma([(x * 8) as u8]))
            .save(dir.join(name))
            .unwrap()
    };
    grey("x_opacity.png");
    grey("x_roughness.png");
    let mut r =
        engine::api::BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
    r.recursive = true;
    r.accept = engine::policy::AcceptSuggestions::High;
    r.overrides = ["file:**/x.png.subtype=diffuse", "alpha.policy=blend"]
        .iter()
        .map(|s| engine::overrides::parse_set(s).unwrap())
        .collect();
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "fill-record");
    let e = engine::api::Engine::new().unwrap();
    let cancel = engine::api::CancelToken::default();
    let s = e
        .run(e.plan(r, &rep, &cancel).unwrap(), &rep, &cancel)
        .unwrap();
    assert_eq!(s.converted, 2, "{s:?} {:#?}", sink.take());
    let m = Manifest::at(&d.path().join("out")).load().unwrap();
    let rec = |name: &str| {
        m.values()
            .find(|e| e.raw["output"].as_str().is_some_and(|o| o.ends_with(name)))
            .unwrap_or_else(|| panic!("no record of {name}"))
    };
    let x = rec("x.dds");
    let fill: Vec<_> = x.sources.iter().filter(|s| s.fill.is_some()).collect();
    assert_eq!(fill.len(), 1, "{:?}", x.sources);
    assert!(fill[0].path.ends_with("x_opacity.png"), "{}", fill[0].path);
    assert_eq!(fill[0].fill.as_deref(), Some("a:r"));
    let rmaos = rec("x_rmaos.dds");
    assert!(!rmaos.sources.is_empty());
    // Note FM12: every packed source names the channels it feeds.
    assert!(
        rmaos.raw["sources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["fill"].as_str().is_some_and(|f| f.starts_with("ch:"))),
        "{}",
        rmaos.raw["sources"]
    );
}

/// One CS conversion of three BC6H sources at `effort` (Note NN, plan D9): `ir.png` (16-bit colour in range: every mip
/// MaxValue at Max), `sky.tif` (an HDR sky: every mip MaxPeak) and `mixed.tif` (float colour whose one bright texel
/// takes mip 0 out of range: MaxPeak there, MaxValue below).
struct Bc6hRun {
    _dir: tempfile::TempDir,
    /// The conversion's request, under `if-changed`.
    req: engine::api::BatchRequest,
    /// By file stem: the job and the record its conversion wrote, read back through `Manifest::read`.
    jobs: std::collections::BTreeMap<String, (ResolvedJob, serde_json::Value)>,
}

fn bc6h_run(effort: &str) -> Bc6hRun {
    use image::{DynamicImage, ImageBuffer, Rgb};
    let noise = |x: u32, y: u32| {
        (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)).wrapping_mul(2_654_435_761) >> 21
    };
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/m");
    std::fs::create_dir_all(&dir).unwrap();
    DynamicImage::ImageRgb16(ImageBuffer::from_fn(16, 16, |x, y| {
        Rgb([
            (3000 + x * 3000 + noise(x, y)) as u16,
            (3000 + y * 3000 + noise(y, x)) as u16,
            (20000 + noise(x + 7, y)) as u16,
        ])
    }))
    .save(dir.join("ir.png"))
    .unwrap();
    DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, y| {
        let low = (1 + noise(x + 68, y + 124) % 31) as f32 / 128.0;
        let spike = if (x + 2 * y + 4).is_multiple_of(13) {
            12.0
        } else {
            0.0
        };
        Rgb([low + spike, low * 0.7 + spike, low * 0.4 + spike])
    }))
    .save(dir.join("sky.tif"))
    .unwrap();
    // Linear 2.0 stores above 1.0 sRGB-encoded; every 2x2 average holding it is below 1.0.
    DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, y| {
        let v = 0.05 + (x + y) as f32 / 200.0;
        if (x, y) == (5, 6) {
            Rgb([2.0, 1.8, 1.6])
        } else {
            Rgb([v, v * 0.8, v * 0.6])
        }
    }))
    .save(dir.join("mixed.tif"))
    .unwrap();
    let mut req =
        engine::api::BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
    req.recursive = true;
    req.accept = engine::policy::AcceptSuggestions::High;
    req.on_existing = engine::api::OnExisting::IfChanged;
    let effort = format!("encoder.effort={effort}");
    req.overrides = [
        "file:**/ir.png.subtype=diffuse",
        "file:**/ir.png.format=bc6h_uf16",
        "file:**/ir.png.color.tag=n/a",
        "file:**/mixed.tif.subtype=diffuse",
        "file:**/mixed.tif.format=bc6h_uf16",
        "file:**/mixed.tif.color.tag=n/a",
        "file:**/sky.tif.subtype=hdr_sky",
        &effort,
    ]
    .iter()
    .map(|s| engine::overrides::parse_set(s).unwrap())
    .collect();
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "bc6h-max-record");
    let e = engine::api::Engine::new().unwrap();
    let cancel = engine::api::CancelToken::default();
    let plan = e.plan(req.clone(), &rep, &cancel).unwrap();
    let jobs = plan.jobs.clone();
    assert_eq!(jobs.len(), 3, "{:#?}", sink.take());
    let s = e.run(plan, &rep, &cancel).unwrap();
    assert_eq!(s.converted, 3, "{s:?} {:#?}", sink.take());
    let out = d.path().join("out");
    let records = Manifest::at(&out).read().unwrap();
    let jobs = jobs
        .into_iter()
        .map(|job| {
            assert_eq!(
                job.profile.format,
                Format::Bc6hUf16,
                "{}",
                job.input.display()
            );
            let stem = job.input.file_stem().unwrap().to_str().unwrap().to_owned();
            let raw = records[&output_key(&out, &job.output)].raw.clone();
            (stem, (job, raw))
        })
        .collect();
    Bc6hRun { _dir: d, req, jobs }
}

/// The route of each mip `job` encodes, from the job's own preparation (`bc6h_level_for` on the mip's halves).
fn bc6h_mip_routes(job: &ResolvedJob) -> Vec<engine::encode::Bc6hRoute> {
    use engine::ops::{preprocess_with, SourceTransfer};
    use engine::quantize::{to_encoder_input, EncoderInput};
    let p = &job.profile;
    let (img, info) = engine::load::load_image(&job.input).unwrap();
    let work = preprocess_with(img, p, SourceTransfer::for_profile(&info, p));
    engine::mips::build_chain(&work, p)
        .iter()
        .map(|mip| {
            let EncoderInput::Hdr(halves) = to_encoder_input(mip, &work, p) else {
                panic!("{}: not half-float input", job.input.display())
            };
            engine::encode::bc6h_level_for(p, &halves)
        })
        .collect()
}

/// Note NN5: the written record of a Max BC6H output names the one route its mips took, today's full name typed here,
/// beside the other tags of an ordinary record.
#[test]
fn a_max_bc6h_record_names_its_routes() {
    use engine::encode::Bc6hRoute::{MaxPeak, MaxValue};
    let run = bc6h_run("max");
    for (name, route, tag) in [
        ("ir", MaxValue, "fork-bc6h-r1-ir"),
        ("sky", MaxPeak, "fork-bc6h-r1-hdr"),
    ] {
        let (job, raw) = &run.jobs[name];
        let routes = bc6h_mip_routes(job);
        assert!(routes.iter().all(|&r| r == route), "{name}: {routes:?}");
        assert_eq!(raw["encoders"]["bc6h_max"], tag, "{name}");
        let mut rest = raw["encoders"].clone();
        rest.as_object_mut().unwrap().remove("bc6h_max");
        assert_eq!(rest, frozen_encoders(), "{name}: the other tags");
    }
}

/// Note NN5: a file whose first mip takes MaxPeak and the others MaxValue names both routes, in-range first.
#[test]
fn a_mixed_route_file_names_both() {
    use engine::encode::Bc6hRoute::{MaxPeak, MaxValue};
    let run = bc6h_run("max");
    let (job, raw) = &run.jobs["mixed"];
    let routes = bc6h_mip_routes(job);
    assert!(
        routes.len() > 1 && routes[0] == MaxPeak && routes[1..].iter().all(|&r| r == MaxValue),
        "{routes:?}"
    );
    assert_eq!(
        raw["encoders"]["bc6h_max"],
        "fork-bc6h-r1-ir+fork-bc6h-r1-hdr"
    );
}

/// Note NN5: the records the writer wrote for an in-range, an HDR and a mixed Max file, read back from the manifest,
/// are current under today's route names (`Bc6hMaxNames::current`, through `currency_preview`), also under `--ev`.
#[test]
fn a_written_max_record_is_current() {
    use engine::api::{EvScope, PreviewVerdict};
    let run = bc6h_run("max");
    let e = engine::api::Engine::new().unwrap();
    let cancel = engine::api::CancelToken::default();
    for ev in [EvScope::Off, EvScope::All] {
        let mut req = run.req.clone();
        req.ev = ev.clone();
        let rep = Reporter::new(Arc::new(VecSink::default()), "bc6h-max-currency");
        let plan = e.plan(req, &rep, &cancel).unwrap();
        let verdicts = e.currency_preview(&plan, &cancel).unwrap();
        assert_eq!(verdicts.len(), 3, "{ev:?}: {verdicts:?}");
        assert!(
            verdicts.values().all(|v| *v == PreviewVerdict::Current),
            "{ev:?}: {verdicts:?}"
        );
    }
}

/// Note NN5: the same three BC6H files at Default write no `bc6h_max`: their records' tags are an ordinary record's.
#[test]
fn a_default_bc6h_record_has_no_bc6h_max() {
    let run = bc6h_run("default");
    for (name, (_, raw)) in &run.jobs {
        assert_eq!(raw["profile"]["encoder"]["effort"], "default", "{name}");
        assert_eq!(raw["encoders"], frozen_encoders(), "{name}");
    }
}
