use bcrdo::{apply_level, Format, Place, Spec};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::Command;
use texcore::dds::{read_dds, DdsPixelFormat};
use texcore::decode::{decode_level, Decoded};

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn check(root: &Path, row: [&str; 13], output: &mut impl Write) {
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
        exact_alpha: cut == 0 && matches!(class, "Bc7ColourAlpha" | "Bc3ColourAlpha"),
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
    assert_eq!(
        (
            actual_base.as_str(),
            actual_pre.as_str(),
            actual_out.as_str(),
            actual_guard.as_str()
        ),
        (base_sha, pre_sha, out_sha, guard),
        "{class} {rel}"
    );
}

#[test]
#[ignore = "needs SDC_RDO_CORPUS (Task 1's corpus folder)"]
fn matches_the_prototype_on_the_corpus() {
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
    let manifest = fs::read_to_string(root.join("hashes.csv")).unwrap();
    let mut lines = manifest.lines();
    writeln!(output, "# commit {commit}; {}", lines.next().unwrap()).unwrap();
    assert_eq!(lines.next().unwrap(), "class,role,variant,stratum,rel,lambda_bits,cut,exact_opaque,exact_mask,baseline_sha256,pre_guard_data_sha256,output_data_sha256,guard");
    let mut count = 0;
    for line in lines {
        // The manifest uses unquoted game paths and fixed ASCII fields.
        let fields: Vec<_> = line.split(',').collect();
        check(
            root,
            fields.try_into().expect("13 corpus fields"),
            &mut output,
        );
        count += 1;
    }
    assert!(count > 0, "empty corpus");
    eprintln!("{count} corpus rows, 0 mismatches");
}
