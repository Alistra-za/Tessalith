//! Exercise the mip commands on generated DDS files.
mod common;

use engine::config::Effort;
use engine::dds::{dds_bytes, DdsDesc, Format, ResolvedHeader};
use engine::mip_edit::{add, replace, resize, Alpha, Content, Options};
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
    let mut top = [63, 127, 141, 255].repeat(8 * 65);
    *top.last_mut().unwrap() = alpha;
    dds(
        8,
        65,
        Format::Rgba8,
        &[top, [72, 88, 221, 255].repeat(4 * 32)],
    )
}

fn dds(width: u32, height: u32, format: Format, levels: &[Vec<u8>]) -> Vec<u8> {
    let desc = DdsDesc {
        width,
        height,
        format,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    dds_bytes(&desc, levels).unwrap()
}

#[test]
fn colour_data_keeps_hidden_colour_and_averages_alpha_separately() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let src = dds(2, 1, Format::Rgba8, &[vec![255, 0, 0, 0, 0, 0, 255, 128]]);
    fs::write(root.join("mask.dds"), &src).unwrap();
    for verb in ["add", "replace"] {
        run(
            root,
            &[
                verb, "mask.dds", "--kind", "colour", "--alpha", "data", "--out", verb,
            ],
            0,
        );
        let out = fs::read(root.join(verb).join("mask.dds")).unwrap();
        assert_eq!(&out[src.len()..], &[188, 0, 188, 64]);
    }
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
    for word in [
        "a.dds",
        "--alpha",
        "opaque",
        "blend",
        "cutout",
        "--alpha data",
    ] {
        assert!(preview.1.contains(word), "{preview:?}");
    }
    args.pop();
    assert_eq!(run(root, &args, 1), preview);
    assert!(!root.join("mips/a.dds").exists());
    assert_eq!(
        fs::read(root.join("mips/b_n.dds")).unwrap(),
        add(
            &opaque,
            Content::Colour(Alpha::Opaque),
            Options::new(Effort::Max)
        )
        .unwrap()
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
        replace(
            &leaf,
            Content::Colour(Alpha::Cutout { threshold: 127 }),
            Options::new(Effort::Max)
        )
        .unwrap()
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
        replace(
            &leaf,
            Content::Colour(Alpha::Cutout { threshold: 128 }),
            Options::new(Effort::Max)
        )
        .unwrap()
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
        &["resize", "x.dds", "--max", "0"],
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

#[test]
fn complete_colour_needs_no_alpha_choice() {
    let d = tempfile::tempdir().unwrap();
    for (verb, size) in [("add", 4u32), ("replace", 1)] {
        let levels: Vec<_> = (0..=size.ilog2())
            .map(|i| [37, 62, 191, 128].repeat((size >> i).pow(2) as usize))
            .collect();
        let src = dds(size, size, Format::Rgba8, &levels);
        fs::write(d.path().join("full.dds"), &src).unwrap();
        let (out, _) = run(d.path(), &[verb, "full.dds", "--kind", "colour"], 0);
        assert!(out.contains("already complete"));
        assert!(!d.path().join("mips").exists());
    }
}

#[test]
fn add_checks_the_smallest_level_but_replace_discards_it() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let mut src = texture(255);
    *src.last_mut().unwrap() = 128;
    fs::write(root.join("fade.dds"), &src).unwrap();
    let mut args = vec!["add", "fade.dds", "--kind", "colour"];
    let (out, err) = run(root, &args, 1);
    assert!(
        out.is_empty() && err.contains("level 1 has alpha below 255") && err.contains("--alpha"),
        "{err}"
    );
    assert!(!root.join("mips").exists());
    args.push("--dry-run");
    assert_eq!(run(root, &args, 1).1, err);
    run(root, &["replace", "fade.dds", "--kind", "colour"], 0);
    assert_eq!(
        fs::read(root.join("mips/fade.dds")).unwrap(),
        replace(
            &src,
            Content::Colour(Alpha::Opaque),
            Options::new(Effort::Max)
        )
        .unwrap()
    );
    run(
        root,
        &[
            "add",
            "fade.dds",
            "--kind",
            "colour",
            "--alpha",
            "blend",
            "--overwrite",
        ],
        0,
    );
    assert_eq!(
        fs::read(root.join("mips/fade.dds")).unwrap(),
        add(
            &src,
            Content::Colour(Alpha::Blend),
            Options::new(Effort::Max)
        )
        .unwrap()
    );
}

#[test]
fn nan_alpha_is_not_opaque() {
    let d = tempfile::tempdir().unwrap();
    let mut top = [0, 60, 0, 56, 0, 52, 0, 60].repeat(4);
    top[30..].copy_from_slice(&0x7e00u16.to_le_bytes());
    fs::write(d.path().join("hdr.dds"), dds(2, 2, Format::Rgba16f, &[top])).unwrap();
    for verb in ["add", "replace"] {
        let (_, err) = run(d.path(), &[verb, "hdr.dds", "--kind", "colour"], 1);
        assert!(
            err.contains("level 0") && err.contains("NaN") && err.contains("--alpha"),
            "{err}"
        );
    }
    assert!(!d.path().join("mips").exists());
}

#[test]
fn out_keeps_the_first_pattern_root_and_matching_names_in_different_folders() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let source = |alpha| {
        let mut bytes = texture(255);
        *bytes.last_mut().unwrap() = alpha;
        bytes
    };
    for (folder, alpha) in [("tex/a/iron", 84), ("tex/b/iron", 170)] {
        fs::create_dir_all(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("x.dds"), source(alpha)).unwrap();
    }
    for (pattern, out) in [("tex", "small"), ("tex/?/iron/*.dds", "glob")] {
        let args = [
            "resize",
            pattern,
            "tex/a/iron/x.dds",
            "--recursive",
            "--max",
            "32",
            "--out",
            out,
            "--overwrite",
        ];
        assert_eq!(run(root, &args, 0).0.lines().count(), 2);
        for (folder, alpha) in [("a", 84), ("b", 170)] {
            assert_eq!(
                fs::read(root.join(out).join(folder).join("iron/x.dds")).unwrap(),
                resize(&source(alpha), 32).unwrap()
            );
        }
        assert!(!root.join(out).join("x.dds").exists());
    }
}

#[test]
fn a_second_recursive_run_skips_the_nested_output_tree() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::create_dir_all(root.join("tex/sub")).unwrap();
    fs::write(root.join("tex/sub/x.dds"), texture(255)).unwrap();
    let args = [
        "replace",
        "tex",
        "--recursive",
        "--kind",
        "data",
        "--out",
        "tex/result",
        "--overwrite",
    ];
    let first = run(root, &args, 0);
    let second = run(root, &args, 0);
    assert_eq!(second, first);
    assert_eq!(second.0.lines().count(), 1);
    assert!(root.join("tex/result/sub/x.dds").exists());
    assert!(!root.join("tex/result/result").exists());

    // A junction can put the output below the pattern in spelling only.
    fs::rename(root.join("tex/result"), root.join("outside")).unwrap();
    junction(&root.join("tex").join("result"), &root.join("outside"));
    assert_eq!(run(root, &args, 0), first);
    assert!(!root.join("outside/result").exists());
}

fn rerun_with_output_junction(out: &str) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::create_dir_all(root.join("Tex/sub")).unwrap();
    fs::write(root.join("Tex/sub/x.dds"), texture(255)).unwrap();
    fs::create_dir(root.join("outside")).unwrap();
    junction(&root.join("Tex").join("result"), &root.join("outside"));
    let args = [
        "replace",
        "tex",
        "--recursive",
        "--kind",
        "data",
        "--out",
        out,
        "--overwrite",
    ];
    let first = run(root, &args, 0);
    assert_eq!(first.0.lines().count(), 1);
    assert!(root.join("outside/sub/x.dds").exists());
    assert_eq!(run(root, &args, 0), first);
    assert!(!root.join("outside/result").exists());
}

#[test]
fn output_junction_is_skipped_despite_different_case() {
    rerun_with_output_junction("Tex/result");
}

#[test]
fn a_junction_to_an_external_output_is_skipped() {
    rerun_with_output_junction("outside");
}

#[test]
fn an_invalid_unicode_name_is_reported_once() {
    use std::os::windows::ffi::OsStringExt;
    let d = tempfile::tempdir().unwrap();
    let mut name: Vec<u16> = "rock".encode_utf16().collect();
    name.push(0xd800);
    name.extend(".dds".encode_utf16());
    fs::write(
        d.path().join(std::ffi::OsString::from_wide(&name)),
        texture(255),
    )
    .unwrap();
    let (_, err) = run(d.path(), &["resize", ".", "--max", "32"], 1);
    assert!(err.contains("not valid Unicode"), "{err}");
    assert_eq!(err.matches("rock\u{fffd}.dds").count(), 1, "{err}");
    assert!(!d.path().join("resized").exists());
}

#[test]
fn mip_refuses_parent_steps_after_wildcards() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::create_dir_all(root.join("tex/sub")).unwrap();
    fs::write(root.join("tex/x.dds"), texture(255)).unwrap();
    let (_, err) = run(
        root,
        &["add", "tex/*/../x.dds", "--kind", "data", "--out", "out"],
        1,
    );
    assert!(err.contains(".."));
    assert!(!root.join("out").exists());
}

fn junction(link: &Path, target: &Path) {
    assert!(std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap()
        .status
        .success());
}

#[test]
fn a_link_below_out_cannot_redirect_a_mip_write() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    for dir in ["source/tex/armor", "source/out", "away"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::write(root.join("source/tex/armor/x.dds"), texture(255)).unwrap();
    fs::write(root.join("away/x.dds"), b"mine").unwrap();
    junction(
        &root.join("source").join("out").join("armor"),
        &root.join("away"),
    );
    let (_, err) = run(
        root,
        &[
            "add",
            "source/tex",
            "--recursive",
            "--kind",
            "data",
            "--out",
            "source/out",
            "--overwrite",
        ],
        1,
    );
    assert!(err.contains("link"), "{err}");
    assert_eq!(fs::read(root.join("away/x.dds")).unwrap(), b"mine");
    assert!(!root.join("source/out/x.dds").exists());

    // A literal tail after * must not follow that junction out of a nested --out.
    let (out, _) = run(
        root,
        &[
            "resize",
            "source/*/armor/x.dds",
            "--max",
            "32",
            "--out",
            "source/out",
        ],
        0,
    );
    assert_eq!(out.lines().count(), 1);
    assert!(root.join("source/out/tex/armor/x.dds").exists());
}

#[test]
fn bc2_reports_only_sizes_and_levels_in_previews_and_writes() {
    let d = tempfile::tempdir().unwrap();
    let mut src = dds(8, 4, Format::Bc3, &[vec![0x77; 32]]);
    src[128..132].copy_from_slice(&74u32.to_le_bytes());
    fs::write(d.path().join("leaf.dds"), &src).unwrap();
    for verb in ["add", "replace"] {
        let mut args = vec![
            verb,
            "leaf.dds",
            "--kind",
            "colour",
            "--alpha",
            "blend",
            "--out",
            verb,
            "--dry-run",
        ];
        let preview = run(d.path(), &args, 0);
        args.pop();
        assert_eq!(run(d.path(), &args, 0), preview);
        let dest = Path::new(verb).join("leaf.dds");
        assert_eq!(
            preview.0.trim(),
            format!(
                "leaf.dds: 8x4 (1 mip) -> 8x4 (4 mips) -> {}",
                dest.display()
            )
        );
        let result = fs::read(d.path().join(dest)).unwrap();
        assert_eq!(result[128..src.len()], src[128..]);
    }
}

#[test]
fn premultiplied_files_are_refused_without_stopping_the_batch() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let desc = DdsDesc {
        width: 8,
        height: 8,
        format: Format::Bc3,
        srgb: false,
        header: ResolvedHeader::Legacy,
    };
    let mut src = dds_bytes(&desc, &[vec![0x77; 64], vec![0x44; 16]]).unwrap();
    for tag in ["DXT2", "DXT4", "DXT5"] {
        src[84..88].copy_from_slice(tag.as_bytes());
        fs::write(root.join(format!("{tag}.dds")), &src).unwrap();
    }
    let mut dx10 = texture(255);
    dx10[144..148].copy_from_slice(&10u32.to_le_bytes());
    fs::write(root.join("DX10.dds"), dx10).unwrap();
    for verb in ["add", "replace"] {
        let mut args = vec![
            verb,
            ".",
            "--kind",
            "colour",
            "--alpha",
            "blend",
            "--out",
            verb,
            "--dry-run",
        ];
        let preview = run(root, &args, 1);
        let out = root.join(verb);
        assert!(!out.exists());
        args.pop();
        assert_eq!(run(root, &args, 1), preview);
        let (stdout, stderr) = preview;
        assert_eq!(stdout.lines().count(), 1);
        assert!(out.join("DXT5.dds").is_file());
        for tag in ["DXT2", "DXT4", "DX10"] {
            assert!(
                stderr.contains(&format!(
                    "{tag} stores premultiplied alpha; sdc mip can only resize it"
                )),
                "{stderr}"
            );
            assert!(!out.join(format!("{tag}.dds")).exists());
        }
    }
}

#[test]
fn effort_reaches_both_build_commands_and_defaults_to_max() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let blocks = (0..4096).map(|i| (i * 37 + i / 17 * 11) as u8).collect();
    let src = dds(64, 64, Format::Bc5, &[blocks]);
    fs::write(root.join("normal.dds"), &src).unwrap();
    let expected = |effort| add(&src, Content::Normal, Options::new(effort)).unwrap();
    assert_ne!(expected(Effort::Fast), expected(Effort::Max));
    for verb in ["add", "replace"] {
        for (value, effort) in [
            ("", Effort::Max),
            ("fast", Effort::Fast),
            ("default", Effort::Default),
            ("max", Effort::Max),
        ] {
            let mut args = vec![verb, "normal.dds", "--kind", "normal", "--overwrite"];
            if !value.is_empty() {
                args.extend(["--effort", value]);
            }
            run(root, &args, 0);
            assert_eq!(
                fs::read(root.join("mips/normal.dds")).unwrap(),
                expected(effort)
            );
        }
        run(
            root,
            &[
                verb,
                "normal.dds",
                "--kind",
                "normal",
                "--effort",
                "ultrafast",
            ],
            2,
        );
    }
}

#[test]
fn only_a_write_or_refusal_claims_a_shared_destination() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    for folder in ["a", "b", "c", "out"] {
        fs::create_dir(root.join(folder)).unwrap();
    }
    fs::write(root.join("a/x.dds"), texture(23)).unwrap();
    let winner = texture(255);
    fs::write(root.join("b/x.dds"), &winner).unwrap();
    let mut other = winner.clone();
    other[148] = 9;
    fs::write(root.join("c/X.dds"), other).unwrap();
    fs::write(root.join("c/y.dds"), &winner).unwrap();
    let dest = root.join("out/x.dds");
    fs::write(&dest, b"mine").unwrap();
    for verb in ["add", "replace"] {
        let mut args = vec![
            verb,
            "a",
            "b",
            "c",
            "--kind",
            "colour",
            "--out",
            "out",
            "--overwrite",
            "--dry-run",
        ];
        let preview = run(root, &args, 1);
        assert!(preview.0.starts_with(r"b\x.dds:"), "{preview:?}");
        assert!(preview.0.lines().nth(1).unwrap().starts_with(r"c\y.dds:"));
        assert!(preview
            .1
            .starts_with(r"a\x.dds: level 0 has alpha below 255"));
        assert_eq!(
            preview.1.lines().nth(1),
            Some(r"c\X.dds: the output out\X.dds is also b\x.dds's, kept for that one")
        );
        assert_eq!(fs::read(&dest).unwrap(), b"mine");
        assert!(!root.join("out/y.dds").exists());
        args.pop();
        assert_eq!(run(root, &args, 1), preview);
        let build = if verb == "add" { add } else { replace };
        let expected = build(
            &winner,
            Content::Colour(Alpha::Opaque),
            Options::new(Effort::Max),
        )
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), expected);
        assert_eq!(fs::read(root.join("out/y.dds")).unwrap(), expected);
        args.pop();
        let (out, err) = run(root, &args, 1);
        assert!(out.is_empty());
        assert!(
            err.contains(r"is also b\x.dds's, whose refusal covers it"),
            "{err}"
        );
        assert!(err.contains("Not written (3):"), "{err}");
        fs::remove_file(root.join("out/y.dds")).unwrap();
        fs::write(&dest, b"mine").unwrap();
    }
}

#[test]
fn resize_keeps_mixed_results_in_order_and_the_highest_exit_code() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::create_dir_all(root.join("out/b.dds")).unwrap();
    fs::create_dir(root.join("in")).unwrap();
    for name in ["a", "b", "c", "d", "e"] {
        fs::write(root.join(format!("in/{name}.dds")), texture(67)).unwrap();
    }
    fs::write(root.join("in/c.dds"), b"bad").unwrap();
    let (out, err) = run(root, &["resize", "in", "--max", "32", "--out", "out"], 3);
    assert_eq!(
        out,
        ["a", "d", "e"]
            .map(|n| format!("in\\{n}.dds: 8x65 (2 mips) -> 4x32 (1 mip) -> out\\{n}.dds\n"))
            .concat()
    );
    assert_eq!(
        err,
        "out\\b.dds: out\\b.dds is a folder\nin\\c.dds: not a DDS file\n"
    );
    assert_eq!(
        fs::read(root.join("out/e.dds")).unwrap(),
        resize(&texture(67), 32).unwrap()
    );
}
