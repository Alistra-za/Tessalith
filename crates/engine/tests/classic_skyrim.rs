//! Classic Skyrim (Note XE). Check the actual files independently of Tessalith's DDS reader.
use engine::api::{BatchRequest, CancelToken, Engine, Plan};
use engine::config::{Category, Format, Subtype, Target};
use engine::cube::marker::{write_marker, MarkerOverwrite};
use engine::derive::{recipe::LegacyParams, DeriveMode, DeriveRequest};
use engine::events::{NullSink, Reporter};
use engine::overrides::parse_set;
use engine::policy::{offered_for, AcceptSuggestions, JobStatus};
use engine::presets::PresetRegistry;
use image::{ImageBuffer, Rgba};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[path = "common/plan_req.rs"]
mod plan_req;
use plan_req::plan_req;

const CLASSIC: &str = "classic-skyrim";
const PRESETS: [&str; 3] = ["fast-preview", "vanilla-compact", "vanilla-quality"];

#[test]
fn covers_every_selectable_vanilla_preset() {
    let reg = PresetRegistry::builtin().unwrap();
    let mut ids = vec![];
    for preset in reg.selectable() {
        let chain = reg.chain(&preset.id).unwrap();
        if chain.iter().rev().find_map(|p| p.target) != Some(Target::Cs) {
            ids.push(preset.id.as_str());
        }
    }
    ids.sort_unstable();
    assert_eq!(ids, PRESETS);
}

fn request(root: &Path, target: &str, preset: &str) -> BatchRequest {
    let mut r = BatchRequest::with_target(
        vec![root.join("in")],
        root.join(target),
        Some(target.parse().unwrap()),
    );
    r.targets_dir = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../targets"));
    r.accept = AcceptSuggestions::High;
    r.recursive = true;
    r.preset = Some(preset.into());
    r
}

const N: u32 = 64;

fn source(root: &Path, name: &str, st: Subtype, alpha: bool) {
    let file = root.join("in/textures").join(format!("{name}.png"));
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let (w, h) = match st {
        Subtype::Cubemap => (4 * N, 3 * N),
        Subtype::ComplexGrass => (N, 2 * N),
        _ => (N, N),
    };
    ImageBuffer::from_fn(w, h, |x, y| {
        let a = if alpha {
            (13 + (x * 3 + y * 5) % 231) as u8
        } else {
            255
        };
        if st == Subtype::Cubemap && x / N != 1 && y / N != 1 {
            return Rgba([0, 0, 0, 255]);
        }
        if st.category() == Category::Normal || (st == Subtype::ComplexGrass && y >= N) {
            let frequency = match st {
                Subtype::LandscapeNormal => 0.55,
                Subtype::Msn => 0.8,
                Subtype::DetailNormal => 1.4,
                _ => 1.,
            };
            let u = 0.58 * (frequency * f64::from(x * 5 + y) / 19.).sin();
            let v = 0.51 * (frequency * f64::from(y * 7 + x) / 23.).cos();
            let z = (1. - u * u - v * v).sqrt();
            let code = |n: f64| ((n + 1.) * 127.5).round() as u8;
            Rgba([code(u), code(v), code(z), a])
        } else {
            Rgba([
                (x * 3 + y) as u8,
                (y * 2 + 47) as u8,
                (x + 2 * y + 17) as u8,
                a,
            ])
        }
    })
    .save(file)
    .unwrap();
}

fn offered(st: Subtype) -> bool {
    offered_for(Target::Vanilla, st, true)
}

// Leave underscores to the suffix detector on the packed and derived sets.
fn samples(st: Subtype) -> impl Iterator<Item = (String, bool)> {
    let alpha = st.category() != Category::Grayscale && st != Subtype::GenericTwoChannel;
    let stem = st.id().replace('_', "");
    [("solid", false), ("vary", true)]
        .into_iter()
        .filter(move |&(_, varying)| !varying || alpha)
        .map(move |(suffix, varying)| (format!("{stem}{suffix}"), varying))
}

fn project(root: &Path, preset: &str) -> BatchRequest {
    use Subtype::*;
    // The landscape derivation carries its packed height into diffuse alpha and keeps the _p.
    for (name, st) in [
        ("steel", Diffuse),
        ("steel_n", Normal),
        ("steel_rmaos", GenericData),
        ("steel_height", Height),
    ] {
        source(root, &format!("landscape/{name}"), st, false);
    }
    let cs = plan_req(request(root, "cs", "cs-quality"));
    let sets = engine::also::derive_sets(&cs, &Default::default()).0;
    assert_eq!(sets.len(), 1);
    let mut r = request(root, CLASSIC, preset);
    r.derive = Some(DeriveRequest {
        mode: DeriveMode::Vanilla,
        params: LegacyParams::default(),
        sets,
        drop: vec![],
        left_out: Default::default(),
        scanned: false,
    });
    for (name, st) in [
        ("iron_n", Normal),
        ("iron_height", Height),
        ("iron_glossiness", Gray),
    ] {
        source(root, name, st, false);
    }
    for setting in [
        "set:iron.shader=complex_material",
        "subtype:complex_material.mips.variance_bake=true",
    ] {
        r.overrides.push(parse_set(setting).unwrap());
    }
    for st in Subtype::ALL.into_iter().filter(|&s| offered(s)) {
        for (name, varying) in samples(st) {
            source(root, &name, st, varying);
            let policy = match st {
                ComplexGrass => "cutout",
                ComplexMaterial => "data",
                _ if !varying => "remove",
                Diffuse | UiSky => "blend",
                _ => "data",
            };
            for setting in [
                format!("subtype={}", st.id()),
                format!("alpha.policy={policy}"),
            ] {
                r.overrides
                    .push(parse_set(&format!("file:**/{name}.png.{setting}")).unwrap());
            }
        }
    }
    r
}

fn run(plan: Plan, expected: usize) {
    let rep = Reporter::new(Arc::new(NullSink), "classic");
    let summary = Engine::new()
        .unwrap()
        .run(plan, &rep, &CancelToken::default())
        .unwrap();
    assert_eq!(summary.converted as usize, expected, "{summary:?}");
    assert_eq!(summary.failed, 0, "{summary:?}");
}

#[test]
fn refuses_unavailable_types_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let mut r = request(d, CLASSIC, "vanilla-quality");
    for st in Subtype::ALL
        .into_iter()
        .filter(|&s| !offered(s) || s == Subtype::ComplexGrass)
    {
        let id = st.id();
        source(d, id, st, false);
        r.overrides
            .push(parse_set(&format!("file:**/{id}.png.subtype={id}")).unwrap());
    }
    let plan = plan_req(r);
    assert_eq!(plan.jobs.len(), plan.request.overrides.len());
    for j in &plan.jobs {
        let id = j.input.file_stem().unwrap().to_str().unwrap();
        assert!(
            matches!(j.status, JobStatus::Blocked { .. })
                && j.warnings
                    .iter()
                    .any(|w| w.code.as_str() == "CFG-UNAVAILABLE"
                        && w.message
                            .contains(&format!("{id} is unavailable under Classic Skyrim"))),
            "{id}: {:?}",
            j.warnings
        );
    }
    run(plan, 0);
}

// The legacy header ends at byte 128. The only DX10 files accepted here are vanilla comparisons.
fn inspect(file: &Path, st: Subtype, classic: bool) -> Format {
    use Format::*;
    let b = fs::read(file).unwrap();
    let word = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    assert_eq!(&b[..4], b"DDS ");
    assert_eq!((word(4), word(76)), (124, 32));
    let (w, h) = (word(16), word(12));
    let cube = st == Subtype::Cubemap;
    let size = match st {
        Subtype::Cubemap if file.ends_with("marker_e.dds") => (1, 1),
        Subtype::ComplexGrass => (N, 2 * N),
        _ => (N, N),
    };
    assert_eq!((w, h), size, "{file:?}");
    assert_eq!(
        word(112) & 0xfe00,
        if cube { 0xfe00 } else { 0 },
        "{file:?}"
    );
    let dx10 = &b[84..88] == b"DX10";
    assert!(!classic || !dx10, "DX10 header in {file:?}");
    let fmt = match (word(80), &b[84..88]) {
        (4, b"DXT1") => Bc1,
        (4, b"DXT5") => Bc3,
        (4, b"DX10") => match word(128) {
            80 => Bc4,
            83 => Bc5,
            98 => Bc7,
            code => panic!("{file:?} DXGI {code}"),
        },
        (flags, [0, 0, 0, 0]) => {
            match (flags, word(88), [word(92), word(96), word(100), word(104)]) {
                (0x20000, 8, [255, 0, 0, 0]) => R8,
                (0x40, 24, [0xff0000, 0xff00, 0xff, 0]) => Rgb8,
                (0x41, 32, [0xff0000, 0xff00, 0xff, 0xff000000]) => Rgba8,
                _ => panic!("bad masks in {file:?}"),
            }
        }
        _ => panic!("bad pixel format in {file:?}"),
    };
    // Grass stops with two stacked 1x1 halves. UI and the 1x1 marker have no lower levels.
    let levels = match st {
        Subtype::UiSky => 1,
        Subtype::ComplexGrass => w.ilog2() + 1,
        _ => w.max(h).ilog2() + 1,
    };
    assert_eq!(word(28), levels, "{file:?}");
    let mut bytes = if dx10 { 148 } else { 128 };
    for level in 0..levels {
        let x = (w >> level).max(1);
        let y = (h >> level).max(1);
        let blocks = x.div_ceil(4) * y.div_ceil(4);
        let face = match fmt {
            Bc1 | Bc4 => blocks * 8,
            Bc3 | Bc5 | Bc7 => blocks * 16,
            R8 => x * y,
            Rgb8 => x * y * 3,
            Rgba8 => x * y * 4,
            _ => unreachable!(),
        };
        bytes += face * if cube { 6 } else { 1 };
    }
    assert_eq!(b.len(), bytes as usize, "mip payload of {file:?}");
    fmt
}

type Files = BTreeMap<PathBuf, (Subtype, Format)>;

fn export(r: BatchRequest, out: &Path, classic: bool) -> Files {
    use Subtype::*;
    let plan = plan_req(r);
    assert!(plan.failed.is_empty(), "{:?}", plan.failed);
    let job = |name: &str| {
        plan.jobs
            .iter()
            .find(|j| j.output.ends_with(name))
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let iron = job("iron_m.dds");
    assert!(iron.pack.is_some() && iron.bake.is_some());
    assert!(job("steel.dds").derive.as_ref().unwrap().height.is_some());
    assert!(job("steel_p.dds").pack.is_some());
    let mut paths = BTreeMap::new();
    for j in &plan.jobs {
        let st = j.profile.subtype;
        if st == ComplexGrass && classic {
            assert!(matches!(j.status, JobStatus::Blocked { .. }));
            assert!(j
                .warnings
                .iter()
                .any(|w| w.code.as_str() == "CFG-UNAVAILABLE"
                    && w.message
                        .contains("complex_grass is unavailable under Classic Skyrim")));
        } else {
            assert_eq!(
                j.status,
                JobStatus::Ready,
                "{:?}: {:?}",
                j.output,
                j.warnings
            );
            assert!(paths.insert(j.output.clone(), st).is_none());
        }
    }
    // Both grass sources must reach the block above, even in a mixed project.
    let refused = if classic {
        samples(ComplexGrass).count()
    } else {
        0
    };
    assert_eq!(plan.jobs.len(), paths.len() + refused);
    run(plan, paths.len());
    let marker = out.join("textures/marker_e.dds");
    write_marker(&marker, [81, 53, 27], 168, MarkerOverwrite::No)
        .unwrap()
        .unwrap();
    assert!(paths.insert(marker, Cubemap).is_none());
    let mut files = Files::new();
    let mut total = 0;
    for entry in walkdir::WalkDir::new(out) {
        let path = entry.unwrap().into_path();
        if path.extension().is_some_and(|e| e == "dds") {
            let st = paths
                .remove(&path)
                .unwrap_or_else(|| panic!("unexpected {path:?}"));
            let fmt = inspect(&path, st, classic);
            if path.ends_with("marker_e.dds") {
                assert_eq!(fmt, Format::Rgba8);
            }
            total += fs::metadata(&path).unwrap().len();
            files.insert(path.strip_prefix(out).unwrap().into(), (st, fmt));
        }
    }
    assert!(paths.is_empty(), "missing {paths:?}");
    eprintln!("{}: {} DDS, {total} bytes", out.display(), files.len());
    files
}

fn compare(preset: &str) {
    use Format::*;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classic = project(root, preset);
    let mut vanilla = classic.clone();
    vanilla.target = Some(Target::Vanilla.into());
    vanilla.set_export(root.join("vanilla"));
    eprintln!("preset {preset}");
    let mut files = export(classic, &root.join(CLASSIC), true);
    let base = export(vanilla, &root.join("vanilla"), false);
    for st in Subtype::ALL.into_iter().filter(|&s| offered(s)) {
        for (name, _) in samples(st) {
            let file = PathBuf::from(format!("textures/{name}.dds"));
            assert_eq!(base.get(&file).map(|v| v.0), Some(st), "{file:?}");
        }
    }
    for (path, (st, from)) in base {
        if st == Subtype::ComplexGrass {
            assert!(!files.contains_key(&path));
            continue;
        }
        let (kind, to) = files
            .remove(&path)
            .unwrap_or_else(|| panic!("missing {path:?}"));
        assert_eq!(kind, st);
        eprintln!("{} {} {from:?} -> {to:?}", path.display(), st.id());
        match from {
            Bc4 => assert_eq!(to, R8),
            Bc5 => assert_eq!(to, Bc1),
            Bc7 => {
                // Complex material keeps the data channel even when it is constant.
                let removed = st != Subtype::ComplexMaterial
                    && path.ends_with(format!("{}solid.dds", st.id().replace('_', "")));
                assert_eq!(to, if removed { Bc1 } else { Bc3 }, "{path:?}");
            }
            _ => assert_eq!(from, to),
        }
    }
    assert!(files.is_empty());
}

#[test]
fn quality() {
    compare("vanilla-quality");
}
#[test]
fn compact() {
    compare("vanilla-compact");
}
#[test]
fn preview() {
    compare("fast-preview");
}

// RGB code PSNR of mip zero against an uncompressed export of the same normal.
// BC1 blocks decode to RGBA. The legacy RGBA8 reference stores BGRA.
fn psnr(bc1: &[u8], raw: &[u8]) -> f64 {
    let side = N as usize;
    let mut error = 0.;
    let blocks = bc1[..side * side / 2].as_chunks::<8>().0;
    for (i, b) in blocks.iter().enumerate() {
        let mut decoded = [0; 64];
        bcdec_rs::bc1(b, &mut decoded, 16);
        let start = i / (side / 4) * 4 * side + i % (side / 4) * 4;
        for (j, pixel) in decoded.as_chunks::<4>().0.iter().enumerate() {
            let pos = 4 * (start + j / 4 * side + j % 4);
            for c in 0..3 {
                error += (f64::from(pixel[c]) - f64::from(raw[pos + 2 - c])).powi(2);
            }
        }
    }
    10. * (255. * 255. * (3 * side * side) as f64 / error).log10()
}

#[test]
fn opaque_normal_quality() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut r = request(root, CLASSIC, "vanilla-quality");
    let normals: Vec<_> = Subtype::ALL
        .into_iter()
        .filter(|&st| offered(st) && st.category() == Category::Normal)
        .collect();
    for st in &normals {
        let name = st.id().replace('_', "");
        source(root, &name, *st, false);
        r.overrides
            .push(parse_set(&format!("file:**/{name}.png.subtype={}", st.id())).unwrap());
    }
    r.overrides.push(parse_set("alpha.policy=remove").unwrap());
    run(plan_req(r.clone()), normals.len());
    r.set_export(root.join("reference"));
    r.overrides.push(parse_set("format=rgba8").unwrap());
    run(plan_req(r), normals.len());
    for st in normals {
        let name = format!("textures/{}.dds", st.id().replace('_', ""));
        let bc = root.join(CLASSIC).join(&name);
        let raw = root.join("reference").join(&name);
        assert_eq!(inspect(&bc, st, true), Format::Bc1);
        assert_eq!(inspect(&raw, st, true), Format::Rgba8);
        let db = psnr(
            &fs::read(bc).unwrap()[128..],
            &fs::read(raw).unwrap()[128..],
        );
        eprintln!("{} BC1 vs RGBA8 {db:.2} dB", st.id());
    }
}
