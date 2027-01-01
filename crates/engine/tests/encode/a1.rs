//! Note NL: A1 direction weights through the written DDS. Each admitted (sub-type, effort) cell of Task 3's table,
//! typed here, writes per band the bytes of bc7e's tuned entry called on each block alone with that block's tuple
//! (computed by this file's own copy of the arithmetic), followed by the rotated mode 4/5 fix; every table-stock cell
//! and every excluded job writes the stock bytes. The expected payloads start from the export's own encoder inputs
//! (`encoder_inputs_for_test`), so the mip chain, resize and padding are the export's.
use super::*;
use encoders_sys::bc7_fixup::force_opaque_rotated;
use encoders_sys::{
    bc7e_compress_blocks_on, bc7e_compress_blocks_tuned_on, gather_blocks, ispc_target, Bc7Level,
    Bc7Params, Bc7Tune,
};
use engine::api::*;
use engine::events::*;
use engine::manifest::{output_key, Manifest};
use engine::policy::ResolvedJob;
use engine::shader::Shader;
use image::{DynamicImage, ImageBuffer, Luma, Rgb, Rgba};
use std::path::Path;

/// Task 3's admitted rows (A1 r2 `verdicts-task3.txt`), typed: a label and the `--set` fields that give the row.
const ROWS: [(&str, &[&str]); 3] = [
    ("pbr_normal", &["subtype=pbr_normal"]),
    ("coat_normal", &["subtype=coat_normal"]),
    ("normal+remove", &["subtype=normal", "alpha.policy=remove"]),
];

/// Task 3's admitted cells: every row at Fast, Default and Max. Ultrafast is stock on every row.
const ADMITTED: [(&str, Effort); 9] = [
    ("pbr_normal", Effort::Fast),
    ("pbr_normal", Effort::Default),
    ("pbr_normal", Effort::Max),
    ("coat_normal", Effort::Fast),
    ("coat_normal", Effort::Default),
    ("coat_normal", Effort::Max),
    ("normal+remove", Effort::Fast),
    ("normal+remove", Effort::Default),
    ("normal+remove", Effort::Max),
];

fn effort_set(e: Effort) -> String {
    let token = match e {
        Effort::Ultrafast => "ultrafast",
        Effort::Fast => "fast",
        Effort::Default => "default",
        Effort::Max => "max",
    };
    format!("encoder.effort={token}")
}

fn row_sets(label: &str) -> &'static [&'static str] {
    ROWS.iter().find(|(l, _)| *l == label).unwrap().1
}

/// This file's copy of the A1 tuple arithmetic (the trial's `a1_weights.rs`, arithmetic mean only), kept apart from
/// the engine's, plus an f64 reference.
mod oracle {
    const Q: u64 = 65_536;
    const MEAN_NORM_SQUARED: u64 = (16 * Q).pow(2);

    fn unit_component(value: i32, squared_norm: u64) -> i64 {
        let numerator = (u64::from(value.unsigned_abs()) * Q).pow(2);
        let floor = (numerator / squared_norm).isqrt();
        let rounded = floor + u64::from(4 * numerator >= squared_norm * (2 * floor + 1).pow(2));
        i64::from(value.signum()) * rounded as i64
    }

    pub fn tuple(block: &[[u8; 4]], alpha: u32) -> [u32; 4] {
        assert_eq!(block.len(), 16);
        let mut sum = [0i64; 3];
        for &[r, g, b, _] in block {
            let signed = [r, g, b].map(|byte| 2 * i32::from(byte) - 255);
            let squared_norm = signed.iter().map(|v| v.pow(2) as u64).sum();
            for (total, value) in sum.iter_mut().zip(signed) {
                *total += unit_component(value, squared_norm);
            }
        }
        let [r, g, b] = sum.map(|component| {
            let v = component.unsigned_abs().pow(2);
            (100 * (MEAN_NORM_SQUARED - v) + MEAN_NORM_SQUARED / 2)
                .checked_div(MEAN_NORM_SQUARED)
                .unwrap_or(100)
                .max(5) as u32
        });
        [r, g, b, alpha * 100]
    }

    /// `100·(1 − (S_c / 16)²)` per channel, before rounding and the floor of 5, in f64.
    pub fn unrounded(block: &[[u8; 4]]) -> [f64; 3] {
        let mut sum = [0f64; 3];
        for &[r, g, b, _] in block {
            let v = [r, g, b].map(|byte| 2.0 * f64::from(byte) - 255.0);
            let len = v.iter().map(|c| c * c).sum::<f64>().sqrt();
            for (total, c) in sum.iter_mut().zip(v) {
                *total += c / len;
            }
        }
        sum.map(|s| 100.0 * (1.0 - (s / 16.0).powi(2)))
    }
}

/// A smooth tangent-space bump, unit directions, with different slopes along x and y (64 x 64).
fn tangent(alpha: Option<fn(u32, u32) -> u8>) -> DynamicImage {
    let n = |x: u32, y: u32| {
        let (fx, fy) = (f64::from(x) / 63.0, f64::from(y) / 63.0);
        let nx = 0.7 * (fx - 0.35) + 0.25 * (6.0 * fy).sin() * fx;
        let ny = 0.45 * (5.0 * fx + 1.0).cos() * (1.0 - fy) - 0.2 * fy;
        let nz = (1.0 - nx * nx - ny * ny).max(0.04).sqrt();
        let len = (nx * nx + ny * ny + nz * nz).sqrt();
        [nx, ny, nz].map(|c| (127.5 + 127.5 * c / len).round().clamp(0.0, 255.0) as u8)
    };
    match alpha {
        None => DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| Rgb(n(x, y)))),
        Some(a) => DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
            let [r, g, b] = n(x, y);
            Rgba([r, g, b, a(x, y)])
        })),
    }
}

fn varying_alpha(x: u32, y: u32) -> u8 {
    (40 + (x * 3 + y * 2) % 180) as u8
}

/// The fixture of a row: RGB for the opaque rows, a varying alpha for `coat_normal`.
fn fixture(label: &str) -> DynamicImage {
    tangent((label == "coat_normal").then_some(varying_alpha as fn(u32, u32) -> u8))
}

struct Converted {
    _dir: tempfile::TempDir,
    job: ResolvedJob,
    dds: Vec<u8>,
    encoders: serde_json::Value,
}

/// `img` saved as `in/<rel>`, planned from `in/<root>` (empty: `in`) under `target` with `sets` and an optional shader
/// pick for one set key, then run with `jobs` workers. Returns the one job, its DDS and its record's `encoders`.
fn convert_at(
    rel: &str,
    root: &str,
    img: &DynamicImage,
    sets: &[&str],
    pick: Option<(&str, Shader)>,
    target: Target,
    jobs: usize,
) -> Converted {
    export(rel, root, &|p| img.save(p).unwrap(), sets, target, &|req| {
        req.jobs = jobs;
        if let Some((set, shader)) = pick {
            req.set_shaders.insert(set.into(), shader.into());
        }
    })
}

/// [`convert_at`] of what `write` puts at the path it is given, under a request `setup` has changed.
fn export(
    rel: &str,
    root: &str,
    write: &dyn Fn(&Path),
    sets: &[&str],
    target: Target,
    setup: &dyn Fn(&mut BatchRequest),
) -> Converted {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in").join(rel);
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    write(&src);
    let out = d.path().join("out");
    let mut req = BatchRequest::new(vec![d.path().join("in").join(root)], out.clone(), target);
    req.recursive = true;
    req.accept = engine::policy::AcceptSuggestions::High;
    req.on_existing = OnExisting::Overwrite;
    // A1 weights BC7 alone, and BC5 is the PBR default (Note SG), so a `pbr_normal` row here chooses BC7.
    let bc7 =
        sets.contains(&"subtype=pbr_normal") && !sets.iter().any(|s| s.starts_with("format="));
    req.overrides = sets
        .iter()
        .chain(bc7.then_some(&"format=bc7"))
        .map(|s| engine::overrides::parse_set(s).unwrap())
        .collect();
    setup(&mut req);
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "a1");
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    assert_eq!(plan.jobs.len(), 1, "{rel}: {:#?}", sink.take());
    let job = plan.jobs[0].clone();
    let summary = e.run(plan, &rep, &CancelToken::default()).unwrap();
    assert_eq!(
        (summary.converted, summary.failed),
        (1, 0),
        "{rel}: {:#?}",
        sink.take()
    );
    let dds = std::fs::read(&job.output).unwrap();
    // The manifest sits in the export root, which an input root below `textures` moves down (Note HQ1).
    let root = job
        .output
        .ancestors()
        .find(|a| a.join("_sdc/manifest.jsonl").is_file())
        .unwrap();
    assert!(root.starts_with(&out));
    let records = Manifest::at(root).read().unwrap();
    // The record keeps the spelling on disk; the key folds ASCII case (Note BF).
    let key = output_key(root, &job.output);
    let encoders = records
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&key))
        .unwrap_or_else(|| panic!("{key} not in {:?}", records.keys()))
        .1
        .raw["encoders"]
        .clone();
    Converted {
        _dir: d,
        job,
        dds,
        encoders,
    }
}

fn convert(label: &str, img: &DynamicImage, sets: &[&str]) -> Converted {
    let c = convert_at("textures/a/x_n.png", "", img, sets, None, Target::Cs, 2);
    assert_eq!(c.job.profile.format, Format::Bc7, "{label}");
    c
}

/// Production's level per effort (`Fast` is L3, NK1), typed here.
fn level(e: Effort) -> Bc7Level {
    match e {
        Effort::Ultrafast => Bc7Level::Ultrafast,
        Effort::Fast => Bc7Level::Basic,
        Effort::Default => Bc7Level::Veryslow,
        Effort::Max => Bc7Level::Max,
    }
}

/// The tune a band of `p` is encoded with (Note LR8): `alphaN` weights unless perceptual, the channel guard and the
/// data tolerance.
fn band_tune(p: &Profile) -> Bc7Tune {
    let e = &p.encoder;
    let mask = e.channel_guard.mask();
    Bc7Tune {
        weights: e
            .bc7_weights
            .filter(|w| !e.perceptual && *w != Bc7Weights::Linear)
            .map(Bc7Weights::weights),
        exact_constants: (mask != 0).then_some(mask),
        flat_tolerance: (e.bc7_flat_tolerance == engine::config::Bc7FlatTolerance::Data)
            .then_some(encoders_sys::Bc7FlatTolerance::Data),
        signed_partitions: false,
    }
}

/// The kernel call a payload is expected from.
#[derive(Clone, Copy, PartialEq)]
enum Call {
    Stock,
    /// The tuned entry with this file's tuple (Note NL).
    Weighted,
    /// The tuned entry with the signed partition estimate (Note PC4).
    Signed,
}

/// The payload of each level `job`'s export writes, each block encoded alone by `call`, then the rotated mode 4/5 fix
/// on opaque blocks.
fn expected(job: &ResolvedJob, call: Call) -> Vec<Vec<u8>> {
    let p = &job.profile;
    let params = Bc7Params {
        level: level(p.encoder.effort),
        perceptual: p.encoder.perceptual,
        exact_opaque: p.alpha.exact_opaque,
    };
    let tune = Bc7Tune {
        signed_partitions: call == Call::Signed,
        ..band_tune(p)
    };
    let n = p.encoder.bc7_weights.map_or(1, |w| w.weights()[3]);
    engine::encode::encoder_inputs_for_test(job)
        .iter()
        .map(|(w, h, input)| {
            let EncoderInput::Ldr(px) = input else {
                panic!("BC7 is LDR")
            };
            let blocks = gather_blocks(px, *w, *h);
            let mut out = vec![0u8; blocks.len()];
            for (o, b) in out.chunks_mut(16).zip(blocks.chunks(16)) {
                if call == Call::Weighted {
                    let t = Bc7Tune {
                        weights: Some(oracle::tuple(b, n)),
                        ..tune
                    };
                    bc7e_compress_blocks_tuned_on(b, o, params, t, ispc_target());
                } else if tune == Bc7Tune::default() {
                    bc7e_compress_blocks_on(b, o, params, ispc_target());
                } else {
                    bc7e_compress_blocks_tuned_on(b, o, params, tune, ispc_target());
                }
                if b.iter().all(|t| t[3] == 255) {
                    force_opaque_rotated(o.try_into().unwrap());
                }
            }
            out
        })
        .collect()
}

fn payloads(dds: &[u8]) -> Vec<Vec<u8>> {
    let f = engine::dds::read_dds(dds).unwrap();
    f.surfaces()
        .iter()
        .map(|(_, _, r)| f.data[r.clone()].to_vec())
        .collect()
}

/// `c` wrote the weighted payload on every level, with the `nm` route name; the stock payload differs on a level.
fn assert_weighted(what: &str, c: &Converted) {
    let written = payloads(&c.dds);
    assert!(written.len() > 3, "{what}: a multi-level chain");
    let want = expected(&c.job, Call::Weighted);
    assert_eq!(written.len(), want.len(), "{what}");
    for (l, (got, want)) in written.iter().zip(&want).enumerate() {
        assert!(got == want, "{what}: level {l} is not the weighted payload");
    }
    assert_ne!(
        written,
        expected(&c.job, Call::Stock),
        "{what}: the fixture must tell weighted from stock"
    );
    assert_eq!(c.encoders["bc7e_fixes"], "bc7e-r1-nm", "{what}");
}

/// `c` wrote the stock payload on every level, with the `want` route name.
fn assert_stock(what: &str, c: &Converted, want: &str) {
    let written = payloads(&c.dds);
    let stock = expected(&c.job, Call::Stock);
    assert_eq!(written.len(), stock.len(), "{what}");
    for (l, (got, want)) in written.iter().zip(&stock).enumerate() {
        assert!(got == want, "{what}: level {l} is not the stock payload");
    }
    assert_eq!(c.encoders["bc7e_fixes"], want, "{what}");
}

#[test]
fn a1_oracle_tuples_match_hand_values_and_an_f64_reference() {
    let flat = [128, 128, 255, 255];
    assert_eq!(oracle::tuple(&[flat; 16], 1), [100, 100, 5, 100]);
    let mut block = [flat; 16];
    block[8..].fill([127, 127, 0, 255]);
    assert_eq!(oracle::tuple(&block, 1), [100, 100, 100, 100]);
    block[8..].fill([255, 128, 128, 0]);
    assert_eq!(oracle::tuple(&block, 16), [75, 100, 75, 1600]);
    // Inside the skipped band below: red is 99.49994 in f64, which rounds to 99, while the Q16 sum gives 100.
    let tie = [[135, 144, 232, 255]; 16];
    assert!((oracle::unrounded(&tie)[0] - 99.49994).abs() < 1e-5);
    assert_eq!(oracle::tuple(&tie, 1), [100, 98, 5, 100]);
    // A channel's value is never an exact .5 (each direction component is odd over an irrational length), so away
    // from a tie the integer tuple is the f64 one rounded. The Q16 sum moves a value by under 0.002, so within 0.005
    // of a tie either rounding may be right.
    let (mut compared, mut near) = (0, 0);
    for label in ["pbr_normal", "coat_normal"] {
        let px: Vec<[u8; 4]> = fixture(label).to_rgba8().pixels().map(|p| p.0).collect();
        for b in gather_blocks(&px, 64, 64).chunks(16) {
            let t = oracle::tuple(b, 1);
            for (c, r) in oracle::unrounded(b).into_iter().enumerate() {
                if (r.fract() - 0.5).abs() < 0.005 {
                    near += 1;
                    continue;
                }
                assert_eq!(t[c], (r.round() as u32).max(5), "{label} channel {c}: {r}");
                compared += 1;
            }
        }
    }
    eprintln!(
        "tuples: {compared} channels equal the f64 reference, {near} within 0.005 of a tie skipped"
    );
    assert!(compared > 1000 && near < compared / 50);
}

/// Every admitted cell writes the weighted payload and records `bc7e-r1-nm`.
#[test]
fn a1_admitted_cells_write_the_weighted_payload() {
    for (label, effort) in ADMITTED {
        let mut sets = row_sets(label).to_vec();
        let e = effort_set(effort);
        sets.push(&e);
        let c = convert(label, &fixture(label), &sets);
        let p = &c.job.profile;
        assert_eq!(p.encoder.effort, effort, "{label}");
        assert_eq!(p.target, Target::Cs);
        assert!(!p.encoder.perceptual, "{label}");
        if label == "coat_normal" {
            assert_ne!(p.alpha.policy, AlphaPolicy::Remove, "coat keeps its alpha");
        } else {
            assert_eq!(p.alpha.policy, AlphaPolicy::Remove, "{label}");
        }
        assert_weighted(&format!("{label} at {effort:?}"), &c);
    }
}

/// The table-stock cells (Ultrafast on every row), `n_spec` (a `normal` with data alpha) at every admitted effort,
/// write the stock payload and record `bc7e-r1-std`.
#[test]
fn a1_stock_cells_write_the_stock_payload() {
    for (label, _) in ROWS {
        let mut sets = row_sets(label).to_vec();
        let e = effort_set(Effort::Ultrafast);
        sets.push(&e);
        let c = convert(label, &fixture(label), &sets);
        assert_eq!(c.job.profile.encoder.effort, Effort::Ultrafast);
        assert_stock(&format!("{label} at Ultrafast"), &c, "bc7e-r1-std");
    }
    let spec = tangent(Some(varying_alpha));
    for effort in [Effort::Fast, Effort::Default, Effort::Max] {
        let e = effort_set(effort);
        let c = convert(
            "n_spec",
            &spec,
            &["subtype=normal", "alpha.policy=data", e.as_str()],
        );
        assert_eq!(c.job.profile.alpha.policy, AlphaPolicy::Data);
        assert_stock(&format!("n_spec at {effort:?}"), &c, "bc7e-r1-std");
    }
}

/// Note NR3b: a Vanilla `normal` with its alpha removed is an admitted cell, as under Community Shaders.
#[test]
fn a_vanilla_opaque_normal_takes_the_weights() {
    let c = convert_at(
        "textures/a/x_n.png",
        "",
        &fixture("normal+remove"),
        &["subtype=normal", "alpha.policy=remove"],
        None,
        Target::Vanilla,
        2,
    );
    assert_eq!(c.job.profile.format, Format::Bc7);
    assert_eq!(c.job.profile.target, Target::Vanilla);
    assert_eq!(route(&c.job), Bc7Route::Nm);
    assert_weighted("vanilla normal+remove", &c);
}

/// Note NR3b: a PBR Landscape pick does not exclude `pbr_normal`.
#[test]
fn a_pbr_landscape_normal_takes_the_weights() {
    let c = convert_at(
        "textures/a/x_n.png",
        "",
        &fixture("pbr_normal"),
        &["subtype=pbr_normal"],
        Some(("textures/a/x", Shader::PbrLandscape)),
        Target::Cs,
        2,
    );
    assert_eq!(
        c.job.shader.as_ref().map(|s| s.shader.builtin().unwrap()),
        Some(Shader::PbrLandscape)
    );
    assert_eq!(c.job.profile.subtype, Subtype::PbrNormal);
    assert_eq!(route(&c.job), Bc7Route::Nm);
    assert_weighted("pbr_normal under a PbrLandscape pick", &c);
}

/// Branch review #2: the route never reads the GUI-only set shader pick. A Vanilla `normal` with its alpha removed
/// outside `textures/landscape/` takes the same route from the GUI's request (with the Landscape pick in
/// `set_shaders`) as from `sdc convert`'s (without it).
#[test]
fn a_landscape_pick_outside_the_landscape_folder_routes_as_the_cli_does() {
    let plan = |pick| {
        convert_at(
            "textures/a/x_n.png",
            "",
            &fixture("normal+remove"),
            &["subtype=normal", "alpha.policy=remove"],
            pick,
            Target::Vanilla,
            2,
        )
    };
    let gui = plan(Some(("textures/a/x", Shader::Landscape)));
    let cli = plan(None);
    assert_eq!(
        gui.job.shader.as_ref().map(|s| s.shader.builtin().unwrap()),
        Some(Shader::Landscape),
        "premise"
    );
    assert_eq!(gui.job.profile, cli.job.profile, "premise");
    assert_eq!(route(&gui.job), route(&cli.job));
    assert_eq!(gui.encoders["bc7e_fixes"], cli.encoders["bc7e_fixes"]);
}

/// Guard (R2-3): under `textures/landscape/` a `normal` with its alpha removed, which the Landscape shader reads, keeps
/// the stock encode, with the pick or without it. Mutation: drop the landscape-path exclusion.
#[test]
fn a_landscape_folder_normal_keeps_stock() {
    for pick in [None, Some(("textures/landscape/x", Shader::Landscape))] {
        let c = convert_at(
            "textures/landscape/x_n.png",
            "",
            &fixture("normal+remove"),
            &["subtype=normal", "alpha.policy=remove"],
            pick,
            Target::Cs,
            2,
        );
        assert_eq!(c.job.profile.subtype, Subtype::Normal);
        assert_eq!(c.job.profile.alpha.policy, AlphaPolicy::Remove);
        assert_stock(
            &format!("normal+remove under textures/landscape/ ({pick:?})"),
            &c,
            "bc7e-r1-std",
        );
    }
}

/// Note NR2 (Q10 ii): uniform and weighted RDO both overran the angle budget on the weighted route, so an admitted cell
/// with an applicable RDO level takes the stock route and RDO's own `Bc7Normal` budget holds. Every admitted row, and the route is in the
/// record, so a plain run rewrites an old weighted output.
#[test]
fn rdo_turns_the_route_to_std() {
    for (label, _) in ROWS {
        let mut sets = row_sets(label).to_vec();
        sets.push("encoder.rdo=balanced");
        let c = convert(label, &fixture(label), &sets);
        assert_eq!(c.job.profile.encoder.rdo, RdoLevel::Balanced, "{label}");
        assert_eq!(route(&c.job), Bc7Route::Std, "{label}");
        assert_eq!(c.encoders["bc7e_fixes"], "bc7e-r1-std", "{label}");
    }
}

/// Guard (Note NR2): the route yields to RDO only where RDO applies. An `alphaN` weighting has no RDO class, so the
/// cell keeps the weights it was given. Mutation: key the route on `encoder.rdo != Off`.
#[test]
fn a_set_rdo_with_no_class_keeps_the_weighted_route() {
    let c = convert(
        "alpha16",
        &fixture("coat_normal"),
        &[
            "subtype=coat_normal",
            "encoder.bc7_weights=alpha16",
            "encoder.rdo=balanced",
        ],
    );
    assert_eq!(engine::rdo::class(&c.job.profile), None);
    assert_eq!(route(&c.job), Bc7Route::Nm);
    assert_eq!(c.encoders["bc7e_fixes"], "bc7e-r1-nm");
}

/// R2-2: a game path under `textures/terrain/` is stock whatever the input root and spelling; `terrainx` is not
/// terrain.
#[test]
fn a1_terrain_paths_write_the_stock_payload() {
    let img = fixture("pbr_normal");
    let sets = ["subtype=pbr_normal"];
    for (rel, root) in [
        ("textures/terrain/tamriel/tamriel.4.0.0_n.png", ""),
        ("Textures/Terrain/Tamriel/Tamriel.4.0.0_N.png", ""),
        ("textures/terrain/tamriel/tamriel.4.0.0_n.png", "textures"),
        (
            "textures/terrain/tamriel/tamriel.4.0.0_n.png",
            "textures/terrain",
        ),
    ] {
        let c = convert_at(rel, root, &img, &sets, None, Target::Cs, 2);
        assert!(
            c.job.game_path.starts_with("textures/terrain/"),
            "{rel} from {root:?}: {}",
            c.job.game_path
        );
        assert_stock(&format!("{rel} from {root:?}"), &c, "bc7e-r1-std");
    }
    let c = convert_at(
        "textures/terrainx/rock_n.png",
        "",
        &img,
        &sets,
        None,
        Target::Cs,
        2,
    );
    assert_weighted("textures/terrainx/", &c);
    let c = convert_at(
        "textures/landscape/rock_n.png",
        "",
        &img,
        &sets,
        None,
        Target::Cs,
        2,
    );
    // NR3b, NR12: the landscape path keeps only a `normal` stock; a PBR Landscape `pbr_normal` is weighted.
    assert_weighted("pbr_normal under textures/landscape/", &c);
}

/// O5: weights reach a compact resize and explicit `linear` and `alphaN` (whose N is the tuple's alpha weight), and the
/// bytes do not depend on the worker count.
#[test]
fn a1_reaches_resize_and_explicit_weightings() {
    let c = convert(
        "resize",
        &fixture("pbr_normal"),
        &["subtype=pbr_normal", "resize=half", "resize_floor=16"],
    );
    assert_eq!(engine::dds::read_dds(&c.dds).unwrap().width, 32);
    assert_weighted("pbr_normal resized to half", &c);
    let c = convert(
        "linear",
        &fixture("pbr_normal"),
        &["subtype=pbr_normal", "encoder.bc7_weights=linear"],
    );
    assert_eq!(c.job.profile.encoder.bc7_weights, Some(Bc7Weights::Linear));
    assert_weighted("pbr_normal with linear", &c);
    let c = convert(
        "alpha16",
        &fixture("coat_normal"),
        &["subtype=coat_normal", "encoder.bc7_weights=alpha16"],
    );
    assert_eq!(c.job.profile.encoder.bc7_weights, Some(Bc7Weights::Alpha16));
    assert_weighted("coat_normal with alpha16", &c);
    let img = fixture("pbr_normal");
    let one = convert_at(
        "textures/a/x_n.png",
        "",
        &img,
        &["subtype=pbr_normal"],
        None,
        Target::Cs,
        1,
    );
    let four = convert_at(
        "textures/a/x_n.png",
        "",
        &img,
        &["subtype=pbr_normal"],
        None,
        Target::Cs,
        4,
    );
    assert_weighted("pbr_normal on one worker", &one);
    assert!(payloads(&one.dds) == payloads(&four.dds), "1 and 4 workers");
}

/// Other sub-types keep the stock route: BC7 skin detail and `msn` write the stock payload, and a BC5 skin detail
/// records `std`. (Complex grass, the complex `_m` and the other types keep the identity pins of `encode_versions`.)
#[test]
fn a1_other_types_keep_the_stock_route() {
    let img = fixture("pbr_normal");
    for (what, sets) in [
        (
            "BC7 skin detail",
            &["subtype=skin_detail", "format=bc7"][..],
        ),
        ("msn", &["subtype=msn", "format=bc7"][..]),
    ] {
        let c = convert(what, &img, sets);
        assert_stock(what, &c, "bc7e-r1-std");
    }
    let c = convert_at(
        "textures/a/x_n.png",
        "",
        &img,
        &["subtype=skin_detail", "format=bc5"],
        None,
        Target::Cs,
        2,
    );
    assert_eq!(c.job.profile.format, Format::Bc5);
    assert_eq!(c.encoders["bc7e_fixes"], "bc7e-r1-std", "BC5 skin detail");
}

/// Note PC4: two materials whose R rises as G falls, each on its own line, so the signed estimate ranks other
/// partitions than the stock one.
fn opposed(x: u32, y: u32) -> [u8; 3] {
    let k = (7 * x + 5 * y) % 16;
    if ((x + 2 * y) / 5 + y / 7).is_multiple_of(2) {
        [20 + 8 * k, 170 - 8 * k, 60]
    } else {
        [110 + 8 * k, 250 - 8 * k, 150 + 2 * k]
    }
    .map(|c| c as u8)
}

/// Writes `opposed` as a `w` x `h` RGB image.
fn rgb_map(w: u32, h: u32) -> impl Fn(&Path) {
    move |p| {
        ImageBuffer::from_fn(w, h, |x, y| Rgb(opposed(x, y)))
            .save(p)
            .unwrap()
    }
}

/// Writes `opposed` as a `w` x `h` RGBA image with `alpha`.
fn rgba_map(w: u32, h: u32, alpha: fn(u32, u32) -> u8) -> impl Fn(&Path) {
    move |p| {
        ImageBuffer::from_fn(w, h, |x, y| {
            let [r, g, b] = opposed(x, y);
            Rgba([r, g, b, alpha(x, y)])
        })
        .save(p)
        .unwrap()
    }
}

/// Writes `opposed` as a 64 x 64 16-bit RGBA PNG with `alpha`.
fn rgba16_map(alpha: fn(u32, u32) -> u16) -> impl Fn(&Path) {
    move |p| {
        DynamicImage::ImageRgba16(ImageBuffer::from_fn(64, 64, |x, y| {
            let [r, g, b] = opposed(x, y).map(|c| u16::from(c) * 257);
            Rgba([r, g, b, alpha(x, y)])
        }))
        .save(p)
        .unwrap()
    }
}

/// Writes `opposed` as a 64 x 64 DDS: RGBA8 with alpha 255, or RGBA16F with `alpha`.
fn dds_map(alpha: Option<fn(u32, u32) -> f32>) -> impl Fn(&Path) {
    move |p| {
        let format = if alpha.is_some() {
            Format::Rgba16f
        } else {
            Format::Rgba8
        };
        let desc = engine::dds::DdsDesc {
            width: 64,
            height: 64,
            format,
            srgb: false,
            header: engine::dds::resolve_header(format, false, HeaderForm::Auto),
        };
        let mut data = vec![];
        for (y, x) in (0..64).flat_map(|y| (0..64).map(move |x| (y, x))) {
            let [r, g, b] = opposed(x, y);
            match alpha {
                None => data.extend([r, g, b, 255]),
                Some(a) => {
                    for v in [r, g, b]
                        .map(|c| f32::from(c) / 255.0)
                        .into_iter()
                        .chain([a(x, y)])
                    {
                        data.extend(half::f16::from_f32(v).to_bits().to_le_bytes());
                    }
                }
            }
        }
        std::fs::write(p, engine::dds::dds_bytes(&desc, &[data]).unwrap()).unwrap();
    }
}

/// The sources of a packed `_rmaos` without specular: roughness and metallic opposed.
fn pack_sources(p: &Path) {
    let gray = |name: &str, f: fn(u32, u32) -> u8| {
        ImageBuffer::from_fn(64, 64, |x, y| Luma([f(x, y)]))
            .save(p.with_file_name(name))
            .unwrap()
    };
    gray("x_roughness.png", |x, y| opposed(x, y)[0]);
    gray("x_metallic.png", |x, y| opposed(x, y)[1]);
    gray("x_ao.png", |x, y| opposed(x, y)[2]);
}

fn solid(_: u32, _: u32) -> u8 {
    255
}

/// One texel at 254.
fn speck(x: u32, y: u32) -> u8 {
    255 - u8::from((x, y) == (20, 20))
}

/// An export of one map at `cs-max`.
fn at_max(rel: &str, write: &dyn Fn(&Path), sets: &[&str]) -> Converted {
    export(rel, "", write, sets, Target::Cs, &|req| {
        req.preset = Some("cs-max".into());
        req.jobs = 2;
    })
}

const RMAOS: &str = "subtype=rmaos";
const DATA: &str = "subtype=generic_data";
const KEEP: &str = "alpha.policy=data";
const PNG: &str = "textures/a/x.png";

/// Note PC4: at Max a data map whose written alpha is 255 for certain encodes every mip with the signed estimate, and
/// its record says `bc7e-r2-pdm`, whatever its source and alpha policy.
#[test]
fn max_data_maps_with_surely_opaque_alpha_take_the_signed_estimate() {
    use AlphaPolicy::{Data, Remove};
    type Row<'a> = (
        &'a str,
        &'a str,
        Box<dyn Fn(&Path)>,
        &'a [&'a str],
        AlphaPolicy,
    );
    // Planned first on a stand-in whose alpha is 0.5: its own 255 is seen only in the assembled image.
    let solid_specular = |p: &Path| {
        pack_sources(p);
        ImageBuffer::from_fn(64, 64, |x, y| Luma([solid(x, y)]))
            .save(p.with_file_name("x_specular.png"))
            .unwrap()
    };
    let rows: [Row; 14] = [
        (
            "rmaos RGB",
            PNG,
            Box::new(rgb_map(64, 64)),
            &[RMAOS],
            Remove,
        ),
        (
            "rmaos 255",
            PNG,
            Box::new(rgba_map(64, 64, solid)),
            &[RMAOS],
            Remove,
        ),
        (
            "rmaos 255 data",
            PNG,
            Box::new(rgba_map(64, 64, solid)),
            &[RMAOS, KEEP],
            Data,
        ),
        (
            "rmaos packed",
            "textures/a/x_roughness.png",
            Box::new(pack_sources),
            &[],
            Remove,
        ),
        (
            "rmaos packed, 255 specular",
            "textures/a/x_roughness.png",
            Box::new(solid_specular),
            &[KEEP],
            Data,
        ),
        (
            "rmaos varying, removed",
            PNG,
            Box::new(rgba_map(64, 64, varying_alpha)),
            &[RMAOS, "alpha.policy=remove"],
            Remove,
        ),
        (
            "rmaos specks of 254",
            PNG,
            Box::new(rgba_map(64, 64, speck)),
            &[RMAOS],
            Remove,
        ),
        ("data RGB", PNG, Box::new(rgb_map(64, 64)), &[DATA], Remove),
        (
            "data RGB data",
            PNG,
            Box::new(rgb_map(64, 64)),
            &[DATA, KEEP],
            Data,
        ),
        (
            "data 255",
            PNG,
            Box::new(rgba_map(64, 64, solid)),
            &[DATA],
            Data,
        ),
        (
            "data DDS",
            "textures/a/x.dds",
            Box::new(dds_map(None)),
            &[DATA, "reencode=true"],
            Data,
        ),
        (
            "data half of 96 x 160",
            PNG,
            Box::new(rgba_map(96, 160, solid)),
            &[DATA, "resize=half", "resize_floor=16"],
            Data,
        ),
        (
            "data varying, swizzle rgb1",
            PNG,
            Box::new(rgba_map(64, 64, varying_alpha)),
            &[DATA, KEEP, "channels.swizzle=rgb1"],
            Data,
        ),
        (
            "data RGB linear",
            PNG,
            Box::new(rgb_map(64, 64)),
            &[DATA, "encoder.bc7_weights=linear"],
            Remove,
        ),
    ];
    let mut wrong = vec![];
    for (what, rel, write, sets, policy) in rows {
        let c = at_max(rel, &write, sets);
        let p = &c.job.profile;
        let subtype = if what.starts_with("rmaos") {
            Subtype::Rmaos
        } else {
            Subtype::GenericData
        };
        assert_eq!(
            (p.subtype, p.format, p.encoder.effort, p.alpha.policy),
            (subtype, Format::Bc7, Effort::Max, policy),
            "{what}"
        );
        let signed = expected(&c.job, Call::Signed);
        assert_ne!(signed, expected(&c.job, Call::Stock), "{what}: the fixture");
        let name = c.encoders["bc7e_fixes"].as_str().unwrap().to_owned();
        if payloads(&c.dds) != signed || name != "bc7e-r2-pdm" {
            wrong.push((what, name));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

const SKIN: &str = "subtype=skin_rfaos";
const COMPLEX: &str = "subtype=complex_material";
const COMPLEX_PATH: &str = "textures/a/x_m.png";
const LINEAR: &str = "encoder.bc7_weights=linear";
const REMOVE: &str = "alpha.policy=remove";

/// The four types of the signed route: the sub-type set, the name each records off the route, and a path it can have.
const TYPES: [(&str, &str, &str); 4] = [
    (RMAOS, "bc7e-r1-pdm", PNG),
    (DATA, "bc7e-r1-std", PNG),
    (SKIN, "bc7e-r1-pdm", PNG),
    (COMPLEX, "bc7e-r1-pdm", COMPLEX_PATH),
];

/// The sources of a packed `_rmaos` whose specular varies. The fact is the assembled image's, not that of the opaque
/// stand-in a pack is first planned on.
fn varying_specular(p: &Path) {
    pack_sources(p);
    ImageBuffer::from_fn(64, 64, |x, y| Luma([varying_alpha(x, y)]))
        .save(p.with_file_name("x_specular.png"))
        .unwrap()
}

/// Note PC6: at Max a data map whose alpha holds data, or a `skin_rfaos` or complex `_m` whose alpha is opaque, encodes
/// every mip with the signed estimate and records `bc7e-r2-pdm`. Each row is built so the flag matters (R and G opposed
/// along two lines, blocks with alpha that pick mode 7). Catches a route that names two types or the opaque claim only,
/// and one that leaves `linear` weights off it.
#[test]
fn max_data_alpha_maps_take_the_signed_estimate() {
    use AlphaPolicy::{Data, Remove};
    type Row<'a> = (
        String,
        &'a str,
        Box<dyn Fn(&Path)>,
        Vec<&'a str>,
        AlphaPolicy,
    );
    let mut rows: Vec<Row> = vec![];
    for (subtype, _, path) in TYPES {
        for (what, extra) in [("varying", None), ("varying, linear", Some(LINEAR))] {
            let sets = [subtype, KEEP].into_iter().chain(extra).collect();
            let write = Box::new(rgba_map(64, 64, varying_alpha));
            rows.push((format!("{subtype} {what}"), path, write, sets, Data));
        }
    }
    let row = |what: &str,
               rel: &'static str,
               write: Box<dyn Fn(&Path)>,
               sets: &[&'static str],
               policy| { (what.to_owned(), rel, write, sets.to_vec(), policy) };
    let dds = "textures/a/x.dds";
    rows.extend([
        // The policy a varying alpha is given unasked.
        row(
            "rmaos varying, unasked",
            PNG,
            Box::new(rgba_map(64, 64, varying_alpha)),
            &[RMAOS],
            Data,
        ),
        row(
            "data varying, unasked",
            PNG,
            Box::new(rgba_map(64, 64, varying_alpha)),
            &[DATA],
            Data,
        ),
        row(
            "rmaos one texel at 254",
            PNG,
            Box::new(rgba_map(64, 64, speck)),
            &[RMAOS, KEEP],
            Data,
        ),
        row(
            "data 16-bit 65534",
            PNG,
            Box::new(rgba16_map(|_, _| 65534)),
            &[DATA, KEEP],
            Data,
        ),
        row(
            "data swizzle rgbr",
            PNG,
            Box::new(rgba_map(64, 64, solid)),
            &[DATA, KEEP, "channels.swizzle=rgbr"],
            Data,
        ),
        // Every mip rounds to 255, and the map is still a data map.
        row(
            "data half size, one in four at 254",
            PNG,
            Box::new(rgba_map(64, 64, |x, y| 255 - (x % 2 * (y % 2)) as u8)),
            &[DATA, KEEP, "resize=half", "resize_floor=16"],
            Data,
        ),
        row(
            "data half of 96 x 160, odd mips",
            PNG,
            // The left third is opaque, so blocks without alpha tell the estimates apart.
            Box::new(rgba_map(96, 160, |x, y| {
                if x < 32 {
                    255
                } else {
                    varying_alpha(x, y)
                }
            })),
            &[DATA, KEEP, "resize=half", "resize_floor=16"],
            Data,
        ),
        row(
            "data +inf alpha",
            dds,
            Box::new(dds_map(Some(|x, y| {
                if (x, y) == (9, 9) {
                    f32::INFINITY
                } else {
                    1.0
                }
            }))),
            &[DATA, KEEP, "reencode=true"],
            Data,
        ),
        row(
            "data NaN alpha",
            dds,
            Box::new(dds_map(Some(
                |x, y| if (x, y) == (9, 9) { f32::NAN } else { 1.0 },
            ))),
            &[DATA, KEEP, "reencode=true"],
            Data,
        ),
        row(
            "packed rmaos, varying specular",
            "textures/a/x_roughness.png",
            Box::new(varying_specular),
            &[],
            Data,
        ),
        row(
            "skin_rfaos opaque",
            PNG,
            Box::new(rgb_map(64, 64)),
            &[SKIN],
            Remove,
        ),
        row(
            "complex _m opaque",
            COMPLEX_PATH,
            Box::new(rgb_map(64, 64)),
            &[COMPLEX, "alpha.policy=remove"],
            Remove,
        ),
    ]);
    let mut wrong = vec![];
    for (what, rel, write, sets, policy) in rows {
        let c = at_max(rel, &write, &sets);
        let p = &c.job.profile;
        assert_eq!(
            (p.format, p.encoder.effort, p.alpha.policy),
            (Format::Bc7, Effort::Max, policy),
            "{what}"
        );
        let claim = (c.job.opaque_alpha, c.job.data_alpha);
        assert!(
            if policy == Data {
                claim.1
            } else {
                claim == (true, false)
            },
            "{what}: {claim:?}"
        );
        let signed = expected(&c.job, Call::Signed);
        assert_ne!(signed, expected(&c.job, Call::Stock), "{what}: the fixture");
        let name = c.encoders["bc7e_fixes"].as_str().unwrap().to_owned();
        if payloads(&c.dds) != signed || name != "bc7e-r2-pdm" {
            wrong.push((what.clone(), name));
        }
        if what.contains("one in four at 254") {
            let inputs = engine::encode::encoder_inputs_for_test(&c.job);
            let opaque = |(_, _, i): &(u32, u32, EncoderInput)| {
                let EncoderInput::Ldr(px) = i else {
                    panic!("BC7 is LDR")
                };
                px.iter().all(|t| t[3] == 255)
            };
            assert!(inputs.iter().all(opaque), "premise: every mip is at 255");
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The alpha policy, payload and route name of a guard row of `everything_else_keeps_its_encode`.
fn assert_kept(what: &str, c: &Converted, policy: AlphaPolicy, name: &str) {
    assert_eq!(c.job.profile.format, Format::Bc7, "{what}");
    assert_eq!(c.job.profile.alpha.policy, policy, "{what}");
    assert_stock(what, c, name);
}

/// Guard (Notes PC4, PC6): everything the signed route does not name writes the bytes and the name it wrote before.
/// Mutations: drop the effort, weights, RDO, perceptual, sub-type, opaque or data condition of `signed`; read opacity
/// from 8-bit codes; leave out the coverage step; drop the alpha 0 or letter `0` exclusion of `data_alpha`.
#[test]
fn everything_else_keeps_its_encode() {
    use AlphaPolicy::{Cutout, Data, Remove};
    for (subtype, name, path) in TYPES {
        let ground = |what: &str, c: &Converted, policy| {
            assert_kept(&format!("{subtype} {what}"), c, policy, name)
        };
        for effort in ["ultrafast", "fast", "default"] {
            let e = format!("encoder.effort={effort}");
            let c = at_max(path, &rgb_map(64, 64), &[subtype, REMOVE, &e]);
            ground(&format!("at {effort}"), &c, Remove);
            let c = at_max(path, &rgba_map(64, 64, varying_alpha), &[subtype, KEEP, &e]);
            ground(&format!("with data alpha at {effort}"), &c, Data);
        }
        // Only `alpha16` stays off the route (`linear` is on it).
        let alpha16 = "encoder.bc7_weights=alpha16";
        let c = at_max(path, &rgb_map(64, 64), &[subtype, REMOVE, alpha16]);
        ground("alpha16", &c, Remove);
        let c = at_max(
            path,
            &rgba_map(64, 64, varying_alpha),
            &[subtype, KEEP, alpha16],
        );
        ground("alpha16 with data alpha", &c, Data);
        for (policy, set) in [
            (AlphaPolicy::Cutout, "alpha.policy=cutout"),
            (AlphaPolicy::Blend, "alpha.policy=blend"),
            (AlphaPolicy::CutoutBlend, "alpha.policy=cutout_blend"),
        ] {
            let c = at_max(path, &rgba_map(64, 64, varying_alpha), &[subtype, set]);
            ground(set, &c, policy);
        }
    }

    type Row<'a> = (&'a str, Box<dyn Fn(&Path)>, &'a [&'a str], AlphaPolicy);
    // Alpha that rounds to 255 or is not finite, under a policy that is not data and with no coverage step: no opaque
    // claim, so the stock route, whatever the 8-bit codes say (Note PC4).
    let rows: [Row; 9] = [
        (
            "cutout, one texel at 254",
            Box::new(rgba_map(64, 64, speck)),
            &[DATA, "alpha.policy=cutout", "mips.coverage=off"],
            Cutout,
        ),
        (
            "cutout, 16-bit 65534",
            Box::new(rgba16_map(|_, _| 65534)),
            &[DATA, "alpha.policy=cutout", "mips.coverage=off"],
            Cutout,
        ),
        // Every mip rounds to 255: an opaque map the claim misses on purpose.
        (
            "cutout, half size, one in four at 254",
            Box::new(rgba_map(64, 64, |x, y| 255 - (x % 2 * (y % 2)) as u8)),
            &[
                DATA,
                "alpha.policy=cutout",
                "mips.coverage=off",
                "resize=half",
                "resize_floor=16",
            ],
            Cutout,
        ),
        (
            "cutout +inf alpha",
            Box::new(dds_map(Some(|x, y| {
                if (x, y) == (9, 9) {
                    f32::INFINITY
                } else {
                    1.0
                }
            }))),
            &[
                DATA,
                "alpha.policy=cutout",
                "mips.coverage=off",
                "reencode=true",
            ],
            Cutout,
        ),
        (
            "cutout NaN alpha",
            Box::new(dds_map(Some(
                |x, y| if (x, y) == (9, 9) { f32::NAN } else { 1.0 },
            ))),
            &[
                DATA,
                "alpha.policy=cutout",
                "mips.coverage=off",
                "reencode=true",
            ],
            Cutout,
        ),
        (
            "swizzle rgb0",
            Box::new(rgba_map(64, 64, solid)),
            &[DATA, KEEP, "channels.swizzle=rgb0"],
            Data,
        ),
        (
            "16-bit cutout, 65534 beside 65535",
            Box::new(rgba16_map(|x, _| if x < 32 { 65534 } else { 65535 })),
            &[DATA, "alpha.policy=cutout", "mips.coverage_rank=tent"],
            Cutout,
        ),
        (
            "cutout at 1.0",
            Box::new(rgba_map(64, 64, solid)),
            &[DATA, "alpha.policy=cutout"],
            Cutout,
        ),
        (
            "diffuse",
            Box::new(rgb_map(64, 64)),
            &["subtype=diffuse"],
            Remove,
        ),
    ];
    for (what, write, sets, policy) in rows {
        let rel = if what.ends_with("alpha") {
            "textures/a/x.dds"
        } else {
            PNG
        };
        let c = at_max(rel, &write, sets);
        assert_kept(what, &c, policy, "bc7e-r1-std");
        if what.contains("one in four") {
            let inputs = engine::encode::encoder_inputs_for_test(&c.job);
            let opaque = |(_, _, i): &(u32, u32, EncoderInput)| {
                let EncoderInput::Ldr(px) = i else {
                    panic!("BC7 is LDR")
                };
                px.iter().all(|t| t[3] == 255)
            };
            assert!(inputs.iter().all(opaque), "premise: every mip is at 255");
        }
    }

    // A complex `_m` that writes alpha 0: parallax off, or a source without alpha (Note AH1).
    let m = "textures/a/x_m.png";
    let c = at_max(
        m,
        &rgba_map(64, 64, varying_alpha),
        &["subtype=complex_material", KEEP, "alpha.parallax=false"],
    );
    assert!(!c.job.data_alpha, "premise: planned as alpha 0");
    assert_kept("complex _m, parallax off", &c, Data, "bc7e-r1-pdm");
    let c = at_max(m, &rgb_map(64, 64), &["subtype=complex_material", KEEP]);
    assert!(!c.job.data_alpha, "premise: planned as alpha 0");
    assert_kept("complex _m, no source alpha", &c, Data, "bc7e-r1-pdm");

    // The normals, with data in alpha too: only `normal` is stock, and the weighted routes stay weighted.
    let normal = |p: &Path| fixture("coat_normal").save(p).unwrap();
    let c = at_max("textures/a/x_n.png", &normal, &["subtype=normal", KEEP]);
    assert!(c.job.data_alpha, "premise: data in alpha");
    assert_kept("normal with data alpha", &c, Data, "bc7e-r1-std");
    for subtype in ["subtype=pbr_normal", "subtype=coat_normal"] {
        let c = at_max("textures/a/x_n.png", &normal, &[subtype, KEEP]);
        assert!(c.job.data_alpha, "premise: data in alpha, {subtype}");
        assert_weighted(&format!("{subtype} with data alpha"), &c);
    }
    let c = at_max(
        "textures/a/x_n.png",
        &|p| fixture("pbr_normal").save(p).unwrap(),
        &["subtype=pbr_normal"],
    );
    assert_weighted("pbr_normal at cs-max", &c);
    let c = at_max(PNG, &rgb_map(96, 16), &["subtype=cubemap", "format=bc7"]);
    assert!(c.job.cube.is_some(), "premise: a cube");
    assert_kept("cube", &c, Remove, "bc7e-r1-std");
}

/// Writes `opposed` as a 64 x 64 uncompressed 32-bit TGA, whose size does not depend on its texels.
fn tga(p: &Path, alpha: fn(u32, u32) -> u8) {
    let mut b = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 64, 0, 64, 0, 32, 0x28];
    for (y, x) in (0..64).flat_map(|y| (0..64).map(move |x| (y, x))) {
        let [r, g, bl] = opposed(x, y);
        b.extend([bl, g, r, alpha(x, y)]);
    }
    std::fs::write(p, b).unwrap();
}

/// Note PC4: a source replaced after planning under the same size and date passes the stamp check, so the signed route
/// asks its prepared levels too: that file fails and nothing of it is written, while the run's other file is. Saved
/// again, it takes today's encode. Catches an alpha map encoded on the opaque route under its name. The job is an
/// opaque claim that is not a data job (Note PC6: a data job is not held to it, see the test after).
#[test]
fn a_source_changed_behind_its_stamp_fails() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("x.tga");
    tga(&src, solid);
    rgb_map(64, 64)(&dir.join("y.png"));
    let out = d.path().join("out");
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "a1");
    let cancel = CancelToken::default();
    let e = Engine::new().unwrap();
    let plan = || {
        let mut req = BatchRequest::new(vec![d.path().join("in")], out.clone(), Target::Cs);
        req.recursive = true;
        req.preset = Some("cs-max".into());
        req.accept = engine::policy::AcceptSuggestions::High;
        req.overrides = [DATA, "alpha.policy=cutout", "mips.coverage=off"]
            .map(|s| engine::overrides::parse_set(s).unwrap())
            .to_vec();
        e.plan(req, &rep, &cancel).unwrap()
    };
    let planned = plan();
    let premise = planned.jobs.iter().find(|j| j.input == src).unwrap();
    assert!(
        premise.opaque_alpha && !premise.data_alpha,
        "an opaque claim, not data"
    );
    let stamp = std::fs::metadata(&src).unwrap().modified().unwrap();
    let dated = |t| {
        let f = std::fs::File::options().write(true).open(&src).unwrap();
        f.set_modified(t).unwrap();
    };
    tga(&src, varying_alpha);
    dated(stamp);
    let job = planned.jobs.iter().find(|j| j.input == src).unwrap();
    let session = engine::session::Session::new().unwrap();
    let refused = session.preview(job, u32::MAX, &cancel).unwrap_err();
    let message = "source changed since planning; save it again and re-run";
    assert_eq!(refused.to_string(), message, "the preview");
    let s = e.run(planned, &rep, &cancel).unwrap();
    assert_eq!((s.converted, s.failed), (1, 1), "{s:#?}");
    let errors: Vec<String> = sink
        .take()
        .into_iter()
        .filter_map(|ev| match ev.kind {
            EventKind::FileFailed { error, .. } => Some(error),
            _ => None,
        })
        .collect();
    assert_eq!(errors, [message]);
    let records = || Manifest::at(&out).read().unwrap();
    let keys: Vec<String> = records().into_keys().collect();
    assert_eq!(keys, ["textures/a/y.dds"]);
    assert!(!out.join("textures/a/x.dds").exists());

    dated(stamp + std::time::Duration::from_secs(5));
    let planned = plan();
    let job = planned
        .jobs
        .iter()
        .find(|j| j.input.ends_with("x.tga"))
        .unwrap()
        .clone();
    let s = e.run(planned, &rep, &cancel).unwrap();
    assert_eq!((s.converted, s.failed), (1, 0), "{s:#?}");
    let written = payloads(&std::fs::read(&job.output).unwrap());
    assert!(written == expected(&job, Call::Stock));
    let raw = &records()["textures/a/x.dds"].raw;
    assert_eq!(raw["encoders"]["bc7e_fixes"], "bc7e-r1-std");
}

/// Note PC6: the opaque claim rests on stored statistics, so a data job is not held to it: its source replaced behind
/// the stamp by one with varying alpha encodes (export and preview), as the signed route's data estimate takes any
/// alpha. Catches the opaque check left on a data job.
#[test]
fn a_data_job_whose_source_changed_behind_its_stamp_encodes() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("x.tga");
    tga(&src, solid);
    let out = d.path().join("out");
    let rep = Reporter::new(Arc::new(VecSink::default()), "a1");
    let cancel = CancelToken::default();
    let e = Engine::new().unwrap();
    let mut req = BatchRequest::new(vec![d.path().join("in")], out.clone(), Target::Cs);
    req.recursive = true;
    req.preset = Some("cs-max".into());
    req.accept = engine::policy::AcceptSuggestions::High;
    req.overrides = vec![engine::overrides::parse_set(DATA).unwrap()];
    let planned = e.plan(req, &rep, &cancel).unwrap();
    let job = planned.jobs[0].clone();
    assert!(job.opaque_alpha && job.data_alpha, "both facts");
    assert_eq!(
        engine::encode::route(&job),
        engine::encode::Bc7Route::PdmSigned
    );
    let stamp = std::fs::metadata(&src).unwrap().modified().unwrap();
    tga(&src, varying_alpha);
    let f = std::fs::File::options().write(true).open(&src).unwrap();
    f.set_modified(stamp).unwrap();
    drop(f);
    let session = engine::session::Session::new().unwrap();
    session
        .preview(&job, u32::MAX, &cancel)
        .expect("the preview");
    let s = e.run(planned, &rep, &cancel).unwrap();
    assert_eq!((s.converted, s.failed), (1, 0), "{s:#?}");
    let records = Manifest::at(&out).read().unwrap();
    assert_eq!(
        records["textures/a/x.dds"].raw["encoders"]["bc7e_fixes"],
        "bc7e-r2-pdm"
    );
}

/// Note PC6: a complex `_m` with parallax on keeps its source alpha as height. A source that loses it behind the stamp
/// (no alpha channel, so it is written as 0) is refused at Max, where the job takes the signed estimate, and nothing is written; at Default
/// the same file encodes. Catches the `alpha_zero` refusal left out, and one that holds at every effort.
#[test]
fn a_complex_m_that_lost_its_alpha_behind_its_stamp_is_refused_at_max_only() {
    // The last row: an opaque claim (not data) by the swizzle `rgb1`, which writes alpha 1 whatever the source holds.
    let swizzled = [
        "alpha.policy=blend",
        "mips.coverage=off",
        "channels.swizzle=rgb1",
    ];
    let rows: [(&[&str], &str, bool); 3] = [
        (&[KEEP], "max", true),
        (&[KEEP], "default", false),
        (&swizzled, "max", true),
    ];
    for (sets, effort, refused) in rows {
        let swizzle = sets.len() > 1;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("in/textures/a");
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("x_m.tga");
        tga(&src, varying_alpha);
        let out = d.path().join("out");
        let sink = Arc::new(VecSink::default());
        let rep = Reporter::new(sink.clone(), "a1");
        let cancel = CancelToken::default();
        let e = Engine::new().unwrap();
        let mut req = BatchRequest::new(vec![d.path().join("in")], out.clone(), Target::Cs);
        req.recursive = true;
        req.preset = Some("cs-max".into());
        req.accept = engine::policy::AcceptSuggestions::High;
        let effort_set = format!("encoder.effort={effort}");
        req.overrides = [COMPLEX, "alpha.parallax=true", &effort_set]
            .into_iter()
            .chain(sets.iter().copied())
            .map(|s| engine::overrides::parse_set(s).unwrap())
            .collect();
        let planned = e.plan(req, &rep, &cancel).unwrap();
        let job = planned.jobs[0].clone();
        assert_eq!(job.data_alpha, !swizzle, "{effort}: premise");
        assert_eq!(job.opaque_alpha, swizzle, "{effort}: premise");
        let stamp = std::fs::metadata(&src).unwrap().modified().unwrap();
        // The same size with no alpha channel: a 24-bit TGA, padded with the bytes the 32-bit one has more.
        let mut b = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 64, 0, 64, 0, 24, 0x20];
        for (y, x) in (0..64).flat_map(|y| (0..64).map(move |x| (y, x))) {
            let [r, g, bl] = opposed(x, y);
            b.extend([bl, g, r]);
        }
        b.resize(std::fs::metadata(&src).unwrap().len() as usize, 0);
        std::fs::write(&src, b).unwrap();
        let f = std::fs::File::options().write(true).open(&src).unwrap();
        f.set_modified(stamp).unwrap();
        drop(f);
        let s = e.run(planned, &rep, &cancel).unwrap();
        let errors: Vec<String> = sink
            .take()
            .into_iter()
            .filter_map(|ev| match ev.kind {
                EventKind::FileFailed { error, .. } => Some(error),
                _ => None,
            })
            .collect();
        if refused {
            assert_eq!((s.converted, s.failed), (0, 1), "{effort}: {s:#?}");
            assert_eq!(
                errors,
                ["source changed since planning; save it again and re-run"]
            );
            assert!(!job.output.exists(), "nothing is written");
        } else {
            assert_eq!(
                (s.converted, s.failed),
                (1, 0),
                "{effort}: {s:#?} {errors:?}"
            );
            assert!(job.output.exists());
        }
    }
}

/// Puts beside `p` the opacity `helper`, which fills its alpha, and a project with the rules in `toml`.
fn filled(p: &Path, helper: &str, opacity: &dyn Fn(&Path), toml: &str) {
    opacity(&p.with_file_name(helper));
    let assigned = "[files.\"textures/a/x_opacity\"]\nhelper.fills = [\"diffuse.a\"]\n";
    let root = p.ancestors().nth(3).unwrap();
    std::fs::write(root.join("sdc.toml"), format!("{assigned}{toml}")).unwrap();
}

/// Notes PC4, PC6: the filled alpha decides, not the RGB source's. A rule on it makes the diffuse a `generic_data`: as
/// data it takes the signed route, as a cutout with no coverage step it has no opaque claim and keeps the stock one.
/// Mutation: read the facts from the RGB source.
#[test]
fn a_varying_fill_is_judged_by_the_fill() {
    let rule = "[[rules]]\nmatch = { alpha = \"varying\" }\nsubtype = \"generic_data\"\n";
    let cutout = "overrides = { alpha = { policy = \"cutout\" }, mips = { coverage = \"off\" } }\n";
    for (extra, signed) in [("", true), (cutout, false)] {
        let rule = format!("{rule}{extra}");
        let write = |p: &Path| {
            rgb_map(64, 64)(p);
            let opacity = |p: &Path| {
                ImageBuffer::from_fn(64, 64, |x, y| Luma([varying_alpha(x, y)]))
                    .save(p)
                    .unwrap()
            };
            filled(p, "x_opacity.png", &opacity, &rule);
        };
        let c = at_max(PNG, &write, &[]);
        assert!(c.job.fill.is_some(), "premise: filled");
        assert_eq!(c.job.profile.subtype, Subtype::GenericData, "premise");
        assert_eq!(c.job.data_alpha, signed, "{extra}");
        if signed {
            assert!(payloads(&c.dds) == expected(&c.job, Call::Signed));
            assert_eq!(c.encoders["bc7e_fixes"], "bc7e-r2-pdm");
        } else {
            assert!(!c.job.opaque_alpha, "the fill is not opaque");
            assert_kept("cutout fill", &c, AlphaPolicy::Cutout, "bc7e-r1-std");
        }
    }
}

/// Note PC4: at the fill loop's retry limit the job is judged by the fill it exports with. The opacity is enlarged from
/// 32 texels, 0.8 in the first column and 2.0 beside it: clamped it varies, wrapped (`0.75 * 0.8 + 0.25 * 2.0 = 1.1`)
/// the fill is 1.0 everywhere. Each rule flips the edge, and with it whether the EXR is read straight, so the job is
/// resolved on the wrapped fill, whose red divided by its own alpha is 1.0, and exports the clamped one, whose stored
/// red is `NEAR`. The swizzle writes red as alpha. The policy is a cutout with no coverage step, so the opaque claim
/// alone decides (a data job is signed whatever the fill). Mutation: keep the fact from the loop.
#[test]
fn the_retry_limit_judges_the_fill_it_exports() {
    /// Below 1.0, and 255 as an 8-bit code, so the unfilled EXR's alpha is constant 255 but not exact.
    const NEAR: f32 = 1.0 - 1.0 / 1024.0;
    let rule = |matches: &str, subtype: &str, edge: &str, straight: bool| {
        format!(
            "[[rules]]\nmatch = {{ {matches} }}\nsubtype = \"{subtype}\"\noverrides = {{ alpha = {{ policy = \"cutout\", exr_straight = {straight} }}, channels = {{ swizzle = \"rgbr\" }}, mips = {{ edge = \"{edge}\", coverage = \"off\" }} }}\n"
        )
    };
    let toml = [
        rule("source_alpha = \"opaque\"", "generic_data", "clamp", true),
        rule("alpha = \"varying\"", "generic_data", "wrap", false),
        rule("alpha = \"constant255\"", "diffuse", "clamp", true),
    ]
    .concat();
    let write = |p: &Path| {
        ImageBuffer::from_fn(64, 64, |x, y| {
            let [_, g, b] = opposed(x, y).map(|c| f32::from(c) / 256.0);
            Rgba([NEAR, g, b, NEAR])
        })
        .save(p)
        .unwrap();
        let opacity = |p: &Path| {
            ImageBuffer::from_fn(32, 32, |x, _| Rgb([if x == 0 { 0.8f32 } else { 2.0 }; 3]))
                .save(p)
                .unwrap()
        };
        filled(p, "x_opacity.exr", &opacity, &toml);
    };
    let c = at_max("textures/a/x.exr", &write, &[]);
    let p = &c.job.profile;
    assert!(c.job.fill.is_some(), "premise: filled");
    assert_eq!(
        (p.subtype, p.alpha.exr_straight, p.mips.edge),
        (Subtype::GenericData, true, MipEdge::Clamp),
        "premise: the second flip"
    );
    assert_kept("retry limit", &c, AlphaPolicy::Cutout, "bc7e-r1-std");
}

/// The mips `preview` encodes for `c`'s job within `max_size`.
fn previewed(c: &Converted, max_size: u32) -> Vec<Vec<u8>> {
    let session = engine::session::Session::new().unwrap();
    let cancel = CancelToken::default();
    session
        .preview_without_rdo(&c.job, max_size, &cancel)
        .unwrap()
        .levels
}

/// `c`'s payloads as the RDO search leaves the stock encode of each level: its result where that shrinks the LZ4 frame,
/// else the stock bytes. The search parameters are written out here for an opaque map.
fn rdo_reference(c: &Converted) -> Vec<Vec<u8>> {
    let p = &c.job.profile;
    assert_eq!(p.alpha.policy, AlphaPolicy::Remove, "premise");
    let exact = p.alpha.exact_opaque;
    let spec = bcrdo::Spec {
        format: bcrdo::Format::Bc7,
        lambda: engine::rdo::lambda(p).unwrap().1,
        opaque_alpha_min: Some(if exact { 255 } else { 254 }),
        cut: None,
        exact_mask: p.encoder.channel_guard.mask() | u8::from(exact) << 3,
        exact_alpha: false,
    };
    let dds = engine::dds::read_dds(&c.dds).unwrap();
    let header = c.dds.len() - dds.data.len();
    let frame = |b: &[u8]| lz4f::compress_entry(b, &mut Vec::new()).unwrap();
    let inputs = engine::encode::encoder_inputs_for_test(&c.job);
    let stock = expected(&c.job, Call::Stock);
    assert_eq!(stock.len(), dds.levels.len());
    (stock.into_iter().zip(&inputs).zip(&dds.levels))
        .map(|((stock, (w, h, input)), (_, _, range))| {
            let EncoderInput::Ldr(px) = input else {
                panic!("BC7 is LDR")
            };
            let place = bcrdo::Place {
                offset: header + range.start,
                independent: c.dds.len() > lz4f::INDEPENDENT_ABOVE,
            };
            let mut searched = stock.clone();
            bcrdo::apply_level(&mut searched, px, *w, *h, place, &spec, &|| false).unwrap();
            if frame(&searched) < frame(&stock) {
                searched
            } else {
                stock
            }
        })
        .collect()
}

/// Guard (Notes PC4, PC6, NR2): `rmaos`, generic data and `skin_rfaos` with an RDO level keep today's route, opaque or with
/// data in alpha: the preview that skips the RDO step writes the stock encode, and the export of an opaque map the RDO
/// search's result (the data rows check the name and the preview only). The complex `_m` has no RDO class, so
/// `encoder.rdo` does nothing and it stays signed. Mutations: drop the RDO condition of `signed`; skip the RDO step
/// for these maps.
#[test]
fn an_rdo_level_keeps_the_stock_estimate() {
    // The complex `_m` has no RDO class (exact-zero alpha guard), so no level reaches it.
    for (subtype, name, path) in TYPES.into_iter().filter(|t| t.0 != COMPLEX) {
        for (level, resolved, lambda) in [
            ("light", RdoLevel::Light, 0.071_504_995_f32),
            ("balanced", RdoLevel::Balanced, 0.130_534_22),
            ("strong", RdoLevel::Strong, 0.4),
        ] {
            let what = format!("{subtype} {level}");
            let rdo = format!("encoder.rdo={level}");
            let c = at_max(path, &rgb_map(64, 64), &[subtype, &rdo]);
            // `rdo_reference` takes production's lambda, so the reference can't show a wrong one.
            assert_eq!(c.job.profile.encoder.rdo, resolved, "{what}");
            assert_eq!(
                engine::rdo::lambda(&c.job.profile),
                Some((engine::rdo::RdoClass::Bc7Data, lambda)),
                "{what}"
            );
            assert_eq!(c.encoders["bc7e_fixes"], name, "{what}");
            let stock = expected(&c.job, Call::Stock);
            assert!(previewed(&c, u32::MAX) == stock, "{what}");
            let searched = rdo_reference(&c);
            assert_ne!(searched, stock, "{what}: the search changes the fixture");
            assert!(payloads(&c.dds) == searched, "{what}: the export");

            // Data in alpha: the same route, the preview that skips the RDO step included.
            let what = format!("{what} with data alpha");
            let c = at_max(
                path,
                &rgba_map(64, 64, varying_alpha),
                &[subtype, KEEP, &rdo],
            );
            assert!(c.job.data_alpha, "{what}");
            assert_eq!(c.encoders["bc7e_fixes"], name, "{what}");
            assert!(
                previewed(&c, u32::MAX) == expected(&c.job, Call::Stock),
                "{what}"
            );
        }
    }
    // No class, so `encoder.rdo` does nothing and the route stays signed.
    let c = at_max(
        COMPLEX_PATH,
        &rgba_map(64, 64, varying_alpha),
        &[COMPLEX, KEEP, "encoder.rdo=balanced"],
    );
    assert!(engine::rdo::class(&c.job.profile).is_none());
    assert_eq!(c.encoders["bc7e_fixes"], "bc7e-r2-pdm");
    assert!(payloads(&c.dds) == expected(&c.job, Call::Signed));
}

/// Note PC4, PC6: the route is the whole map's, not that of the mips a small preview keeps. A blend map with one texel at
/// 254 has no opaque claim, so its small preview keeps the stock estimate on mips that are all opaque; the same map as
/// data takes the signed estimate on them, as its export does. Mutation: decide the route from the prepared levels.
#[test]
fn a_small_preview_follows_the_whole_maps_route() {
    // Squares of 4 x 4 texels, so the mips kept still hold opposed channels.
    let map = |p: &Path| {
        ImageBuffer::from_fn(256, 256, |x, y| {
            let [r, g, b] = opposed(x / 4, y / 4);
            Rgba([r, g, b, speck(x, y)])
        })
        .save(p)
        .unwrap()
    };
    for (sets, call, other) in [
        (
            [DATA, "alpha.policy=blend", "mips.coverage=off"],
            Call::Stock,
            Call::Signed,
        ),
        ([DATA, KEEP, "mips.coverage=off"], Call::Signed, Call::Stock),
    ] {
        let c = at_max(PNG, &map, &sets);
        let small = previewed(&c, 64);
        let first = payloads(&c.dds).len() - small.len();
        assert!(first > 0, "premise: a part of the chain");
        let inputs = engine::encode::encoder_inputs_for_test(&c.job);
        for (_, _, input) in &inputs[first..] {
            let EncoderInput::Ldr(px) = input else {
                panic!("BC7 is LDR")
            };
            assert!(px.iter().all(|t| t[3] == 255), "premise: opaque mips");
        }
        let claim = (c.job.opaque_alpha, c.job.data_alpha);
        assert_eq!(claim, (false, call == Call::Signed), "{sets:?}");
        assert!(small == expected(&c.job, call)[first..], "{sets:?}");
        assert!(
            small != expected(&c.job, other)[first..],
            "{sets:?}: fixture"
        );
    }
}

/// Note PC4: perceptual and a three-letter swizzle, whose missing letter would read as alpha 0, never reach the signed
/// route: validation refuses both on a data map.
#[test]
fn perceptual_and_a_short_swizzle_are_refused() {
    use engine::codes::Code::{CfgInvalid, FmtPerceptualData};
    for (subtype, set, code) in [
        (RMAOS, "encoder.perceptual=true", FmtPerceptualData),
        (DATA, "encoder.perceptual=true", FmtPerceptualData),
        (SKIN, "encoder.perceptual=true", FmtPerceptualData),
        (COMPLEX, "encoder.perceptual=true", FmtPerceptualData),
        (DATA, "channels.swizzle=rgb", CfgInvalid),
    ] {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("in").join(PNG);
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        rgb_map(64, 64)(&src);
        let mut req =
            BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
        req.recursive = true;
        req.preset = Some("cs-max".into());
        req.accept = engine::policy::AcceptSuggestions::High;
        req.overrides = [subtype, set]
            .map(|s| engine::overrides::parse_set(s).unwrap())
            .into();
        let rep = Reporter::new(Arc::new(VecSink::default()), "a1");
        let plan = Engine::new()
            .unwrap()
            .plan(req, &rep, &CancelToken::default())
            .unwrap();
        if code == FmtPerceptualData {
            // A preview can still be asked for the refused job, and the kernel call panics on perceptual.
            assert_ne!(route(&plan.jobs[0]).name(), "bc7e-r2-pdm", "{subtype}");
        }
        let status = &plan.jobs[0].status;
        assert!(
            matches!(status, engine::policy::JobStatus::Error { codes }
                if codes.contains(&code)),
            "{subtype} {set}: {status:?}"
        );
    }
}

// The tests below use the A1 API; the RED run on the code before it left them out.

/// The engine's admitted table is Task 3's, typed above, and not empty.
#[test]
fn the_admitted_table_is_task_3s() {
    let label = |r: A1Row| match r {
        A1Row::PbrNormal => "pbr_normal",
        A1Row::CoatNormal => "coat_normal",
        A1Row::NormalRemove => "normal+remove",
    };
    let table: Vec<_> = A1_ADMITTED.iter().map(|&(r, e)| (label(r), e)).collect();
    assert!(!table.is_empty());
    assert_eq!(table, ADMITTED.to_vec());
}

/// A weighted level stops at a set cancel flag like a stock one, and the job-aware seam (`EncodeCtx::route`) writes
/// the weighted bytes the profile-only seam does not.
#[test]
fn a1_levels_cancel_and_follow_the_context() {
    let px: Vec<[u8; 4]> = fixture("pbr_normal")
        .to_rgba8()
        .pixels()
        .map(|p| p.0)
        .collect();
    let input = EncoderInput::Ldr(px);
    let p = profile(Subtype::PbrNormal);
    let ctx = |route, stop| EncodeCtx {
        cancel: Some(Arc::new(AtomicBool::new(stop))),
        route,
        alpha_zero: false,
    };
    assert!(encode_level(&input, 64, 64, &p, &ctx(Bc7Route::Nm, true)).is_err());
    let weighted = encode_level(&input, 64, 64, &p, &ctx(Bc7Route::Nm, false)).unwrap();
    let stock = encode_level(&input, 64, 64, &p, &EncodeCtx::default()).unwrap();
    assert_ne!(weighted, stock);
    assert_eq!(
        stock,
        encode_level(&input, 64, 64, &p, &ctx(Bc7Route::Std, false)).unwrap()
    );
}
