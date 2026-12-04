//! Time of `bcrdo::apply_level` alone, per class, on the corpus files the RDO tests use (Note LP, Task 8).
//!
//!   cargo run -p bcrdo --offline --release --example rdo_speed -- [<corpus folder>] [--rows N] [--rounds N]
//!       [--threads N] [--strong]
//!
//! `<corpus folder>` defaults to `SDC_RDO_CORPUS`: `hashes.csv`, `baseline/<variant>/<stratum>/<rel>` and
//! `ref/ref_rgba8/<stratum>/<rel>`. The first `--rows` rows of each class (default 8) are run at the row's own
//! lambda and guards, every mip, `--rounds` times (default 3); the minimum round time per file is kept. Only
//! `apply_level` is timed (no load, no guard, no write). `--threads` sizes rayon's pool (default: all cores; 1 gives
//! the one-thread figure). One line per file, then one per class: milliseconds per texture and per Mpix of the chain.
//!
//! `--strong` adds, for the `Bc1Colour` rows, the compiled BC1 Strong filter (`prefilter_bc1_strong`, once per mip)
//! timed on its own, and `apply_level` at Strong's lambda `0x404787ed` on the filtered pixels over the unfiltered
//! baseline's bytes (the filtered re-encode is not timed here; the end-to-end figure is `speed.py`'s).
use bcrdo::{apply_level, prefilter_bc1_strong, Format, Place, Spec};
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::Instant;
use texcore::dds::{read_dds, DdsPixelFormat};
use texcore::decode::{decode_level, Decoded};

const STRONG_BITS: u32 = 0x404787ed;

struct Row {
    class: String,
    variant: String,
    stratum: String,
    rel: String,
    lambda: f32,
    cut: u8,
    exact_opaque: bool,
    mask: u8,
}

struct Level {
    w: u32,
    h: u32,
    range: std::ops::Range<usize>,
    px: Vec<[u8; 4]>,
}

struct Loaded {
    format: Format,
    data: Vec<u8>,
    header: usize,
    levels: Vec<Level>,
    independent: bool,
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .map(|i| args[i + 1].clone())
}

fn load(root: &Path, row: &Row) -> Result<Loaded, Box<dyn Error>> {
    let base = fs::read(
        root.join("baseline")
            .join(&row.variant)
            .join(&row.stratum)
            .join(&row.rel),
    )?;
    let reference = fs::read(root.join("ref/ref_rgba8").join(&row.stratum).join(&row.rel))?;
    let baseline = read_dds(&base)?;
    let reference = read_dds(&reference)?;
    let format = match baseline.format {
        DdsPixelFormat::Bc1 { .. } => Format::Bc1,
        DdsPixelFormat::Bc3 { .. } => Format::Bc3,
        DdsPixelFormat::Bc7 { .. } => Format::Bc7,
        other => return Err(format!("unexpected corpus format {other:?}").into()),
    };
    let mut levels = Vec::new();
    for ((w, h, range), (_, _, rr)) in baseline.levels.iter().zip(&reference.levels) {
        let Decoded::Ldr(px) = decode_level(reference.format, *w, *h, &reference.data[rr.clone()])?
        else {
            return Err("expected an 8-bit corpus reference".into());
        };
        levels.push(Level {
            w: *w,
            h: *h,
            range: range.clone(),
            px,
        });
    }
    Ok(Loaded {
        format,
        header: if baseline.dx10.is_some() { 148 } else { 128 },
        independent: base.len() > lz4f::INDEPENDENT_ABOVE,
        data: baseline.data.clone(),
        levels,
    })
}

fn spec_for(row: &Row, format: Format, lambda: f32) -> Spec {
    Spec {
        format,
        lambda,
        opaque_alpha_min: Some(if row.exact_opaque { 255 } else { 254 }),
        cut: (row.cut != 0).then_some(row.cut),
        exact_mask: row.mask,
        exact_alpha: row.cut == 0
            && matches!(row.class.as_str(), "Bc7ColourAlpha" | "Bc3ColourAlpha"),
    }
}

/// Seconds for `apply_level` over every mip of the file, one copy of the data per call.
fn time_apply(l: &Loaded, spec: &Spec, filtered: Option<&[Vec<[u8; 4]>]>) -> f64 {
    let mut data = l.data.clone();
    let t = Instant::now();
    for (i, lv) in l.levels.iter().enumerate() {
        let px = filtered.map_or(&lv.px, |f| &f[i]);
        let place = Place {
            offset: l.header + lv.range.start,
            independent: l.independent,
        };
        apply_level(
            &mut data[lv.range.clone()],
            px,
            lv.w,
            lv.h,
            place,
            spec,
            &|| false,
        )
        .unwrap();
    }
    t.elapsed().as_secs_f64()
}

fn time_filter(l: &Loaded) -> (f64, Vec<Vec<[u8; 4]>>) {
    let t = Instant::now();
    let out: Vec<_> = l
        .levels
        .iter()
        .map(|lv| prefilter_bc1_strong(&lv.px, lv.w, lv.h))
        .collect();
    (t.elapsed().as_secs_f64(), out)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = args
        .first()
        .filter(|a| !a.starts_with("--"))
        .cloned()
        .or_else(|| std::env::var("SDC_RDO_CORPUS").ok())
        .ok_or("usage: rdo_speed [<corpus folder>] [--rows N] [--rounds N] [--threads N] [--strong] (default folder: SDC_RDO_CORPUS)")?;
    let root = Path::new(&root);
    let rows_per_class: usize = arg(&args, "--rows").map_or(8, |v| v.parse().unwrap());
    let rounds: usize = arg(&args, "--rounds").map_or(3, |v| v.parse().unwrap());
    let strong = args.iter().any(|a| a == "--strong");
    if let Some(n) = arg(&args, "--threads") {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n.parse()?)
            .build_global()?;
    }
    println!("threads {}", rayon::current_num_threads());

    let manifest = fs::read_to_string(root.join("hashes.csv"))?;
    let mut taken: BTreeMap<String, usize> = BTreeMap::new();
    let mut totals: BTreeMap<String, (usize, f64, f64)> = BTreeMap::new();
    let mut strong_totals: BTreeMap<&str, (f64, f64, f64)> = BTreeMap::new();
    for line in manifest.lines().skip(2) {
        let f: Vec<_> = line.split(',').collect();
        let n = taken.entry(f[0].to_string()).or_default();
        if *n >= rows_per_class {
            continue;
        }
        *n += 1;
        let row = Row {
            class: f[0].into(),
            variant: f[2].into(),
            stratum: f[3].into(),
            rel: f[4].into(),
            lambda: f32::from_bits(u32::from_str_radix(f[5].strip_prefix("0x").unwrap(), 16)?),
            cut: f[6].parse()?,
            exact_opaque: f[7] == "1",
            mask: f[8].parse()?,
        };
        let l = load(root, &row)?;
        let mpix: f64 = l
            .levels
            .iter()
            .map(|v| f64::from(v.w) * f64::from(v.h))
            .sum::<f64>()
            / 1e6;
        let spec = spec_for(&row, l.format, row.lambda);
        let best = (0..rounds)
            .map(|_| time_apply(&l, &spec, None))
            .fold(f64::INFINITY, f64::min);
        println!(
            "{}\t{}\t{:.1} ms\t{:.1} ms/Mpix\t{:.2} Mpix",
            row.class,
            row.rel,
            best * 1e3,
            best * 1e3 / mpix,
            mpix
        );
        let e = totals.entry(row.class.clone()).or_default();
        *e = (e.0 + 1, e.1 + best, e.2 + mpix);
        if strong && row.class == "Bc1Colour" {
            let (mut filter, mut filtered) = (f64::INFINITY, Vec::new());
            for _ in 0..rounds {
                let (t, out) = time_filter(&l);
                if t < filter {
                    filter = t;
                }
                filtered = out;
            }
            let spec = spec_for(&row, l.format, f32::from_bits(STRONG_BITS));
            let rdo = (0..rounds)
                .map(|_| time_apply(&l, &spec, Some(&filtered)))
                .fold(f64::INFINITY, f64::min);
            println!(
                "Bc1Strong\t{}\tfilter {:.1} ms ({:.1} ms/Mpix)\tapply {:.1} ms",
                row.rel,
                filter * 1e3,
                filter * 1e3 / mpix,
                rdo * 1e3
            );
            let s = strong_totals.entry("Bc1Strong").or_default();
            *s = (s.0 + filter, s.1 + rdo, s.2 + mpix);
        }
    }
    for (class, (n, secs, mpix)) in &totals {
        println!(
            "CLASS {class}: {n} files, {:.1} ms per texture, {:.1} ms/Mpix",
            secs * 1e3 / *n as f64,
            secs * 1e3 / mpix
        );
    }
    for (name, (filter, rdo, mpix)) in &strong_totals {
        let n = totals["Bc1Colour"].0 as f64;
        println!(
            "CLASS {name}: filter {:.1} ms per texture ({:.1} ms/Mpix), apply at Strong {:.1} ms per texture",
            filter * 1e3 / n,
            filter * 1e3 / mpix,
            rdo * 1e3 / n
        );
    }
    Ok(())
}
