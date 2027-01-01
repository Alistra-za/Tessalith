//! Note IP: BC5 is an allowed format for a TruePBR set's `_n` (`pbr_normal`) under cs. The file is a BC5 UNORM DDS
//! whose red and green are the source's X and Y, and the set's `_rmaos` does not depend on the `_n`'s format.
use engine::api::*;
use engine::codes::Severity;
use engine::config::*;
use engine::dds::{read_dds, DdsPixelFormat};
use engine::decode::{decode_level, Decoded};
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, JobStatus};
use image::{ImageBuffer, Rgb, Rgba};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const SIZE: u32 = 32;

/// A unit-length DirectX normal map whose X and Y differ and change from texel to texel, so a swapped channel or a
/// flipped green moves the decoded red and green far past BC5's error.
fn source_n(dir: &Path) -> PathBuf {
    let p = dir.join("in/textures/pbr/iron_n.png");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(SIZE, SIZE, |x, y| {
        let nx = 0.6 * (x as f32 * 0.35 + y as f32 * 0.2).sin();
        let ny = 0.3 + 0.3 * (x as f32 * 0.15 - y as f32 * 0.3).cos();
        let nz = (1.0 - nx * nx - ny * ny).sqrt();
        let e = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u8;
        Rgb([e(nx), e(ny), e(nz)])
    })
    .save(&p)
    .unwrap();
    p
}

fn source_rmaos(dir: &Path) {
    let p = dir.join("in/textures/pbr/iron_rmaos.png");
    ImageBuffer::from_fn(SIZE, SIZE, |x, _| Rgba([(x * 6) as u8, 0, 200, 255]))
        .save(p)
        .unwrap();
}

/// Plans and runs the set into `<dir>/<out>` with `sets`, validation on; the plan must have no Blocking warning.
fn convert(dir: &Path, out: &str, sets: &[&str]) -> BatchSummary {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join(out), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.validate = true;
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    let engine = Engine::new().unwrap();
    let plan = engine
        .plan(
            req,
            &Reporter::new(Arc::new(NullSink), "bc5"),
            &CancelToken::default(),
        )
        .unwrap();
    for j in &plan.jobs {
        assert_eq!(
            j.status,
            JobStatus::Ready,
            "{:?}: {:?}",
            j.output,
            j.warnings
        );
        assert!(
            j.warnings.iter().all(|w| w.severity < Severity::Blocking),
            "{:?}",
            j.warnings
        );
    }
    engine
        .run(
            plan,
            &Reporter::new(Arc::new(NullSink), "bc5"),
            &CancelToken::default(),
        )
        .unwrap()
}

fn decoded_mip0(path: &Path) -> (DdsPixelFormat, Vec<[u8; 4]>) {
    let f = read_dds(&std::fs::read(path).unwrap()).unwrap();
    let (w, h, r) = f.levels[0].clone();
    let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
        panic!("LDR expected")
    };
    (f.format, px)
}

/// The decoded X and Y of the written `_n` match the source's within BC5's error.
fn assert_xy_kept(dir: &Path, px: &[[u8; 4]]) {
    let src = image::open(dir.join("in/textures/pbr/iron_n.png"))
        .unwrap()
        .to_rgb8();
    let (mut worst, mut sum) = (0u8, 0u32);
    for (i, t) in px.iter().enumerate() {
        let s = src.get_pixel(i as u32 % SIZE, i as u32 / SIZE);
        for c in 0..2 {
            let diff = t[c].abs_diff(s[c]);
            worst = worst.max(diff);
            sum += u32::from(diff);
        }
    }
    let mean = f64::from(sum) / (px.len() * 2) as f64;
    assert!(worst <= 12 && mean <= 3.0, "worst {worst}, mean {mean}");
}

/// The RED is the first `convert`: the plan's `_n` blocks on FMT-BC5-NORMAL before the change. Green convention is
/// DirectX (no flip) and the source is unit length, which BC5's unit base keeps.
#[test]
fn a_pbr_normal_converts_to_bc5_and_keeps_x_and_y() {
    let d = tempfile::tempdir().unwrap();
    source_n(d.path());
    source_rmaos(d.path());
    let s = convert(d.path(), "bc5", &["file:**/iron_n.png.format=bc5"]);
    assert_eq!((s.converted, s.failed), (2, 0), "{s:?}");
    let (format, px) = decoded_mip0(&d.path().join("bc5/textures/pbr/iron_n.dds"));
    assert_eq!(format, Format::Bc5.pixel_format(false));

    assert_xy_kept(d.path(), &px);

    // The bake and the pack read the `_n` source, never its output (R9): the `_rmaos` bytes are the same as
    // beside a BC7 `_n`.
    let s = convert(d.path(), "bc7", &["file:**/iron_n.png.format=bc7"]);
    assert_eq!((s.converted, s.failed), (2, 0), "{s:?}");
    let (bc7_format, _) = decoded_mip0(&d.path().join("bc7/textures/pbr/iron_n.dds"));
    assert_ne!(bc7_format, format);
    assert_eq!(
        std::fs::read(d.path().join("bc5/textures/pbr/iron_rmaos.dds")).unwrap(),
        std::fs::read(d.path().join("bc7/textures/pbr/iron_rmaos.dds")).unwrap()
    );
}

/// Note IR: an Advanced Skin set's `_n` is a `pbr_normal` that CS rebuilds Z for (PR 3404), so BC5 plans Ready and
/// converts to a BC5 file with X and Y kept, as in a PBR set. The RED is the Blocked plan the old rule gave it; the
/// same file under `Default` still blocks.
#[test]
fn an_advanced_skin_normal_converts_to_bc5() {
    let d = tempfile::tempdir().unwrap();
    source_n(d.path());
    let engine = Engine::new().unwrap();
    let plan_with = |shader: engine::shader::Shader, out: &str| {
        let mut req = BatchRequest::new(vec![d.path().join("in")], d.path().join(out), Target::Cs);
        req.recursive = true;
        req.accept = AcceptSuggestions::High;
        req.validate = true;
        req.overrides = [
            "file:**/iron_n.png.subtype=pbr_normal",
            "file:**/iron_n.png.format=bc5",
        ]
        .iter()
        .map(|s| parse_set(s).unwrap())
        .collect();
        req.set_shaders
            .insert("textures/pbr/iron".into(), shader.into());
        engine
            .plan(
                req,
                &Reporter::new(Arc::new(NullSink), "bc5"),
                &CancelToken::default(),
            )
            .unwrap()
    };
    let plan = plan_with(engine::shader::Shader::Default, "blocked");
    let n = &plan.jobs[0];
    assert_eq!(n.profile.format, Format::Bc5, "{:?}", n.warnings);
    assert_eq!(
        n.status,
        JobStatus::Blocked {
            codes: vec![engine::codes::Code::FmtBc5Normal]
        },
        "{:?}",
        n.warnings
    );

    let plan = plan_with(engine::shader::Shader::AdvancedSkin, "skin");
    let picks: Vec<_> = plan
        .shaders
        .values()
        .map(|p| p.shader.builtin().unwrap())
        .collect();
    assert_eq!(picks, [engine::shader::Shader::AdvancedSkin]);
    let n = &plan.jobs[0];
    assert_eq!(n.profile.format, Format::Bc5, "{:?}", n.warnings);
    assert_eq!(n.status, JobStatus::Ready, "{:?}", n.warnings);
    assert!(n.warnings.iter().all(|w| w.severity < Severity::Blocking));
    let s = engine
        .run(
            plan,
            &Reporter::new(Arc::new(NullSink), "bc5"),
            &CancelToken::default(),
        )
        .unwrap();
    assert_eq!((s.converted, s.failed), (1, 0), "{s:?}");
    let (format, px) = decoded_mip0(&d.path().join("skin/textures/pbr/iron_n.dds"));
    assert_eq!(format, Format::Bc5.pixel_format(false));
    assert_xy_kept(d.path(), &px);
}

// Note SG: the default `pbr_normal` format under cs is BC5 where every reader rebuilds blue and nothing is lost.

fn request(dir: &Path, out: &str, sets: &[&str]) -> BatchRequest {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join(out), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.validate = true;
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    req
}

fn plan_of(req: BatchRequest) -> Plan {
    Engine::new()
        .unwrap()
        .plan(
            req,
            &Reporter::new(Arc::new(NullSink), "sg"),
            &CancelToken::default(),
        )
        .unwrap()
}

/// The planned `_n` at `name`, which must not be stopped by anything.
fn planned<'a>(plan: &'a Plan, name: &str) -> &'a engine::policy::ResolvedJob {
    let j = plan
        .jobs
        .iter()
        .find(|j| j.input.ends_with(name))
        .unwrap_or_else(|| panic!("no job for {name}"));
    assert_eq!(j.status, JobStatus::Ready, "{name}: {:?}", j.warnings);
    assert_eq!(j.profile.subtype, Subtype::PbrNormal, "{name}");
    j
}

fn source_flat(dir: &Path, rel: &str, alpha: Option<fn(u32) -> u8>) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    match alpha {
        Some(a) => ImageBuffer::from_fn(SIZE, SIZE, |x, _| Rgba([128, 128, 255, a(x)]))
            .save(p)
            .unwrap(),
        None => ImageBuffer::from_fn(SIZE, SIZE, |_, _| Rgb([128u8, 128, 255]))
            .save(p)
            .unwrap(),
    }
}

const IRON: &str = "textures/pbr/iron";
const TYPED: &str = "file:**/iron_n.png.subtype=pbr_normal";

#[test]
fn the_default_is_bc5_for_a_pbr_family_set() {
    use engine::shader::Shader;
    for shader in [Shader::Pbr, Shader::PbrGrass, Shader::PbrLandscape] {
        let d = tempfile::tempdir().unwrap();
        source_n(d.path());
        source_rmaos(d.path());
        let mut req = request(d.path(), "out", &[]);
        req.set_shaders.insert(IRON.into(), shader.into());
        let plan = plan_of(req);
        let j = planned(&plan, "iron_n.png");
        assert_eq!(j.profile.format, Format::Bc5, "{shader:?}");
    }
}

/// Note SG: an ordinary mesh may read a PBR set's file outside `textures\pbr\` (two meshes can share
/// `armor/common_n`), so it keeps BC7. An Advanced Skin normal is BC5 wherever it lies.
#[test]
fn a_pbr_family_default_needs_textures_pbr_and_advanced_skin_does_not() {
    use engine::shader::Shader;
    for (rel, set, shader, want) in [
        (
            "textures/pbr/iron",
            "textures/pbr/iron",
            Shader::AdvancedSkin,
            Format::Bc5,
        ),
        (
            "textures/actors/head",
            "textures/actors/head",
            Shader::AdvancedSkin,
            Format::Bc5,
        ),
        (
            "textures/armor/common",
            "textures/armor/common",
            Shader::Pbr,
            Format::Bc7,
        ),
        (
            "textures/pbrx/iron",
            "textures/pbrx/iron",
            Shader::Pbr,
            Format::Bc7,
        ),
        (
            "Textures/PBR/iron",
            "textures/pbr/iron",
            Shader::Pbr,
            Format::Bc5,
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        source_flat(d.path(), &format!("{rel}_n.png"), None);
        let typed = ["file:**/*_n.png.subtype=pbr_normal"];
        let mut req = request(d.path(), "out", &typed);
        req.set_shaders.insert(set.into(), shader.into());
        let plan = plan_of(req);
        let name = format!("{}_n.png", rel.rsplit('/').next().unwrap());
        let j = planned(&plan, &name);
        assert_eq!(j.profile.format, want, "{rel} {shader:?}");
    }
}
#[test]
fn the_default_stays_bc7_where_bc5_would_lose_or_block_something() {
    use engine::shader::Shader;
    type Case = (
        &'static str,
        Shader,
        Option<fn(u32) -> u8>,
        &'static [&'static str],
    );
    let varying: fn(u32) -> u8 = |x| (x * 8) as u8;
    let cases: [Case; 8] = [
        ("reader does not rebuild", Shader::Default, None, &[TYPED]),
        (
            "kept alpha",
            Shader::Pbr,
            Some(varying),
            &["file:**/iron_n.png.alpha.policy=data"],
        ),
        (
            "kept alpha, cutout",
            Shader::Pbr,
            Some(varying),
            &["file:**/iron_n.png.alpha.policy=cutout"],
        ),
        (
            "kept alpha, blend",
            Shader::Pbr,
            Some(varying),
            &["file:**/iron_n.png.alpha.policy=blend"],
        ),
        (
            "kept alpha, cutout_blend",
            Shader::Pbr,
            Some(varying),
            &["file:**/iron_n.png.alpha.policy=cutout_blend"],
        ),
        (
            "keep base",
            Shader::Pbr,
            None,
            &["file:**/iron_n.png.mips.normal_base=keep"],
        ),
        (
            "srgb tag",
            Shader::Pbr,
            None,
            &["file:**/iron_n.png.color.tag=srgb"],
        ),
        (
            "chosen",
            Shader::Pbr,
            None,
            &["file:**/iron_n.png.format=bc7"],
        ),
    ];
    for (name, shader, alpha, sets) in cases {
        let d = tempfile::tempdir().unwrap();
        match alpha {
            Some(a) => source_flat(d.path(), "textures/pbr/iron_n.png", Some(a)),
            None => drop(source_n(d.path())),
        }
        source_rmaos(d.path());
        let mut req = request(d.path(), "out", sets);
        req.set_shaders.insert(IRON.into(), shader.into());
        // Blocks BC7 too unless allowed; BC5 has no `_SRGB` form, which no `--allow` lifts.
        req.allow.insert(engine::codes::Code::TagSrgbNonpbr);
        let plan = plan_of(req);
        let j = planned(&plan, "iron_n.png");
        assert_eq!(j.profile.format, Format::Bc7, "{name}");
    }
    // A plain `normal` is another type and is not touched.
    let d = tempfile::tempdir().unwrap();
    source_n(d.path());
    let mut req = request(d.path(), "out", &["file:**/iron_n.png.subtype=normal"]);
    req.set_shaders.insert(IRON.into(), Shader::Pbr.into());
    let plan = plan_of(req);
    assert_eq!(plan.jobs[0].profile.format, Format::Bc7);
}

/// No shader is chosen here: the set is inferred PBR, so the default is BC5, as `inspect` says too.
#[test]
fn an_inferred_pbr_set_gives_bc5() {
    let d = tempfile::tempdir().unwrap();
    source_n(d.path());
    source_rmaos(d.path());
    let plan = plan_of(request(d.path(), "out", &[]));
    assert_eq!(planned(&plan, "iron_n.png").profile.format, Format::Bc5);
}

/// A BC7 chosen for the type, by `--set` or in the project, is a choice as a file's own is.
#[test]
fn a_bc7_chosen_for_the_type_stays() {
    for (name, set, project) in [
        ("--set", Some("subtype:pbr_normal.format=bc7"), None),
        (
            "project",
            None,
            Some("[subtypes.pbr_normal]\nformat = \"bc7\"\n"),
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        source_n(d.path());
        source_rmaos(d.path());
        let mut req = request(d.path(), "out", set.as_slice());
        req.project_config_inline =
            project.map(|t| engine::presets::ConfigFile::parse(t, "sdc.toml").unwrap());
        req.set_shaders
            .insert(IRON.into(), engine::shader::Shader::Pbr.into());
        let plan = plan_of(req);
        let j = planned(&plan, "iron_n.png");
        assert_eq!(j.profile.format, Format::Bc7, "{name}");
    }
}

/// A lender `02/cloak` (PBR) and a `07/cloak` borrower whose shader reads Z directly.
fn lent(dir: &Path, sets: &[&str]) -> BatchRequest {
    use engine::shader::Shader;
    source_flat(dir, "textures/pbr/02/cloak_n.png", None);
    source_flat(dir, "textures/pbr/02/cloak_d.png", None);
    source_flat(dir, "textures/pbr/07/cloak_d.png", None);
    let mut req = request(dir, "out", sets);
    req.set_shaders
        .insert("textures/pbr/02/cloak".into(), Shader::Pbr.into());
    req.set_shaders
        .insert("textures/pbr/07/cloak".into(), Shader::Default.into());
    req
}

fn borrow(req: &mut BatchRequest) {
    req.borrowed_normal.insert(
        "textures/pbr/07/cloak".into(),
        "textures/pbr/02/cloak".into(),
    );
}

#[test]
fn a_borrower_that_reads_z_directly_turns_the_default_back_to_bc7() {
    let d = tempfile::tempdir().unwrap();
    let typed = ["file:**/02/cloak_n.png.subtype=pbr_normal"];
    let mut req = lent(d.path(), &typed);
    let plan = plan_of(req.clone());
    assert_eq!(planned(&plan, "02/cloak_n.png").profile.format, Format::Bc5);
    borrow(&mut req);
    let plan = plan_of(req);
    let n = planned(&plan, "02/cloak_n.png");
    assert_eq!(n.profile.format, Format::Bc7);
    assert!(n.read_by_non_pbr);
}

/// Note SG: a borrower that has no shader pick (its set has no file of its own) is not known to rebuild blue, so the
/// default stays BC7; a chosen BC5 is not blocked by it.
#[test]
fn a_borrower_without_a_pick_turns_the_default_back_to_bc7() {
    for (sets, want) in [
        (&[][..], Format::Bc7),
        (&["file:**/02/cloak_n.png.format=bc5"][..], Format::Bc5),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut all = vec!["file:**/02/cloak_n.png.subtype=pbr_normal"];
        all.extend_from_slice(sets);
        let mut req = lent(d.path(), &all);
        req.borrowed_normal.insert(
            "textures/pbr/99/empty".into(),
            "textures/pbr/02/cloak".into(),
        );
        let plan = plan_of(req);
        let j = planned(&plan, "02/cloak_n.png");
        assert_eq!(j.profile.format, want);
        // Only the default: the pickers and the write guard lock on this flag.
        assert!(!j.read_by_non_pbr);
    }
}

/// Note SG: a normal an export entry reads with its stored blue keeps BC7 by default; a chosen BC5 stays as picked and
/// blocks (SW1).
#[test]
fn a_normal_read_with_its_stored_blue_keeps_bc7() {
    for (sets, want) in [
        (&[][..], Format::Bc7),
        (&["file:**/iron_n.png.format=bc5"][..], Format::Bc5),
    ] {
        let d = tempfile::tempdir().unwrap();
        let input = source_n(d.path());
        source_rmaos(d.path());
        let mut req = request(d.path(), "out", sets);
        req.set_shaders
            .insert(IRON.into(), engine::shader::Shader::Pbr.into());
        req.blue_read_normals.insert(input, None);
        let plan = plan_of(req);
        let j = (plan.jobs.iter())
            .find(|j| j.input.ends_with("iron_n.png"))
            .unwrap();
        assert_eq!(j.profile.subtype, Subtype::PbrNormal);
        assert_eq!(j.profile.format, want);
        assert_eq!(j.status == JobStatus::Ready, want == Format::Bc7);
        assert!(!j.read_by_non_pbr);
    }
}

/// Note SG: a BC5 or RG8 that was chosen for a normal which an export entry reads with its stored blue (XPMF, a coat
/// slot) blocks, as beside a borrower that reads Z directly. `allow` lowers it, and the pickers stay open.
#[test]
fn a_chosen_two_channel_normal_read_with_its_stored_blue_blocks() {
    use engine::codes::Code;
    for format in ["bc5", "rg8"] {
        let d = tempfile::tempdir().unwrap();
        let input = source_n(d.path());
        source_rmaos(d.path());
        let chosen = format!("file:**/iron_n.png.format={format}");
        for allow in [false, true] {
            let mut req = request(d.path(), "out", &[&chosen]);
            req.set_shaders
                .insert(IRON.into(), engine::shader::Shader::Pbr.into());
            req.blue_read_normals.insert(input.clone(), None);
            if allow {
                req.allow.insert(Code::FmtBc5Normal);
            }
            let plan = plan_of(req);
            let j = (plan.jobs.iter())
                .find(|j| j.input.ends_with("iron_n.png"))
                .unwrap();
            let w = (j.warnings.iter()).find(|w| w.code == Code::FmtBc5Normal);
            let severity = w.map(|w| w.severity);
            if allow {
                assert_eq!(severity, Some(Severity::Warning), "{format}");
                assert_eq!(j.status, JobStatus::Ready, "{format}");
            } else {
                assert_eq!(severity, Some(Severity::Blocking), "{format}");
                let codes = vec![Code::FmtBc5Normal];
                assert_eq!(j.status, JobStatus::Blocked { codes }, "{format}");
            }
            assert!(!j.read_by_non_pbr, "{format}");
        }
    }
}

/// The `_n` record as 3.6 wrote it: its `pbr_normal` arm and engine version.
fn as_3_6_wrote(out: &Path) {
    let m = out.join("_sdc/manifest.jsonl");
    let text = std::fs::read_to_string(&m).unwrap();
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let mut v: serde_json::Value = serde_json::from_str(line).unwrap();
            if v["profile"]["subtype"] == "pbr_normal" {
                v["encode_version"] = "3.5.0".into();
                v["engine_version"] = "3.6.0".into();
            }
            v.to_string()
        })
        .collect();
    std::fs::write(&m, lines.join("\n") + "\n").unwrap();
}

/// A 3.6 project's default `_n` record is BC7: written anew once, then up to date. A chosen BC7 is up to date as it
/// stands and is no older encode (Note SG3).
#[test]
fn a_default_bc7_normal_is_written_anew_once() {
    let d = tempfile::tempdir().unwrap();
    source_n(d.path());
    source_rmaos(d.path());
    let run = |sets: &[&str]| {
        let mut req = request(d.path(), "out", sets);
        req.on_existing = engine::api::OnExisting::IfChanged;
        req.set_shaders
            .insert(IRON.into(), engine::shader::Shader::Pbr.into());
        let engine = Engine::new().unwrap();
        let sink = || Reporter::new(Arc::new(NullSink), "sg");
        let plan = engine.plan(req, &sink(), &CancelToken::default()).unwrap();
        let s = engine.run(plan, &sink(), &CancelToken::default()).unwrap();
        assert_eq!(s.failed, 0, "{s:?}");
        (s.converted, s.kept_older_encode)
    };
    // The 3.6 default profile is today's chosen BC7.
    let old = ["file:**/iron_n.png.format=bc7"];
    assert_eq!(run(&old), (2, 0));
    as_3_6_wrote(&d.path().join("out"));
    assert_eq!(run(&old), (0, 0), "a chosen BC7 from 3.6");
    assert_eq!(run(&[]), (1, 0), "the default is written anew");
    assert_eq!(run(&[]), (0, 0), "and is then up to date");
}
