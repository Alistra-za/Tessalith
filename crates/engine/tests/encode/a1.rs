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
use image::{DynamicImage, ImageBuffer, Rgb, Rgba};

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
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in").join(rel);
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    img.save(&src).unwrap();
    let out = d.path().join("out");
    let mut req = BatchRequest::new(vec![d.path().join("in").join(root)], out.clone(), target);
    req.recursive = true;
    req.jobs = jobs;
    req.accept = engine::policy::AcceptSuggestions::High;
    req.on_existing = OnExisting::Overwrite;
    req.overrides = sets
        .iter()
        .map(|s| engine::overrides::parse_set(s).unwrap())
        .collect();
    if let Some((set, shader)) = pick {
        req.set_shaders.insert(set.into(), shader);
    }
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

/// The payload of each level `job`'s export writes, block by block: with `weighted`, the tuned entry on the block
/// alone with this file's tuple; else the stock call. Then the rotated mode 4/5 fix on opaque blocks.
fn expected(job: &ResolvedJob, weighted: bool) -> Vec<Vec<u8>> {
    let p = &job.profile;
    let params = Bc7Params {
        level: level(p.encoder.effort),
        perceptual: p.encoder.perceptual,
        exact_opaque: p.alpha.exact_opaque,
    };
    let tune = band_tune(p);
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
                if weighted {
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
    f.levels
        .iter()
        .map(|(_, _, r)| f.data[r.clone()].to_vec())
        .collect()
}

/// `c` wrote the weighted payload on every level, with the `nm` route name; the stock payload differs on a level.
fn assert_weighted(what: &str, c: &Converted) {
    let written = payloads(&c.dds);
    assert!(written.len() > 3, "{what}: a multi-level chain");
    let want = expected(&c.job, true);
    assert_eq!(written.len(), want.len(), "{what}");
    for (l, (got, want)) in written.iter().zip(&want).enumerate() {
        assert!(got == want, "{what}: level {l} is not the weighted payload");
    }
    assert_ne!(
        written,
        expected(&c.job, false),
        "{what}: the fixture must tell weighted from stock"
    );
    assert_eq!(c.encoders["bc7e_fixes"], "bc7e-r1-nm", "{what}");
}

/// `c` wrote the stock payload on every level, with the `want` route name.
fn assert_stock(what: &str, c: &Converted, want: &str) {
    let written = payloads(&c.dds);
    let stock = expected(&c.job, false);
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
        c.job.shader.as_ref().map(|s| s.shader),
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
        gui.job.shader.as_ref().map(|s| s.shader),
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

/// A weighted level stops at a set cancel flag like a stock one, and the job-aware seam (`EncodeCtx::a1`) writes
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
    let ctx = |a1, stop| EncodeCtx {
        cancel: Some(Arc::new(AtomicBool::new(stop))),
        a1,
        alpha_zero: false,
    };
    assert!(encode_level(&input, 64, 64, &p, &ctx(true, true)).is_err());
    let weighted = encode_level(&input, 64, 64, &p, &ctx(true, false)).unwrap();
    let stock = encode_level(&input, 64, 64, &p, &EncodeCtx::default()).unwrap();
    assert_ne!(weighted, stock);
    assert_eq!(
        stock,
        encode_level(&input, 64, 64, &p, &ctx(false, false)).unwrap()
    );
}
