#![cfg(feature = "test-hooks")]

use engine::api::{BatchRequest, CancelToken, Plan};
use engine::config::{Format, Profile, Target};
use engine::dds::read_dds;
use engine::encode::{encode_level, Bc7Route, EncodeCtx};
use engine::events::{NullSink, Reporter};
use engine::quantize::EncoderInput;
use engine::rdo::{self, Level, RdoClass, Row};
use engine::session::Session;
use image::{Rgba, RgbaImage};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

mod rdo_support;
use rdo_support::bc1_noise;

struct Fixture {
    dir: tempfile::TempDir,
    input: PathBuf,
    session: Session,
}

impl Fixture {
    fn new(image: &RgbaImage) -> Self {
        Self::with_source(|root| image.save(root.join("sample.png")).unwrap())
    }

    fn with_source(write: impl FnOnce(&std::path::Path)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input");
        std::fs::create_dir(&input).unwrap();
        write(&input);
        Self {
            dir,
            input,
            session: Session::new().unwrap(),
        }
    }

    fn plan(&self, name: &str, config: &str, jobs: usize) -> Plan {
        let mut req = BatchRequest::new(
            vec![self.input.clone()],
            self.dir.path().join(name),
            Target::Cs,
        );
        req.project_config_inline = Some(toml::from_str(config).unwrap());
        req.jobs = jobs;
        req.validate = true;
        let plan = self
            .session
            .plan(req, &reporter(), &CancelToken::default())
            .unwrap();
        assert_eq!(plan.jobs.len(), 1);
        plan
    }

    fn export(&self, plan: Plan) -> Vec<u8> {
        let path = plan.jobs[0].output.clone();
        let sink = Arc::new(engine::events::VecSink::default());
        let report = Reporter::new(sink.clone(), "rdo-export");
        let result = self
            .session
            .run(plan, &report, &CancelToken::default())
            .unwrap();
        assert_eq!(
            result.converted,
            1,
            "{}: {result:?} {:?}",
            path.display(),
            sink.take()
        );
        std::fs::read(path).unwrap()
    }
}

fn reporter() -> Reporter {
    Reporter::new(Arc::new(NullSink), "rdo")
}

fn payload(bytes: &[u8]) -> Vec<&[u8]> {
    let dds = read_dds(bytes).unwrap();
    let header = bytes.len() - dds.data.len();
    dds.levels
        .into_iter()
        .map(|(_, _, range)| &bytes[header + range.start..header + range.end])
        .collect()
}

fn repeated(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| {
        let block = ((x / 4) ^ (y / 4)) % 11;
        let tile = (x % 4) * 4 + y % 4;
        let drift = (x / 16 + y / 16) % 5;
        Rgba([
            (32 + tile * 8 + block * 3 + drift) as u8,
            (56 + tile * 5 + block * 4 + drift) as u8,
            (88 + tile * 3 + block * 6 + drift) as u8,
            255,
        ])
    })
}

fn colour_config(format: &str, rdo: Option<&str>) -> String {
    let alpha = if format == "bc3" { "blend" } else { "remove" };
    let mut config = format!(
        "[files.\"sample.png\"]\nsubtype = \"diffuse\"\nformat = \"{format}\"\nalpha.policy = \"{alpha}\"\nencoder.perceptual = false\n"
    );
    if let Some(level) = rdo {
        writeln!(config, "encoder.rdo = \"{level}\"").unwrap();
    }
    config
}

#[test]
fn rdo_balanced_changes_bytes_and_never_grows_a_level() {
    install_table();
    let fixture = Fixture::new(&repeated(256, 256));
    let original = fixture.export(fixture.plan("off", &colour_config("bc1", Some("off")), 1));
    let changed =
        fixture.export(fixture.plan("balanced", &colour_config("bc1", Some("balanced")), 1));
    let original = payload(&original);
    let changed = payload(&changed);
    assert!(original != changed, "Balanced wrote the Off payload");
    assert_eq!(original.len(), changed.len());
    let mut frame = Vec::new();
    for (index, (&off, &balanced)) in original.iter().zip(&changed).enumerate() {
        let original_size = lz4f::compress_entry(off, &mut frame).unwrap();
        let rdo_size = lz4f::compress_entry(balanced, &mut frame).unwrap();
        assert!(
            rdo_size <= original_size,
            "mip {index}: {rdo_size} > {original_size}"
        );
    }
}

const STRONG_BC1: f32 = f32::from_bits(0x404787ed);

const fn row(class: RdoClass, lambdas: [f32; 3]) -> Row {
    Row {
        class,
        levels: [
            Some(Level {
                lambda: lambdas[0],
                loss_db: 0.0,
                saving_pct: 0.0,
            }),
            Some(Level {
                lambda: lambdas[1],
                loss_db: 0.0,
                saving_pct: 0.0,
            }),
            Some(Level {
                lambda: lambdas[2],
                loss_db: 0.0,
                saving_pct: 0.0,
            }),
        ],
    }
}

static TEST_TABLE: [Row; 8] = [
    row(RdoClass::Bc7Colour, [0.25, 1.0, 3.0]),
    row(RdoClass::Bc7ColourAlpha, [0.25, 1.5, 4.0]),
    row(RdoClass::Bc7Data, [0.1, 1.3, 8.0]),
    row(RdoClass::Bc1Colour, [0.9, 1.7, STRONG_BC1]),
    row(RdoClass::Bc3ColourAlpha, [0.25, 1.5, 6.0]),
    row(RdoClass::Bc1Perceptual, [0.7, 2.0, 4.2]),
    row(RdoClass::Bc1Data, [0.5, 1.0, 2.2]),
    row(RdoClass::Bc7Normal, [0.2, 1.6, 7.0]),
];

fn install_table() {
    rdo::set_test_table(&TEST_TABLE);
}

/// The two exports are of one build, so a change both share shows only against the recorded hash of the whole file, its
/// header included. BC7's is of an AMD CPU on AVX2 (Notes HZ3, JC2).
#[test]
fn rdo_off_writes_todays_bytes() {
    install_table();
    let fixture = Fixture::new(&repeated(64, 64));
    for (format, sha256) in [
        (
            "bc1",
            "069610102415ce74dd8eb508a1214477cab9b56a93e445c98cf53058ed0e6fff",
        ),
        (
            "bc3",
            "b5a243e3cb7d4d2c5d57c640c20b9e75a180f321766083f72015b6e671397bff",
        ),
        (
            "bc7",
            "b3f7bd18e73632d88c59f287021175024de50f45d9e0dd70e17a34af1b3b2929",
        ),
    ] {
        let omitted = fixture.export(fixture.plan(
            &format!("{format}-omitted"),
            &colour_config(format, None),
            1,
        ));
        let off = fixture.export(fixture.plan(
            &format!("{format}-off"),
            &colour_config(format, Some("off")),
            1,
        ));
        assert!(omitted == off, "{format}: explicit Off changed the DDS");
        let isa = engine::manifest::dispatched_isa();
        if format == "bc7" && (encoders_sys::skip_byte_pins() || isa != "avx2") {
            eprintln!("skipped: the BC7 hash is an AMD AVX2 one, this is {isa}");
            continue;
        }
        let written = hex::encode(Sha256::digest(&off));
        assert_eq!(written, sha256, "{format}: the bytes without RDO changed");
    }
}

/// The encode of one level before RDO; `route` is the job's (Note NL, R2-1: the same job-aware seam as the
/// export).
fn baseline(px: &[[u8; 4]], w: u32, h: u32, p: &Profile, route: Bc7Route) -> Vec<u8> {
    encode_level(
        &EncoderInput::Ldr(px.to_vec()),
        w,
        h,
        p,
        &EncodeCtx {
            cancel: None,
            route,
            alpha_zero: false,
        },
    )
    .unwrap()
}

fn candidate(
    base: &[u8],
    px: &[[u8; 4]],
    dims: (u32, u32),
    place: bcrdo::Place,
    p: &Profile,
    lambda: f32,
) -> Vec<u8> {
    let format = match p.format {
        Format::Bc1 => bcrdo::Format::Bc1,
        Format::Bc7 => bcrdo::Format::Bc7,
        _ => panic!("unexpected control format"),
    };
    let spec = bcrdo::Spec {
        format,
        lambda,
        opaque_alpha_min: (format == bcrdo::Format::Bc7).then_some(254),
        cut: None,
        exact_mask: 0,
        exact_alpha: false,
    };
    let mut bytes = base.to_vec();
    bcrdo::apply_level(&mut bytes, px, dims.0, dims.1, place, &spec, &|| false).unwrap();
    bytes
}

fn frame_size(bytes: &[u8]) -> usize {
    lz4f::compress_entry(bytes, &mut Vec::new()).unwrap()
}

fn kept<'a>(base: &'a [u8], candidate: &'a [u8]) -> &'a [u8] {
    if frame_size(candidate) < frame_size(base) {
        candidate
    } else {
        base
    }
}

// Scalar translation of the Task 1d NumPy bilateral_channel reference. Reflect without
// repeating the endpoints, sum in dy/dx order in f64, and round each RGB channel half up.
fn filtered_reference(px: &[[u8; 4]], w: u32, h: u32) -> Vec<[u8; 4]> {
    let (w, h) = (w as i32, h as i32);
    let mirror = |i: i32, n: i32| {
        if n == 1 {
            return 0;
        }
        let period = 2 * (n - 1);
        let i = i.rem_euclid(period);
        i.min(period - i)
    };
    let mut filtered = px.to_vec();
    for y in 0..h {
        for x in 0..w {
            let index = (y * w + x) as usize;
            for channel in 0..3 {
                let centre = px[index][channel];
                let (mut sum, mut weights) = (0.0, 0.0);
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        let tap = (mirror(y + dy, h) * w + mirror(x + dx, w)) as usize;
                        let value = px[tap][channel];
                        let delta = f64::from(value) - f64::from(centre);
                        let spatial = (-f64::from(dx * dx + dy * dy) / 4.5).exp();
                        let range = (-(delta * delta) / 32.0).exp();
                        let weight = spatial * range;
                        sum += weight * f64::from(value);
                        weights += weight;
                    }
                }
                filtered[index][channel] = (sum / weights + 0.5).floor().clamp(0.0, 255.0) as u8;
            }
        }
    }
    filtered
}

fn check_reference_mips(
    job: &engine::policy::ResolvedJob,
    preview: &engine::session::PreviewResult,
    bytes: &[u8],
    filtered: bool,
) {
    let dds = read_dds(bytes).unwrap();
    let header = bytes.len() - dds.data.len();
    let independent = bytes.len() > lz4f::INDEPENDENT_ABOVE;
    let (profile, route) = (&job.profile, engine::encode::route(job));
    let (_, lambda) = rdo::lambda(profile).unwrap();
    let mut distinguishing_lower = false;
    for (index, ((w, h, range), source)) in
        dds.levels.iter().zip(&preview.source.levels).enumerate()
    {
        let pixels: Vec<_> = source
            .px
            .iter()
            .map(|p| p.map(engine::analyse::code8))
            .collect();
        let place = bcrdo::Place {
            offset: header + range.start,
            independent,
        };
        let original = baseline(&pixels, *w, *h, profile, route);
        let unfiltered_rdo = candidate(&original, &pixels, (*w, *h), place, profile, lambda);
        let unfiltered = kept(&original, &unfiltered_rdo);
        let expected = if filtered {
            let pixels = filtered_reference(&pixels, *w, *h);
            let filtered_base = baseline(&pixels, *w, *h, profile, route);
            let filtered_rdo = candidate(&filtered_base, &pixels, (*w, *h), place, profile, lambda);
            let expected = kept(&filtered_base, &filtered_rdo);
            distinguishing_lower |= index > 0 && expected != unfiltered;
            expected.to_vec()
        } else {
            unfiltered.to_vec()
        };
        assert!(
            dds.data[range.clone()] == expected,
            "wrong mip {index} at {:?} {:?}",
            profile.format,
            profile.encoder.rdo
        );
    }
    if filtered {
        assert!(
            distinguishing_lower,
            "Strong fixture needs a lower mip that changes at the same lambda"
        );
    }
}

#[test]
fn bc1_strong_prefilters_each_mip() {
    install_table();
    let fixture = Fixture::new(&bc1_noise(64, 64, 963, 4));
    for (format, level) in [
        ("bc1", "strong"),
        ("bc1", "light"),
        ("bc1", "balanced"),
        ("bc7", "strong"),
    ] {
        let plan = fixture.plan(
            &format!("{format}-{level}"),
            &colour_config(format, Some(level)),
            1,
        );
        let job = plan.jobs[0].clone();
        let raw = fixture
            .session
            .preview_without_rdo(&job, 64, &CancelToken::default())
            .unwrap();
        let bytes = fixture.export(plan);
        check_reference_mips(&job, &raw, &bytes, format == "bc1" && level == "strong");
        if format == "bc1" && level == "strong" {
            let preview = fixture
                .session
                .preview(&job, 16, &CancelToken::default())
                .unwrap();
            assert!(preview.source.first_level > 0);
            assert!(preview
                .levels
                .iter()
                .map(Vec::as_slice)
                .eq(payload(&bytes)[preview.source.first_level..]
                    .iter()
                    .copied()));
        }
    }
}

fn bc1_fixture_profile() -> Profile {
    use engine::config::{AlphaPolicy, ColorTag, HeaderForm, Subtype};
    let mut p = engine::presets::PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, Subtype::Diffuse)
        .unwrap();
    p.format = Format::Bc1;
    p.color.tag = ColorTag::Unorm;
    p.header = HeaderForm::Legacy;
    p.alpha.policy = AlphaPolicy::Remove;
    p.encoder.perceptual = false;
    p
}

const LEGACY_LINKED: bcrdo::Place = bcrdo::Place {
    offset: 128,
    independent: false,
};

fn run_bc1_strong_fixture(name: &str, image: &RgbaImage, mip: usize, expected: &[u8]) {
    let fixture = Fixture::new(image);
    let mut config = colour_config("bc1", Some("strong"))
        + "color.tag = \"unorm\"\ncolor.content = \"linear\"\nheader = \"legacy\"\nmips.filter = \"box\"\n";
    if mip == 0 {
        config.push_str("mips.levels = \"none\"\n");
    }
    let plan = fixture.plan(name, &config, 1);
    let dds = fixture.export(plan);
    let parsed = read_dds(&dds).unwrap();
    let (w, h, range) = &parsed.levels[mip];
    assert_eq!((*w, *h), (image.width() >> mip, image.height() >> mip));
    assert!(
        parsed.data[range.clone()] == *expected,
        "{name}: wrong Strong mip {mip}"
    );
}

#[test]
fn bc1_strong_guard_prices_the_filtered_baseline() {
    install_table();
    let p = bc1_fixture_profile();
    let (w, h) = (12, 8);
    let image = bc1_noise(w, h, 187, 3);
    let px: Vec<_> = image.pixels().map(|p| p.0).collect();
    let filtered = filtered_reference(&px, w, h);
    let filtered_base = baseline(&filtered, w, h, &p, Bc7Route::Std);
    let off = baseline(&px, w, h, &p, Bc7Route::Std);
    let candidate = candidate(
        &filtered_base,
        &filtered,
        (w, h),
        LEGACY_LINKED,
        &p,
        STRONG_BC1,
    );
    let (filtered_frame, candidate_frame, off_frame) = (
        frame_size(&filtered_base),
        frame_size(&candidate),
        frame_size(&off),
    );
    assert_ne!(candidate, filtered_base);
    assert_eq!(candidate_frame, filtered_frame);
    assert!(candidate_frame < off_frame);
    println!("Strong guard fixture: filtered {filtered_frame}, candidate {candidate_frame}, Off {off_frame}");
    run_bc1_strong_fixture("filtered-guard", &image, 0, &filtered_base);
}

#[test]
fn bc1_strong_scores_the_filtered_input() {
    install_table();
    let p = bc1_fixture_profile();
    let (w, h) = (32, 24);
    let image = bc1_noise(w, h, 963, 1);
    let px: Vec<_> = image.pixels().map(|p| p.0).collect();
    let filtered = filtered_reference(&px, w, h);
    let base = baseline(&filtered, w, h, &p, Bc7Route::Std);
    let right = candidate(&base, &filtered, (w, h), LEGACY_LINKED, &p, STRONG_BC1);
    let wrong = candidate(&base, &px, (w, h), LEGACY_LINKED, &p, STRONG_BC1);
    let expected = kept(&base, &right);
    assert_ne!(expected, kept(&base, &wrong));
    run_bc1_strong_fixture("filtered-scoring", &image, 0, expected);
}

#[test]
fn tiny_bc1_strong_keeps_its_filtered_encode() {
    install_table();
    let p = bc1_fixture_profile();
    for (w, h) in [(2, 8), (8, 2)] {
        let (tiny, expected) = (1..120)
            .find_map(|seed| {
                let tiny = bc1_noise(w, h, seed, 1);
                let px: Vec<_> = tiny.pixels().map(|p| p.0).collect();
                let off = baseline(&px, w, h, &p, Bc7Route::Std);
                let filtered = baseline(&filtered_reference(&px, w, h), w, h, &p, Bc7Route::Std);
                (off != filtered).then_some((tiny, filtered))
            })
            .expect("need a tiny mip that distinguishes filtering");
        // Two exact box reductions recover the generated tiny pixels.
        let top = RgbaImage::from_fn(w * 4, h * 4, |x, y| *tiny.get_pixel(x / 4, y / 4));
        run_bc1_strong_fixture("filtered-tiny", &top, 2, &expected);
    }
}

#[test]
fn preview_mips_equal_export_mips_with_rdo() {
    install_table();
    // Production snaps mipmapped textures to powers of two. These retained chains
    // have an internal grid line under the export's regime and would be linked alone.
    let fixture = Fixture::new(&repeated(2048, 1024));
    for (format, form, header, offset) in [
        ("bc1", "legacy", 128, 1_310_848),
        ("bc7", "dx10", 148, 2_621_588),
    ] {
        let config = |level| {
            colour_config(format, Some(level))
                + &format!("color.tag = \"unorm\"\nheader = \"{form}\"\n")
        };
        let plan = fixture.plan(&format!("{format}-balanced"), &config("balanced"), 4);
        let job = plan.jobs[0].clone();
        let off = fixture.plan(&format!("{format}-off"), &config("off"), 4);
        let cancel = CancelToken::default();
        let off_preview = fixture.session.preview(&off.jobs[0], 512, &cancel).unwrap();
        let preview = fixture.session.preview(&job, 512, &cancel).unwrap();
        let bytes = fixture.export(plan);
        let dds = read_dds(&bytes).unwrap();
        assert_eq!(bytes.len() - dds.data.len(), header);
        let (w, h, range) = &dds.levels[2];
        assert_eq!((*w, *h, header + range.start), (512, 256, offset)); // Hand values.
        assert!(bytes.len() > lz4f::INDEPENDENT_ABOVE);
        assert!(header + dds.data.len() - range.start <= lz4f::INDEPENDENT_ABOVE);
        let next_grid = offset.next_multiple_of(65_536);
        assert!(offset < next_grid && next_grid < header + range.end);
        assert_eq!(preview.source.first_level, 2);
        assert_eq!(preview.source.first_level, off_preview.source.first_level);
        assert_eq!(preview.source.dims, off_preview.source.dims);
        assert!(!preview.rdo_skipped);
        assert!(preview
            .levels
            .iter()
            .map(Vec::as_slice)
            .eq(payload(&bytes)[2..].iter().copied()));
        assert!(
            preview.levels != off_preview.levels,
            "{format}: the retained mip bytes must exercise RDO"
        );
        let desc = engine::dds::DdsDesc {
            width: *w,
            height: *h,
            format: job.profile.format,
            srgb: false,
            header: engine::dds::resolve_header(job.profile.format, false, job.profile.header),
        };
        let expected_bytes = engine::dds::dds_bytes(&desc, &preview.levels).unwrap();
        let encoder_inputs: Vec<_> = preview
            .source
            .levels
            .iter()
            .map(|level| {
                EncoderInput::Ldr(
                    level
                        .px
                        .iter()
                        .map(|px| px.map(engine::analyse::code8))
                        .collect(),
                )
            })
            .collect();
        let expected = engine::validate::validate(&engine::validate::ValidationInput {
            bytes: &expected_bytes,
            profile: &job.profile,
            encoder_input: Some(&encoder_inputs),
            base_coverage: None,
            source_peak: None,
            expected_levels: Some(preview.levels.len() as u32),
        });
        assert_eq!(preview.validation, expected.summary);
    }
}

#[test]
fn preview_runs_rdo_and_cancels() {
    install_table();
    let fixture = Fixture::new(&repeated(128, 128));
    let plan = fixture.plan("balanced", &colour_config("bc7", Some("balanced")), 1);
    let job = plan.jobs[0].clone();
    let cancel = CancelToken::default();
    let preview = fixture.session.preview(&job, 128, &cancel).unwrap();
    let baseline = fixture
        .session
        .preview_without_rdo(&job, 128, &cancel)
        .unwrap();
    assert!(preview.levels != baseline.levels);
    let bytes = fixture.export(plan);
    assert!(preview.levels.iter().map(Vec::as_slice).eq(payload(&bytes)));
    cancel.cancel();
    assert_eq!(
        fixture
            .session
            .preview(&job, 128, &cancel)
            .unwrap_err()
            .to_string(),
        "cancelled"
    );
}

#[test]
fn preview_without_rdo_skips_only_rdo() {
    install_table();
    let fixture = Fixture::new(&repeated(256, 256));
    let plan = fixture.plan("balanced", &colour_config("bc7", Some("balanced")), 1);
    let job = plan.jobs[0].clone();
    let off = fixture.export(fixture.plan("off", &colour_config("bc7", Some("off")), 1));
    let active = fixture.export(plan);
    assert!(payload(&active) != payload(&off));
    let cancel = CancelToken::default();
    let without = fixture
        .session
        .preview_without_rdo(&job, 64, &cancel)
        .unwrap();
    assert!(without.rdo_skipped);
    assert!(without
        .levels
        .iter()
        .map(Vec::as_slice)
        .eq(payload(&off)[without.source.first_level..].iter().copied()));

    let cm = fixture.plan(
        "complex",
        &file_config("complex_material", "bc7", "strong", ""),
        1,
    );
    let job = &cm.jobs[0];
    assert_eq!(rdo::class(&job.profile), None);
    let skipped = fixture
        .session
        .preview_without_rdo(job, 64, &cancel)
        .unwrap();
    let full = fixture.session.preview(job, 64, &cancel).unwrap();
    assert!(!skipped.rdo_skipped);
    assert_eq!(skipped.levels, full.levels);
    assert_eq!(skipped.validation.passed, full.validation.passed);
}

#[test]
fn rdo_is_identical_for_any_thread_count_end_to_end() {
    install_table();
    let fixture = Fixture::new(&repeated(512, 512));
    let off = fixture.export(fixture.plan("off", &colour_config("bc7", Some("off")), 1));
    let config = colour_config("bc7", Some("balanced"));
    let one = fixture.export(fixture.plan("one", &config, 1));
    let seven = fixture.export(fixture.plan("seven", &config, 7));
    assert!(payload(&off) != payload(&one));
    assert!(one == seven);
}

fn file_config(subtype: &str, format: &str, level: &str, extra: &str) -> String {
    format!(
        "[files.\"sample.png\"]\nsubtype = \"{subtype}\"\nformat = \"{format}\"\nencoder.rdo = \"{level}\"\n{extra}"
    )
}

#[test]
fn excluded_types_are_untouched() {
    install_table();
    let fixture = Fixture::new(&repeated(64, 32));
    for (id, subtype, format, extra) in [
        ("cm", "complex_material", "bc7", ""),
        (
            "bc1-mask",
            "diffuse",
            "bc1",
            "alpha.policy = \"cutout\"\nencoder.bc1_alpha = true\n",
        ),
        (
            "perceptual",
            "diffuse",
            "bc7",
            "encoder.perceptual = true\n",
        ),
        (
            "weighted",
            "diffuse",
            "bc7",
            "encoder.bc7_weights = \"alpha4\"\n",
        ),
        ("height", "height", "bc4", ""),
        ("flow", "flow", "bc5", ""),
        ("rg", "generic_two_channel", "bc5", ""),
        ("normal", "normal", "bc5", "allow = [\"FMT-BC5-NORMAL\"]\n"),
    ] {
        let off = fixture.plan(
            &format!("{id}-off"),
            &file_config(subtype, format, "off", extra),
            1,
        );
        let strong = fixture.plan(
            &format!("{id}-strong"),
            &file_config(subtype, format, "strong", extra),
            1,
        );
        assert_eq!(rdo::class(&strong.jobs[0].profile), None, "{id}");
        assert!(
            fixture.export(off) == fixture.export(strong),
            "{id} changed bytes"
        );
    }
    let grass = Fixture::new(&RgbaImage::from_fn(32, 64, |x, y| {
        if y < 32 {
            let alpha = if (x * 7 + y * 13) % 10 < 3 { 255 } else { 0 };
            Rgba([64, 128, 38, alpha])
        } else {
            Rgba([108 + x as u8, 128, 250, 12])
        }
    }));
    let cube = Fixture::new(&repeated(96, 16));
    for (fixture, subtype, extra) in [
        (&grass, "complex_grass", ""),
        (&cube, "cubemap", "cubemap.layout = \"hstrip\"\n"),
    ] {
        let off = fixture.plan("off", &file_config(subtype, "bc7", "off", extra), 1);
        let strong = fixture.plan("strong", &file_config(subtype, "bc7", "strong", extra), 1);
        assert_eq!(rdo::class(&strong.jobs[0].profile), None);
        assert!(
            fixture.export(off) == fixture.export(strong),
            "{subtype} changed bytes"
        );
    }
    let hdr = Fixture::with_source(|root| {
        image::DynamicImage::ImageRgb32F(image::Rgb32FImage::from_fn(32, 32, |x, y| {
            image::Rgb([x as f32 / 8.0, y as f32 / 20.0, 1.5])
        }))
        .save(root.join("sample.exr"))
        .unwrap();
    });
    for format in ["bc6h_uf16", "rgba16f"] {
        let config = |level| {
            file_config("pbr_emissive", format, level, "mips.filter = \"kaiser\"\n")
                .replace("sample.png", "sample.exr")
        };
        let off = hdr.plan(&format!("{format}-off"), &config("off"), 1);
        let strong = hdr.plan(&format!("{format}-strong"), &config("strong"), 1);
        assert_eq!(rdo::class(&strong.jobs[0].profile), None);
        assert!(
            hdr.export(off) == hdr.export(strong),
            "{format} changed bytes"
        );
    }
}

#[test]
fn data_types_share_one_lambda() {
    install_table();
    let fixture = Fixture::new(&repeated(128, 128));
    for (subtype, class, lambda) in [
        ("normal", RdoClass::Bc7Normal, 1.6),
        ("msn", RdoClass::Bc7Normal, 1.6),
        ("coat_normal", RdoClass::Bc7Normal, 1.6),
        ("rmaos", RdoClass::Bc7Data, 1.3),
        ("skin_rfaos", RdoClass::Bc7Data, 1.3),
        ("generic_data", RdoClass::Bc7Data, 1.3),
    ] {
        let plan = fixture.plan(subtype, &file_config(subtype, "bc7", "balanced", ""), 1);
        assert_eq!(
            rdo::lambda(&plan.jobs[0].profile),
            Some((class, lambda)),
            "{subtype}"
        );
        if subtype == "normal" {
            let off = fixture.export(fixture.plan(
                "normal-off",
                &file_config(subtype, "bc7", "off", ""),
                1,
            ));
            assert!(payload(&off) != payload(&fixture.export(plan)));
        }
    }
}

#[test]
fn colour_types_share_one_lambda() {
    install_table();
    let fixture = Fixture::new(&repeated(128, 128));
    for (subtype, policy, expected) in [
        ("pbr_emissive", "remove", (RdoClass::Bc7Colour, 1.0)),
        ("subsurface_tint", "remove", (RdoClass::Bc7Colour, 1.0)),
        ("ui_sky", "remove", (RdoClass::Bc7Colour, 1.0)),
        ("diffuse", "blend", (RdoClass::Bc7ColourAlpha, 1.5)),
    ] {
        let extra = format!("alpha.policy = \"{policy}\"\n");
        let plan = fixture.plan(subtype, &file_config(subtype, "bc7", "balanced", &extra), 1);
        assert_eq!(
            rdo::lambda(&plan.jobs[0].profile),
            Some(expected),
            "{subtype}"
        );
        if matches!(subtype, "pbr_emissive" | "diffuse") {
            let off = fixture.export(fixture.plan(
                &format!("{subtype}-off"),
                &file_config(subtype, "bc7", "off", &extra),
                1,
            ));
            assert!(payload(&off) != payload(&fixture.export(plan)), "{subtype}");
        }
    }
}

type DecodedLevel = (u32, u32, Vec<[u8; 4]>);

fn decode(bytes: &[u8]) -> Vec<DecodedLevel> {
    let dds = read_dds(bytes).unwrap();
    dds.levels
        .iter()
        .map(|(w, h, range)| {
            let engine::decode::Decoded::Ldr(px) =
                engine::decode::decode_level(dds.format, *w, *h, &dds.data[range.clone()]).unwrap()
            else {
                panic!("expected LDR")
            };
            (*w, *h, px)
        })
        .collect()
}

#[test]
fn bc7_data_alpha_is_preserved_when_rdo_changes_the_payload() {
    install_table();
    let mut image = repeated(128, 128);
    let mut seed = 192u32;
    for pixel in image.pixels_mut() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        pixel[3] = 125 + (seed >> 30) as u8;
    }
    let fixture = Fixture::new(&image);
    let extra = "alpha.policy = \"data\"\n";
    for (subtype, class) in [
        ("diffuse", RdoClass::Bc7ColourAlpha),
        ("normal", RdoClass::Bc7Normal),
    ] {
        let off = fixture.export(fixture.plan(
            &format!("{subtype}-off"),
            &file_config(subtype, "bc7", "off", extra),
            1,
        ));
        let plan = fixture.plan(subtype, &file_config(subtype, "bc7", "strong", extra), 1);
        assert_eq!(rdo::class(&plan.jobs[0].profile), Some(class));
        let on = fixture.export(plan);
        let before = decode(&off);
        let after = decode(&on);
        let alpha_changed = before
            .iter()
            .zip(&after)
            .any(|(before, after)| before.2.iter().zip(&after.2).any(|(a, b)| a[3] != b[3]));
        assert!(!alpha_changed, "{subtype} decoded alpha changed");
        assert_ne!(
            payload(&off),
            payload(&on),
            "{subtype} RDO must trade bytes"
        );
    }
}

#[test]
fn bc7_remove_alpha_keeps_the_unguarded_rdo_bytes() {
    install_table();
    let fixture = Fixture::new(&bc1_noise(128, 128, 963, 4));
    let config = file_config("pbr_normal", "bc7", "strong", "alpha.policy = \"remove\"\n");
    let plan = fixture.plan("remove-alpha", &config, 1);
    let job = &plan.jobs[0];
    assert_eq!(rdo::class(&job.profile), Some(RdoClass::Bc7Normal));
    assert_eq!(
        job.profile.alpha.policy,
        engine::config::AlphaPolicy::Remove
    );
    let preview = fixture
        .session
        .preview(job, 128, &CancelToken::default())
        .unwrap();
    // Note NR2: the admitted cell yields its weights to RDO, so the reference mips below start from the stock encode.
    assert_eq!(
        engine::encode::route(job),
        Bc7Route::Std,
        "RDO takes an admitted pbr_normal to the stock route"
    );
    let job = job.clone();
    let bytes = fixture.export(plan);
    assert_eq!(preview.source.first_level, 0);
    check_reference_mips(&job, &preview, &bytes, false);
}

#[test]
fn hidden_colour_survives_export_mips_and_resize_without_tinting_edges() {
    let visible = [32, 176, 65, 255];
    let fixture = Fixture::new(&RgbaImage::from_fn(128, 64, |x, y| {
        Rgba(if x < 63 {
            visible
        } else {
            [if (x + y) % 2 == 0 { 0 } else { 255 }, 48, 210, 0]
        })
    }));
    for (filter, policy) in [
        ("box", "blend"),
        ("tent", "cutout"),
        ("kaiser", "cutout_blend"),
    ] {
        let config = file_config(
            "diffuse",
            "rgba8",
            "off",
            &format!("alpha.policy = '{policy}'\nmips.filter = '{filter}'\n"),
        );
        let export = |name: &str, extra: &str| {
            fixture.export(fixture.plan(
                &format!("{filter}-{name}"),
                &format!("{config}{extra}"),
                1,
            ))
        };
        let off = export("default", "");
        assert_eq!(off, export("off", "alpha.keep_hidden_color = false"));
        let off = decode(&off);
        assert_eq!(off[0].2[96], [32, 176, 65, 0]);
        let keep = "alpha.keep_hidden_color = true\n";
        let on = decode(&export("on", keep));
        assert_eq!(on[0].2[96], [0, 48, 210, 0]);
        assert_eq!(on[0].2[97], [255, 48, 210, 0]);
        for (a, b) in on[0].2.iter().zip(&off[0].2) {
            if b[3] != 0 {
                assert_eq!(a, b);
            }
        }
        let half = decode(&export(
            "half",
            &format!("{keep}resize = 'half'\nresize_floor = 1"),
        ));
        for (w, _, px) in [&on[1], &half[0]] {
            assert_eq!(*w, 64);
            assert_eq!(px[48], [188, 48, 210, 0], "{filter}");
            assert_eq!(&px[31][..3], &visible[..3], "{filter}");
        }
    }
}

fn check_hidden_edge(image: RgbaImage, check: impl Fn(&[[u8; 4]], &str)) {
    let fixture = Fixture::new(&image);
    for (filter, width) in [("box", 3), ("tent", 3), ("kaiser", 3), ("kaiser", 6)] {
        for (resize, mip) in [("none", 1), ("half", 0)] {
            let name = format!("{filter}-{width}-{resize}");
            let config = file_config(
                "diffuse",
                "rgba8",
                "off",
                &format!(
                    "alpha.policy = 'blend'\nalpha.keep_hidden_color = true\n\
                     mips.filter = '{filter}'\nmips.kaiser_width = {width}\n\
                     resize = '{resize}'\nresize_floor = 1"
                ),
            );
            let levels = decode(&fixture.export(fixture.plan(&name, &config, 1)));
            assert_eq!(levels[mip].0, 64, "{name}");
            check(&levels[mip].2, &name);
        }
    }
}

#[test]
fn hidden_red_cannot_tint_a_ringing_grey_edge() {
    let image = RgbaImage::from_fn(128, 64, |x, y| {
        Rgba(match x {
            0..=60 => [0, 0, 0, 255],
            61 | 62 if y % 2 == 0 => [128, 128, 128, 255],
            _ => [255, 0, 0, 0],
        })
    });
    check_hidden_edge(image, |px, name| {
        assert_eq!(&px[31][..3], &[128; 3], "{name}");
    });
}

#[test]
fn hidden_checks_beyond_tent_support_ignore_distant_red() {
    let image = RgbaImage::from_fn(128, 64, |x, y| {
        Rgba(if x < 64 {
            [255, 0, 0, 255]
        } else {
            let g = if (x + y) % 2 == 0 { 0 } else { 255 };
            [g, g, g, 0]
        })
    });
    check_hidden_edge(image, |px, name| {
        assert_eq!(&px[33..38], &[[188, 188, 188, 0]; 5], "{name}");
    });
}

#[test]
fn hidden_colour_is_scored_in_bc3_and_bc7_with_rdo() {
    install_table();
    let mut image = repeated(128, 128);
    for (x, _, px) in image.enumerate_pixels_mut() {
        if x >= 64 {
            px[3] = 0;
            px[0] = 144 + px[0] / 3;
            px[1] /= 3;
            px[2] = 48 + px[2] / 3;
        }
    }
    let fixture = Fixture::new(&image);
    for format in ["bc3", "bc7"] {
        let plan = |level, keep| {
            let alpha = format!(
                "alpha.policy = 'blend'\nalpha.keep_hidden_color = {keep}\nencoder.perceptual = false"
            );
            let config = file_config("diffuse", format, level, &alpha);
            fixture.plan(&format!("{format}-{level}-{keep}"), &config, 1)
        };
        let filled = fixture.export(plan("off", false));
        let off = fixture.export(plan("off", true));
        // The visible half ends on a block boundary. Both formats use 16 bytes per 4x4 block.
        let row = 128 / 4 * 16;
        for (a, b) in payload(&off)[0]
            .chunks_exact(row)
            .zip(payload(&filled)[0].chunks_exact(row))
        {
            assert_eq!(&a[..row / 2], &b[..row / 2], "{format}");
        }
        let strong = plan("strong", true);
        let preview = fixture
            .session
            .preview(&strong.jobs[0], 128, &CancelToken::default())
            .unwrap();
        let on = fixture.export(strong);
        assert_ne!(
            payload(&on)[0],
            payload(&off)[0],
            "{format} must exercise RDO"
        );
        assert_eq!(preview.levels[0], payload(&on)[0]);
        for bytes in [&off, &on] {
            for (px, src) in decode(bytes)[0].2.iter().zip(image.pixels()) {
                if src[3] == 0 {
                    assert!(
                        (0..3).all(|c| px[c].abs_diff(src[c]) <= 12),
                        "{format} {px:?} vs {src:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn cut_guard_holds_at_coverage_off() {
    install_table();
    let mut image = repeated(128, 128);
    let mut seed = 192u32;
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        pixel[3] = 122 + ((seed >> 28) as u8 + ((x + y) % 3) as u8) % 13;
    }
    let fixture = Fixture::new(&image);
    let alpha = "alpha.policy = \"cutout\"\nmips.coverage = \"off\"\n";
    let raw =
        fixture.export(fixture.plan("raw", &file_config("diffuse", "rgba8", "off", alpha), 1));
    let source = decode(&raw);
    for format in ["bc3", "bc7"] {
        let off = fixture.export(fixture.plan(
            &format!("{format}-off"),
            &file_config("diffuse", format, "off", alpha),
            1,
        ));
        let strong = fixture.export(fixture.plan(
            &format!("{format}-strong"),
            &file_config("diffuse", format, "strong", alpha),
            1,
        ));
        assert!(
            payload(&off) != payload(&strong),
            "{format} must exercise RDO"
        );
        for ((original, optimized), (w, h, reference)) in
            decode(&off).into_iter().zip(decode(&strong)).zip(&source)
        {
            let (w, h) = (*w as usize, *h as usize);
            for y in (0..h).step_by(4) {
                for x in (0..w).step_by(4) {
                    let wrong_side = |px: &[[u8; 4]]| {
                        (0..16)
                            .filter(|&i| {
                                let p = (y + i / 4).min(h - 1) * w + (x + i % 4).min(w - 1);
                                (px[p][3] >= 128) != (reference[p][3] >= 128)
                            })
                            .count()
                    };
                    assert!(
                        wrong_side(&optimized.2) <= wrong_side(&original.2),
                        "{format} {w}x{h} block {x},{y}"
                    );
                }
            }
        }
    }
}

#[test]
fn channel_guard_holds_end_to_end() {
    install_table();
    let mut image = repeated(128, 128);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let tile = (x / 4 + 3 * (y / 4)) % 7;
        let near = if tile == 0 {
            3 + ((x + y) % 4) as u8
        } else {
            0
        };
        pixel[1] = if y < 64 { near } else { 255 - near };
    }
    let fixture = Fixture::new(&image);
    let plan = fixture.plan("strong", &file_config("rmaos", "bc7", "strong", ""), 1);
    assert_eq!(plan.jobs[0].profile.encoder.channel_guard.mask(), 0b0010);
    let off = fixture.export(fixture.plan("off", &file_config("rmaos", "bc7", "off", ""), 1));
    let strong = fixture.export(plan);
    assert!(
        payload(&off) != payload(&strong),
        "the fixture must exercise RDO"
    );
    let off = decode(&off);
    let strong = decode(&strong);
    let mut exact = [0, 0];
    for ((source, before), after) in image.pixels().zip(&off[0].2).zip(&strong[0].2) {
        if matches!(source[1], 0 | 255) && source[1] == before[1] {
            exact[usize::from(source[1] == 255)] += 1;
            assert_eq!(after[1], before[1]);
        }
    }
    assert!(exact.into_iter().all(|count| count > 0));
}

#[test]
fn cancel_during_rdo_fails_the_file() {
    install_table();
    struct CancelAfterFirstMip(CancelToken);
    impl engine::events::EventSink for CancelAfterFirstMip {
        fn emit(&self, event: &engine::events::EngineEvent) {
            use engine::events::{EventKind, Stage};
            if matches!(
                event.kind,
                EventKind::Progress {
                    stage: Stage::Compress,
                    done: 1,
                    ..
                }
            ) {
                self.0.cancel();
            }
        }
    }
    let fixture = Fixture::new(&repeated(256, 256));
    let config = colour_config("bc7", Some("balanced"));
    let plan = fixture.plan("cancelled", &config, 1);
    let path = plan.jobs[0].output.clone();
    let cancel = CancelToken::default();
    let rep = Reporter::new(Arc::new(CancelAfterFirstMip(cancel.clone())), "rdo-cancel");
    let summary = fixture.session.run(plan, &rep, &cancel).unwrap();
    assert!(cancel.is_cancelled());
    assert_eq!(summary.failed, 0);
    assert_eq!(summary.converted, 0);
    assert_eq!(summary.cancelled.len(), 1);
    assert!(!path.exists());
}
