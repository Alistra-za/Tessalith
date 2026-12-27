//! Per-sub-type encode versions (DECISIONS Note DM): the guard that fails when a sub-type's encode input changes
//! without its `encode_version` arm being bumped.
use engine::analyse::code8;
use engine::api::*;
use engine::config::{Format, RdoLevel, Subtype, Target};
use engine::dds::write_atomic;
use engine::events::*;
use engine::image::Rgba32F;
use engine::manifest::{encode_version, Manifest, ENGINE_VERSION, RELEASED_ENGINE_VERSION};
use engine::policy::{AcceptSuggestions, ResolvedJob};
use engine::rdo::{self, RDO_ENCODE_ID, TABLE_SHA256};
use image::{DynamicImage, ImageBuffer, Rgb, Rgba};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU8;
use std::path::Path;
use std::sync::{Arc, Mutex};

mod rdo_support;

// The encode-input hook in run_target is process-wide.
static FIXTURE_ENCODE: Mutex<()> = Mutex::new(());

#[path = "../../bcenc/tests/support/pins.rs"]
mod pins;

use pins::{expect, Pins};

/// Sub-types no forced fixture can encode, with the reason. Each one is also listed in Note DM.
const UNGUARDED: &[(Subtype, &str)] = &[];

/// Checks `observed` (output key -> object of pinned fields) against the pins in `file` and rewrites the file when
/// the pinned map changes, field by field. A new key or field is pinned; a field whose value differs is accepted
/// only when `accept(key, field)`, else the old value stays and `changed(key)` is returned once for that key; a
/// field in the file that this run did not observe (another CPU's `payload_sha256@<isa>`) is kept; keys no longer
/// observed are dropped.
fn pin_fields(
    file: &Path,
    observed: BTreeMap<String, Value>,
    accept: &dyn Fn(&str, &str) -> bool,
    changed: &dyn Fn(&str) -> String,
) -> Vec<String> {
    let old: BTreeMap<String, Value> = match std::fs::read_to_string(file) {
        Ok(s) => serde_json::from_str(&s).unwrap(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => panic!("{}: {e}", file.display()),
    };
    let mut pins = BTreeMap::new();
    let mut failures = vec![];
    for (key, now) in observed {
        let mut entry = old
            .get(&key)
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let mut failed = false;
        for (field, v) in now.as_object().unwrap() {
            match entry.get(field) {
                Some(was) if was != v && !accept(&key, field) => failed = true,
                _ => {
                    entry.insert(field.clone(), v.clone());
                }
            }
        }
        if failed {
            failures.push(changed(&key));
        }
        pins.insert(key, Value::Object(entry));
    }
    // Compare the parsed map, not the bytes: the checkout is CRLF.
    if pins != old {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text = serde_json::to_string_pretty(&pins).unwrap() + "\n";
        write_atomic(file, text.as_bytes()).unwrap();
    }
    failures
}

/// `pin_fields` for `{ subtype, sha256 }` pins (output key -> (sub-type, hash)): a changed hash is accepted only when
/// `bumped(subtype)`.
fn check_pins(
    file: &Path,
    observed: BTreeMap<String, (Subtype, String)>,
    what: &str,
    bumped: &dyn Fn(Subtype) -> bool,
) -> Vec<String> {
    let subtypes: BTreeMap<String, Subtype> = observed
        .iter()
        .map(|(k, (st, _))| (k.clone(), *st))
        .collect();
    let observed = observed
        .into_iter()
        .map(|(k, (st, sha))| (k, json!({ "subtype": st.id(), "sha256": sha })))
        .collect();
    pin_fields(
        file,
        observed,
        &|key, field| field != "sha256" || bumped(subtypes[key]),
        &|key| {
            format!(
                "{} output changed ({what} of {key}): set its encode_version arm in \
                 crates/engine/src/manifest.rs to ENGINE_VERSION (and bump the engine version if it is \
                 still the released version)",
                subtypes[key].id()
            )
        },
    )
}

/// `pin_fields` with no change accepted: the byte-identity pins (Note FM1).
fn check_strict(file: &Path, observed: BTreeMap<String, Value>) -> Vec<String> {
    pin_fields(file, observed, &|_, _| false, &|key| {
        format!(
            "{key}: output changed. If intended, delete the key from identity.json, re-run, and name the key \
             and the reason in the Note FM item."
        )
    })
}

/// The byte-identity pin of every output `observed` names (keys carry `prefix`), read back from the DDS that
/// `run_target` wrote under `d`: sub-type, format, size and the SHA-256 of the pixel data. BC7 and BC6H bytes depend
/// on the CPU's ISA path, so their hash is keyed `payload_sha256@<isa>`.
fn identity_entries(
    d: &Path,
    prefix: &str,
    observed: &BTreeMap<String, (Subtype, String)>,
) -> BTreeMap<String, Value> {
    use engine::dds::DdsPixelFormat::*;
    observed
        .iter()
        .map(|(key, (st, _))| {
            let path = out_dir(d, prefix).join(key.strip_prefix(prefix).unwrap());
            let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let dds = engine::dds::read_dds(&bytes).unwrap();
            let by_isa = matches!(dds.format, Bc7 { .. } | Bc6hUf16 | Bc6hSf16);
            let field = if by_isa {
                format!("payload_sha256@{}", engine::manifest::dispatched_isa())
            } else {
                "payload_sha256".to_string()
            };
            let mut pin = json!({
                "subtype": st.id(),
                "format": format!("{:?}", dds.format),
                "width": dds.width,
                "height": dds.height,
            });
            pin[field] = hex::encode(Sha256::digest(&dds.data)).into();
            (key.clone(), pin)
        })
        .collect()
}

/// The alpha half (the first 8 bytes) of every 16-byte BC3 block of every level of the DDS at `path`.
fn bc3_alpha_blocks(path: &Path) -> Vec<[u8; 8]> {
    let dds = engine::dds::read_dds(&std::fs::read(path).unwrap()).unwrap();
    assert!(matches!(
        dds.format,
        engine::dds::DdsPixelFormat::Bc3 { .. }
    ));
    dds.data
        .as_chunks::<16>()
        .0
        .iter()
        .map(|b| b[..8].try_into().unwrap())
        .collect()
}

/// The `cutout_bc3_t200` pin only means something if the cutoff changes bytes: its mip 0 alpha blocks equal `bcenc`'s
/// BC3 encode with cutoff 201 (`gt` 200), and at least one of them differs from the default-cutoff (128) encode. The
/// written alpha halves are pinned under the caller's name (`pins/encode_versions/<caller>.json`); the run that wrote
/// the pin also compared them with the vendored C++ rgbcx at cutoff 201 (it left the build after commit e2423519).
fn t200_pins_the_cutoff(d: &Path) {
    let bytes = std::fs::read(out_dir(d, "cov/").join("textures/c/cutout_bc3_t200.dds")).unwrap();
    let dds = engine::dds::read_dds(&bytes).unwrap();
    let px: Vec<[u8; 4]> = rgba_near_cut().to_rgba8().pixels().map(|p| p.0).collect();
    let mut pins = Pins::open(
        &pins::test_dir("encode_versions"),
        "encode_inputs_are_pinned_or_their_type_was_bumped",
    );
    let key = "cutout_bc3_t200:stream=alpha:level=0:radius=5:cut=201";
    let mut written = pins.range(key);
    let mut differs = 0;
    for (b, blk) in encoders_sys::gather_blocks(&px, 64, 64)
        .chunks(16)
        .enumerate()
    {
        let blk: &[[u8; 4]; 16] = blk.try_into().unwrap();
        let alpha = |cut| bcenc::bc3_encode_block(blk, 5, NonZeroU8::new(cut).unwrap(), false);
        let got = &dds.data[b * 16..b * 16 + 8];
        assert_eq!(got, &alpha(201)[..8], "block {b}");
        written.update(got, 1);
        // The control: the default cutoff's alpha half.
        differs += (got != &alpha(128)[..8]) as u32;
    }
    // The control is asserted before the pin is finished, so an accept run that lost the cutoff writes nothing.
    assert!(
        differs > 0,
        "cutout_bc3_t200 is the same under the default cutoff"
    );
    pins.finish_range(key, written);
    pins.finish(&[expect(key, 64 / 4 * (64 / 4), 8)]);
}

fn out_dir(d: &Path, prefix: &str) -> std::path::PathBuf {
    d.join(format!("out-{}", prefix.trim_end_matches('/')))
}

fn bumped(st: Subtype) -> bool {
    encode_version(st) == ENGINE_VERSION && ENGINE_VERSION != RELEASED_ENGINE_VERSION
}

fn put(dir: &Path, rel: &str, img: DynamicImage) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    img.save(p).unwrap();
}

/// 64×64 RGBA gradient with varying alpha.
/// Alpha hashed over 0..=255, so blocks hold texels on both sides of a `gt` 200 test and the BC3 alpha guard has
/// something to protect (a smooth ramp or a narrow band gives the same bytes under any cutoff).
fn rgba_near_cut() -> DynamicImage {
    DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
        let h =
            (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)).wrapping_mul(2_654_435_761);
        Rgba([(x * 4) as u8, (y * 4) as u8, 90, (h >> 24) as u8])
    }))
}

fn rgba64() -> DynamicImage {
    DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
        Rgba([(x * 4) as u8, (y * 4) as u8, 90, ((x + y) * 2) as u8])
    }))
}

/// Float source for the sub-types that need one.
fn hdr64() -> DynamicImage {
    DynamicImage::ImageRgb32F(ImageBuffer::from_fn(64, 64, |x, y| {
        Rgb([4.0 * x as f32 / 63.0, 2.0 * y as f32 / 63.0, 0.25])
    }))
}

fn max_bc6h_fixture(dir: &Path) -> Vec<String> {
    let noise = |x: u32, y: u32| {
        (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)).wrapping_mul(2_654_435_761) >> 21
    };
    // Asymmetric 16-bit colour with within-block noise for the L7 value search.
    let value = DynamicImage::ImageRgb16(ImageBuffer::from_fn(64, 64, |x, y| {
        let ramp = |v| 3000 + v * 56000 / 64;
        Rgb([
            (ramp(x) + noise(x, y)) as u16,
            (ramp(y) + noise(y, x)) as u16,
            (20000 + noise(x + 7, y)) as u16,
        ])
    }));
    // The generated HDR witness from cs_max.rs, with sparse bright texels for the L5 peak search.
    let peak = DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, y| {
        let bits = noise(x + 68, y + 124);
        let low = (1 + bits % 31) as f32 / 128.0;
        let spike = if (x + 2 * y + 4).is_multiple_of(13) {
            (8 + bits % 25) as f32
        } else {
            0.0
        };
        Rgb([
            low + spike,
            low * 0.7 + spike * 0.83,
            low * 0.4 + spike * 0.37,
        ])
    }));
    put(dir, "textures/bc6h/max_value.png", value);
    put(dir, "textures/bc6h/max_peak.tif", peak);
    [
        "file:**/bc6h/max_value.png.subtype=diffuse",
        "file:**/bc6h/max_value.png.format=bc6h_uf16",
        "file:**/bc6h/max_value.png.color.tag=n/a",
        "file:**/bc6h/max_value.png.encoder.effort=max",
        "file:**/bc6h/max_peak.tif.subtype=hdr_sky",
        "file:**/bc6h/max_peak.tif.encoder.effort=max",
    ]
    .map(str::to_owned)
    .into()
}

/// Check the written first mips against their own ISPC-only controls, on the same CPU and target.
fn check_max_bc6h_refinement(jobs: &[ResolvedJob]) {
    use encoders_sys::Bc6hLevel;
    use engine::encode::{bc6h_level_for, Bc6hRoute};
    use engine::ops::{preprocess_with, SourceTransfer};
    use engine::quantize::{to_encoder_input, EncoderInput};

    assert_eq!(jobs.len(), 2);
    let mut unrefined = Vec::new();
    for (subtype, route, level) in [
        (Subtype::Diffuse, Bc6hRoute::MaxValue, Bc6hLevel::MaxValue),
        (Subtype::HdrSky, Bc6hRoute::MaxPeak, Bc6hLevel::VeryslowPeak),
    ] {
        let job = jobs
            .iter()
            .find(|job| job.profile.subtype == subtype)
            .unwrap();
        let p = &job.profile;
        assert_eq!(p.format, Format::Bc6hUf16);
        let (img, info) = engine::load::load_image(&job.input).unwrap();
        let work = preprocess_with(img, p, SourceTransfer::for_profile(&info, p));
        let chain = engine::mips::build_chain(&work, p);
        let mip = &chain[0];
        let EncoderInput::Hdr(halves) = to_encoder_input(mip, &work, p) else {
            panic!("{subtype:?} fixture did not produce half-float BC6H input");
        };
        assert_eq!(bc6h_level_for(p, &halves), route);
        let mut base = vec![0; (mip.width * mip.height) as usize];
        encoders_sys::bc6h_compress_rows(&halves, mip.width, mip.height, &mut base, level);

        let written = std::fs::read(&job.output).unwrap();
        let dds = engine::dds::read_dds(&written).unwrap();
        let (width, height, range) = dds.levels[0].clone();
        assert_eq!(
            (width, height, range.len()),
            (mip.width, mip.height, base.len())
        );
        if dds.data[range] == base {
            unrefined.push(route);
        }
    }
    assert!(
        unrefined.is_empty(),
        "BC6H Max fixtures equal their ISPC bases: {unrefined:?}"
    );
}

/// The payload `job` writes at Max from `rrefine`'s search with `items` (`rust_refine`, the kernel's oracle), on every
/// mip's own ISPC base on the CPU's path, each mip prepared as the pipeline prepares it (on a MaxValue mip, the stored
/// values before half rounding).
fn max_bc6h_reference(job: &ResolvedJob, items: encoders_sys::Bc6hRefineItems) -> Vec<u8> {
    use engine::encode::{encode_bc6h_stored_for_test, Bc6hProbeOptions, EncodeCtx};
    use engine::ops::{domain_for, preprocess_with, SourceTransfer};
    use engine::quantize::stored_rgb;

    let p = &job.profile;
    let (img, info) = engine::load::load_image(&job.input).unwrap();
    let work = preprocess_with(img, p, SourceTransfer::for_profile(&info, p));
    let options = Bc6hProbeOptions {
        rust_refine: true,
        items: Some(items),
        ..Default::default()
    };
    engine::mips::build_chain(&work, p)
        .iter()
        .flat_map(|mip| {
            encode_bc6h_stored_for_test(
                mip.px.iter().map(|q| stored_rgb(q, work.domain)),
                mip.width,
                mip.height,
                domain_for(p),
                p.encoder.effort,
                options,
                &EncodeCtx::default(),
            )
            .unwrap()
            .payload
        })
        .collect()
}

/// Note NN (plan 3.4-bc6h-ispc-refine Task 15): one conversion of `max_bc6h_fixture` writes, for each of the two
/// files, the payload of Max with the re-pick on both routes (`MaxRepick`) from `rrefine`, which differs from the Max
/// search without it.
#[test]
fn max_value_and_peak_write_the_selected_payload() {
    use encoders_sys::Bc6hRefineItems::{Max, MaxRepick};
    const FILES: [&str; 2] = ["max_value.png", "max_peak.tif"];
    let d = tempfile::tempdir().unwrap();
    let sets = max_bc6h_fixture(d.path());
    let mut req = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.overrides = sets
        .iter()
        .map(|s| engine::overrides::parse_set(s).unwrap())
        .collect();
    let e = Engine::new().unwrap();
    let cancel = CancelToken::default();
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "max-bc6h-payload");
    let plan = e.plan(req, &rep, &cancel).unwrap();
    let jobs = FILES.map(|file| {
        plan.jobs
            .iter()
            .find(|j| j.input.file_name().is_some_and(|n| n == file))
            .unwrap()
            .clone()
    });
    let summary = {
        let _encode = FIXTURE_ENCODE.lock().unwrap();
        e.run(plan, &rep, &cancel).unwrap()
    };
    assert_eq!(
        (summary.failed, summary.skipped, summary.validation_failed),
        (0, 0, 0),
        "{:#?}",
        sink.take()
    );
    for (file, job) in FILES.into_iter().zip(&jobs) {
        let written = engine::dds::read_dds(&std::fs::read(&job.output).unwrap())
            .unwrap()
            .data;
        let want = max_bc6h_reference(job, MaxRepick);
        assert_ne!(
            want,
            max_bc6h_reference(job, Max),
            "{file}: the re-pick moves no block"
        );
        assert!(
            written == want,
            "{file}: block {:?} differs from rrefine's Max + re-pick",
            written
                .chunks(16)
                .zip(want.chunks(16))
                .position(|(a, b)| a != b)
        );
    }
}

/// A 64×128 complex-grass source as complex_grass.rs builds one: top = colour with a cutout alpha, bottom = unit
/// normals with specular in alpha, so VAL-GRASS-DETECT passes.
fn grass64() -> DynamicImage {
    let w = 64;
    let mut img = Rgba32F::new(w, 2 * w, [0.0; 4]);
    for y in 0..2 * w {
        for x in 0..w {
            *img.at_mut(x, y) = if y < w {
                let a = if (x * 7 + y * 13) % 10 < 3 { 1.0 } else { 0.0 };
                [0.25, 0.5, 0.15, a]
            } else {
                let t = (x as f32 / w as f32 - 0.5) * 0.8;
                [t.sin() * 0.5 + 0.5, 0.5, t.cos() * 0.5 + 0.5, 12.0 / 255.0]
            };
        }
    }
    DynamicImage::ImageRgba8(ImageBuffer::from_fn(img.width, img.height, |x, y| {
        Rgba(img.at(x, y).map(code8))
    }))
}

fn rgb(w: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(ImageBuffer::from_fn(w, w, |x, y| {
        Rgb([(x * 4) as u8, (y * 4) as u8, 90])
    }))
}

fn flat_normal(w: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(ImageBuffer::from_fn(w, w, |_, _| Rgb([128, 128, 255])))
}

/// golden.rs `pbr_fixture`: a cs PBR set with its `_rmaos` and the roughness variance bake.
fn pbr_fixture() -> Vec<(&'static str, DynamicImage)> {
    vec![
        ("textures/pbr/rock.png", rgb(16)),
        ("textures/pbr/rock_n.png", flat_normal(16)),
        ("textures/pbr/rock_rmaos.png", rgb(16)),
    ]
}

/// A base `_n` and the `_rmaos` its bake reads, under `textures/rnm/` (the folder keeps its name: renaming it would
/// move every identity key).
fn normal_fixture(dir: &Path) {
    let p = |n: &str| format!("textures/rnm/{n}");
    put(
        dir,
        &p("iron.png"),
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(32, 32, |x, y| {
            Rgb([(x * 8) as u8, (y * 8) as u8, 255])
        })),
    );
    put(
        dir,
        &p("iron_n.png"),
        DynamicImage::ImageRgba8(ImageBuffer::from_fn(32, 32, |_, _| {
            Rgba([128, 128, 255, 255])
        })),
    );
    put(
        dir,
        &p("iron_rmaos.png"),
        DynamicImage::ImageRgba8(ImageBuffer::from_fn(32, 32, |_, _| {
            Rgba([128, 0, 255, 255])
        })),
    );
}

/// Two materials whose R rises as G falls, each on its own line, so the signed partition estimate (Note PC4) picks other
/// partitions than the stock one.
fn opposed(x: u32, y: u32) -> [u8; 3] {
    let k = (7 * x + 5 * y) % 16;
    if (x + 2 * y) % 10 < 5 {
        [20 + 8 * k, 170 - 8 * k, 60]
    } else {
        [110 + 8 * k, 250 - 8 * k, 150 + 2 * k]
    }
    .map(|c| c as u8)
}

/// The varying alpha of the Note PC6 data pins.
fn pc6_alpha(x: u32, y: u32) -> u8 {
    (40 + (x * 3 + y * 2) % 180) as u8
}

/// Byte-identity coverage the per-sub-type fixtures lack (identity.json only; encode_inputs.json does not pin it):
/// opaque BC1, a BC1 1-bit alpha cutout, BC3 and BC7 colour with a cutout alpha (box mips) and with a blend alpha, a
/// BC3 cutout at alpha.threshold 200, a mirrored, quarter-turned and blurred BC1 cube, a BC3 cutout with the alpha-weighted tent, a BC3 cutout and a BC3 blend with the alpha-weighted Kaiser, a two-size `_rmaos` pack, an `_rmaos` pack read from G (and its R twin), an opaque `_rmaos` and generic data map at Max (`max_rmaos`, `max_generic`), the Note PC6 maps at Max (`max_rmaos_data`, `max_generic_data`, `max_skin_data`, `max_complex_data` with varying alpha; `max_skin`, `max_complex` opaque), a Gray R8, plus BC4 and BC5. Returns the
/// `[files]` overrides.
fn coverage_fixture(dir: &Path) -> Vec<String> {
    let mut sets = vec![];
    let mut add = |name: &str, img: DynamicImage, fields: &[&str]| {
        put(dir, &format!("textures/c/{name}.png"), img);
        for f in fields {
            sets.push(format!("file:**/c/{name}.png.{f}"));
        }
    };
    // 0/255 checker alpha for the cutout policy; `rgba64` is the smooth ramp for blend.
    let checker = || {
        DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
            let a = if (x / 4 + y / 4) % 2 == 0 { 255 } else { 0 };
            Rgba([(x * 4) as u8, (y * 4) as u8, 90, a])
        }))
    };
    // BC1 stores no alpha (FMT-BC1-ALPHA), so it gets an opaque source; with `encoder.bc1_alpha` it keeps 1-bit alpha.
    add("opaque_bc1", rgb(64), &["subtype=diffuse", "format=bc1"]);
    // FM42: the same source with perceptual (Rec.709-weighted) BC1.
    add(
        "perceptual_bc1",
        rgb(64),
        &["subtype=diffuse", "format=bc1", "encoder.perceptual=true"],
    );
    add(
        "cutout_bc1",
        checker(),
        &[
            "subtype=diffuse",
            "format=bc1",
            "alpha.policy=cutout",
            "encoder.bc1_alpha=true",
            "mips.filter=box",
        ],
    );
    for f in ["bc3", "bc7"] {
        let fmt = format!("format={f}");
        add(
            &format!("cutout_{f}"),
            checker(),
            &[
                "subtype=diffuse",
                &fmt,
                "alpha.policy=cutout",
                "mips.filter=box",
            ],
        );
        add(
            &format!("blend_{f}"),
            rgba64(),
            &["subtype=diffuse", &fmt, "alpha.policy=blend"],
        );
    }
    // An alpha cutout scattered around threshold 200: the BC3 alpha guard keeps texels across 201, not 128 (Note FM).
    add(
        "cutout_bc3_t200",
        rgba_near_cut(),
        &[
            "subtype=diffuse",
            "format=bc3",
            "alpha.policy=cutout",
            "alpha.threshold=200",
            "mips.filter=box",
        ],
    );
    // The alpha-weighted tent (Note FM28): the checker cutout with `mips.filter = tent`.
    add(
        "cutout_bc3_tent",
        checker(),
        &[
            "subtype=diffuse",
            "format=bc3",
            "alpha.policy=cutout",
            "mips.filter=tent",
        ],
    );
    // The alpha-weighted Kaiser (Note NQ1): the same cutout, and the blend ramp, with `mips.filter = kaiser`.
    add(
        "cutout_bc3_kaiser",
        checker(),
        &[
            "subtype=diffuse",
            "format=bc3",
            "alpha.policy=cutout",
            "mips.filter=kaiser",
        ],
    );
    add(
        "blend_bc3_kaiser",
        rgba64(),
        &[
            "subtype=diffuse",
            "format=bc3",
            "alpha.policy=blend",
            "mips.filter=kaiser",
        ],
    );
    // `_SRGB`-tagged BC1 and BC3 (pbr_albedo is the cs sub-type that carries the tag), an opaque and a blend source.
    add("srgb_bc1", rgb(64), &["subtype=pbr_albedo", "format=bc1"]);
    add(
        "srgb_bc3",
        rgba64(),
        &["subtype=pbr_albedo", "format=bc3", "alpha.policy=blend"],
    );
    // A non-square gradient: BC1 and BC3 with a 2:1 mip chain.
    let wide = DynamicImage::ImageRgb8(ImageBuffer::from_fn(32, 16, |x, y| {
        Rgb([(x * 8) as u8, (y * 14) as u8, ((x * y) % 256) as u8])
    }));
    add(
        "wide_bc1",
        wide.clone(),
        &["subtype=diffuse", "format=bc1", "mips.filter=box"],
    );
    add(
        "wide_bc3_noalpha",
        wide,
        &["subtype=diffuse", "format=bc3", "mips.filter=box"],
    );
    add(
        "wide_bc3",
        DynamicImage::ImageRgba8(ImageBuffer::from_fn(32, 16, |x, y| {
            Rgba([
                (y * 15) as u8,
                (x * 7) as u8,
                ((x * y) % 256) as u8,
                (x * 8) as u8,
            ])
        })),
        &[
            "subtype=diffuse",
            "format=bc3",
            "mips.filter=box",
            "alpha.policy=blend",
        ],
    );
    add("gray_bc4", rgb(64), &["subtype=height", "format=bc4"]);
    // Note FM38: 24-bit RGB (legacy header, B, G, R bytes), square and with a 2:1 mip chain.
    add("opaque_rgb8", rgb(64), &["subtype=diffuse", "format=rgb8"]);
    add(
        "wide_rgb8",
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(32, 16, |x, y| {
            Rgb([(x * 8) as u8, (y * 14) as u8, ((x * y) % 256) as u8])
        })),
        &["subtype=diffuse", "format=rgb8", "mips.filter=box"],
    );
    // Note FM39: an `_rmaos` whose data alpha is constant 255, on BC1. It takes the `remove` path, so its bytes are
    // the `opaque_bc1` kind (the `rmaos` arm of `encode_version` covers the verdict).
    add(
        "rmaos_bc1_data255",
        DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
            Rgba([(x * 4) as u8, (y * 4) as u8, 90, 255])
        })),
        &["subtype=rmaos", "format=bc1", "alpha.policy=data"],
    );
    // Note NF2: the same `_rmaos` with channel-weighted BC1.
    add(
        "channel_bc1",
        DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
            Rgba([(x * 4) as u8, (y * 4) as u8, 90, 255])
        })),
        &[
            "subtype=rmaos",
            "format=bc1",
            "alpha.policy=data",
            "encoder.bc1_weights=channel",
        ],
    );
    // Note FM37: the Gray sub-type as R8, red read from an RGB source (its BC4 form is the forced `gray` fixture).
    add("gray_r8", rgb(64), &["subtype=gray", "format=r8"]);
    // A normal cannot be BC5 (FMT-BC5-NORMAL), so BC5 is a two-channel map.
    add(
        "rg_bc5",
        rgb(64),
        &["subtype=generic_two_channel", "format=bc5"],
    );
    // Note FM29: an NPOT source written at its power-of-two size (1000 enlarged to 1024), and a 512 height map that
    // `resize = "half"` takes to its 256 floor.
    add(
        "npot_1000_bc1",
        rgb(1000),
        &["subtype=diffuse", "format=bc1", "mips.filter=box"],
    );
    add("height_half", rgb(512), &["subtype=height", "resize=half"]);
    // Note FM44: a 128 normal halved relative to its set's 64 diffuse (slot 1) is written at 32, not its own half 64.
    add("relhalf", rgb(64), &["subtype=diffuse", "format=bc1"]);
    add(
        "relhalf_n",
        DynamicImage::ImageRgb8(ImageBuffer::from_pixel(128, 128, Rgb([128, 128, 255]))),
        &[
            "subtype=normal",
            "resize=half",
            "resize_floor=16",
            "resize_relative_to=slot1",
        ],
    );
    // Note NL: a smooth hemisphere bump of unit directions, RGB only, so an opaque `normal` (`alpha.policy = remove`)
    // at Default: an admitted A1 route, pinned here only.
    add(
        "a1_tangent_n",
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| {
            let (dx, dy) = ((f64::from(x) - 31.5) / 40.0, (f64::from(y) - 31.5) / 40.0);
            let (nx, ny) = (0.6 * dx, 0.6 * dy);
            let nz = (1.0 - nx * nx - ny * ny).sqrt();
            Rgb([nx, ny, nz].map(|c| (127.5 + 127.5 * c).round() as u8))
        })),
        &["subtype=normal"],
    );
    // Note PC4: opaque data maps at Max, pinned here only. The tune differs between the two types.
    let max = "encoder.effort=max";
    add(
        "max_rmaos",
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| Rgb(opposed(x, y)))),
        &["subtype=rmaos", max],
    );
    add(
        "max_generic",
        DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
            let [r, g, b] = opposed(x, y);
            Rgba([r, g, b, 255])
        })),
        &["subtype=generic_data", max],
    );
    // Note PC6: the same two lines with a varying alpha (data) on the four types, and opaque `skin_rfaos` and complex
    // `_m` (RGB, `remove`), the two whose opaque route is new.
    let with_alpha = || {
        DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
            let [r, g, b] = opposed(x, y);
            Rgba([r, g, b, pc6_alpha(x, y)])
        }))
    };
    let opposed_rgb =
        || DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| Rgb(opposed(x, y))));
    for (name, subtype) in [
        ("max_rmaos_data", "rmaos"),
        ("max_generic_data", "generic_data"),
        ("max_skin_data", "skin_rfaos"),
        ("max_complex_data", "complex_material"),
    ] {
        add(
            name,
            with_alpha(),
            &[&format!("subtype={subtype}"), "alpha.policy=data", max],
        );
    }
    for (name, subtype) in [
        ("max_skin", "skin_rfaos"),
        ("max_complex", "complex_material"),
    ] {
        add(
            name,
            opposed_rgb(),
            &[&format!("subtype={subtype}"), "alpha.policy=remove", max],
        );
    }
    // Note NR3a, NR3b: a PBR Landscape set whose `_n` carries a varying alpha. It is typed `pbr_normal` by the pick,
    // loses the alpha (Q9) and takes the weighted route.
    put(dir, "textures/landscape/rock.png", rgb(64));
    put(
        dir,
        "textures/landscape/rock_n.png",
        DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
            let (dx, dy) = ((f64::from(x) - 31.5) / 40.0, (f64::from(y) - 31.5) / 40.0);
            let (nx, ny) = (0.6 * dx, 0.6 * dy);
            let nz = (1.0 - nx * nx - ny * ny).sqrt();
            let [r, g, b] = [nx, ny, nz].map(|c| (127.5 + 127.5 * c).round() as u8);
            Rgba([r, g, b, (40 + (x * 3 + y * 2) % 180) as u8])
        })),
    );
    put(dir, "textures/landscape/rock_rmaos.png", rgb(64));
    // Note FM30: a pack of two sizes. The 32x32 AO is enlarged to the roughness map's 64x64 (the `_rmaos` is BC7).
    let ramp = |w: u32| {
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(w, w, |x, y| {
            let v = ((x + y) * 255 / (2 * (w - 1))) as u8;
            Rgb([v, v, v])
        }))
    };
    add("twosize_roughness", ramp(64), &[]);
    add("twosize_ao", ramp(32), &[]);
    // Note FM36: a pack whose roughness holds its value in G (R is 0), read with `channels.grayscale_source = "g"`.
    // `rpick` is the same pack under the default R pick, so the two pins differ only if the override took effect.
    for name in ["gpick", "rpick"] {
        let g = DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| {
            Rgb([0, ((x + y) * 2) as u8, 0])
        }));
        add(&format!("{name}_roughness"), g, &[]);
        add(&format!("{name}_ao"), ramp(64), &[]);
    }
    // Notes NU6, NU7: a 6:1 strip of 16-px faces, each face its own gradient, mirrored, turned a quarter and blurred.
    add(
        "cube_mirror_yaw_blur",
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(96, 16, |x, y| {
            Rgb([
                (x * 2 + y) as u8,
                (y * 15) as u8,
                (x / 16 * 40 + x % 16 * 3) as u8,
            ])
        })),
        &[
            "subtype=cubemap",
            "format=bc1",
            "cubemap.mirror=true",
            "cubemap.yaw=90",
            "cubemap.blur=0.35",
        ],
    );
    sets.push("file:**/c/gpick_rmaos.png.channels.grayscale_source=g".into());
    // Note SG: BC5 is the PBR default; this key pins the weighted BC7 route.
    sets.push("file:**/landscape/rock_n.png.format=bc7".into());
    sets
}

/// A tangent vector of length 0.5 to 0.8 whose direction and length change from texel to texel, as codes, so a path
/// that keeps the authored length and one that renormalizes write different values.
fn short_vector(x: u32, y: u32) -> [u8; 3] {
    let nx = 0.6 * (f64::from(x) * 0.7 + f64::from(y) * 0.3).sin();
    let ny = 0.6 * (f64::from(x) * 0.4 - f64::from(y) * 0.9).cos();
    let nz = (1.0 - nx * nx - ny * ny).sqrt();
    let len = 0.5 + 0.3 * f64::from((x + 3 * y) % 8) / 7.0;
    [nx, ny, nz].map(|c| (127.5 + 127.5 * c * len).round() as u8)
}

fn short_normal() -> DynamicImage {
    DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| Rgb(short_vector(x, y))))
}

/// A unit bump left of x = 32 and flat +Z right of it, so the 2x2 footprints of mip 1 hold both zero and non-zero
/// variance.
fn half_bump() -> DynamicImage {
    DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| {
        if x >= 32 {
            return Rgb([128, 128, 255]);
        }
        let nx = 0.6 * (f64::from(x) * 1.3 + f64::from(y) * 0.7).sin();
        let ny = 0.6 * (f64::from(x) * 0.9 - f64::from(y) * 1.1).cos();
        let nz = (1.0 - nx * nx - ny * ny).sqrt();
        Rgb([nx, ny, nz].map(|c| (127.5 + 127.5 * c).round() as u8))
    }))
}

/// A complex material `_m`: metal 64, gloss varying per texel, B a ramp (its smallest mip stays coloured).
fn complex_m() -> DynamicImage {
    DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| {
        Rgb([64, (60 + (x * 5 + y * 3) % 150) as u8, (x * 3) as u8])
    }))
}

/// The coat roughness (A) of the coat fixtures.
fn coat_alpha(x: u32, y: u32) -> u8 {
    (30 + (x * 7 + y * 5) % 200) as u8
}

/// Byte-identity pins for the normal and channel paths the sub-type and coverage fixtures leave unpinned, under
/// `textures/f/`: tangent `normal`, `coat_normal`, `detail_normal` and `skin_wet` with `mips.normal_base = keep`, a
/// coat self-bake, a BC5 `pbr_normal` with a real `_rmaos` bake, an opaque `skin_detail` (BC5), and a complex `_m`
/// with and without the opt-in gloss bake.
fn family_fixture(dir: &Path) {
    let p = |n: &str| format!("textures/f/{n}.png");
    for name in ["keep_n", "detail_keep", "wet_keep", "detail_opaque"] {
        put(dir, &p(name), short_normal());
    }
    for name in ["coat_keep", "coat_bake"] {
        put(
            dir,
            &p(name),
            DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
                let [r, g, b] = short_vector(x, y);
                Rgba([r, g, b, coat_alpha(x, y)])
            })),
        );
    }
    put(dir, &p("bumpy_n"), short_normal());
    put(
        dir,
        &p("bumpy_rmaos"),
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| {
            Rgb([(40 + x * 2 + y) as u8, 0, 200])
        })),
    );
    for set in ["gloss", "plain"] {
        put(dir, &p(set), rgb(64));
        put(dir, &p(&format!("{set}_n")), half_bump());
        put(dir, &p(&format!("{set}_m")), complex_m());
    }
}

/// The `[files]` overrides of `family_fixture`; with `bake` false its three bakes are switched off (the control plan).
fn family_sets(bake: bool) -> Vec<String> {
    let mut sets: Vec<String> = [
        "keep_n.png.mips.normal_base=keep",
        "coat_keep.png.subtype=coat_normal",
        "coat_keep.png.mips.normal_base=keep",
        "coat_bake.png.subtype=coat_normal",
        "detail_keep.png.subtype=detail_normal",
        "detail_keep.png.mips.normal_base=keep",
        "wet_keep.png.subtype=skin_wet",
        "wet_keep.png.mips.normal_base=keep",
        "detail_opaque.png.subtype=skin_detail",
        "bumpy_n.png.format=bc5",
        "gloss_m.png.subtype=complex_material",
        "plain_m.png.subtype=complex_material",
    ]
    .iter()
    .map(|s| format!("file:**/f/{s}"))
    .collect();
    // The `_rmaos` and coat bakes are the built-in default (Note PU).
    let mips: &[&str] = if bake {
        &[
            "gloss_m.png.mips.variance_bake=true",
            "coat_bake.png.mips.variance_bake=true",
        ]
    } else {
        &[
            "coat_keep.png.mips.variance_bake=false",
            "coat_bake.png.mips.variance_bake=false",
            "bumpy_rmaos.png.mips.variance_bake=false",
        ]
    };
    sets.extend(mips.iter().map(|s| format!("file:**/f/{s}")));
    sets
}

/// The premises of the `family_fixture` pins: each output's written format, resolved sub-type and bake attachment,
/// and a decoded or prepared value that only its intended path gives.
fn check_family_fixtures(d: &Path, identity: &BTreeMap<String, Value>) {
    use engine::config::NormalBase;
    use engine::dds::DdsPixelFormat;
    let plan = |bake| {
        Engine::new()
            .unwrap()
            .plan(
                fixture_request(d, &family_sets(bake), Target::Cs, "fam-plan/"),
                &Reporter::new(Arc::new(NullSink), "family"),
                &CancelToken::default(),
            )
            .unwrap()
    };
    let (on, off) = (plan(true), plan(false));
    let job = |p: &'_ Plan, name: &str| -> ResolvedJob {
        p.jobs
            .iter()
            .find(|j| j.input.ends_with(format!("{name}.png")))
            .unwrap_or_else(|| panic!("no job for {name}"))
            .clone()
    };
    let session = engine::session::Session::new().unwrap();
    let chain = |j: &ResolvedJob| {
        let c = session
            .preview_source(j, 16384, &CancelToken::default())
            .unwrap();
        assert_eq!(c.first_level, 0);
        c.levels
    };
    let bc7 = format!("{:?}", DdsPixelFormat::Bc7 { srgb: false });
    let bc5 = format!("{:?}", Format::Bc5.pixel_format(false));
    for (name, subtype, format) in [
        ("keep_n", Subtype::Normal, &bc7),
        ("coat_keep", Subtype::CoatNormal, &bc7),
        ("coat_bake", Subtype::CoatNormal, &bc7),
        ("detail_keep", Subtype::DetailNormal, &bc7),
        ("wet_keep", Subtype::SkinWet, &bc7),
        ("detail_opaque", Subtype::SkinDetail, &bc5),
        ("bumpy_n", Subtype::PbrNormal, &bc5),
        ("bumpy_rmaos", Subtype::Rmaos, &bc7),
        ("gloss_m", Subtype::ComplexMaterial, &bc7),
        ("plain_m", Subtype::ComplexMaterial, &bc7),
    ] {
        let pin = &identity[&format!("fam/textures/f/{name}.dds")];
        assert_eq!(
            (pin["subtype"].as_str(), pin["format"].as_str()),
            (Some(subtype.id()), Some(format.as_str())),
            "{name}"
        );
        assert_eq!(job(&on, name).profile.subtype, subtype, "{name}");
    }
    let len = |p: [f32; 4]| p[..3].iter().map(|c| c * c).sum::<f32>().sqrt();
    let authored = |x: u32, y: u32| {
        let v = short_vector(x, y).map(|c| f32::from(c) / 127.5 - 1.0);
        (v, v.iter().map(|c| c * c).sum::<f32>().sqrt())
    };
    // Keep: mip 0 holds the authored length. Tangent and coat carry the mean length into mip 1; detail and wet
    // renormalize it.
    for (name, lower_kept) in [
        ("keep_n", true),
        ("coat_keep", true),
        ("detail_keep", false),
        ("wet_keep", false),
    ] {
        let j = job(&on, name);
        assert_eq!(j.profile.mips.normal_base, NormalBase::Keep, "{name}");
        assert!(j.bake.is_none(), "{name}");
        let c = chain(&j);
        for y in 0..64 {
            for x in 0..64 {
                let got = len(c[0].at(x, y));
                assert!(
                    (got - authored(x, y).1).abs() < 0.01,
                    "{name} mip 0 ({x},{y}): length {got}"
                );
            }
        }
        let shortest = c[1].px.iter().map(|&p| len(p)).fold(f32::MAX, f32::min);
        assert_eq!(
            shortest < 0.9,
            lower_kept,
            "{name} mip 1 shortest {shortest}"
        );
    }
    // The coat self-bake (the built-in default under keep, explicit on `coat_bake`) raises the coat roughness (A) of
    // some mip 1 texel over the unbaked chain.
    for name in ["coat_keep", "coat_bake"] {
        let j = job(&on, name);
        assert!(j.profile.bakes_variance(), "{name}");
        assert!(j.bake.is_none(), "{name}");
        let (baked, plain) = (chain(&j), chain(&job(&off, name)));
        assert!(baked[0].px == plain[0].px, "{name} mip 0 bakes nothing");
        assert!(
            baked[1]
                .px
                .iter()
                .zip(&plain[1].px)
                .any(|(b, p)| b[3] > p[3] + 2.0 / 255.0),
            "{name} mip 1 alpha unbaked"
        );
    }
    // BC5 rebuilds Z, so the written X and Y are the unit direction's, not the authored codes.
    for name in ["detail_opaque", "bumpy_n"] {
        assert!(job(&on, name).bake.is_none(), "{name}");
        let dds = engine::dds::read_dds(
            &std::fs::read(out_dir(d, "fam/").join(format!("textures/f/{name}.dds"))).unwrap(),
        )
        .unwrap();
        let (w, h, r) = dds.levels[0].clone();
        let engine::decode::Decoded::Ldr(px) =
            engine::decode::decode_level(dds.format, w, h, &dds.data[r]).unwrap()
        else {
            panic!("{name}: LDR expected")
        };
        let (mut unit, mut kept) = (0.0, 0.0);
        for (i, t) in px.iter().enumerate() {
            let (x, y) = (i as u32 % 64, i as u32 / 64);
            let (v, l) = authored(x, y);
            for c in 0..2 {
                unit += (f32::from(t[c]) - (v[c] / l + 1.0) * 127.5).abs();
                kept += (f32::from(t[c]) - (v[c] + 1.0) * 127.5).abs();
            }
        }
        let n = (px.len() * 2) as f32;
        assert!(
            unit / n <= 5.0 && kept / n >= 12.0,
            "{name}: mean error to unit {}, to authored {}",
            unit / n,
            kept / n
        );
    }
    assert_eq!(
        on.shaders[&job(&on, "bumpy_n").set_key].shader,
        engine::shader::Shader::Pbr,
        "{:?}",
        on.shaders
    );
    // The `_rmaos` bakes the BC5 `_n`'s variance: some mip 1 roughness is above the unbaked chain's.
    let j = job(&on, "bumpy_rmaos");
    assert!(j.bake.as_ref().unwrap().normal.ends_with("bumpy_n.png"));
    let unbaked = job(&off, "bumpy_rmaos");
    assert!(unbaked.bake.is_none());
    let (baked, plain) = (chain(&j), chain(&unbaked));
    assert!(
        baked[1]
            .px
            .iter()
            .zip(&plain[1].px)
            .any(|(b, p)| b[0] > p[0] + 2.0 / 255.0),
        "rmaos mip 1 roughness unbaked"
    );
    // The gloss bake lowers G on the bumpy half and leaves the flat half bit for bit; without the opt-in the `_m`
    // has no bake and its mip 1 G is 1 - √(mean (1 - g)²) (Note PS3).
    let j = job(&on, "gloss_m");
    assert!(j.bake.as_ref().unwrap().normal.ends_with("gloss_n.png"));
    let (baked, plain) = (chain(&j), chain(&job(&off, "gloss_m")));
    let (b, u) = (&baked[1], &plain[1]);
    let mut lowered = 0;
    for y in 0..32 {
        for x in 0..32 {
            let (bg, ug) = (b.at(x, y)[1], u.at(x, y)[1]);
            if x >= 16 {
                assert_eq!(bg, ug, "flat gloss at ({x},{y})");
            } else {
                lowered += u32::from(bg < ug - 2.0 / 255.0);
            }
        }
    }
    assert!(lowered > 0, "gloss mip 1 unbaked");
    let j = job(&on, "plain_m");
    assert!(j.bake.is_none());
    let c = chain(&j);
    let src = complex_m().to_rgb8();
    let r2 = |x: u32, y: u32| (1.0 - f64::from(src.get_pixel(x, y)[1]) / 255.0).powi(2);
    // A footprint across the G wrap (206, 61, 209, 64): its box mean is 135 codes, its r² mean about 115.
    let want = 1.0 - ((r2(28, 2) + r2(29, 2) + r2(28, 3) + r2(29, 3)) / 4.0).sqrt();
    assert!(
        (f64::from(c[1].at(14, 1)[1]) - want).abs() < 1e-4,
        "plain gloss mip 1 {} vs the r² mean {want}",
        c[1].at(14, 1)[1]
    );
}

/// Sub-types vanilla refuses (CFG-UNAVAILABLE: cs-only, Note DM2), so the vanilla run cannot pin them; the cs run
/// does.
const CS_ONLY: &[Subtype] = &[
    Subtype::PbrAlbedo,
    Subtype::PbrEmissive,
    Subtype::PbrSubsurface,
    Subtype::PbrFuzz,
    Subtype::PbrNormal,
    Subtype::CoatNormal,
    Subtype::Rmaos,
    Subtype::SkinRfaos,
    Subtype::Flow,
    Subtype::HdrSky,
    Subtype::SkinAlbedo,
    Subtype::SkinSk,
    Subtype::SkinWet,
    Subtype::SkinDetail,
    Subtype::HairNormalFlow,
];

fn fixture_request(d: &Path, sets: &[String], target: Target, prefix: &str) -> BatchRequest {
    let mut req = BatchRequest::new(vec![d.join("in")], out_dir(d, prefix), target);
    req.validate = true;
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.on_existing = OnExisting::Overwrite;
    req.overrides = sets
        .iter()
        .map(|s| engine::overrides::parse_set(s).unwrap())
        .collect();
    req
}

/// Runs the fixture in `d/in` under `target` into `d/out-<prefix>` and returns the summary, the skip and fail
/// events, and the encode-input hashes keyed `<prefix><output key>`.
fn run_target(
    d: &Path,
    sets: &[String],
    target: Target,
    prefix: &str,
) -> (
    BatchSummary,
    Vec<EngineEvent>,
    BTreeMap<String, (Subtype, String)>,
) {
    let hooks = tempfile::tempdir().unwrap();
    let req = fixture_request(d, sets, target, prefix);
    let _encode = FIXTURE_ENCODE.lock().unwrap();
    std::env::set_var("SDC_TEST_ENCODE_INPUT_DIR", hooks.path());
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "encode-versions");
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    let max_jobs = (prefix == "max/").then(|| plan.jobs.clone());
    let summary = e.run(plan, &rep, &CancelToken::default()).unwrap();
    std::env::remove_var("SDC_TEST_ENCODE_INPUT_DIR");
    let events: Vec<_> = sink
        .take()
        .into_iter()
        .filter(|e| {
            matches!(
                e.kind,
                EventKind::FileFailed { .. } | EventKind::FileSkipped { .. }
            )
        })
        .collect();
    if let Some(jobs) = max_jobs {
        assert_eq!(
            (summary.failed, summary.skipped, summary.validation_failed),
            (0, 0, 0),
            "{events:#?}"
        );
        check_max_bc6h_refinement(&jobs);
    }
    let mut observed = BTreeMap::new();
    for f in std::fs::read_dir(hooks.path()).unwrap() {
        let f = f.unwrap().path();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        let st: Subtype = serde_json::from_value(v["subtype"].clone()).unwrap();
        let name = f.file_name().unwrap().to_str().unwrap();
        let key = name.strip_suffix(".json").unwrap().replace('~', "/");
        observed.insert(
            format!("{prefix}{key}"),
            (st, v["sha256"].as_str().unwrap().to_string()),
        );
    }
    (summary, events, observed)
}

#[test]
fn encode_inputs_are_pinned_or_their_type_was_bumped() {
    if engine::manifest::dispatched_isa() == "avx512" {
        assert!(
            std::env::var("SDC_TEST_AVX512").as_deref() == Ok("1"),
            "this test binary was built without encoders-sys/test-hooks: the BC7 and BC6H pins need the AVX2 path"
        );
        eprintln!("skipped: identity.json holds no AVX-512 pins");
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let mut sets = vec![];
    for st in Subtype::ALL {
        use Subtype::*;
        let id = st.id();
        let (file, img) = match st {
            HdrSky => (format!("{id}.hdr"), hdr64()),
            ComplexGrass => (format!("{id}.png"), grass64()),
            // These store no alpha: an alpha source is blocked by LOSS-ALPHA-DATA.
            PbrEmissive | Glow | SubsurfaceTint | BacklightTint | Msn | Envmask | Flow | Height
            | MsnSpecular | GenericTwoChannel | SkinSk | ProjectedNoise | Gray => {
                (format!("{id}.png"), rgb(64))
            }
            // DECISIONS DS8: a one-file cube needs a layout, so a 6:1 h-strip of 64-px faces.
            Cubemap => (
                format!("{id}.png"),
                DynamicImage::ImageRgb8(ImageBuffer::from_fn(384, 64, |x, y| {
                    Rgb([(x * 4) as u8, (y * 4) as u8, 90])
                })),
            ),
            _ => (format!("{id}.png"), rgba64()),
        };
        put(d.path(), &format!("textures/h/{file}"), img);
        sets.push(format!("file:**/h/{file}.subtype={id}"));
        // The mesh decides these alphas, so a forced sub-type still needs the meaning given.
        if st.alpha_from_mesh() && st != ComplexGrass {
            sets.push(format!("file:**/h/{file}.alpha.policy=blend"));
        }
    }
    // Note SG: BC5 is the PBR default; `pbr_n.dds` pins the weighted BC7 cell (Note NL6).
    sets.push("file:**/h/pbr_normal.png.format=bc7".into());
    for (rel, img) in pbr_fixture() {
        put(d.path(), rel, img);
    }
    normal_fixture(d.path());
    // Note NR3b: an opaque `normal` (alpha removed) takes the weighted route on Vanilla too.
    put(
        d.path(),
        "textures/vn/opaque_n.png",
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| {
            let (dx, dy) = ((f64::from(x) - 31.5) / 40.0, (f64::from(y) - 31.5) / 40.0);
            let (nx, ny) = (0.6 * dx, 0.6 * dy);
            let nz = (1.0 - nx * nx - ny * ny).sqrt();
            Rgb([nx, ny, nz].map(|c| (127.5 + 127.5 * c).round() as u8))
        })),
    );
    sets.push("file:**/vn/opaque_n.png.subtype=normal".into());
    let guarded = || {
        Subtype::ALL
            .into_iter()
            .filter(|st| UNGUARDED.iter().all(|(u, _)| u != st))
    };
    let seen = |o: &BTreeMap<String, (Subtype, String)>| -> BTreeSet<Subtype> {
        o.values().map(|(st, _)| *st).collect()
    };

    let (summary, events, mut observed) = run_target(d.path(), &sets, Target::Cs, "");
    // Every fixture encodes and passes validation, so each pin covers the passing path (complex_grass included).
    assert_eq!(
        (summary.failed, summary.skipped, summary.validation_failed),
        (0, 0, 0),
        "{events:#?}"
    );
    assert_eq!(
        seen(&observed),
        guarded().collect(),
        "sub-types with a cs encode-input pin"
    );
    let mut identity = identity_entries(d.path(), "", &observed);

    // Vanilla has its own pixel paths (packing arms, no PBR), so it is pinned too, under `vanilla/`.
    let (summary, events, vanilla) = run_target(d.path(), &sets, Target::Vanilla, "vanilla/");
    assert_eq!(
        (summary.failed, summary.validation_failed),
        (0, 0),
        "{events:#?}"
    );
    // Only the cs-only sub-types are refused: their forced fixtures are skipped with CFG-UNAVAILABLE.
    let refused: BTreeSet<String> = events
        .iter()
        .map(|e| match &e.kind {
            EventKind::FileSkipped { code: Some(c), .. } if c.as_str() == "CFG-UNAVAILABLE" => {
                // A forced fixture by its sub-type id, any other file by its path under `in/`.
                let p = e.path.clone().unwrap_or_default().replace('\\', "/");
                let rel = p.rsplit_once("/in/").map_or(p.as_str(), |(_, r)| r);
                rel.strip_prefix("textures/h/")
                    .map_or(rel.to_string(), |f| {
                        f.split('.').next().unwrap().to_string()
                    })
            }
            _ => panic!("unexpected vanilla event: {e:#?}"),
        })
        .collect();
    // The two `_rmaos` fixture members are cs-only rmaos as well.
    let mut want_refused: BTreeSet<String> = CS_ONLY.iter().map(|st| st.id().to_string()).collect();
    want_refused.extend([
        "textures/pbr/rock_rmaos.png".into(),
        "textures/rnm/iron_rmaos.png".into(),
    ]);
    assert_eq!(refused, want_refused, "vanilla refusals: {refused:#?}");
    assert_eq!(
        seen(&vanilla),
        guarded().filter(|st| !CS_ONLY.contains(st)).collect(),
        "sub-types with a vanilla encode-input pin"
    );
    identity.extend(identity_entries(d.path(), "vanilla/", &vanilla));
    let vrecords = engine::manifest::Manifest::at(&out_dir(d.path(), "vanilla/"))
        .read()
        .unwrap();
    let vn = &vrecords["textures/vn/opaque_n.dds"].raw;
    assert_eq!(
        (
            &vn["profile"]["target"],
            &vn["profile"]["subtype"],
            &vn["profile"]["alpha"]["policy"],
            &vn["encoders"]["bc7e_fixes"],
        ),
        (
            &json!("vanilla"),
            &json!("normal"),
            &json!("remove"),
            &json!("bc7e-r1-nm")
        ),
        "{vn:#}"
    );
    observed.extend(vanilla);

    // Note NG5: production Max needs both the input fingerprint and the strict written payload pin.
    let max = tempfile::tempdir().unwrap();
    let (_, _, max_inputs) = run_target(
        max.path(),
        &max_bc6h_fixture(max.path()),
        Target::Cs,
        "max/",
    );
    assert_eq!(max_inputs.len(), 2);
    identity.extend(identity_entries(max.path(), "max/", &max_inputs));
    // Note NN5: each Max fixture's record names the one route its mips took.
    let records = engine::manifest::Manifest::at(&out_dir(max.path(), "max/"))
        .read()
        .unwrap();
    for (key, tag) in [
        ("textures/bc6h/max_value.dds", "fork-bc6h-r1-ir"),
        ("textures/bc6h/max_peak.dds", "fork-bc6h-r1-hdr"),
    ] {
        assert_eq!(records[key].raw["encoders"]["bc6h_max"], tag, "{key}");
    }
    observed.extend(max_inputs);

    // Byte-identity coverage (Note FM1): formats and alpha policies the fixtures above may not reach.
    let c = tempfile::tempdir().unwrap();
    let cov_sets = coverage_fixture(c.path());
    let (summary, events, cov) = run_target(c.path(), &cov_sets, Target::Cs, "cov/");
    assert_eq!(
        (summary.failed, summary.skipped, summary.validation_failed),
        (0, 0, 0),
        "{events:#?}"
    );
    identity.extend(identity_entries(c.path(), "cov/", &cov));
    let out = out_dir(c.path(), "cov/");
    let records = engine::manifest::Manifest::at(&out).load().unwrap();
    for (key, format, bytes, requested) in [
        (
            "cov/textures/c/wide_bc3_noalpha.dds",
            engine::dds::DdsPixelFormat::Bc1 { srgb: false },
            360,
            json!("bc3"),
        ),
        (
            "cov/textures/c/wide_bc3.dds",
            engine::dds::DdsPixelFormat::Bc3 { srgb: false },
            720,
            Value::Null,
        ),
    ] {
        assert_eq!(cov.keys().filter(|p| p.as_str() == key).count(), 1, "{key}");
        let rel = key.strip_prefix("cov/").unwrap();
        let dds = engine::dds::read_dds(&std::fs::read(out.join(rel)).unwrap()).unwrap();
        assert_eq!((dds.format, dds.data.len()), (format, bytes), "{key}");
        assert_eq!(
            records[rel].raw["profile"]["format_requested"], requested,
            "{key}"
        );
        if requested.is_string() {
            // Base ac178675: SHA-256 of bytes 8..16 of every BC3 block, across all mips.
            assert_eq!(
                hex::encode(Sha256::digest(&dds.data)),
                "510d45bc8c2a9a62b97e4157341b103357ed0673471b557ed4ffdc53609cbcaa"
            );
        }
    }
    // Note NL: the A1 fixture resolves to the admitted (`normal`, `remove`, Default) cell under an ordinary pick.
    let a1 = &records["textures/c/a1_tangent_n.dds"].raw;
    assert_eq!(
        (
            &a1["profile"]["target"],
            &a1["profile"]["subtype"],
            &a1["profile"]["alpha"]["policy"],
            &a1["profile"]["encoder"]["effort"],
            &a1["encoders"]["bc7e_fixes"],
        ),
        (
            &json!("cs"),
            &json!("normal"),
            &json!("remove"),
            &json!("default"),
            &json!("bc7e-r1-nm"),
        ),
        "{a1:#}"
    );
    assert!(
        !matches!(
            a1["shader"]["shader"].as_str(),
            Some("landscape" | "pbr_landscape")
        ),
        "{a1:#}"
    );
    let pl = &records["textures/landscape/rock_n.dds"].raw;
    assert_eq!(
        (
            &pl["profile"]["subtype"],
            &pl["profile"]["alpha"]["policy"],
            &pl["encoders"]["bc7e_fixes"],
            pl["shader"]["shader"].as_str(),
        ),
        (
            &json!("pbr_normal"),
            &json!("remove"),
            &json!("bc7e-r1-nm"),
            Some("pbr_landscape"),
        ),
        "{pl:#}"
    );
    // Note PC4: each Max data map took the signed route, and its mip 0 is not what another route writes.
    // Note PC6 adds the data-alpha maps and the two opaque types; each premise is the route, the policy and the flagged
    // payload, so a pin cannot sit on another route.
    let pins = [
        ("max_rmaos", "remove", false),
        ("max_generic", "data", false),
        ("max_rmaos_data", "data", true),
        ("max_generic_data", "data", true),
        ("max_skin_data", "data", true),
        ("max_complex_data", "data", true),
        ("max_skin", "remove", false),
        ("max_complex", "remove", false),
    ];
    for (name, policy, varying) in pins {
        let texels = (0..64 * 64).map(|i| {
            let (x, y) = (i % 64, i / 64);
            let [r, g, b] = opposed(x, y);
            [r, g, b, if varying { pc6_alpha(x, y) } else { 255 }]
        });
        let input = engine::quantize::EncoderInput::Ldr(texels.collect());
        let rel = format!("textures/c/{name}.dds");
        let raw = &records[&rel].raw;
        assert_eq!(
            (
                &raw["encoders"]["bc7e_fixes"],
                &raw["profile"]["alpha"]["policy"]
            ),
            (&json!("bc7e-r2-pdm"), &json!(policy)),
            "{name}"
        );
        let p: engine::config::Profile = serde_json::from_value(raw["profile"].clone()).unwrap();
        let dds = engine::dds::read_dds(&std::fs::read(out.join(rel)).unwrap()).unwrap();
        let mip0 = &dds.data[dds.levels[0].2.clone()];
        for route in engine::encode::Bc7Route::ALL {
            let ctx = engine::encode::EncodeCtx {
                route,
                ..Default::default()
            };
            let level = engine::encode::encode_level(&input, 64, 64, &p, &ctx).unwrap();
            let signed = route == engine::encode::Bc7Route::PdmSigned;
            assert_eq!(level == mip0, signed, "{name} as {route:?}");
        }
    }
    let dims = |name: &str| {
        let p = &identity[&format!("cov/textures/c/{name}.dds")];
        (p["width"].as_u64(), p["height"].as_u64())
    };
    assert_eq!(dims("npot_1000_bc1"), (Some(1024), Some(1024)));
    assert_eq!(dims("height_half"), (Some(256), Some(256)));
    assert_eq!(dims("relhalf_n"), (Some(32), Some(32)));
    assert_eq!(dims("twosize_rmaos"), (Some(64), Some(64)));
    assert_eq!(dims("gpick_rmaos"), (Some(64), Some(64)));
    t200_pins_the_cutoff(c.path());
    // The tent pin only means something if the weighted tent changes bytes against the box cutout.
    let sha =
        |name: &str| identity[&format!("cov/textures/c/{name}.dds")]["payload_sha256"].clone();
    assert_ne!(sha("cutout_bc3_tent"), sha("cutout_bc3"));
    // Note NQ1: the weighted Kaiser changes the RGB blocks against box and tent, and leaves every BC3 alpha block as
    // the box job's (the literal "alpha bytes equal box's" pin).
    assert_ne!(sha("cutout_bc3_kaiser"), sha("cutout_bc3"));
    assert_ne!(sha("cutout_bc3_kaiser"), sha("cutout_bc3_tent"));
    assert_ne!(sha("blend_bc3_kaiser"), sha("blend_bc3"));
    let alpha = |name: &str| {
        bc3_alpha_blocks(&out_dir(c.path(), "cov/").join(format!("textures/c/{name}.dds")))
    };
    assert_eq!(alpha("cutout_bc3_kaiser"), alpha("cutout_bc3"));
    assert_eq!(alpha("blend_bc3_kaiser"), alpha("blend_bc3"));
    assert_ne!(sha("perceptual_bc1"), sha("opaque_bc1"));
    assert_ne!(sha("channel_bc1"), sha("rmaos_bc1_data255"));
    // `_rmaos` is BC7, so its hash is the ISA-keyed one.
    let bc7 = |name: &str| {
        identity[&format!("cov/textures/c/{name}.dds")]
            [format!("payload_sha256@{}", engine::manifest::dispatched_isa())]
        .clone()
    };
    assert_ne!(bc7("gpick_rmaos"), bc7("rpick_rmaos"));
    let formats: BTreeSet<&str> = identity
        .values()
        .map(|p| p["format"].as_str().unwrap())
        .collect();
    for want in ["Bc1", "Bc3", "Bc4", "Bc5", "Rgb8"] {
        assert!(
            formats.iter().any(|f| f.starts_with(want)),
            "identity pins cover no {want} output: {formats:?}"
        );
    }
    let covered = |name: &str| identity.keys().any(|k| k.contains(name));
    for name in [
        "opaque_bc1",
        "perceptual_bc1",
        "cutout_bc1",
        "cutout_bc3",
        "cutout_bc7",
        "blend_bc3",
        "blend_bc7",
        "srgb_bc1",
        "srgb_bc3",
        "wide_bc1",
        "npot_1000_bc1",
        "height_half",
        "relhalf_n",
        "a1_tangent_n",
        "max_rmaos",
        "max_generic",
        "max_rmaos_data",
        "max_generic_data",
        "max_skin_data",
        "max_complex_data",
        "max_skin",
        "max_complex",
        "gray_r8",
        "opaque_rgb8",
        "wide_rgb8",
        "rmaos_bc1_data255",
        "channel_bc1",
        "twosize_rmaos",
        "gpick_rmaos",
        "rpick_rmaos",
        "cube_mirror_yaw_blur",
    ] {
        assert!(covered(name), "identity pins miss the {name} fixture");
    }
    // Identity only, like the coverage run: the encode inputs of these fixtures are not pinned.
    let f = tempfile::tempdir().unwrap();
    family_fixture(f.path());
    let (summary, events, fam) = run_target(f.path(), &family_sets(true), Target::Cs, "fam/");
    assert_eq!(
        (summary.failed, summary.skipped, summary.validation_failed),
        (0, 0, 0),
        "{events:#?}"
    );
    let fam = identity_entries(f.path(), "fam/", &fam);
    check_family_fixtures(f.path(), &fam);
    identity.extend(fam);

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/encode_versions");
    // The bytes first: a moved encode input fails below, and must not hide a moved byte.
    let identity_file = dir.join("identity.json");
    if encoders_sys::intel_cpu() {
        without_isa_hashes(&identity_file, &mut identity);
    }
    let failures = check_strict(&identity_file, identity);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let failures = check_pins(
        &dir.join("encode_inputs.json"),
        observed,
        "encode input",
        &bumped,
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// On an Intel CPU (Note JC): drops every `payload_sha256@<isa>` field from `identity`, so `pin_fields` keeps the
/// recorded AMD hash and compares every other field. A by-ISA hash with no recorded value fails: it is recorded on an
/// AMD CPU.
fn without_isa_hashes(file: &Path, identity: &mut BTreeMap<String, Value>) {
    eprintln!(
        "Intel CPU: the BC7/BC6H hashes are not compared; the other identity pins are (Note JC)"
    );
    let recorded: BTreeMap<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let mut unrecorded = vec![];
    for (key, pin) in identity.iter_mut() {
        let pin = pin.as_object_mut().unwrap();
        let isa: Vec<String> = pin
            .keys()
            .filter(|f| f.starts_with("payload_sha256@"))
            .cloned()
            .collect();
        for field in isa {
            if recorded.get(key).and_then(|r| r.get(&field)).is_none() {
                unrecorded.push(format!(
                    "{key}: no recorded {field}; record it on an AMD CPU"
                ));
            }
            pin.remove(&field);
        }
    }
    assert!(unrecorded.is_empty(), "{}", unrecorded.join("\n"));
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
struct RdoPins {
    rdo_encode_id: String,
    table_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bc1_strong_weights_sha256: Option<String>,
    liblz4_version: u32,
    independent_above: usize,
    lambdas: BTreeMap<String, BTreeMap<String, Option<String>>>,
    outputs: BTreeMap<String, RdoOutputPin>,
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
struct RdoOutputPin {
    no_level: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    payload_sha256: Option<String>,
    #[serde(
        rename = "payload_sha256@avx2",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    avx2: Option<String>,
}

// Like check_strict, add new fixture keys and compare existing fields before rewriting.
// The ID is the only opt-in to re-record an observed byte or lambda change.
fn check_rdo_pins(file: &Path, mut now: RdoPins, can_record_bc7: bool) {
    let old: Option<RdoPins> = match std::fs::read_to_string(file) {
        Ok(s) => Some(serde_json::from_str(&s).unwrap()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => panic!("{}: {e}", file.display()),
    };
    let same_id = old
        .as_ref()
        .filter(|old| now.rdo_encode_id == old.rdo_encode_id);
    assert!(
        can_record_bc7 || same_id.is_some(),
        "record RDO ID {} on an AMD AVX2 machine",
        now.rdo_encode_id
    );
    if let Some(old) = same_id {
        let rule = "a table edit that alters RDO output moves the ID";
        if let Some(recorded) = &old.bc1_strong_weights_sha256 {
            assert_eq!(
                now.bc1_strong_weights_sha256.as_ref(),
                Some(recorded),
                "bc1_strong_weights_sha256 changed; move the RDO ID"
            );
        }
        assert_eq!(
            now.liblz4_version, old.liblz4_version,
            "liblz4_version changed; move the RDO ID"
        );
        assert_eq!(
            now.independent_above, old.independent_above,
            "independent_above changed; move the RDO ID"
        );
        assert_eq!(now.lambdas, old.lambdas, "lambdas changed; {rule}");
        for (key, was) in &old.outputs {
            let pin = now
                .outputs
                .get(key)
                .unwrap_or_else(|| panic!("{key}: pin removed; {rule}"));
            assert_eq!(pin.no_level, was.no_level, "{key}.no_level changed; {rule}");
            assert_eq!(
                pin.payload_sha256, was.payload_sha256,
                "{key}.payload_sha256 changed; {rule}"
            );
            if let (Some(current), Some(recorded)) = (&pin.avx2, &was.avx2) {
                assert_eq!(
                    current, recorded,
                    "{key}.payload_sha256@avx2 changed; {rule}"
                );
            }
        }
    }
    // Only BC7 lacks a plain payload hash. A skipped BC7 observation can reuse a hash from this ID only.
    for (key, pin) in &mut now.outputs {
        if pin.payload_sha256.is_none() && pin.avx2.is_none() {
            if !can_record_bc7 {
                pin.avx2 = same_id
                    .and_then(|old| old.outputs.get(key))
                    .and_then(|was| was.avx2.clone());
            }
            assert!(
                pin.avx2.is_some(),
                "{key}: record payload_sha256@avx2 on an AMD AVX2 machine"
            );
        }
    }
    if old.as_ref() != Some(&now) {
        let text = serde_json::to_string_pretty(&now).unwrap() + "\n";
        write_atomic(file, text.as_bytes()).unwrap();
    }
}

fn rdo_pin_sample() -> RdoPins {
    RdoPins {
        rdo_encode_id: "test-t1".into(),
        table_sha256: "table".into(),
        bc1_strong_weights_sha256: Some("weights".into()),
        liblz4_version: 11101,
        independent_above: 262144,
        lambdas: BTreeMap::new(),
        outputs: BTreeMap::from([("bc7_existing".into(), rdo_bc7_pin(Some("amd-hash")))]),
    }
}

fn rdo_bc7_pin(avx2: Option<&str>) -> RdoOutputPin {
    RdoOutputPin {
        no_level: false,
        payload_sha256: None,
        avx2: avx2.map(str::to_owned),
    }
}

fn assert_rdo_pin_rejected(file: &Path, now: RdoPins, can_record_bc7: bool, expected: &str) {
    let before = std::fs::read(file).unwrap();
    let result = std::panic::catch_unwind(|| check_rdo_pins(file, now, can_record_bc7));
    assert!(
        std::fs::read(file).unwrap() == before,
        "rejected pin rewrote the file"
    );
    let panic = result.expect_err("pin update should have been rejected");
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap();
    assert!(message.contains(expected), "{message}");
}

#[test]
fn rdo_pin_intel_refuses_a_new_id() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("rdo.json");
    check_rdo_pins(&file, rdo_pin_sample(), true);
    let mut now = rdo_pin_sample();
    now.rdo_encode_id = "test-t2".into();
    now.outputs.insert("bc7_existing".into(), rdo_bc7_pin(None));
    assert_rdo_pin_rejected(
        &file,
        now,
        false,
        "record RDO ID test-t2 on an AMD AVX2 machine",
    );
}

#[test]
fn rdo_pin_intel_refuses_a_new_bc7_fixture() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("rdo.json");
    check_rdo_pins(&file, rdo_pin_sample(), true);
    let mut now = rdo_pin_sample();
    now.outputs.insert("bc7_existing".into(), rdo_bc7_pin(None));
    now.outputs.insert("bc7_new".into(), rdo_bc7_pin(None));
    assert_rdo_pin_rejected(
        &file,
        now,
        false,
        "bc7_new: record payload_sha256@avx2 on an AMD AVX2 machine",
    );
}

#[test]
fn rdo_pin_same_id_rewrite_keeps_amd_hashes() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("rdo.json");
    let mut old = rdo_pin_sample();
    old.outputs
        .insert("bc7_second".into(), rdo_bc7_pin(Some("second-amd-hash")));
    check_rdo_pins(&file, old, true);
    let mut now = rdo_pin_sample();
    now.table_sha256 = "new-table".into();
    now.outputs.insert("bc7_existing".into(), rdo_bc7_pin(None));
    now.outputs.insert("bc7_second".into(), rdo_bc7_pin(None));
    check_rdo_pins(&file, now, false);
    let recorded: RdoPins = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(recorded.table_sha256, "new-table");
    assert_eq!(
        recorded.outputs["bc7_existing"].avx2.as_deref(),
        Some("amd-hash")
    );
    assert_eq!(
        recorded.outputs["bc7_second"].avx2.as_deref(),
        Some("second-amd-hash")
    );
}

#[test]
fn rdo_pin_weights_change_requires_an_id_bump() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("rdo.json");
    check_rdo_pins(&file, rdo_pin_sample(), true);
    let mut now = rdo_pin_sample();
    now.bc1_strong_weights_sha256 = Some("changed-weights".into());
    assert_rdo_pin_rejected(
        &file,
        now,
        true,
        "bc1_strong_weights_sha256 changed; move the RDO ID",
    );
}

fn can_record_rdo_bc7_hashes() -> bool {
    if encoders_sys::skip_byte_pins() || engine::manifest::dispatched_isa() != "avx2" {
        return false;
    }
    // CPUID leaf 0 returns the vendor string in EBX, EDX, ECX.
    let vendor = std::arch::x86_64::__cpuid(0);
    [
        vendor.ebx.to_le_bytes(),
        vendor.edx.to_le_bytes(),
        vendor.ecx.to_le_bytes(),
    ] == [*b"Auth", *b"enti", *b"cAMD"]
}

fn bc1_strong_weights_sha256() -> String {
    let mut hash = Sha256::new();
    for bits in bcrdo::bc1_strong_weight_bits() {
        hash.update(bits.to_le_bytes());
    }
    hex::encode(hash.finalize())
}

#[test]
fn rdo_outputs_are_pinned_or_the_rdo_id_moved() {
    let d = tempfile::tempdir().unwrap();
    let sets = rdo_fixtures(d.path());
    let out = d.path().join("out");
    let mut req = BatchRequest::new(vec![d.path().join("in")], out.clone(), Target::Cs);
    req.validate = true;
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.project_config_inline =
        Some(toml::from_str("[defaults]\nencoder.rdo = \"balanced\"\n").unwrap());
    req.overrides = sets
        .iter()
        .map(|s| engine::overrides::parse_set(s).unwrap())
        .collect();

    let engine = Engine::new().unwrap();
    let cancel = CancelToken::default();
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "rdo-pins");
    let plan = engine.plan(req, &rep, &cancel).unwrap();
    let jobs: Vec<_> = plan
        .jobs
        .iter()
        .map(|job| {
            let name = job.input.file_stem().unwrap().to_str().unwrap().to_owned();
            let level = if name.ends_with("_strong") {
                RdoLevel::Strong
            } else {
                RdoLevel::Balanced
            };
            assert_eq!(job.profile.encoder.rdo, level, "{name}");
            let path = job.output.clone();
            let no_level = rdo::lambda(&job.profile).is_none();
            (name, path, job.profile.format, no_level)
        })
        .collect();
    assert_eq!(jobs.len(), 16, "{:#?}", sink.take());
    let summary = {
        let _encode = FIXTURE_ENCODE.lock().unwrap();
        engine.run(plan, &rep, &cancel).unwrap()
    };
    assert_eq!(
        (summary.failed, summary.skipped, summary.validation_failed),
        (0, 0, 0),
        "{:#?}",
        sink.take()
    );

    let records = Manifest::at(&out).read().unwrap();
    let can_record_bc7 = can_record_rdo_bc7_hashes();
    let mut outputs = BTreeMap::new();
    for (name, path, format, no_level) in jobs {
        let key = engine::manifest::output_key(&out, &path);
        let record = &records[&key];
        assert_eq!(
            record.rdo.as_deref(),
            (!no_level).then_some(RDO_ENCODE_ID),
            "{name}"
        );
        assert_eq!(record.raw.get("rdo").is_none(), no_level, "{name}");
        // Note NL: the `normal` fixture keeps data alpha (alpha bytes 255 do not make it `remove`), so it is `n_spec`
        // and stock, and its pin stays; the `rmaos` is a packed data map.
        let route = |raw: &Value| {
            (
                raw["profile"]["alpha"]["policy"].clone(),
                raw["encoders"]["bc7e_fixes"].clone(),
            )
        };
        match name.as_str() {
            "bc7_normal" => assert_eq!(route(&record.raw), (json!("data"), json!("bc7e-r1-std"))),
            "bc7_rmaos" => assert_eq!(record.raw["encoders"]["bc7e_fixes"], "bc7e-r1-pdm"),
            // Note NR2 (Q10 ii): an admitted cell with RDO takes the stock route, so this pin is RDO over stock.
            "bc7_normal_nm" => {
                assert_eq!(route(&record.raw), (json!("remove"), json!("bc7e-r1-std")))
            }
            _ => {}
        }
        let bytes = std::fs::read(path).unwrap();
        let dds = engine::dds::read_dds(&bytes).unwrap();
        if matches!(name.as_str(), "bc7_colour" | "bc7_colour_independent") {
            // Hand values for each full BC7 chain, including its three one-block mips.
            let expected = if name == "bc7_colour" {
                21_872
            } else {
                349_552
            };
            assert_eq!(dds.data.len(), expected, "{name}: wrong chain size");
            assert_eq!(
                bytes.len() > lz4f::INDEPENDENT_ABOVE,
                name == "bc7_colour_independent",
                "{name}: wrong Pack regime"
            );
        }
        let hash = || hex::encode(Sha256::digest(&dds.data));
        let pin = RdoOutputPin {
            no_level,
            payload_sha256: (format != Format::Bc7).then(hash),
            avx2: (format == Format::Bc7 && can_record_bc7).then(hash),
        };
        assert!(outputs.insert(name, pin).is_none());
    }
    let mut lambdas = BTreeMap::<_, BTreeMap<_, _>>::new();
    for (class, level, bits) in rdo::table_lambda_bits() {
        let level = match level {
            RdoLevel::Light => "light",
            RdoLevel::Balanced => "balanced",
            RdoLevel::Strong => "strong",
            RdoLevel::Off => unreachable!("Off does not have a lambda table column"),
        };
        lambdas
            .entry(format!("{class:?}"))
            .or_default()
            .insert(level.to_owned(), bits.map(|b| format!("0x{b:08x}")));
    }
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/encode_versions/rdo.json");
    check_rdo_pins(
        &file,
        RdoPins {
            rdo_encode_id: RDO_ENCODE_ID.into(),
            table_sha256: TABLE_SHA256.into(),
            bc1_strong_weights_sha256: Some(bc1_strong_weights_sha256()),
            liblz4_version: lz4f::liblz4_version(),
            independent_above: lz4f::INDEPENDENT_ABOVE,
            lambdas,
            outputs,
        },
        can_record_bc7,
    );
}

fn rdo_fixtures(dir: &Path) -> Vec<String> {
    let mut sets = vec![];
    let mut add = |name: &str, img, fields: &[&str]| {
        put(
            dir,
            &format!("textures/rdo/{name}.png"),
            DynamicImage::ImageRgba8(img),
        );
        for field in fields {
            sets.push(format!("file:**/rdo/{name}.png.{field}"));
        }
    };
    let colour = |size| rdo_support::bc1_noise(size, size, 963, 4);
    let alpha = |f: fn(u32, u32) -> u8| {
        let mut img = colour(128);
        for (x, y, pixel) in img.enumerate_pixels_mut() {
            pixel[3] = f(x, y);
        }
        img
    };
    let cutout = |x, y| ((x * 29 + y * 13) % 256) as u8;
    let smooth_alpha = |x, y| (32 + (x * 3 + y * 5) % 192) as u8;
    let opaque_bc7 = &["subtype=diffuse", "format=bc7", "alpha.policy=remove"];
    add("bc7_colour", colour(128), opaque_bc7);
    add("bc7_colour_independent", colour(512), opaque_bc7);
    for (name, policy) in [
        ("bc7_cutout", "cutout"),
        ("bc7_blend", "blend"),
        ("bc7_data_alpha", "data"),
    ] {
        let img = if policy == "cutout" {
            alpha(cutout)
        } else {
            alpha(smooth_alpha)
        };
        add(
            name,
            img,
            &[
                "subtype=diffuse",
                "format=bc7",
                &format!("alpha.policy={policy}"),
            ],
        );
    }
    add(
        "bc7_normal",
        ImageBuffer::from_fn(128, 128, |x, y| {
            Rgba([
                (104 + (x * 11 + y * 3) % 49) as u8,
                (104 + (x * 5 + y * 7) % 49) as u8,
                253,
                255,
            ])
        }),
        &["subtype=normal", "format=bc7"],
    );
    add(
        "bc7_normal_strong",
        ImageBuffer::from_fn(128, 128, |x, y| {
            Rgba([
                (104 + (x * 11 + y * 3) % 49) as u8,
                (104 + (x * 5 + y * 7) % 49) as u8,
                253,
                255,
            ])
        }),
        &["subtype=normal", "format=bc7", "encoder.rdo=strong"],
    );
    let mut rmaos = alpha(smooth_alpha);
    for (x, _, pixel) in rmaos.enumerate_pixels_mut() {
        pixel[1] = if x < 64 { 0 } else { 255 };
    }
    // Note NS: Strong is pinned for the two BC7 classes it re-levelled.
    add(
        "bc7_rmaos_strong",
        rmaos.clone(),
        &["subtype=rmaos", "format=bc7", "encoder.rdo=strong"],
    );
    add("bc7_rmaos", rmaos, &["subtype=rmaos", "format=bc7"]);
    add(
        "bc1_colour",
        colour(128),
        &["subtype=diffuse", "format=bc1", "alpha.policy=remove"],
    );
    // Same noise recipe as bc1_strong_prefilters_each_mip, at the pin fixture size.
    add(
        "bc1_colour_strong",
        colour(128),
        &[
            "subtype=diffuse",
            "format=bc1",
            "alpha.policy=remove",
            "encoder.rdo=strong",
        ],
    );
    // Note NR2: the two BC1 classes Task 10 measured, and an opaque `normal` whose RDO takes the stock route.
    add(
        "bc1_perceptual",
        colour(128),
        &[
            "subtype=diffuse",
            "format=bc1",
            "alpha.policy=remove",
            "encoder.perceptual=true",
        ],
    );
    add(
        "bc1_data",
        colour(128),
        &["subtype=rmaos", "format=bc1", "alpha.policy=remove"],
    );
    add(
        "bc7_normal_nm",
        ImageBuffer::from_fn(128, 128, |x, y| {
            Rgba([
                (104 + (x * 11 + y * 3) % 49) as u8,
                (104 + (x * 5 + y * 7) % 49) as u8,
                253,
                255,
            ])
        }),
        &["subtype=normal", "format=bc7", "alpha.policy=remove"],
    );
    add(
        "bc3_cutout",
        alpha(cutout),
        &["subtype=diffuse", "format=bc3", "alpha.policy=cutout"],
    );
    add(
        "bc3_subsurface_data_alpha",
        alpha(smooth_alpha),
        &["subtype=pbr_subsurface", "format=bc3", "alpha.policy=data"],
    );
    sets
}

#[test]
fn check_strict_fails_any_change_and_adds_new_keys() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("identity.json");
    let read = || std::fs::read_to_string(&f).unwrap();
    let one = |h: &str| BTreeMap::from([("a.dds".to_string(), json!({ "payload_sha256": h }))]);
    assert!(check_strict(&f, one("x")).is_empty()); // new key pinned
    assert!(check_strict(&f, one("x")).is_empty()); // unchanged
    let fails = check_strict(&f, one("y"));
    assert_eq!(fails.len(), 1);
    assert!(fails[0].contains("a.dds") && fails[0].contains("Note FM"));
    assert!(
        read().contains("\"x\"") && !read().contains("\"y\""),
        "old pin kept"
    );

    // Another CPU's ISA field survives a run that only observes this machine's, and a new field is added.
    std::fs::write(
        &f,
        r#"{"b.dds": {"payload_sha256@avx512": "z", "payload_sha256@avx2": "p"}}"#,
    )
    .unwrap();
    let here = BTreeMap::from([(
        "b.dds".to_string(),
        json!({ "payload_sha256@avx2": "p", "w": 4 }),
    )]);
    assert!(check_strict(&f, here).is_empty());
    let pins: Value = serde_json::from_str(&read()).unwrap();
    assert_eq!(
        pins["b.dds"],
        json!({ "payload_sha256@avx512": "z", "payload_sha256@avx2": "p", "w": 4 })
    );
    // This machine's own ISA field is still strict.
    let changed = BTreeMap::from([("b.dds".to_string(), json!({ "payload_sha256@avx2": "q" }))]);
    assert_eq!(check_strict(&f, changed).len(), 1);
    // A key no run observed is dropped.
    assert!(check_strict(&f, one("x")).is_empty());
    assert!(!read().contains("b.dds"));
}

#[test]
fn check_pins_fails_an_unbumped_change_and_accepts_a_bumped_one() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("pins.json");
    let read =
        || -> Value { serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap() };
    let normal =
        |h: &str| BTreeMap::from([("h/normal.dds".to_string(), (Subtype::Normal, h.to_string()))]);
    std::fs::write(
        &file,
        r#"{"h/normal.dds": {"subtype":"normal","sha256":"aa"}}"#,
    )
    .unwrap();

    let f = check_pins(&file, normal("bb"), "encode input", &|_| false);
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0].contains("normal output changed"), "{f:?}");
    assert_eq!(read()["h/normal.dds"]["sha256"], "aa");

    let f = check_pins(&file, normal("bb"), "encode input", &|_| true);
    assert!(f.is_empty(), "{f:?}");
    assert_eq!(read()["h/normal.dds"]["sha256"], "bb");

    let mut both = normal("bb");
    both.insert("h/msn.dds".into(), (Subtype::Msn, "cc".into()));
    let f = check_pins(&file, both, "encode input", &|_| false);
    assert!(f.is_empty(), "{f:?}");
    assert_eq!(
        read()["h/msn.dds"],
        json!({"subtype": "msn", "sha256": "cc"})
    );

    let f = check_pins(&file, normal("bb"), "encode input", &|_| false);
    assert!(f.is_empty(), "{f:?}");
    assert!(read().get("h/msn.dds").is_none(), "unobserved key dropped");
}

/// Adding a `Profile` field must not change any built-in preset's `profile_sha256`, or `--on-existing if-changed`
/// re-encodes everything. Optional fields need `skip_serializing_if` so they vanish from the hash while unset.
#[test]
fn builtin_profile_hashes_are_pinned() {
    let reg = engine::presets::PresetRegistry::builtin().unwrap();
    let mut ids: Vec<String> = reg.selectable().iter().map(|p| p.id.clone()).collect();
    ids.push("sdc-base".into());
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 8, "a new built-in preset: check it is pinned");
    let mut observed = BTreeMap::new();
    for id in &ids {
        for (target, tid) in [(Target::Cs, "cs"), (Target::Vanilla, "vanilla")] {
            for st in Subtype::ALL {
                if let Ok(p) = reg.profile(id, target, st) {
                    let sha = engine::manifest::profile_sha256(&p).unwrap();
                    observed.insert(format!("{id}/{tid}/{}", st.id()), (st, sha));
                }
            }
        }
    }
    assert!(observed.keys().any(|k| k.starts_with("cs-quality/cs/")));
    // Every id x target x sub-type must resolve, so a combination that newly becomes Err shows here.
    assert_eq!(observed.len(), ids.len() * 2 * Subtype::ALL.len());
    let file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/encode_versions/profile_hashes.json");
    let failures = check_pins(&file, observed, "profile_sha256", &bumped);
    assert!(
        failures.is_empty(),
        "{}\nif a new Profile field caused it, make the field `#[serde(default, skip_serializing_if = ...)]` instead",
        failures.join("\n")
    );
}
