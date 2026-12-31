//! Exercise the mip commands on generated DDS files.
mod common;

use engine::dds::{dds_bytes, DdsDesc, Format, ResolvedHeader};
use engine::mip_edit::{add, replace, resize, Alpha, Content};
use std::fs;
use std::path::Path;

fn run(root: &Path, args: &[&str], code: i32) -> (String, String) {
    let out = common::sdc()
        .current_dir(root)
        .arg("mip")
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{args:?}\n{stdout}\n{stderr}"
    );
    (stdout, stderr)
}

// Only the last texel of level zero distinguishes opaque from translucent.
// Level one has unrelated colours, so add and replace must disagree.
fn texture(alpha: u8) -> Vec<u8> {
    let desc = DdsDesc {
        width: 8,
        height: 65,
        format: Format::Rgba8,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let mut top = [63, 127, 141, 255].repeat(8 * 65);
    *top.last_mut().unwrap() = alpha;
    dds_bytes(&desc, &[top, [72, 88, 221, 255].repeat(4 * 32)]).unwrap()
}

#[test]
fn alpha_choice_is_per_file_even_in_a_preview() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let opaque = texture(255);
    let leaf = texture(254);
    fs::write(root.join("a.dds"), &leaf).unwrap();
    fs::write(root.join("b_n.DDS"), &opaque).unwrap();
    fs::write(root.join("other.png"), b"not a DDS").unwrap();
    let mut args = vec!["add", ".", "--kind", "colour", "--dry-run"];
    let preview = run(root, &args, 1);
    assert!(!root.join("mips").exists());
    assert!(preview.0.contains("8x65 (2 mips) -> 8x65 (7 mips)"));
    for word in ["a.dds", "--alpha", "opaque", "blend", "cutout"] {
        assert!(preview.1.contains(word), "{preview:?}");
    }
    args.pop();
    assert_eq!(run(root, &args, 1), preview);
    assert!(!root.join("mips/a.dds").exists());
    assert_eq!(
        fs::read(root.join("mips/b_n.dds")).unwrap(),
        add(&opaque, Content::Colour(Alpha::Opaque)).unwrap()
    );
    let mut leaf = leaf;
    for px in leaf[148..].as_chunks_mut::<4>().0 {
        px[3] = 128;
    }
    fs::write(root.join("a.dds"), &leaf).unwrap();
    run(
        root,
        &["replace", "a.dds", "--kind", "colour", "--alpha", "cutout"],
        0,
    );
    assert_eq!(
        fs::read(root.join("mips/a.dds")).unwrap(),
        replace(&leaf, Content::Colour(Alpha::Cutout { threshold: 127 })).unwrap()
    );
    run(
        root,
        &[
            "replace",
            "a.dds",
            "--kind",
            "colour",
            "--alpha",
            "cutout",
            "--threshold",
            "128",
            "--out",
            "other",
        ],
        0,
    );
    let changed = fs::read(root.join("other/a.dds")).unwrap();
    assert_ne!(changed, fs::read(root.join("mips/a.dds")).unwrap());
    assert_eq!(
        changed,
        replace(&leaf, Content::Colour(Alpha::Cutout { threshold: 128 })).unwrap()
    );
}

#[test]
fn recursive_resize_skips_outputs_and_protects_inputs() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let bytes = texture(43);
    for dir in ["tex", "tex/mips", "tex/sub/resized"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::write(root.join("tex/x.dds"), &bytes).unwrap();
    for path in ["tex/mips/old.dds", "tex/sub/resized/old.dds"] {
        fs::write(root.join(path), b"bad").unwrap();
    }
    let mut args = vec!["resize", "tex", "tex/*.dds", "--recursive", "--max", "32"];
    assert_eq!(run(root, &args, 0).0.lines().count(), 1);
    let dest = root.join("tex/resized/x.dds");
    assert_eq!(fs::read(&dest).unwrap(), resize(&bytes, 32).unwrap());
    fs::write(&dest, b"theirs").unwrap();
    assert!(run(root, &["resize", "tex", "--max", "65"], 0)
        .0
        .contains("already fits"));
    assert!(run(root, &args, 1).1.contains("Not written"));
    assert_eq!(fs::read(&dest).unwrap(), b"theirs");
    args.push("--overwrite");
    run(root, &args, 0);
    assert_eq!(fs::read(&dest).unwrap(), resize(&bytes, 32).unwrap());
    args.extend(["--out", "tex"]);
    assert!(run(root, &args, 1).1.contains("input of this run"));
    assert_eq!(fs::read(root.join("tex/x.dds")).unwrap(), bytes);
}

#[test]
fn invalid_options_are_usage_errors_before_any_write() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("x.dds"), texture(255)).unwrap();
    for args in [
        &["add", "x.dds"][..],
        &["resize", "x.dds"],
        &["replace", "x.dds", "--kind", "normal", "--alpha", "blend"],
        &["add", "x.dds", "--kind", "colour", "--threshold", "12"],
        &[
            "add",
            "x.dds",
            "--kind",
            "colour",
            "--alpha",
            "opaque",
            "--threshold",
            "12",
        ],
    ] {
        run(d.path(), args, 2);
    }
    assert!(!d.path().join("mips").exists());
}
