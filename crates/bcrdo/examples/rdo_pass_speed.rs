//! Time of the whole per-mip RDO pass as the engine runs it (`engine::rdo::apply_level`): the search
//! (`bcrdo::apply_level` on a copy of the level) and the size guard (two `lz4f::compress_entry` calls when the
//! candidate differs). Built once per liblz4 setting to compare the guard's compressors.
//!
//!   cargo run -p bcrdo --offline --release --example rdo_pass_speed -- <list.tsv> <out.tsv> [--threads N]
//!
//! `<list.tsv>` has a header and one row per texture and level: `id class level lambda_bits opaque_min cut mask
//! exact_alpha filtered original reference`. `original` is the encoded DDS the pass starts from, `reference` an
//! uncompressed RGBA8 or BGRA8 DDS of the encoder input with the same mips.
//! `opaque_min`, `cut` and `mask` are 0 when off; `filtered` 1 runs BC1 Strong's prefilter on the reference first (untimed; the original then is not the filtered encode, so
//! that row's candidates differ from production's). Rows run once each, in order; `--threads` sizes rayon's pool.
//!
//! `<out.tsv>` must not exist yet. It gets `ARM <liblz4 version> <frame bytes of a fixed buffer>` (which compressor this build has), one
//! `ROW id class level search_s guard_s mips` per row and one `MIP id index candidate_sha256 original_frame
//! rdo_frame decision` per level, decision `rdo`, `original` or `unchanged` as in the engine.
use bcrdo::{apply_level, prefilter_bc1_strong, Format, Place, Spec};
use sha2::{Digest, Sha256};
use std::error::Error;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;
use texcore::dds::{read_dds, DdsPixelFormat};
use texcore::decode::{decode_level, Decoded};

struct Level {
    w: u32,
    h: u32,
    offset: usize,
    bytes: Vec<u8>,
    px: Vec<[u8; 4]>,
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .map(|i| args[i + 1].clone())
}

fn load(
    original: &Path,
    reference: &Path,
    filtered: bool,
) -> Result<(Format, bool, Vec<Level>), Box<dyn Error>> {
    let base = fs::read(original)?;
    let baseline = read_dds(&base)?;
    let reference_bytes = fs::read(reference)?;
    let reference_path = reference.display();
    let reference = read_dds(&reference_bytes)?;
    // `decode_level` also returns 8-bit pixels for a block-compressed file, which would score against encoded pixels.
    if !matches!(
        reference.format,
        DdsPixelFormat::Rgba8 { .. } | DdsPixelFormat::Bgra8 { .. }
    ) {
        return Err(format!(
            "{reference_path}: the reference is {:?}, not RGBA8 or BGRA8",
            reference.format
        )
        .into());
    }
    let format = match baseline.format {
        DdsPixelFormat::Bc1 { .. } => Format::Bc1,
        DdsPixelFormat::Bc3 { .. } => Format::Bc3,
        DdsPixelFormat::Bc7 { .. } => Format::Bc7,
        other => return Err(format!("{}: unexpected format {other:?}", original.display()).into()),
    };
    if baseline.levels.len() != reference.levels.len() {
        return Err(format!(
            "{}: level count differs from the reference",
            original.display()
        )
        .into());
    }
    let header = base.len() - baseline.data.len();
    let mut levels = Vec::new();
    for ((w, h, range), (rw, rh, rr)) in baseline.levels.iter().zip(&reference.levels) {
        if (w, h) != (rw, rh) {
            return Err(format!(
                "{}: level size differs from the reference",
                original.display()
            )
            .into());
        }
        let Decoded::Ldr(px) = decode_level(reference.format, *w, *h, &reference.data[rr.clone()])?
        else {
            return Err("expected an 8-bit reference".into());
        };
        let px = if filtered {
            prefilter_bc1_strong(&px, *w, *h)
        } else {
            px
        };
        levels.push(Level {
            w: *w,
            h: *h,
            offset: header + range.start,
            bytes: baseline.data[range.clone()].to_vec(),
            px,
        });
    }
    // Pack's entry rule: the whole DDS file is one entry (Note LP1).
    Ok((format, base.len() > lz4f::INDEPENDENT_ABOVE, levels))
}

struct Row<'a> {
    id: &'a str,
    class: &'a str,
    level: &'a str,
    original: &'a str,
    reference: &'a str,
    filtered: bool,
    /// Everything but the format, which the original file gives.
    spec: Spec,
}

fn parse_list(text: &str) -> Result<Vec<Row<'_>>, Box<dyn Error>> {
    let mut rows = text.lines();
    let header = rows.next().ok_or("empty list")?;
    if header != "id\tclass\tlevel\tlambda_bits\topaque_min\tcut\tmask\texact_alpha\tfiltered\toriginal\treference" {
        return Err(format!("unexpected list header {header}").into());
    }
    rows.filter(|r| !r.is_empty())
        .map(|row| {
            let f: Vec<&str> = row.split('\t').collect();
            let [id, class, level, bits, opaque_min, cut, mask, exact_alpha, filtered, original, reference] =
                f[..]
            else {
                return Err(format!("expected 11 fields: {row}").into());
            };
            let opaque_min: u8 = opaque_min.parse()?;
            let cut: u8 = cut.parse()?;
            Ok(Row {
                id,
                class,
                level,
                original,
                reference,
                filtered: filtered == "1",
                spec: Spec {
                    format: Format::Bc7,
                    lambda: f32::from_bits(u32::from_str_radix(bits.trim_start_matches("0x"), 16)?),
                    opaque_alpha_min: (opaque_min != 0).then_some(opaque_min),
                    cut: (cut != 0).then_some(cut),
                    exact_mask: mask.parse()?,
                    exact_alpha: exact_alpha == "1",
                },
            })
        })
        .collect()
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [list, out, ..] = args.as_slice() else {
        return Err("usage: rdo_pass_speed <list.tsv> <out.tsv> [--threads N]".into());
    };
    if let Some(n) = arg(&args, "--threads") {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n.parse()?)
            .build_global()?;
    }
    run(Path::new(list), Path::new(out))
}

fn run(list: &Path, out: &Path) -> Result<(), Box<dyn Error>> {
    let list_dir = list.parent().unwrap_or(Path::new("."));
    let text = fs::read_to_string(list).map_err(|e| format!("{}: {e}", list.display()))?;
    let rows = parse_list(&text)?;
    // `create_new`: swapped or repeated arguments must not empty the list or an earlier result.
    let out_file = fs::File::create_new(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut o = BufWriter::new(out_file);
    let probe: Vec<u8> = (0..300_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 27) as u8)
        .collect();
    let probe_len = lz4f::compress_entry(&probe, &mut Vec::new())?;
    writeln!(
        o,
        "ARM\t{}\t{probe_len}\tthreads {}",
        lz4f::liblz4_version(),
        rayon::current_num_threads()
    )?;
    for row in rows {
        let Row {
            id, class, level, ..
        } = row;
        let (format, independent, levels) = load(
            &list_dir.join(row.original),
            &list_dir.join(row.reference),
            row.filtered,
        )?;
        let spec = Spec { format, ..row.spec };
        let (mut search, mut guard) = (0f64, 0f64);
        let mut mips = Vec::with_capacity(levels.len());
        for (index, lv) in levels.iter().enumerate() {
            let place = Place {
                offset: lv.offset,
                independent,
            };
            let t = Instant::now();
            let mut candidate = lv.bytes.clone();
            apply_level(&mut candidate, &lv.px, lv.w, lv.h, place, &spec, &|| false)
                .map_err(|_| "cancelled")?;
            search += t.elapsed().as_secs_f64();
            let (decision, original_frame, rdo_frame) = if candidate == lv.bytes {
                ("unchanged", 0, 0)
            } else {
                let t = Instant::now();
                let mut frame = Vec::new();
                let original_frame = lz4f::compress_entry(&lv.bytes, &mut frame)?;
                frame.clear();
                let rdo_frame = lz4f::compress_entry(&candidate, &mut frame)?;
                guard += t.elapsed().as_secs_f64();
                let decision = if rdo_frame < original_frame {
                    "rdo"
                } else {
                    "original"
                };
                (decision, original_frame, rdo_frame)
            };
            let sha = hex::encode(Sha256::digest(&candidate));
            mips.push(format!(
                "MIP\t{id}\t{index}\t{sha}\t{original_frame}\t{rdo_frame}\t{decision}"
            ));
        }
        writeln!(
            o,
            "ROW\t{id}\t{class}\t{level}\t{search:.6}\t{guard:.6}\t{}",
            mips.len()
        )?;
        for m in mips {
            writeln!(o, "{m}")?;
        }
        o.flush()?;
    }
    writeln!(o, "END")?;
    o.flush()?;
    Ok(())
}

/// Run with `cargo test -p bcrdo --example rdo_pass_speed`.
#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("rdo_pass_speed-{}-{name}", std::process::id()))
    }

    #[test]
    fn the_list_given_as_the_output_survives() {
        let list = scratch("list.tsv");
        let text = concat!(
            "id\tclass\tlevel\tlambda_bits\topaque_min\tcut\tmask\texact_alpha\tfiltered\toriginal\treference\n",
            "a\tBc1Colour\tlight\t0x3f800000\t0\t0\t0\t0\t0\ta.dds\tb.dds\n"
        );
        fs::write(&list, text).unwrap();
        let result = run(&list, &list);
        let after = fs::read_to_string(&list).unwrap();
        fs::remove_file(&list).unwrap();
        assert_eq!(after, text);
        assert!(result.is_err());
    }

    #[test]
    fn a_compressed_reference_is_refused_by_name_and_format() {
        // A 4x4 DXT1 file: magic, the 124-byte header (height, width, pixel format, caps), one block.
        let mut dds = vec![0u8; 136];
        dds[..4].copy_from_slice(b"DDS ");
        for (at, v) in [
            (4, 124u32),
            (8, 0x1007),
            (12, 4),
            (16, 4),
            (76, 32),
            (80, 4),
            (108, 0x1000),
        ] {
            dds[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        dds[84..88].copy_from_slice(b"DXT1");
        let path = scratch("bc1.dds");
        fs::write(&path, dds).unwrap();
        let result = load(&path, &path, false);
        fs::remove_file(&path).unwrap();
        let error = result.err().expect("a BC1 reference").to_string();
        assert!(
            error.contains("bc1.dds") && error.contains("Bc1"),
            "{error}"
        );
    }
}
