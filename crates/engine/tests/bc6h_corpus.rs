//! Opt-in BC6H Max corpus runner: full-corpus parity with the frozen trial, parity of the kernel refine with the Rust
//! refine, and timing of the production mip path (Note NG). It feeds stored RGB through the same preparation and band
//! encode as the ordinary encoder, using the `test-hooks` entry, so what it writes is what the engine writes.
//!
//! Run (release, one image list and an empty output directory per run):
//!   SDC_BC6H_CORPUS=parity|refine-parity|time SDC_BC6H_BENCH=<bench root> SDC_BC6H_IMAGES=<list>
//!   SDC_BC6H_OUT=<scratch folder> cargo test --release --offline -p engine -p sdc --test bc6h_corpus -- --nocapture
//! The list holds `<set> <image>` lines: `A1k` and `B512` (in-range, `Effort::Max` takes MaxValue), `hdr_real`
//! (linear HDR, takes MaxPeak) and, outside `parity` mode, `gen <name>` for the generated mips. A timing list
//! can contain only one BC6H route.
//! Optional: SDC_BC6H_TARGET=sse2|avx2|avx512 (the ISPC path every encode is forced to, default avx2; `parity` takes
//! only avx2, the dumps' path), SDC_BC6H_DUMPS (default `<bench>/bc6h-max/dumps-t4`), SDC_BC6H_DATA (default
//! `<bench>/bc6h-max/refine-data`), SDC_BC6H_COMMIT (the engine commit recorded in the headers), SDC_BC6H_WORKERS
//! (Rayon workers, default Rayon's), SDC_BC6H_REFINE=kernel|rust (default kernel; `rust` refines MaxValue and MaxPeak
//! with `rrefine`'s per-block search, the kernel's oracle, recorded in the headers as `# refine-path`),
//! SDC_BC6H_ARM=control|max|max-repick (default max; control = `Effort::Default`: L6 value or L5 peak, ISPC only, `time`
//! only; max = the Max search without the re-pick, items `0x08` and `0x0A`, as 3.3 shipped it; max-repick = production
//! Max, the re-pick with production's skip before that search, the combo trial's `--refine 0x18` and `0x1A`; both on
//! either refine) and for `time` SDC_BC6H_REPS (default 3).
//! `parity` checks the live tone table, then each image's fresh ISPC base against the archived dump, then refines and
//! compares every HDR block mask with the trial's. It writes per-image payloads and trial-schema CSVs to the scratch
//! folder, and fails on any difference, naming the image and block. The payloads are compared with the trial's CSVs
//! outside the runner.
//! `refine-parity` encodes each image at Max twice on the target, with the kernel refine and with the Rust refine, and
//! compares the two bases, block observations and payloads. It needs no dumps or trial data. It writes both payloads
//! per image and `refine-parity.csv` (differing blocks per image), then fails on any difference, naming the first
//! image and block.
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use encoders_sys::{Bc6hLevel, Bc6hRefineItems, IspcTarget};
use engine::config::Effort;
use engine::encode::{
    bc6h_tone_table_bytes_for_test, encode_bc6h_stored_for_test, Bc6hBlockObservation,
    Bc6hProbeOptions, Bc6hProbeOutput, Bc6hRoute, EncodeCtx,
};
use engine::ops::Domain;
use rrefine::bc6h::ValueAccumulator;
use sha2::{Digest, Sha256};

/// The trial's tone table (`pins::TONE_TABLE_SHA256`) and its qualifying-mask list.
const TONE_TABLE_SHA256: &str = "39f382fce25192cf909b639bf49acec9fd5cc3c68ddd160f714f465ff53b9a97";
const QMASK_LIST_SHA256: &str = "3a8e512719bc94d0e7051eb14b05152814e18e830ca628e38d4ed8638e9693ac";
/// The production knobs written into the headers: they are fixed in `rrefine`, and the payload comparison is what
/// proves them equal to the trial's.
const KNOBS: &str = "sweeps 8 wide 4,8,16 parts 8 polish 2";
/// The combo trial's knobs (`maxplus-combo` `pc2-candidates.cmds`), written for the `max-repick` arm.
const REPICK_KNOBS: &str = "sweeps 8 wide 4,8,16 parts 8 polish 3 ptop 8 skip-rel 0.5";
const HALF_MAX: f32 = 65504.0;

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn read(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    InRange,
    Hdr,
    Gen,
}

struct Source {
    kind: Kind,
    set: String,
    image: String,
    w: u32,
    h: u32,
    rgb: Vec<[f32; 3]>,
    domain: Domain,
    input_sha: String,
    path: String,
    clamped: u64,
}

impl Source {
    fn dump_name(&self) -> String {
        let (w, h) = (self.w, self.h);
        match self.kind {
            Kind::InRange => format!("{}_{}_{w}x{h}.bin", self.set, self.image.replace('/', "_")),
            _ => format!("{}_{}_{w}x{h}.bin", self.set, self.image),
        }
    }
}

struct Cfg {
    mode: String,
    bench: PathBuf,
    images: PathBuf,
    out: PathBuf,
    dumps: PathBuf,
    data: PathBuf,
    commit: String,
    workers: usize,
    arm: String,
    reps: usize,
    rust_refine: bool,
    target: IspcTarget,
}

impl Cfg {
    /// The probe options every encode of the run starts from.
    fn options(&self) -> Bc6hProbeOptions {
        Bc6hProbeOptions {
            rust_refine: self.rust_refine,
            items: Some(if self.arm().1 {
                Bc6hRefineItems::MaxRepick
            } else {
                Bc6hRefineItems::Max
            }),
            target: Some(self.target),
            ..Default::default()
        }
    }

    /// `SDC_BC6H_ARM`'s effort and whether it adds the re-pick.
    fn arm(&self) -> (Effort, bool) {
        match self.arm.as_str() {
            "control" => (Effort::Default, false),
            "max" => (Effort::Max, false),
            "max-repick" => (Effort::Max, true),
            other => panic!("SDC_BC6H_ARM {other}: control, max or max-repick"),
        }
    }
}

/// `SDC_BC6H_TARGET`'s value: unset means AVX2, the path the trial and the timings ran.
fn parse_target(name: Option<&str>) -> IspcTarget {
    match name {
        None | Some("avx2") => IspcTarget::Avx2,
        Some("sse2") => IspcTarget::Sse2,
        Some("avx512") => IspcTarget::Avx512,
        Some(other) => panic!("SDC_BC6H_TARGET {other}: sse2, avx2 or avx512"),
    }
}

fn build_profile() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

fn prepare_output_dir(out: &Path) {
    std::fs::create_dir_all(out).unwrap();
    assert!(
        std::fs::read_dir(out).unwrap().next().is_none(),
        "SDC_BC6H_OUT must be empty: {}",
        out.display()
    );
    // Claim the directory exclusively if two runners both saw it empty.
    std::fs::File::create_new(out.join(".bc6h-corpus-run"))
        .unwrap_or_else(|e| panic!("cannot claim SDC_BC6H_OUT {}: {e}", out.display()));
}

fn cfg() -> Option<Cfg> {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let mode = var("SDC_BC6H_CORPUS")?;
    let need = |k: &str| {
        PathBuf::from(var(k).unwrap_or_else(|| panic!("SDC_BC6H_CORPUS is set: {k} is required")))
    };
    let bench = need("SDC_BC6H_BENCH");
    let out = need("SDC_BC6H_OUT");
    prepare_output_dir(&out);
    Some(Cfg {
        dumps: var("SDC_BC6H_DUMPS")
            .map_or_else(|| bench.join("bc6h-max").join("dumps-t4"), PathBuf::from),
        data: var("SDC_BC6H_DATA")
            .map_or_else(|| bench.join("bc6h-max").join("refine-data"), PathBuf::from),
        images: need("SDC_BC6H_IMAGES"),
        commit: var("SDC_BC6H_COMMIT").unwrap_or_else(|| "unrecorded".into()),
        workers: var("SDC_BC6H_WORKERS").map_or(0, |v| v.parse().unwrap()),
        arm: var("SDC_BC6H_ARM").unwrap_or_else(|| "max".into()),
        reps: var("SDC_BC6H_REPS").map_or(3, |v| v.parse().unwrap()),
        rust_refine: match var("SDC_BC6H_REFINE").as_deref() {
            None | Some("kernel") => false,
            Some("rust") => true,
            Some(other) => panic!("SDC_BC6H_REFINE {other}: kernel or rust"),
        },
        target: {
            let target = parse_target(var("SDC_BC6H_TARGET").as_deref());
            assert!(
                target.supported(),
                "this CPU cannot run the {target:?} path"
            );
            target
        },
        mode,
        bench,
        out,
    })
}

fn pool(workers: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()
        .unwrap()
}

fn clamp_half(v: f32) -> f32 {
    if v > 0.0 {
        v.min(HALF_MAX)
    } else {
        0.0
    }
}

/// The frozen scorer's in-range load: 16-bit RGB over 65535, cropped to whole blocks.
fn load_in_range(c: &Cfg, set: &str, image: &str) -> Source {
    let dir = if set == "A1k" { "setA-1k" } else { "setB-512" };
    let path = image
        .split('/')
        .fold(c.bench.join("bc6h-max").join(dir), |p, part| p.join(part));
    let bytes = read(&path);
    let mut r = ::image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .unwrap();
    r.no_limits();
    let im = r.decode().unwrap().to_rgb16();
    let (w, h) = im.dimensions();
    let (w4, h4) = (w / 4 * 4, h / 4 * 4);
    let rgb = (0..h4)
        .flat_map(|y| (0..w4).map(move |x| (x, y)))
        .map(|(x, y)| {
            let q = im.get_pixel(x, y);
            [q[0], q[1], q[2]].map(|v| f32::from(v) / 65535.0)
        })
        .collect();
    Source {
        kind: Kind::InRange,
        set: set.into(),
        image: image.into(),
        w: w4,
        h: h4,
        rgb,
        domain: Domain::HdrSrgb,
        input_sha: sha(&bytes),
        path: path.display().to_string(),
        clamped: 0,
    }
}

/// The frozen scorer's half load and clamp (`load_f16`, `clamp_image`).
fn load_hdr(c: &Cfg, image: &str) -> Source {
    let root = c.bench.clone();
    let path = ["images2", "images3"]
        .iter()
        .map(|d| root.join(d).join("hdr_real").join(format!("{image}.f16")))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("no .f16 for hdr_real {image} under {}", root.display()));
    let b = read(&path);
    let u = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    assert_eq!(u(0), 0x0036_3146, "{}: not an F16 file", path.display());
    let (w, h) = (u(4), u(8));
    assert!(w % 4 == 0 && h % 4 == 0);
    let n = w as usize * h as usize;
    assert_eq!(b.len(), 12 + n * 8, "{}: truncated", path.display());
    let mut clamped = 0;
    let rgb = (0..n)
        .map(|i| {
            [0, 1, 2].map(|c| {
                let o = 12 + i * 8 + c * 2;
                let bits = u16::from_le_bytes([b[o], b[o + 1]]);
                let v = clamp_half(half::f16::from_bits(bits).to_f32());
                clamped += u64::from(half::f16::from_f32(v).to_bits() != bits);
                v
            })
        })
        .collect();
    Source {
        kind: Kind::Hdr,
        set: "hdr_real".into(),
        image: image.into(),
        w,
        h,
        rgb,
        domain: Domain::Hdr,
        input_sha: sha(&b),
        path: path.display().to_string(),
        clamped,
    }
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Generated mips (`time` mode). `offgrid-WxH`: sRGB-encoded smooth colour on the 16-bit grid whose green is a dark
/// off-grid float (below 2^-9 / 255, so scaled by 255 it falls between 2^-32 units) in a block checkerboard.
/// `odd-WxH`: the same without the dark blocks. `oddhdr-WxH`: linear HDR with spikes (MaxPeak).
fn gen_source(name: &str) -> Source {
    let (prefix, dims) = name.split_once('-').expect("gen name is <kind>-<W>x<H>");
    let (w, h) = dims.split_once('x').expect("gen dims are <W>x<H>");
    let (w, h): (u32, u32) = (w.parse().unwrap(), h.parse().unwrap());
    let mut rng = Lcg(0x5eed_0000 + u64::from(w) * 31 + u64::from(h));
    let hdr = prefix == "oddhdr";
    let dark = prefix == "offgrid";
    let rgb: Vec<[f32; 3]> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if hdr {
                let base = 0.01 + 0.4 * rng.next();
                let spike = if (x + 2 * y) % 13 == 0 {
                    8.0 + 24.0 * rng.next()
                } else {
                    1.0
                };
                return [base * spike, base * spike * 0.7, base * spike * 0.4];
            }
            let t = (x + y) as f32 / (w + h) as f32;
            let mut code = |phase: f32| {
                let v = (t + phase).fract() * 60000.0 + 2000.0 * rng.next();
                v.floor().clamp(0.0, 65535.0) / 65535.0
            };
            let (r, g, b) = (code(0.0), code(0.3), code(0.6));
            let dark_block = dark && ((x / 4) * 7 + (y / 4) * 3) % 4 == 0;
            let g = if dark_block {
                1.0e-7 + 4.0e-6 * rng.next()
            } else {
                g
            };
            [r, g, b]
        })
        .collect();
    let bytes: Vec<u8> = rgb.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    Source {
        kind: Kind::Gen,
        set: "gen".into(),
        image: name.into(),
        w,
        h,
        rgb,
        domain: if hdr { Domain::Hdr } else { Domain::HdrSrgb },
        input_sha: sha(&bytes),
        path: "generated".into(),
        clamped: 0,
    }
}

fn sources(c: &Cfg) -> Vec<Source> {
    let text = String::from_utf8(read(&c.images)).unwrap();
    assert!(
        !text.trim().is_empty(),
        "SDC_BC6H_IMAGES must list at least one image"
    );
    let mut seen = std::collections::BTreeSet::new();
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let (set, image) = l
                .split_once(' ')
                .unwrap_or_else(|| panic!("not a '<set> <image>' line: {l:?}"));
            assert!(seen.insert((set, image)), "{set} {image} is listed twice");
            match set {
                "A1k" | "B512" => load_in_range(c, set, image),
                "hdr_real" => load_hdr(c, image),
                "gen" => gen_source(image),
                _ => panic!("unknown set {set}"),
            }
        })
        .collect()
}

fn encode(s: &Source, effort: Effort, options: Bc6hProbeOptions) -> Bc6hProbeOutput {
    encode_bc6h_stored_for_test(
        s.rgb.iter().copied(),
        s.w,
        s.h,
        s.domain,
        effort,
        options,
        &EncodeCtx::default(),
    )
    .unwrap()
}

fn first_diff(a: &[u8], b: &[u8]) -> Option<usize> {
    if a.len() != b.len() {
        return Some(a.len().min(b.len()) / 16);
    }
    a.chunks(16).zip(b.chunks(16)).position(|(x, y)| x != y)
}

fn block_report(what: &str, s: &Source, expect: &[u8], got: &[u8], names: (&str, &str)) -> String {
    let i = first_diff(expect, got).unwrap_or(0);
    let bw = (s.w as usize).div_ceil(4);
    let at = |v: &[u8]| {
        v.get(i * 16..i * 16 + 16)
            .map_or("absent".into(), hex::encode)
    };
    format!(
        "FAIL {what} key={}/{} block={i} x={} y={} {} {} {} {} (lengths {} and {})",
        s.set,
        s.image,
        i % bw,
        i / bw,
        names.0,
        at(expect),
        names.1,
        at(got),
        expect.len(),
        got.len()
    )
}

/// The trial's masks: one little-endian u16 per block in `qmask/hdr_real_<image>.bin`.
fn trial_masks(c: &Cfg, image: &str) -> Vec<u16> {
    let b = read(&c.data.join("qmask").join(format!("hdr_real_{image}.bin")));
    b.chunks(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect()
}

fn qmask_list_sha(c: &Cfg) -> String {
    let dir = c.data.join("qmask");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let text: String = names
        .iter()
        .map(|n| format!("{}  qmask/{n}\n", sha(&read(&dir.join(n)))))
        .collect();
    sha(text.as_bytes())
}

/// The trial's names for a route: its `# level` header, `level` column, ISPC flags and Rust item mask.
struct Labels {
    header_level: &'static str,
    level: &'static str,
    flags: &'static str,
    refine: &'static str,
}

impl Labels {
    /// `level` column of an HDR row: the level plus `+r<mask>` when Rust items ran.
    fn level_col(&self) -> String {
        self.tagged(self.level)
    }

    fn tagged(&self, base: &str) -> String {
        if self.refine == "0x00" {
            base.to_string()
        } else {
            format!("{base}+r{}", self.refine)
        }
    }
}

/// `repick`: the `max-repick` arm, whose Rust items the combo trial ran as `0x18` and `0x1A`.
fn labels(route: Bc6hRoute, repick: bool) -> Labels {
    let (header_level, level, flags, refine) = match route {
        Bc6hRoute::MaxValue if repick => ("7 (max_value)", "max_value", "0x200000", "0x18"),
        Bc6hRoute::MaxValue => ("7 (max_value)", "max_value", "0x200000", "0x08"),
        Bc6hRoute::MaxPeak if repick => ("veryslow_peak", "veryslow_peak", "0x00", "0x1A"),
        Bc6hRoute::MaxPeak => ("veryslow_peak", "veryslow_peak", "0x00", "0x0A"),
        Bc6hRoute::Ispc(Bc6hLevel::VeryslowValue) => {
            ("6 (veryslow_value)", "veryslow_value", "0x00", "0x00")
        }
        Bc6hRoute::Ispc(Bc6hLevel::VeryslowPeak) => {
            ("veryslow_peak", "veryslow_peak", "0x00", "0x00")
        }
        Bc6hRoute::Ispc(level) => panic!("unexpected route {level:?}"),
    };
    Labels {
        header_level,
        level,
        flags,
        refine,
    }
}

fn counts(blocks: &[Option<Bc6hBlockObservation>]) -> (usize, usize) {
    let n = |want| {
        blocks
            .iter()
            .filter(|b| **b == Some(Bc6hBlockObservation::Value(want)))
            .count()
    };
    (n(ValueAccumulator::Grid), n(ValueAccumulator::Wide))
}

fn headers(
    c: &Cfg,
    kind: Kind,
    route: Bc6hRoute,
    reps: usize,
    dumps_source: &str,
    tone: &str,
) -> String {
    let repick = c.arm().1;
    let l = labels(route, repick);
    let mut h = String::new();
    let mut w = |s: String| writeln!(h, "{s}").unwrap();
    w("# tool bc6h_corpus (engine test runner)".into());
    w(format!("# level {}", l.header_level));
    w(format!("# flags {}", l.flags));
    w(format!("# isa {}", c.target.name()));
    w(if kind == Kind::Hdr {
        format!("# threads {} reps {reps}", c.workers)
    } else {
        format!("# reps {reps}")
    });
    w(format!("# refine {}", l.refine));
    w(format!(
        "# refine-path {}",
        if c.rust_refine { "rust" } else { "kernel" }
    ));
    w(format!(
        "# knobs {}",
        if repick { REPICK_KNOBS } else { KNOBS }
    ));
    w(dumps_source.into());
    w(format!("# engine-commit {}", c.commit));
    w(format!("# build profile {}", build_profile()));
    if kind == Kind::Hdr {
        w(format!("# tone-table sha256 {tone}"));
        w(format!("# qmask sha256 {}", qmask_list_sha(c)));
    }
    h
}

fn parity(c: &Cfg) {
    assert_eq!(
        c.target,
        IspcTarget::Avx2,
        "parity compares with the trial's AVX2 dumps"
    );
    let (effort, repick) = c.arm();
    assert_eq!(
        effort,
        Effort::Max,
        "parity compares Max with the trial: SDC_BC6H_ARM max or max-repick"
    );
    let srcs = sources(c);
    let tone = sha(&bc6h_tone_table_bytes_for_test());
    std::fs::write(c.out.join("tone-table.txt"), format!("{tone}\n")).unwrap();
    assert_eq!(
        tone, TONE_TABLE_SHA256,
        "TONE MISMATCH: the live tone table differs from the trial's pin"
    );
    let qlist = qmask_list_sha(c);
    assert_eq!(
        qlist, QMASK_LIST_SHA256,
        "the qmask list differs from the trial's pin"
    );
    assert!(
        srcs.iter().all(|s| s.kind != Kind::Gen),
        "generated mips are for time mode"
    );
    let pool = pool(c.workers);
    let dump_dir = |s: &Source| c.dumps.join(if s.kind == Kind::Hdr { "L5" } else { "L7n" });
    let want_route = |s: &Source| {
        if s.kind == Kind::Hdr {
            Bc6hRoute::MaxPeak
        } else {
            Bc6hRoute::MaxValue
        }
    };

    // Fresh forced-AVX2 ISPC bases first: nothing is scored or refined unless they equal the dumps.
    let mut failures = Vec::new();
    for s in &srcs {
        let base = pool.install(|| {
            encode(
                s,
                Effort::Max,
                Bc6hProbeOptions {
                    base_only: true,
                    ..c.options()
                },
            )
        });
        assert_eq!(
            base.route,
            want_route(s),
            "{}/{} routed wrongly",
            s.set,
            s.image
        );
        let dump = read(&dump_dir(s).join(s.dump_name()));
        if base.payload != dump {
            failures.push(block_report(
                "base",
                s,
                &dump,
                &base.payload,
                ("dump", "fresh"),
            ));
        }
    }
    std::fs::write(c.out.join("base-failures.txt"), failures.join("\n")).unwrap();
    assert!(
        failures.is_empty(),
        "{} fresh bases differ from the archived dumps; first: {}",
        failures.len(),
        failures[0]
    );
    eprintln!(
        "bases: {}/{} equal the archived dumps",
        srcs.len(),
        srcs.len()
    );

    let payloads = c.out.join("payloads");
    std::fs::create_dir_all(&payloads).unwrap();
    let mut rows: BTreeMap<Kind, String> = BTreeMap::new();
    let mut inputs: BTreeMap<Kind, String> = BTreeMap::new();
    let mut routes: BTreeMap<Kind, Bc6hRoute> = BTreeMap::new();
    let mut mask_failures = Vec::new();
    for s in &srcs {
        let o = pool.install(|| {
            encode(
                s,
                Effort::Max,
                Bc6hProbeOptions {
                    observe_blocks: true,
                    capture_base: true,
                    ..c.options()
                },
            )
        });
        let key = s.kind;
        routes.insert(key, o.route);
        let blocks = o.blocks.as_ref().expect("observed blocks");
        let payload_sha = sha(&o.payload);
        let base_sha = sha(o.base.as_ref().expect("captured base"));
        std::fs::write(payloads.join(s.dump_name()), &o.payload).unwrap();
        let l = labels(o.route, repick);
        let row = if s.kind == Kind::Hdr {
            let trial = trial_masks(c, &s.image);
            let mut mask_sha = Sha256::new();
            let mut mismatches = 0;
            for (i, ob) in blocks.iter().enumerate() {
                let Some(Bc6hBlockObservation::Peak(m)) = ob else {
                    panic!("{}/{} block {i}: no mask observed", s.set, s.image);
                };
                mask_sha.update(m.to_le_bytes());
                if trial.get(i) != Some(m) {
                    mismatches += 1;
                    if mismatches == 1 {
                        let bw = s.w as usize / 4;
                        mask_failures.push(format!(
                            "FAIL mask key={}/{} block={i} x={} y={} trial {:#06x} production {m:#06x}",
                            s.set,
                            s.image,
                            i % bw,
                            i / bw,
                            trial.get(i).copied().unwrap_or(0xffff)
                        ));
                    }
                }
            }
            if trial.len() != blocks.len() {
                mask_failures.push(format!(
                    "FAIL mask key={}/{} trial holds {} masks, production {} blocks",
                    s.set,
                    s.image,
                    trial.len(),
                    blocks.len()
                ));
            }
            format!(
                "hdr_real,{},{},{},{},{payload_sha},{base_sha},{},{mismatches}\n",
                s.image,
                l.level_col(),
                c.target.name(),
                s.clamped,
                hex::encode(mask_sha.finalize())
            )
        } else {
            let (grid, wide) = counts(blocks);
            format!(
                "{},{},{},{},{},{},{payload_sha},{base_sha},{grid},{wide}\n",
                s.set,
                s.image,
                s.w,
                s.h,
                l.level,
                l.tagged(l.flags)
            )
        };
        rows.entry(key).or_default().push_str(&row);
        writeln!(
            inputs.entry(key).or_default(),
            "# input {} {} {} {}",
            s.set,
            s.image,
            s.input_sha,
            s.path
        )
        .unwrap();
        eprintln!("{}/{}: {payload_sha}", s.set, s.image);
    }
    for (key, rows) in &rows {
        let kind = *key;
        let dumps = c.dumps.join(if kind == Kind::Hdr { "L5" } else { "L7n" });
        let source = sha(&read(&dumps.join("SOURCE.txt")));
        let head = headers(
            c,
            kind,
            routes[key],
            1,
            &format!("# dumps {} SOURCE sha256 {source}", dumps.display()),
            &tone,
        );
        let cols = if kind == Kind::Hdr {
            "set,image,level,target,clamped,payload_sha256,base_sha256,mask_sha256,mask_mismatches"
        } else {
            "set,image,w,h,level,flags,payload_sha256,base_sha256,grid_blocks,wide_blocks"
        };
        let name = if kind == Kind::Hdr {
            "engine-hdr.csv"
        } else {
            "engine-in.csv"
        };
        std::fs::write(
            c.out.join(name),
            format!("{head}{}{cols}\n{rows}", inputs[key]),
        )
        .unwrap();
    }
    std::fs::write(c.out.join("mask-failures.txt"), mask_failures.join("\n")).unwrap();
    assert!(
        mask_failures.is_empty(),
        "{} HDR block masks differ from the trial's; first: {}",
        mask_failures.len(),
        mask_failures[0]
    );
}

fn refine_parity(
    c: &Cfg,
    encode: impl Fn(&Source, Effort, Bc6hProbeOptions) -> Bc6hProbeOutput + Sync,
) {
    assert!(
        c.arm().0 == Effort::Max,
        "refine-parity compares two Max refines: SDC_BC6H_ARM max or max-repick"
    );
    let srcs = sources(c);
    let tone = sha(&bc6h_tone_table_bytes_for_test());
    let pool = pool(c.workers);
    let target = c.target.name();
    let arms = ["kernel", "rust"];
    let dirs = arms.map(|arm| c.out.join("payloads").join(arm));
    for dir in &dirs {
        std::fs::create_dir_all(dir).unwrap();
    }
    let (mut rows, mut inputs, mut failures) = (String::new(), String::new(), Vec::new());
    let mut differing = 0;
    for s in &srcs {
        let [kernel, rust] = [false, true].map(|rust_refine| {
            pool.install(|| {
                encode(
                    s,
                    Effort::Max,
                    Bc6hProbeOptions {
                        observe_blocks: true,
                        capture_base: true,
                        rust_refine,
                        ..c.options()
                    },
                )
            })
        });
        let key = format!("{}/{}", s.set, s.image);
        assert_eq!(kernel.route, rust.route, "{key}: the two refines' routes");
        let blocks = (s.w.div_ceil(4) * s.h.div_ceil(4)) as usize;
        for o in [&kernel, &rust] {
            // Every base block that unpacks is refined and observed; one of a reserved mode is neither.
            let bases = o.base.as_deref().unwrap_or_default().as_chunks::<16>().0;
            let seen = o.blocks.as_deref().unwrap_or_default();
            let fits = |(base, seen): (&[u8; 16], &Option<Bc6hBlockObservation>)| {
                let of_route = match seen {
                    None => false,
                    Some(Bc6hBlockObservation::Value(_)) => o.route == Bc6hRoute::MaxValue,
                    Some(Bc6hBlockObservation::Peak(_)) => o.route == Bc6hRoute::MaxPeak,
                };
                match rrefine::bc6h::unpacks(base) {
                    true => of_route,
                    false => seen.is_none(),
                }
            };
            assert!(
                o.payload.len() == blocks * 16
                    && o.base.as_ref().is_some_and(|b| b.len() == blocks * 16)
                    && seen.len() == blocks
                    && bases.iter().zip(seen).all(fits),
                "{key}: the observations don't fit the base blocks"
            );
        }
        let kernel_base = kernel.base.as_deref().expect("captured base");
        let rust_base = rust.base.as_deref().expect("captured base");
        let base_equal = kernel_base == rust_base;
        if !base_equal {
            failures.push(block_report(
                "base",
                s,
                kernel_base,
                rust_base,
                ("kernel", "rust"),
            ));
        }
        let observations_equal = kernel.blocks == rust.blocks;
        if !observations_equal {
            let (k, r) = (
                kernel.blocks.as_deref().unwrap_or_default(),
                rust.blocks.as_deref().unwrap_or_default(),
            );
            let i = k
                .iter()
                .zip(r)
                .position(|(a, b)| a != b)
                .unwrap_or(k.len().min(r.len()));
            failures.push(format!(
                "FAIL observations key={key} block={i} kernel {:?} rust {:?} (lengths {} and {})",
                k.get(i),
                r.get(i),
                k.len(),
                r.len()
            ));
        }
        let diffs: Vec<usize> = if kernel.payload.len() == rust.payload.len() {
            let pairs = kernel.payload.chunks(16).zip(rust.payload.chunks(16));
            pairs
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(i, _)| i)
                .collect()
        } else {
            (0..kernel.payload.len().max(rust.payload.len()).div_ceil(16)).collect()
        };
        if !diffs.is_empty() {
            failures.push(block_report(
                "refine",
                s,
                &kernel.payload,
                &rust.payload,
                ("kernel", "rust"),
            ));
        }
        differing += usize::from(!(diffs.is_empty() && base_equal && observations_equal));
        for (dir, o) in dirs.iter().zip([&kernel, &rust]) {
            std::fs::write(dir.join(s.dump_name()), &o.payload).unwrap();
        }
        let bw = (s.w as usize).div_ceil(4);
        let first = diffs
            .first()
            .map_or(",,".into(), |i| format!("{i},{},{}", i % bw, i / bw));
        writeln!(
            rows,
            "{},{},{},{},{:?},{target},{},{},{first},{base_equal},{observations_equal},{},{},{}",
            s.set,
            s.image,
            s.w,
            s.h,
            kernel.route,
            kernel.payload.len() / 16,
            diffs.len(),
            sha(&kernel.payload),
            sha(&rust.payload),
            sha(kernel_base),
        )
        .unwrap();
        writeln!(
            inputs,
            "# input {} {} {} {}",
            s.set, s.image, s.input_sha, s.path
        )
        .unwrap();
        eprintln!("{key}: {} differing blocks", diffs.len());
    }
    let mut head = String::new();
    for line in [
        "# tool bc6h_corpus (engine test runner)".to_string(),
        "# mode refine-parity: the kernel refine against rrefine's per-block search, each on its own fresh base"
            .into(),
        format!("# isa {target}"),
        format!("# arm {}", c.arm),
        format!("# workers {}", c.workers),
        format!("# engine-commit {}", c.commit),
        format!("# build profile {}", build_profile()),
        format!("# tone-table sha256 {tone}"),
    ] {
        writeln!(head, "{line}").unwrap();
    }
    let cols = "set,image,w,h,route,target,blocks,differing_blocks,first_block,first_x,first_y,base_equal,observations_equal,kernel_payload_sha256,rust_payload_sha256,base_sha256";
    std::fs::write(
        c.out.join("refine-parity.csv"),
        format!("{head}{inputs}{cols}\n{rows}"),
    )
    .unwrap();
    std::fs::write(c.out.join("refine-failures.txt"), failures.join("\n")).unwrap();
    assert!(
        failures.is_empty(),
        "{differing} of {} images differ between the kernel and the Rust refine; first: {}",
        srcs.len(),
        failures[0]
    );
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn secs(d: Duration) -> f64 {
    d.as_secs_f64()
}

fn timing(c: &Cfg, encode: impl Fn(&Source, Effort, Bc6hProbeOptions) -> Bc6hProbeOutput + Sync) {
    let (effort, repick) = c.arm();
    let t = Instant::now();
    let tone = sha(&bc6h_tone_table_bytes_for_test());
    let tone_init = secs(t.elapsed());
    let srcs = sources(c);
    let pool = pool(c.workers);
    let mut rows = String::new();
    let mut inputs = String::new();
    let mut route = None;
    for s in &srcs {
        let inner = if s.kind == Kind::Gen && s.w * s.h < 4096 {
            200
        } else {
            1
        };
        let run = |options: Bc6hProbeOptions| {
            pool.install(|| {
                let t = Instant::now();
                let mut last = None;
                for _ in 0..inner {
                    last = Some(encode(s, effort, options));
                }
                (secs(t.elapsed()) / f64::from(inner), last.unwrap())
            })
        };
        let mut totals = Vec::new();
        let mut hashes = std::collections::BTreeSet::new();
        for _ in 0..c.reps {
            let (dt, o) = run(c.options());
            totals.push(dt);
            hashes.insert(sha(&o.payload));
            assert_eq!(
                o.route,
                *route.get_or_insert(o.route),
                "{}/{}: timing list mixes BC6H routes",
                s.set,
                s.image
            );
        }
        assert_eq!(hashes.len(), 1, "{}/{}: repeats differ", s.set, s.image);
        let timed_hash = hashes.into_iter().next().unwrap();
        let (mut prep, mut peak, mut ispc, mut refine, mut probed) =
            (vec![], vec![], vec![], vec![], vec![]);
        for _ in 0..c.reps {
            let (dt, o) = run(Bc6hProbeOptions {
                time_phases: true,
                ..c.options()
            });
            let p = o.phases.unwrap();
            prep.push(secs(p.prepare));
            peak.push(secs(p.peak_and_mask));
            ispc.push(secs(p.ispc));
            refine.push(secs(p.refine));
            probed.push(dt);
        }
        // Outside every timer: the Grid and Wide MaxValue blocks (`rrefine::bc6h::value_grid_source` of each block's
        // source), and how many Wide blocks the refine changed.
        let obs = pool.install(|| {
            encode(
                s,
                effort,
                Bc6hProbeOptions {
                    observe_blocks: true,
                    capture_base: true,
                    ..c.options()
                },
            )
        });
        assert_eq!(
            sha(&obs.payload),
            timed_hash,
            "{}/{}: diagnostic payload differs from timed payload",
            s.set,
            s.image
        );
        let (grid, wide, wide_changed) = match obs.blocks.as_ref() {
            Some(b) if obs.route == Bc6hRoute::MaxValue => {
                let (g, w) = counts(b);
                let base = obs.base.as_ref().unwrap();
                let changed = b
                    .iter()
                    .enumerate()
                    .filter(|(i, ob)| {
                        **ob == Some(Bc6hBlockObservation::Value(ValueAccumulator::Wide))
                            && obs.payload[i * 16..i * 16 + 16] != base[i * 16..i * 16 + 16]
                    })
                    .count();
                (g, w, changed)
            }
            _ => (0, 0, 0),
        };
        let l = labels(obs.route, repick);
        let level = if s.domain == Domain::Hdr {
            l.level_col()
        } else {
            l.level.to_string()
        };
        writeln!(
            rows,
            "{},{},{},{},{level},{},{},{:.6},{timed_hash},{:.6},{:.6},{:.6},{:.6},{:.6},{grid},{wide},{wide_changed}",
            s.set,
            s.image,
            s.w,
            s.h,
            l.tagged(l.flags),
            c.target.name(),
            median(totals.clone()),
            median(prep),
            median(peak),
            median(ispc),
            median(refine),
            median(probed),
        )
        .unwrap();
        writeln!(
            inputs,
            "# input {} {} {} {}",
            s.set, s.image, s.input_sha, s.path
        )
        .unwrap();
        eprintln!(
            "{}/{}: total {:.4}s ({:?})",
            s.set,
            s.image,
            median(totals),
            obs.route
        );
    }
    let kind = if srcs.iter().all(|s| s.domain == Domain::Hdr) {
        Kind::Hdr
    } else {
        Kind::InRange
    };
    let route = route.expect("at least one image");
    let mut head = headers(c, kind, route, c.reps, "# dumps none", &tone);
    writeln!(head, "# arm {} workers {}", c.arm, c.workers).unwrap();
    writeln!(head, "# tone-init-s {tone_init:.6}").unwrap();
    writeln!(head, "# no-score: timing only").unwrap();
    let cols = "set,image,w,h,level,flags,target,encode_s,payload_sha256,prep_s,peak_mask_s,ispc_s,refine_s,probed_total_s,grid_blocks,wide_blocks,wide_changed";
    std::fs::write(
        c.out.join(format!("time-{}.csv", c.arm)),
        format!("{head}{inputs}{cols}\n{rows}"),
    )
    .unwrap();
}

fn fixture_cfg(scratch: &Path, mode: &str) -> Cfg {
    let c = Cfg {
        mode: mode.into(),
        bench: scratch.join("bench"),
        images: scratch.join("images.txt"),
        out: scratch.join("out"),
        dumps: scratch.join("dumps"),
        data: scratch.join("data"),
        commit: "test".into(),
        workers: 1,
        arm: "max".into(),
        reps: 1,
        rust_refine: false,
        target: IspcTarget::Avx2,
    };
    std::fs::create_dir(&c.out).unwrap();
    c
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

#[test]
fn the_target_variable_names_the_three_paths() {
    assert_eq!(parse_target(None), IspcTarget::Avx2);
    assert_eq!(parse_target(Some("sse2")), IspcTarget::Sse2);
    assert_eq!(parse_target(Some("avx2")), IspcTarget::Avx2);
    assert_eq!(parse_target(Some("avx512")), IspcTarget::Avx512);
    let other = std::panic::catch_unwind(|| parse_target(Some("avx")))
        .expect_err("an unknown target was accepted");
    assert_eq!(
        panic_text(other.as_ref()),
        "SDC_BC6H_TARGET avx: sse2, avx2 or avx512"
    );
}

/// The chosen target reaches every encode of a timing run and its header and rows.
#[test]
fn timing_forces_the_chosen_target_on_every_encode() {
    let scratch = tempfile::tempdir().unwrap();
    let mut c = fixture_cfg(scratch.path(), "time");
    c.target = IspcTarget::Sse2;
    std::fs::write(&c.images, "gen odd-4x4\n").unwrap();
    let others = AtomicUsize::new(0);
    timing(&c, |s, effort, options| {
        if options.target != Some(IspcTarget::Sse2) {
            others.fetch_add(1, Ordering::Relaxed);
        }
        fixture_encode(s, effort, options)
    });
    assert_eq!(others.load(Ordering::Relaxed), 0, "encodes on another path");
    let csv = std::fs::read_to_string(c.out.join("time-max.csv")).unwrap();
    assert!(csv.contains("\n# isa sse2\n"), "{csv}");
    assert!(csv.contains(",sse2,"), "{csv}");
    assert!(!csv.contains("avx2"), "{csv}");
}

#[test]
#[should_panic(expected = "parity compares with the trial's AVX2 dumps")]
fn parity_refuses_another_target() {
    let scratch = tempfile::tempdir().unwrap();
    let mut c = fixture_cfg(scratch.path(), "parity");
    c.target = IspcTarget::Sse2;
    std::fs::write(&c.images, "A1k missing.png\n").unwrap();
    parity(&c);
}

/// A two-image refine-parity run whose Rust refine differs from the kernel's in blocks 2 and 3 of the first image: the
/// run writes both images' rows and payloads, then fails naming block 2.
#[test]
fn refine_parity_reports_a_differing_block() {
    let scratch = tempfile::tempdir().unwrap();
    let mut c = fixture_cfg(scratch.path(), "refine-parity");
    c.target = IspcTarget::Sse2;
    std::fs::write(&c.images, "gen odd-8x8\ngen odd-12x4\n").unwrap();
    let wrong = AtomicUsize::new(0);
    let encode = |s: &Source, effort: Effort, options: Bc6hProbeOptions| {
        let ok = effort == Effort::Max
            && options.target == Some(IspcTarget::Sse2)
            && options.observe_blocks
            && options.capture_base
            && !options.base_only;
        if !ok {
            wrong.fetch_add(1, Ordering::Relaxed);
        }
        let blocks = (s.w / 4 * (s.h / 4)) as usize;
        let base: Vec<u8> = (0..blocks * 16).map(|i| i as u8).collect();
        let mut payload: Vec<u8> = base.iter().map(|b| b ^ 0x80).collect();
        if options.rust_refine && s.image == "odd-8x8" {
            payload[2 * 16] ^= 1;
            payload[3 * 16 + 5] ^= 1;
        }
        Bc6hProbeOutput {
            route: Bc6hRoute::MaxValue,
            payload,
            base: Some(base),
            blocks: Some(vec![
                Some(Bc6hBlockObservation::Value(
                    ValueAccumulator::Grid
                ));
                blocks
            ]),
            phases: None,
        }
    };
    let panic =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| refine_parity(&c, encode)))
            .expect_err("refine-parity passed a differing block");
    assert_eq!(
        wrong.load(Ordering::Relaxed),
        0,
        "an encode with other options"
    );
    let text = panic_text(panic.as_ref());
    assert!(text.starts_with("1 of 2 images differ"), "{text}");
    assert!(
        text.contains("FAIL refine key=gen/odd-8x8 block=2 x=0 y=1 kernel "),
        "{text}"
    );
    let csv = std::fs::read_to_string(c.out.join("refine-parity.csv")).unwrap();
    assert!(csv.contains("\n# isa sse2\n"), "{csv}");
    let rows: Vec<&str> = csv.lines().filter(|l| l.starts_with("gen,")).collect();
    assert_eq!(rows.len(), 2, "{csv}");
    assert!(
        rows[0].starts_with("gen,odd-8x8,8,8,MaxValue,sse2,4,2,2,0,1,true,true,"),
        "{csv}"
    );
    assert!(
        rows[1].starts_with("gen,odd-12x4,12,4,MaxValue,sse2,3,0,,,,true,true,"),
        "{csv}"
    );
    for arm in ["kernel", "rust"] {
        let dir = c.out.join("payloads").join(arm);
        assert_eq!(
            std::fs::read(dir.join("gen_odd-8x8_8x8.bin"))
                .unwrap()
                .len(),
            64
        );
        assert_eq!(
            std::fs::read(dir.join("gen_odd-12x4_12x4.bin"))
                .unwrap()
                .len(),
            48
        );
    }
}

/// `SDC_BC6H_ARM=max-repick` reaches both refines of a refine-parity run, the kernel's and the Rust one, and its header
/// names the arm.
#[test]
fn refine_parity_passes_the_repick_arm_to_both_refines() {
    let scratch = tempfile::tempdir().unwrap();
    let mut c = fixture_cfg(scratch.path(), "refine-parity");
    c.arm = "max-repick".into();
    std::fs::write(&c.images, "gen odd-8x8\n").unwrap();
    let (kernel, rust, other) = (
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    );
    refine_parity(&c, |s, effort, options| {
        let count = match (effort, options.items, options.rust_refine) {
            (Effort::Max, Some(Bc6hRefineItems::MaxRepick), false) => &kernel,
            (Effort::Max, Some(Bc6hRefineItems::MaxRepick), true) => &rust,
            _ => &other,
        };
        count.fetch_add(1, Ordering::Relaxed);
        let blocks = (s.w / 4 * (s.h / 4)) as usize;
        // The last block has a reserved mode, which nothing refines and no arm observes.
        let mut base = vec![0; blocks * 16];
        base[(blocks - 1) * 16] = 0x13;
        let mut seen = vec![Some(Bc6hBlockObservation::Value(ValueAccumulator::Grid)); blocks];
        seen[blocks - 1] = None;
        Bc6hProbeOutput {
            route: Bc6hRoute::MaxValue,
            payload: vec![1; blocks * 16],
            base: Some(base),
            blocks: Some(seen),
            phases: None,
        }
    });
    let counts = [&kernel, &rust, &other].map(|n| n.load(Ordering::Relaxed));
    assert_eq!(counts, [1, 1, 0], "kernel, rust and other encodes");
    let csv = std::fs::read_to_string(c.out.join("refine-parity.csv")).unwrap();
    assert!(csv.contains("\n# arm max-repick\n"), "{csv}");
}

/// Two arms that captured no block, or only some, are equal and prove nothing. `vec![None; 4]` is what the probe starts
/// from, and all-zero bases unpack. The last two: a run that encoded nothing, and a block of a reserved mode (0x13), which
/// no arm refines, with an observation.
#[test]
fn refine_parity_fails_without_an_observation_per_block() {
    let value = Some(Bc6hBlockObservation::Value(ValueAccumulator::Grid));
    let peak = Some(Bc6hBlockObservation::Peak(0));
    for (base, blocks) in [
        (vec![0; 64], Some(vec![None; 4])),
        (vec![0; 64], None),
        (vec![0; 64], Some(vec![])),
        (vec![0; 64], Some(vec![None; 3])),
        (vec![0; 64], Some(vec![peak; 4])),
        (vec![], None),
        (vec![0x13; 64], Some(vec![value; 4])),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let c = fixture_cfg(scratch.path(), "refine-parity");
        std::fs::write(&c.images, "gen odd-8x8\n").unwrap();
        let encode = |_: &Source, _: Effort, _: Bc6hProbeOptions| Bc6hProbeOutput {
            route: Bc6hRoute::MaxValue,
            payload: vec![1; base.len()],
            base: Some(base.clone()),
            blocks: blocks.clone(),
            phases: None,
        };
        let panic =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| refine_parity(&c, encode)))
                .expect_err("refine-parity passed without its observations");
        let text = panic_text(panic.as_ref());
        assert!(
            text.contains("gen/odd-8x8: the observations don't fit the base blocks"),
            "{blocks:?}: {text}"
        );
    }
}

#[test]
#[should_panic(expected = "refine-parity compares two Max refines: SDC_BC6H_ARM max or max-repick")]
fn refine_parity_refuses_the_control_arm() {
    let scratch = tempfile::tempdir().unwrap();
    let mut c = fixture_cfg(scratch.path(), "refine-parity");
    c.arm = "control".into();
    std::fs::write(&c.images, "gen odd-4x4\n").unwrap();
    refine_parity(&c, |s, effort, options| Bc6hProbeOutput {
        base: Some(vec![0; 16]),
        blocks: Some(vec![None]),
        ..fixture_encode(s, effort, options)
    });
}

#[test]
fn parity_rejects_blank_image_lists_before_writing_results() {
    let scratch = tempfile::tempdir().unwrap();
    let c = fixture_cfg(scratch.path(), "parity");

    for list in ["", " \t\r\n\n"] {
        std::fs::write(&c.images, list).unwrap();
        let result = std::panic::catch_unwind(|| parity(&c));
        assert!(
            std::fs::read_dir(&c.out).unwrap().next().is_none(),
            "parity wrote results for an empty image list"
        );
        let panic = result.expect_err("parity accepted an empty image list");
        assert_eq!(
            panic.downcast_ref::<&str>().copied(),
            Some("SDC_BC6H_IMAGES must list at least one image")
        );
    }
}

#[test]
#[should_panic(expected = "SDC_BC6H_OUT must be empty")]
fn runner_rejects_a_previous_runs_artifacts() {
    let scratch = tempfile::tempdir().unwrap();
    let out = scratch.path();
    std::fs::create_dir(out.join("payloads")).unwrap();
    for name in [
        "engine-hdr.csv",
        "payloads/hdr_real_prior_4x4.bin",
        "mask-failures.txt",
    ] {
        std::fs::write(out.join(name), b"previous run").unwrap();
    }
    prepare_output_dir(out);
}

// Model the two routes and the probe options without requiring an AVX2 encoder or a corpus.
fn fixture_encode(s: &Source, _: Effort, options: Bc6hProbeOptions) -> Bc6hProbeOutput {
    Bc6hProbeOutput {
        route: if s.domain == Domain::Hdr {
            Bc6hRoute::MaxPeak
        } else {
            Bc6hRoute::MaxValue
        },
        payload: vec![0; 16],
        base: None,
        blocks: None,
        phases: options.time_phases.then(Default::default),
    }
}

#[test]
#[should_panic(expected = "diagnostic payload differs from timed payload")]
fn timing_rejects_diagnostic_payload_drift() {
    let scratch = tempfile::tempdir().unwrap();
    let mut c = fixture_cfg(scratch.path(), "time");
    c.reps = 2;
    std::fs::write(&c.images, "gen odd-4x4\n").unwrap();
    timing(&c, |s, effort, options| {
        let mut out = fixture_encode(s, effort, options);
        if !options.observe_blocks && !options.time_phases {
            out.payload[0] = 1;
        }
        out
    });
}

/// `SDC_BC6H_REFINE=rust` reaches every encode of a timing run (the timed, the probed and the observed ones) and the
/// header.
#[test]
fn timing_passes_the_rust_refine_choice_to_every_encode() {
    let scratch = tempfile::tempdir().unwrap();
    let mut c = fixture_cfg(scratch.path(), "time");
    c.reps = 2;
    c.rust_refine = true;
    std::fs::write(&c.images, "gen odd-4x4\n").unwrap();
    let (calls, kernel) = (AtomicUsize::new(0), AtomicUsize::new(0));
    timing(&c, |s, effort, options| {
        calls.fetch_add(1, Ordering::Relaxed);
        if !options.rust_refine {
            kernel.fetch_add(1, Ordering::Relaxed);
        }
        fixture_encode(s, effort, options)
    });
    // Two timed and two probed runs of 200 encodes each (a generated mip under 4096 texels), and one observed encode.
    assert_eq!(calls.load(Ordering::Relaxed), 801);
    assert_eq!(
        kernel.load(Ordering::Relaxed),
        0,
        "encodes without the choice"
    );
    let csv = std::fs::read_to_string(c.out.join("time-max.csv")).unwrap();
    assert!(csv.contains("\n# refine-path rust\n"), "{csv}");
}

#[test]
#[should_panic(expected = "timing list mixes BC6H routes")]
fn timing_rejects_a_mixed_route_list() {
    let scratch = tempfile::tempdir().unwrap();
    let c = fixture_cfg(scratch.path(), "time");
    std::fs::write(&c.images, "gen odd-4x4\ngen oddhdr-4x4\n").unwrap();
    timing(&c, fixture_encode);
}

/// `SDC_BC6H_ARM=max-repick` encodes at Max with the re-pick on every encode of a timing run, and the header and rows
/// carry the combo trial's item masks and knobs, on both routes.
#[test]
fn timing_passes_the_repick_arm_to_every_encode() {
    for (image, level, flags) in [
        ("odd-4x4", "max_value", "0x200000+r0x18"),
        ("oddhdr-4x4", "veryslow_peak+r0x1A", "0x00+r0x1A"),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let mut c = fixture_cfg(scratch.path(), "time");
        c.arm = "max-repick".into();
        c.rust_refine = true;
        std::fs::write(&c.images, format!("gen {image}\n")).unwrap();
        // An HDR header hashes the qualifying-mask list.
        std::fs::create_dir_all(c.data.join("qmask")).unwrap();
        let (calls, other) = (AtomicUsize::new(0), AtomicUsize::new(0));
        timing(&c, |s, effort, options| {
            calls.fetch_add(1, Ordering::Relaxed);
            if effort != Effort::Max
                || options.items != Some(Bc6hRefineItems::MaxRepick)
                || !options.rust_refine
            {
                other.fetch_add(1, Ordering::Relaxed);
            }
            fixture_encode(s, effort, options)
        });
        assert_eq!(calls.load(Ordering::Relaxed), 401, "{image}");
        assert_eq!(
            other.load(Ordering::Relaxed),
            0,
            "{image}: encodes without the arm"
        );
        let csv = std::fs::read_to_string(c.out.join("time-max-repick.csv")).unwrap();
        let refine = if image == "odd-4x4" { "0x18" } else { "0x1A" };
        for line in [
            format!("\n# refine {refine}\n"),
            "\n# knobs sweeps 8 wide 4,8,16 parts 8 polish 3 ptop 8 skip-rel 0.5\n".into(),
            "\n# arm max-repick workers 1\n".into(),
            format!(",{level},{flags},"),
        ] {
            assert!(csv.contains(&line), "{image}: no {line:?} in {csv}");
        }
    }
}

/// The engine's `repick` hook re-picks from the same ISPC base on both routes, with the kernel and with the Rust refine.
#[test]
fn the_repick_hook_moves_blocks_from_the_same_base() {
    for name in ["odd-16x16", "oddhdr-16x16"] {
        let s = gen_source(name);
        for rust_refine in [true, false] {
            let options = Bc6hProbeOptions {
                rust_refine,
                capture_base: true,
                items: Some(Bc6hRefineItems::Max),
                ..Default::default()
            };
            let max = encode(&s, Effort::Max, options);
            let repick = encode(
                &s,
                Effort::Max,
                Bc6hProbeOptions {
                    items: Some(Bc6hRefineItems::MaxRepick),
                    ..options
                },
            );
            let what = format!("{name} rust_refine {rust_refine}");
            assert_eq!(repick.route, max.route, "{what}");
            assert_eq!(repick.base, max.base, "{what}: the bases");
            assert_ne!(repick.payload, max.payload, "{what}: no block re-picked");
        }
    }
}

/// The `repick` hook re-picks exactly the blocks the production skip keeps (`skips_repick` against the mip's
/// `skip_threshold` over the naturals of the hook's own bases in raster order), on both routes: every block is
/// `rrefine`'s search of its base, with or without the re-pick as the skip says, and a skipped block on each route would
/// move if it re-picked, so a hook that ignores the skip writes other bytes.
#[test]
fn the_repick_hook_applies_the_production_skip() {
    use rrefine::bc6h::oracle::{
        refine_hdr_block_items, refine_value_block_items, ITEM_JOINT, ITEM_NEIGH, ITEM_REPICK,
    };
    use rrefine::bc6h::{hdr_natural, mip_peak, skip_threshold, skips_repick, value_natural};
    for name in ["odd-16x16", "oddhdr-16x16"] {
        let s = gen_source(name);
        let hdr = name.starts_with("oddhdr");
        let out = encode(
            &s,
            Effort::Max,
            Bc6hProbeOptions {
                rust_refine: true,
                capture_base: true,
                items: Some(Bc6hRefineItems::MaxRepick),
                ..Default::default()
            },
        );
        assert_eq!(
            out.route,
            if hdr {
                Bc6hRoute::MaxPeak
            } else {
                Bc6hRoute::MaxValue
            }
        );
        let base = out.base.expect("the base is captured");
        // 16 x 16: no padding, and the stored values are in range, so the halves are the stored values' own.
        let w = s.w as usize;
        let halves: Vec<[u16; 4]> = s
            .rgb
            .iter()
            .map(|rgb| {
                let [r, g, b] = rgb.map(|v| half::f16::from_f32(v).to_bits());
                [r, g, b, 0x3c00]
            })
            .collect();
        let texel =
            |i: usize, t: usize| (4 * (i / (w / 4)) + t / 4) * w + 4 * (i % (w / 4)) + t % 4;
        let stored = |i: usize| -> [[f32; 3]; 16] { std::array::from_fn(|t| s.rgb[texel(i, t)]) };
        let rgb = |i: usize| -> [[u16; 3]; 16] {
            std::array::from_fn(|t| {
                let [r, g, b, _] = halves[texel(i, t)];
                [r, g, b]
            })
        };
        let blocks = base.len() / 16;
        let base_of = |i: usize| -> [u8; 16] { base[16 * i..16 * i + 16].try_into().unwrap() };
        let naturals: Vec<_> = (0..blocks)
            .map(|i| {
                if hdr {
                    hdr_natural(&rgb(i), &base_of(i))
                } else {
                    value_natural(&stored(i), &base_of(i))
                }
            })
            .collect();
        let threshold = skip_threshold(naturals.iter().copied());
        let peak = mip_peak(&halves, w, || false).unwrap();
        let refine = |i: usize, repick: bool| {
            if hdr {
                let items = ITEM_NEIGH | ITEM_JOINT | if repick { ITEM_REPICK } else { 0 };
                refine_hdr_block_items(&rgb(i), &base_of(i), peak, items)
            } else {
                let items = ITEM_JOINT | if repick { ITEM_REPICK } else { 0 };
                refine_value_block_items(&stored(i), &base_of(i), items)
            }
        };
        let (mut picked, mut skipped_movers) = (0, 0);
        for (i, &natural) in naturals.iter().enumerate() {
            let skip = skips_repick(natural, threshold);
            let want = refine(i, !skip);
            assert_eq!(out.payload[16 * i..16 * i + 16], want, "{name} block {i}");
            picked += usize::from(!skip);
            skipped_movers += usize::from(skip && refine(i, true) != want);
        }
        println!("SKIP {name} blocks={blocks} picked={picked} skipped_movers={skipped_movers}");
        assert!(picked > 0, "{name}: no block re-picks");
        assert!(
            skipped_movers > 0,
            "{name}: no skipped block would move if it re-picked"
        );
    }
}

#[test]
#[should_panic(expected = "parity compares Max with the trial: SDC_BC6H_ARM max or max-repick")]
fn parity_refuses_the_control_arm() {
    let scratch = tempfile::tempdir().unwrap();
    let mut c = fixture_cfg(scratch.path(), "parity");
    c.arm = "control".into();
    std::fs::write(&c.images, "A1k missing.png\n").unwrap();
    parity(&c);
}

#[test]
fn bc6h_max_corpus_parity_and_timing() {
    let Some(c) = cfg() else {
        eprintln!(
            "skipped: set SDC_BC6H_CORPUS=parity|refine-parity|time with SDC_BC6H_BENCH, SDC_BC6H_IMAGES and SDC_BC6H_OUT"
        );
        return;
    };
    match c.mode.as_str() {
        "parity" => parity(&c),
        "refine-parity" => refine_parity(&c, encode),
        "time" => timing(&c, encode),
        other => panic!("SDC_BC6H_CORPUS {other}: parity, refine-parity or time"),
    }
}
