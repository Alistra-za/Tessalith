use bcrdo::{apply_level, Format, Place, Spec};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::Command;
use texcore::dds::{read_dds, DdsPixelFormat};
use texcore::decode::{decode_level, Decoded};

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn sample_normal_alpha(sample: &str) -> HashMap<String, bool> {
    let mut lines = sample.lines();
    assert!(lines
        .next()
        .unwrap()
        .starts_with("relpath,stratum,subtype,"));
    lines
        .filter_map(|line| {
            // The sample uses unquoted paths in the first column, like hashes.csv.
            let mut fields = line.split(',');
            let rel = fields.next().unwrap();
            if fields.next().unwrap() != "normal" {
                return None;
            }
            let data = match fields.next().unwrap() {
                "normal" | "landscape_normal" => true,
                "pbr_normal" => false,
                subtype => panic!("unexpected normal sample subtype {subtype}"),
            };
            // The corpus records use the engine's ASCII-folded output paths.
            let dds = Path::new(rel).with_extension("dds");
            Some((dds.to_str().unwrap().to_ascii_lowercase(), data))
        })
        .collect()
}

/// The reference beside `hashes.csv`, which is the prototype's and was priced at liblz4 level 9 (HC9); it stays as it
/// was. This copy keeps its baseline and pre-guard columns and has the output and guard columns of the level 10
/// `favorDecSpeed` guard (Note PO), recorded by this test once both copied columns matched on every row.
const REFERENCE: &str = "hashes-lz4l10fds.csv";

/// Writes the row's result to `output`; true when it matches the reference.
fn check(
    root: &Path,
    row: [&str; 13],
    normal_alpha: &HashMap<String, bool>,
    output: &mut impl Write,
) -> bool {
    let [class, _, variant, stratum, rel, lambda, cut, exact_opaque, mask, base_sha, pre_sha, out_sha, guard] =
        row;
    let base = fs::read(root.join("baseline").join(variant).join(stratum).join(rel)).unwrap();
    let reference = fs::read(root.join("ref/ref_rgba8").join(stratum).join(rel)).unwrap();
    let baseline = read_dds(&base).unwrap();
    let reference = read_dds(&reference).unwrap();
    let format = match baseline.format {
        DdsPixelFormat::Bc1 { .. } => Format::Bc1,
        DdsPixelFormat::Bc3 { .. } => Format::Bc3,
        DdsPixelFormat::Bc7 { .. } => Format::Bc7,
        other => panic!("unexpected corpus format {other:?}"),
    };
    let cut: u8 = cut.parse().unwrap();
    let spec = Spec {
        format,
        lambda: f32::from_bits(
            u32::from_str_radix(lambda.strip_prefix("0x").unwrap(), 16).unwrap(),
        ),
        opaque_alpha_min: Some(if exact_opaque == "1" { 255 } else { 254 }),
        cut: (cut != 0).then_some(cut),
        exact_mask: mask.parse().unwrap(),
        exact_alpha: match (class, stratum) {
            ("Bc7ColourAlpha" | "Bc3ColourAlpha", _) => cut == 0,
            ("Bc7Data", "normal") => *normal_alpha
                .get(rel)
                .unwrap_or_else(|| panic!("missing normal sample subtype for {rel}")),
            ("Bc7Data", "coat_normal") => true,
            ("Bc7Data", "rmaos") => false,
            ("Bc7Data", _) => panic!("unexpected BC7 data stratum {stratum}"),
            _ => false,
        },
    };
    let header = if baseline.dx10.is_some() { 148 } else { 128 };
    let independent = base.len() > lz4f::INDEPENDENT_ABOVE;
    let mut candidate = baseline.data.clone();
    assert_eq!(
        baseline.levels.len(),
        reference.levels.len(),
        "{class} {rel}"
    );
    for ((w, h, range), (rw, rh, rr)) in baseline.levels.iter().zip(&reference.levels) {
        assert_eq!((w, h), (rw, rh), "{class} {rel}");
        let Decoded::Ldr(pixels) =
            decode_level(reference.format, *w, *h, &reference.data[rr.clone()]).unwrap()
        else {
            panic!("expected an 8-bit corpus reference for {class} {rel}");
        };
        apply_level(
            &mut candidate[range.clone()],
            &pixels,
            *w,
            *h,
            Place {
                offset: header + range.start,
                independent,
            },
            &spec,
            &|| false,
        )
        .unwrap();
    }
    let actual_base = sha(&base);
    let actual_pre = sha(&candidate);
    let mut verdicts = Vec::with_capacity(baseline.levels.len());
    let mut frame = Vec::new();
    for (i, (_, _, range)) in baseline.levels.iter().enumerate() {
        let before = &baseline.data[range.clone()];
        let after = &mut candidate[range.clone()];
        if before == after {
            verdicts.push(format!("{i}:U:0:0"));
        } else {
            let original_len = lz4f::compress_entry(before, &mut frame).unwrap();
            frame.clear();
            let candidate_len = lz4f::compress_entry(after, &mut frame).unwrap();
            frame.clear();
            let decision = if candidate_len < original_len {
                'K'
            } else {
                after.copy_from_slice(before);
                'R'
            };
            verdicts.push(format!("{i}:{decision}:{original_len}:{candidate_len}"));
        }
    }
    let actual_out = sha(&candidate);
    let actual_guard = verdicts.join(";");
    let ok = (
        actual_base.as_str(),
        actual_pre.as_str(),
        actual_out.as_str(),
        actual_guard.as_str(),
    ) == (base_sha, pre_sha, out_sha, guard);
    let verdict = if ok { "ok" } else { "mismatch" };
    writeln!(
        output,
        "{class}\t{rel}\t{verdict}\t{actual_base}\t{actual_pre}\t{actual_out}\t{actual_guard}"
    )
    .unwrap();
    output.flush().unwrap();
    ok
}

#[test]
#[ignore = "needs SDC_RDO_CORPUS (phase2/corpus) and the research data/sample_main.csv"]
fn search_matches_the_prototype_and_guard_its_level_10_pins() {
    let root = std::env::var_os("SDC_RDO_CORPUS").expect("set SDC_RDO_CORPUS");
    let root = Path::new(&root);
    let out = std::env::var_os("SDC_RDO_CORPUS_OUT").expect("set SDC_RDO_CORPUS_OUT");
    let mut output = BufWriter::new(File::create(out).unwrap());
    let git = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("git rev-parse HEAD");
    assert!(git.status.success(), "git rev-parse HEAD");
    let commit = std::str::from_utf8(&git.stdout).unwrap().trim();
    let dirty = Command::new("git")
        .args(["diff", "--quiet", "HEAD", "--"])
        .status()
        .expect("git diff --quiet HEAD");
    let source = match dirty.code() {
        Some(0) => "",
        Some(1) => " working tree",
        _ => panic!("git diff --quiet HEAD: {dirty}"),
    };
    let manifest_path = root.join(REFERENCE);
    let sample_path = root.join("../../data/sample_main.csv");
    let manifest = fs::read_to_string(&manifest_path).unwrap();
    let sample = fs::read_to_string(&sample_path).unwrap();
    let normal_alpha = sample_normal_alpha(&sample);
    let mut lines = manifest.lines();
    writeln!(
        output,
        "# commit {commit}{source}; {} sha256 {}; {} sha256 {}; {}",
        manifest_path.display(),
        sha(manifest.as_bytes()),
        sample_path.display(),
        sha(sample.as_bytes()),
        lines.next().unwrap()
    )
    .unwrap();
    assert_eq!(lines.next().unwrap(), "class,role,variant,stratum,rel,lambda_bits,cut,exact_opaque,exact_mask,baseline_sha256,pre_guard_data_sha256,output_data_sha256,guard");
    let (mut count, mut mismatches) = (0, 0);
    for line in lines {
        // The manifest uses unquoted game paths and fixed ASCII fields.
        let fields: Vec<_> = line.split(',').collect();
        if !check(
            root,
            fields.try_into().expect("13 corpus fields"),
            &normal_alpha,
            &mut output,
        ) {
            mismatches += 1;
        }
        count += 1;
    }
    assert!(count > 0, "empty corpus");
    assert_eq!(mismatches, 0, "rows marked mismatch in SDC_RDO_CORPUS_OUT");
    eprintln!("{count} corpus rows, 0 mismatches");
}
