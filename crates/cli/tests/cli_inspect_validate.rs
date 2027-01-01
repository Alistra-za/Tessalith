use image::{ImageBuffer, Luma, Rgb, Rgba};
use std::path::{Path, PathBuf};
use std::process::Output;

mod common;
use common::sdc;

fn code(o: &Output) -> i32 {
    o.status.code().expect("sdc was killed by a signal")
}

fn text(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).unwrap()
}

/// `<root>/out/rock.dds`: a 64x32 BC7 diffuse, decoded alpha 254 on part of mip 0 (50 % on the AVX2 path, 39 % on
/// AVX-512; Note LR15), made by `sdc convert`.
fn alpha254_dds(root: &Path) -> PathBuf {
    alpha254_dds_on(root, false)
}

/// `alpha254_dds` with the child's ISPC cap chosen: `avx2` removes `SDC_TEST_AVX512` (a lifted test run sets it for
/// this process, and the child would inherit it), so the bytes are the AVX2 path's on any CPU.
fn alpha254_dds_on(root: &Path, avx2: bool) -> PathBuf {
    let src = root.join("in");
    std::fs::create_dir_all(&src).unwrap();
    ImageBuffer::from_fn(64, 32, |x, y| {
        // A 255..252 alpha ramp every 4 columns: BC7 decodes part of mip 0 to exactly 254.
        Rgba([x as u8 * 4, y as u8 * 8, 90, 255 - (x % 4) as u8])
    })
    .save(src.join("rock.png"))
    .unwrap();
    let out = root.join("out");
    let mut c = sdc();
    c.args(["convert", "--accept-suggestions", "high"])
        .args(["--set", "alpha.policy=blend", "--set", "format=bc7", "-o"])
        .arg(&out)
        .arg(src.join("rock.png"));
    if avx2 {
        c.env_remove("SDC_TEST_AVX512");
    }
    let o = c.output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    out.join("rock.dds")
}

/// `<root>/wall_n.png` converted by `sdc convert`; returns the DDS.
fn converted_normal(root: &Path) -> PathBuf {
    let src = root.join("in");
    std::fs::create_dir_all(&src).unwrap();
    ImageBuffer::from_fn(16, 16, |x, y| Rgb([x as u8 * 16, y as u8 * 16, 128]))
        .save(src.join("wall_n.png"))
        .unwrap();
    let out = root.join("out");
    let o = sdc()
        .args(["convert", "--accept-suggestions", "high", "-o"])
        .arg(&out)
        .arg(src.join("wall_n.png"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    out.join("wall_n.dds")
}

#[test]
fn inspect_reports_suggestions_and_dds_headers() {
    let d = tempfile::tempdir().unwrap();
    ImageBuffer::from_fn(16, 16, |_, _| Rgb([128u8, 128, 255]))
        .save(d.path().join("rock_n.png"))
        .unwrap();
    let o = sdc()
        .args(["inspect", "--verbose"])
        .arg(d.path().join("rock_n.png"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert!(out.contains("normal") && out.contains("high"), "{out}");

    let dds = alpha254_dds(d.path());
    let o = sdc()
        .args(["inspect", "--json"])
        .arg(&dds)
        .output()
        .unwrap();
    assert_eq!(code(&o), 0);
    let out = text(&o.stdout);
    assert!(
        out.contains("\"kind\":\"dds_info\"") && out.contains("Bc7"),
        "{out}"
    );
    let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["mip_count"], 7);
    assert_eq!(v["mips"][0]["alpha"]["min"], 253);
    assert!(v["mips"][0]["alpha"]["eq254"].as_u64().unwrap() > 0, "{v}");
    assert_eq!(v["schema"], 1);
    // The object is exactly what `schema/dds-info.schema.json` describes.
    let info: engine::reports::DdsInfo = serde_json::from_value(v).unwrap();
    assert!(matches!(info, engine::reports::DdsInfo::Info(_)));
}

#[test]
fn inspect_human_output_covers_the_dds_header_and_mip_alpha() {
    let d = tempfile::tempdir().unwrap();
    // Encoded on the AVX2 path: the AVX-512 path writes other bytes for this ramp (Note LR15).
    let dds = alpha254_dds_on(d.path(), true);
    let o = sdc().arg("inspect").arg(&dds).output().unwrap();
    assert_eq!(code(&o), 0);
    let out = text(&o.stdout);
    for want in [
        "format Bc7",
        "64x32",
        "7 mips",
        "Dx10",
        "cubemap false",
        // The exact percentages pin the human output byte for byte (backlog L69), not just the codec.
        "mip 0 64x32  alpha min 253 =255 25.0% =254 50.0% <254 25.0%",
    ] {
        assert!(out.contains(want), "{want}: {out}");
    }
}

#[test]
fn inspect_json_mode_prints_only_json_lines() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in");
    std::fs::create_dir_all(&dir).unwrap();
    ImageBuffer::from_fn(8, 8, |_, _| Rgb([128u8, 128, 255]))
        .save(dir.join("rock_n.png"))
        .unwrap();
    std::fs::write(dir.join("bad.png"), b"not a png").unwrap();
    let o = sdc()
        .args(["inspect", "--json"])
        .arg(&dir)
        .output()
        .unwrap();
    assert_eq!(code(&o), 1, "{}", text(&o.stderr)); // bad.png cannot be read
    let lines: Vec<serde_json::Value> = text(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON: {l}: {e}")))
        .collect();
    let kinds: Vec<&str> = lines.iter().filter_map(|v| v["kind"].as_str()).collect();
    assert!(kinds.contains(&"file_planned"), "{kinds:?}");
    assert!(kinds.contains(&"file_failed"), "{kinds:?}");
    let planned = lines.iter().find(|v| v["kind"] == "file_planned").unwrap();
    assert_eq!(planned["job"]["suggestions"][0]["confidence"], "high");
}

#[test]
fn inspect_lists_dds_files_found_in_a_folder_and_reports_unreadable_ones() {
    let d = tempfile::tempdir().unwrap();
    let dds = converted_normal(d.path());
    std::fs::write(d.path().join("out/junk.dds"), b"not a dds").unwrap();
    let o = sdc()
        .args(["inspect", "--verbose"])
        .arg(dds.parent().unwrap())
        .output()
        .unwrap();
    assert_eq!(code(&o), 1, "{}", text(&o.stderr)); // junk.dds cannot be read
    let out = text(&o.stdout);
    assert!(
        out.contains("wall_n.dds") && out.contains("format Bc"),
        "{out}"
    );
    assert!(out.contains("cannot be read"), "{out}");
    assert!(!out.contains("IN-DDS-SKIPPED"), "{out}");
}

#[test]
fn inspect_missing_input_is_a_usage_error() {
    let o = sdc()
        .args(["inspect", "no-such-file.png"])
        .output()
        .unwrap();
    assert_eq!(code(&o), 2);
}

#[test]
fn inspect_cleans_up_and_writes_nothing_into_its_temp_root() {
    let d = tempfile::tempdir().unwrap();
    ImageBuffer::from_fn(8, 8, |_, _| Rgb([128u8, 128, 255]))
        .save(d.path().join("rock_n.png"))
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let o = sdc()
        .env("TMP", tmp.path())
        .env("TEMP", tmp.path())
        .arg("inspect")
        .arg(d.path().join("rock_n.png"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let left: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().collect();
    assert!(left.is_empty(), "left in the temp folder: {left:?}");
}

#[test]
fn validate_passes_a_bc7_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let dds = alpha254_dds(d.path());
    let o = sdc()
        .args(["validate", "--subtype", "diffuse", "--target", "vanilla"])
        .arg(&dds)
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let err = text(&o.stdout);
    assert!(err.contains("ok"), "{err}");
}

#[test]
fn validate_unreadable_file_exits_1_even_next_to_a_good_one() {
    let d = tempfile::tempdir().unwrap();
    let junk = d.path().join("junk.dds");
    std::fs::write(&junk, b"not a dds").unwrap();
    let o = sdc().arg("validate").arg(&junk).output().unwrap();
    assert_eq!(code(&o), 1);
    assert!(text(&o.stdout).contains("cannot be read"));
    let o = sdc()
        .arg("validate")
        .arg(d.path().join("missing.dds"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 1);
    let dds = alpha254_dds(d.path());
    let o = sdc()
        .args(["validate", "--subtype", "diffuse"])
        .arg(&dds)
        .arg(&junk)
        .output()
        .unwrap();
    assert_eq!(code(&o), 1);
}

#[test]
fn validate_accepts_an_sdc_output_and_fails_one_with_a_bad_header() {
    let d = tempfile::tempdir().unwrap();
    let dds = converted_normal(d.path());
    let o = sdc()
        .args(["validate", "--subtype", "normal", "--json"])
        .arg(&dds)
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert_eq!(out.lines().count(), 1, "{out}");
    let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["kind"], "dds_validation");
    assert_eq!(v["passed"], true);
    assert_eq!(v["subtype"], "normal");
    assert_eq!(v["schema"], 1);
    let rec: engine::reports::DdsValidation = serde_json::from_value(v).unwrap();
    assert!(matches!(rec, engine::reports::DdsValidation::Validated(_)));

    // Clear the LINEARSIZE flag: a header rule (spec §5.7) the file now breaks.
    let mut bytes = std::fs::read(&dds).unwrap();
    let flags = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) & !0x8_0000;
    bytes[8..12].copy_from_slice(&flags.to_le_bytes());
    let bad = d.path().join("bad.dds");
    std::fs::write(&bad, bytes).unwrap();
    let o = sdc()
        .args(["validate", "--subtype", "normal", "--json"])
        .arg(&bad)
        .output()
        .unwrap();
    assert_eq!(code(&o), 4, "{}", text(&o.stderr));
    let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
    assert_eq!(v["passed"], false);
    assert_eq!(v["warnings"][0]["code"], "VAL-HEADER");
    assert!(text(&o.stderr).contains("FAIL"));
}

#[test]
fn validate_infers_the_subtype_from_the_name_and_rejects_bad_flags() {
    let d = tempfile::tempdir().unwrap();
    let dds = converted_normal(d.path());
    let o = sdc().arg("validate").arg(&dds).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(text(&o.stdout).contains("(normal"), "{}", text(&o.stdout));
    for args in [
        &["--subtype", "nonsense"][..],
        &["--subtype", "pbr_albedo", "--target", "vanilla"],
    ] {
        let o = sdc().arg("validate").args(args).arg(&dds).output().unwrap();
        assert_eq!(code(&o), 2, "{args:?}");
    }
}

/// `<root>/in/<name>.png` (16x16 RGBA, alpha from `alpha(x, y)`) converted with `extra`; returns the DDS.
fn converted_rgba(
    root: &Path,
    name: &str,
    alpha: impl Fn(u32, u32) -> u8,
    extra: &[&str],
) -> PathBuf {
    let src = root.join("in");
    std::fs::create_dir_all(&src).unwrap();
    let png = src.join(format!("{name}.png"));
    ImageBuffer::from_fn(16, 16, |x, y| {
        image::Rgba([x as u8 * 12, y as u8 * 12, 90, alpha(x, y)])
    })
    .save(&png)
    .unwrap();
    let out = root.join("out");
    let o = sdc()
        .args(["convert", "--accept-suggestions", "high", "-o"])
        .arg(&out)
        .arg(&png)
        .args(extra)
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    out.join(format!("{name}.dds"))
}

fn validate(args: &[&str], dds: &Path) -> Output {
    sdc().arg("validate").args(args).arg(dds).output().unwrap()
}

#[test]
fn validate_reports_a_bad_grass_corner_without_claiming_a_retry() {
    use engine::config::Format;
    use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("grass.dds");
    let desc = DdsDesc {
        width: 4,
        height: 4,
        format: Format::Bc7,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let mut block = vec![0; 16];
    block[0] = 0x40; // BC7 mode 6 with zero endpoints, indices and p-bits.
    std::fs::write(&path, dds_bytes(&desc, &[block]).unwrap()).unwrap();

    let result = validate(&["--subtype", "complex_grass"], &path);
    assert_eq!(code(&result), 4, "{}", text(&result.stderr));
    let stdout = text(&result.stdout);
    let diagnostic = stdout
        .lines()
        .find(|line| line.contains("VAL-GRASS-DETECT"))
        .unwrap_or_else(|| panic!("missing grass diagnostic:\n{stdout}"));
    assert!(
        diagnostic.contains("decoded bottom-left texel (0, 0, 0)"),
        "{diagnostic}"
    );
    assert!(!diagnostic.contains("re-encod"), "{diagnostic}");
    assert!(
        diagnostic.contains("fails the complex grass corner check"),
        "{diagnostic}"
    );
}

#[test]
fn validate_judges_a_file_that_stores_alpha_by_the_alpha_it_stores() {
    // Review I1: any file with real alpha used to fail VAL-ALPHA-GUARANTEE under the subtype's `remove`.
    let d = tempfile::tempdir().unwrap();
    let blend = converted_rgba(
        d.path(),
        "leaf_d",
        |x, y| (x * 16 + y) as u8 % 250,
        &["--set", "subtype:diffuse.alpha.policy=blend"],
    );
    for target in ["cs", "vanilla"] {
        let o = validate(&["--target", target], &blend);
        let out = text(&o.stdout);
        assert_eq!(code(&o), 0, "{target}: {out}");
        assert!(!out.contains("VAL-ALPHA-GUARANTEE"), "{out}");
    }
    // The same pixels under the names of other sub-types that default to `remove`: `_p` (height) and `_m`.
    for name in ["foo_p", "rock_m"] {
        let copy = d.path().join(format!("{name}.dds"));
        std::fs::copy(&blend, &copy).unwrap();
        for target in ["cs", "vanilla"] {
            let o = validate(&["--target", target], &copy);
            let out = text(&o.stdout);
            assert!(
                !out.contains("VAL-ALPHA-GUARANTEE"),
                "{name} {target}: {out}"
            );
            assert_eq!(code(&o), 0, "{name} {target}: {out}");
        }
    }
}

#[test]
fn validate_applies_the_remove_guarantee_only_when_the_policy_is_remove() {
    // Mostly opaque with a few texels at 239: the file stores alpha, so by default it is judged as `data`;
    // `--alpha-policy remove` holds it to the >= 254 guarantee and fails it.
    let d = tempfile::tempdir().unwrap();
    let dds = converted_rgba(
        d.path(),
        "plate_d",
        |x, y| if x < 2 && y < 2 { 239 } else { 255 },
        &["--set", "subtype:diffuse.alpha.policy=data"],
    );
    let o = validate(&[], &dds);
    assert_eq!(code(&o), 0, "{}", text(&o.stdout));
    assert!(
        text(&o.stdout).contains("alpha data"),
        "{}",
        text(&o.stdout)
    );

    let o = validate(&["--alpha-policy", "remove", "--json"], &dds);
    assert_eq!(code(&o), 4, "{}", text(&o.stdout));
    let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
    assert_eq!(v["alpha_policy"], "remove");
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["code"] == "VAL-ALPHA-GUARANTEE"),
        "{v}"
    );
    let o = validate(&["--alpha-policy", "bogus"], &dds);
    assert_eq!(code(&o), 2);
}

#[test]
fn validate_with_both_subtype_and_policy_given_still_fails_stored_alpha() {
    // Nothing is inferred with both flags, but the file's own alpha (239 in a corner) still fails `remove`.
    let d = tempfile::tempdir().unwrap();
    let dds = converted_rgba(
        d.path(),
        "plate_d",
        |x, y| if x < 2 && y < 2 { 239 } else { 255 },
        &["--set", "subtype:diffuse.alpha.policy=data"],
    );
    let o = validate(
        &["--subtype", "diffuse", "--alpha-policy", "remove", "--json"],
        &dds,
    );
    assert_eq!(code(&o), 4, "{}", text(&o.stdout));
    let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
    assert_eq!(v["alpha_policy"], "remove");
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["code"] == "VAL-ALPHA-GUARANTEE"),
        "{v}"
    );
}

#[test]
fn validate_infers_remove_for_a_flat_opaque_file() {
    let d = tempfile::tempdir().unwrap();
    let dds = converted_rgba(d.path(), "wall_d", |_, _| 255, &[]);
    let o = validate(&["--json"], &dds);
    assert_eq!(code(&o), 0, "{}", text(&o.stdout));
    let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
    assert_eq!(v["alpha_policy"], "remove", "{v}");
}

#[test]
fn result_verbs_print_their_report_on_stdout_and_only_json_with_json() {
    // DECISIONS Note J.
    let d = tempfile::tempdir().unwrap();
    let dds = converted_normal(d.path());
    let o = validate(&[], &dds);
    assert_eq!(code(&o), 0);
    let (out, err) = (text(&o.stdout), text(&o.stderr));
    assert!(
        out.contains("wall_n.dds") && out.contains("validated 1"),
        "{out}"
    );
    assert!(err.is_empty(), "{err}");
    let o = validate(&["--json"], &dds);
    for l in text(&o.stdout).lines() {
        serde_json::from_str::<serde_json::Value>(l).unwrap_or_else(|e| panic!("{l}: {e}"));
    }
    let o = validate(&[], &d.path().join("missing.dds"));
    assert_eq!(code(&o), 1);
    assert!(
        text(&o.stdout).contains("cannot be read"),
        "{}",
        text(&o.stdout)
    );
}

#[test]
fn inspect_json_is_deterministic_and_relative_to_the_mapped_root() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    ImageBuffer::from_fn(8, 8, |_, _| Rgb([128u8, 128, 255]))
        .save(dir.join("rock_n.png"))
        .unwrap();
    let run = || {
        let tmp = tempfile::tempdir().unwrap();
        let o = sdc()
            .env("TMP", tmp.path())
            .env("TEMP", tmp.path())
            .args(["inspect", "--json", "--recursive"])
            .args(["--set", "file:**/rock_n.png.alpha.threshold=100"])
            .arg(d.path().join("in"))
            .output()
            .unwrap();
        assert_eq!(code(&o), 0, "{}", text(&o.stderr));
        text(&o.stdout)
            .lines()
            .map(|l| {
                let mut v: serde_json::Value = serde_json::from_str(l).unwrap();
                v["ts"].take();
                v["batch"].take();
                v
            })
            .collect::<Vec<_>>()
    };
    let (a, b) = (run(), run());
    assert_eq!(a, b);
    let all = serde_json::to_string(&a).unwrap();
    assert!(!all.contains("sdc-inspect-"), "{all}");
    let disc = a.iter().find(|v| v["kind"] == "file_discovered").unwrap();
    assert_eq!(disc["output"], "textures/a/rock_n.dds");
    let planned = a.iter().find(|v| v["kind"] == "file_planned").unwrap();
    assert_eq!(planned["job"]["output"], "textures/a/rock_n.dds");
    let set = a.iter().find(|v| v["kind"] == "set_resolved").unwrap();
    assert!(
        set["set"].as_str().unwrap().starts_with("textures/a/"),
        "{set}"
    );
}

/// The engine names a whole output path in the middle of its reason for a double output.
#[test]
fn inspect_json_and_verbose_never_show_the_temp_folder() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in");
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["x.png", "x_rough.png", "x_ao.png", "x_ao.tga"] {
        ImageBuffer::from_fn(8, 8, |_, _| Rgb([90u8; 3]))
            .save(dir.join(f))
            .unwrap();
    }
    let rule = "[[rules]]\nmatch = { glob = \"**/x_ao.*\" }\nsubtype = \"diffuse\"\n";
    std::fs::write(dir.join("sdc.toml"), rule).unwrap();
    for flag in ["--json", "--verbose"] {
        let run = || {
            let tmp = tempfile::tempdir().unwrap();
            let o = sdc()
                .env("TMP", tmp.path())
                .env("TEMP", tmp.path())
                .args(["inspect", flag])
                .arg(&dir)
                .output()
                .unwrap();
            let out = text(&o.stdout)
                .lines()
                .map(|l| match serde_json::from_str::<serde_json::Value>(l) {
                    Ok(mut v) => {
                        v["ts"].take();
                        v["batch"].take();
                        v.to_string()
                    }
                    Err(_) => l.to_owned(),
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!("{out}\n{}", text(&o.stderr))
        };
        let (a, b) = (run(), run());
        assert!(a.contains("two outputs map to one path (x_ao.dds "), "{a}");
        assert!(!a.contains("sdc-inspect-"), "{a}");
        assert_eq!(a, b, "{flag}");
    }
}

/// A folder without an image has no plan that would name what could not be read.
#[test]
fn inspect_verbose_without_images_names_unreadable_entries() {
    let d = tempfile::tempdir().unwrap();
    let (dir, target) = (d.path().join("in"), d.path().join("target"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(&target).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(dir.join("gone"))
        .arg(&target)
        .output();
    std::fs::remove_dir(&target).unwrap();
    assert!(
        made.as_ref().is_ok_and(|o| o.status.success()),
        "mklink /J failed: {made:?}"
    );
    let run = |flag: &str| {
        let o = sdc().args(["inspect", flag]).arg(&dir).output().unwrap();
        assert_eq!(code(&o), 0, "{}", text(&o.stderr));
        text(&o.stdout)
    };
    let verbose = run("--verbose");
    assert_eq!(verbose.matches("IN-UNREADABLE").count(), 1, "{verbose}");
    assert!(verbose.contains("gone"), "{verbose}");
    // Note PT6: the events of a request without an image stay as they are.
    let json = run("--json");
    assert!(!json.contains("IN-UNREADABLE"), "{json}");
}

#[test]
fn inspect_exits_1_when_an_input_cannot_be_read() {
    let d = tempfile::tempdir().unwrap();
    let dds = converted_normal(d.path());
    let o = sdc().arg("inspect").arg(&dds).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    // 1.x's flag is gone.
    let o = sdc()
        .args(["inspect", "--bc1-decoder", "nvidia"])
        .arg(&dds)
        .output()
        .unwrap();
    assert_eq!(code(&o), 2);

    let junk = d.path().join("junk.dds");
    std::fs::write(&junk, b"not a dds").unwrap();
    let o = sdc().arg("inspect").arg(&junk).output().unwrap();
    assert_eq!(code(&o), 1);
    assert!(text(&o.stdout).contains("cannot be read"));
    let png = d.path().join("bad.png");
    std::fs::write(&png, b"not a png").unwrap();
    let o = sdc()
        .args(["inspect", "--json"])
        .arg(&png)
        .arg(&dds)
        .output()
        .unwrap();
    assert_eq!(code(&o), 1);
    // A missing input stays a usage error.
    let o = sdc().args(["inspect", "nope.png"]).output().unwrap();
    assert_eq!(code(&o), 2);
}

#[test]
fn inspect_and_dry_run_convert_plan_an_image_next_to_its_same_stem_dds() {
    // Review I2: both used to be IN-DUPLICATE and the image lost its plan.
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("mixed");
    std::fs::create_dir_all(&dir).unwrap();
    ImageBuffer::from_fn(8, 8, |_, _| Rgb([128u8, 128, 255]))
        .save(dir.join("rock_n.png"))
        .unwrap();
    let dds = converted_normal(d.path());
    std::fs::copy(&dds, dir.join("rock_n.dds")).unwrap();

    let o = sdc()
        .args(["inspect", "--json"])
        .arg(&dir)
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert!(out.contains("\"kind\":\"file_planned\""), "{out}");
    assert!(out.contains("\"kind\":\"dds_info\""), "{out}");
    assert!(!out.contains("IN-DUPLICATE"), "{out}");
    let o = sdc()
        .args(["inspect", "--verbose"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(
        text(&o.stdout).contains("suggested normal"),
        "{}",
        text(&o.stdout)
    );

    let o = sdc()
        .args(["convert", "--dry-run", "--accept-suggestions", "high", "-o"])
        .arg(d.path().join("planned"))
        .arg(&dir)
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(
        !text(&o.stderr).contains("IN-DUPLICATE"),
        "{}",
        text(&o.stderr)
    );
}

/// A 4x4 BC2 (DXT3) file, or the same with the LINEARSIZE flag cleared.
fn bc2_file(dir: &Path, name: &str, break_header: bool) -> PathBuf {
    let mut b = vec![0u8; 128 + 16];
    let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    b[0..4].copy_from_slice(b"DDS ");
    put(&mut b, 4, 124);
    // CAPS | HEIGHT | WIDTH | PIXELFORMAT | LINEARSIZE
    put(&mut b, 8, if break_header { 0x1007 } else { 0x8_1007 });
    put(&mut b, 12, 4);
    put(&mut b, 16, 4);
    put(&mut b, 20, 16);
    put(&mut b, 76, 32);
    put(&mut b, 80, 4); // DDPF_FOURCC
    b[84..88].copy_from_slice(b"DXT3");
    put(&mut b, 108, 0x1000); // TEXTURE
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    p
}

#[test]
fn validate_does_not_judge_formats_sdc_never_writes_but_still_checks_their_header() {
    let d = tempfile::tempdir().unwrap();
    let good = bc2_file(d.path(), "ui_d.dds", false);
    let o = validate(&["--json"], &good);
    assert_eq!(code(&o), 0, "{}", text(&o.stdout));
    let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
    assert_eq!(v["judged"], false, "{v}");
    assert_eq!(v["passed"], true);
    let note = v["note"].as_str().unwrap();
    assert!(
        note.contains("not judged: format not produced by sdc"),
        "{v}"
    );
    let o = validate(&[], &good);
    assert!(text(&o.stdout).contains("not judged: format not produced by sdc"));

    let bad = bc2_file(d.path(), "ui2_d.dds", true);
    let o = validate(&["--json"], &bad);
    assert_eq!(code(&o), 4, "{}", text(&o.stdout));
    let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
    assert_eq!(v["warnings"][0]["code"], "VAL-HEADER", "{v}");
}

/// A legacy 4x4 RGBA8 file with `DDSD_PITCH` and a row pitch of `pitch` bytes.
fn rgba8_file(dir: &Path, name: &str, pitch: u32) -> PathBuf {
    let mut b = vec![0u8; 128 + 64];
    let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    b[0..4].copy_from_slice(b"DDS ");
    put(&mut b, 4, 124);
    put(&mut b, 8, 0x100F); // CAPS | HEIGHT | WIDTH | PITCH | PIXELFORMAT
    put(&mut b, 12, 4);
    put(&mut b, 16, 4);
    put(&mut b, 20, pitch);
    put(&mut b, 76, 32);
    put(&mut b, 80, 0x41); // DDPF_RGB | DDPF_ALPHAPIXELS
    put(&mut b, 88, 32);
    for (i, m) in [0xff, 0xff00, 0xff_0000, 0xff00_0000]
        .into_iter()
        .enumerate()
    {
        put(&mut b, 92 + i * 4, m);
    }
    put(&mut b, 108, 0x1000); // TEXTURE
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    p
}

/// Codex-B I2 / Note J: a clean uncompressed header (PITCH and a row pitch) is "not judged", exit 0; a wrong
/// pitch is a header failure.
#[test]
fn validate_does_not_judge_a_clean_uncompressed_file() {
    let d = tempfile::tempdir().unwrap();
    let good = rgba8_file(d.path(), "ui_d.dds", 16);
    let o = validate(&["--json"], &good);
    assert_eq!(code(&o), 0, "{}", text(&o.stdout));
    let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
    assert_eq!(v["judged"], false, "{v}");
    assert_eq!(v["passed"], true, "{v}");
    assert!(
        v["note"]
            .as_str()
            .unwrap()
            .contains("not judged: format not produced by sdc"),
        "{v}"
    );

    let bad = rgba8_file(d.path(), "ui2_d.dds", 64);
    let o = validate(&["--json"], &bad);
    assert_eq!(code(&o), 4, "{}", text(&o.stdout));
    let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
    assert_eq!(v["warnings"][0]["code"], "VAL-HEADER", "{v}");
}

#[test]
fn validate_falls_back_when_the_inferred_subtype_is_unavailable_but_not_an_explicit_one() {
    let d = tempfile::tempdir().unwrap();
    let dds = converted_normal(d.path());
    let rmaos = d.path().join("foo_rmaos.dds");
    std::fs::copy(&dds, &rmaos).unwrap();
    let o = validate(&["--target", "vanilla"], &rmaos);
    assert_eq!(code(&o), 0, "{}", text(&o.stdout));
    let out = text(&o.stdout);
    assert!(
        out.contains("rmaos is unavailable") && out.contains("generic_data"),
        "{out}"
    );
    let o = validate(&["--target", "vanilla", "--subtype", "rmaos"], &rmaos);
    assert_eq!(code(&o), 2);
}

#[test]
fn standalone_commands_ignore_project_and_user_targets() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let app = root.join("app");
    std::fs::create_dir_all(app.join("sdc/presets")).unwrap();
    let dds = converted_normal(root);
    std::fs::write(
        app.join("sdc/presets/child.toml"),
        "schema_version=1\nid='child'\nversion='1'\nbase='vanilla-quality'\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let o = sdc()
            .current_dir(root)
            .env("APPDATA", &app)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(code(&o), 0, "{args:?}: {}", text(&o.stderr));
        o.stdout
    };
    for path in [root.join("sdc.toml"), app.join("sdc/config.toml")] {
        std::fs::write(&path, "target='Missing'\n").unwrap();
        let report = run(&["validate", dds.to_str().unwrap(), "--json"]);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&report).unwrap()["target"],
            "cs"
        );
        for (id, target) in [("vanilla-quality", "vanilla"), ("child", "cs")] {
            let show = run(&["presets", "show", id, "--subtype", "diffuse"]);
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&show).unwrap()["target"],
                target
            );
        }
        run(&["cubemap-marker", "-o", "marker.dds", "--overwrite"]);
        assert_eq!(
            std::fs::metadata(root.join("marker.dds")).unwrap().len(),
            152
        );
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn validate_target_help_states_the_default() {
    let o = sdc().args(["validate", "--help"]).output().unwrap();
    assert!(
        text(&o.stdout).contains("default cs"),
        "{}",
        text(&o.stdout)
    );
}

/// Codex-CLI 2: `inspect` validates the shared batch options (`--set`, `--allow`, `--preset`, `--preset-file`,
/// `--config`, the user config and a folder's `sdc.toml`) before any output, even when there is no image to
/// plan: a DDS-only input and an empty folder exit 2 like an image input would.
#[test]
fn inspect_rejects_invalid_options_and_configs_without_images() {
    let d = tempfile::tempdir().unwrap();
    let dds_dir = d.path().join("dds");
    std::fs::create_dir_all(&dds_dir).unwrap();
    bc2_file(&dds_dir, "ui_d.dds", false);
    let empty = d.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let bad_toml = d.path().join("bad.toml");
    std::fs::write(&bad_toml, "this is = = not toml").unwrap();
    let bad_cfg = d.path().join("bad_cfg.toml");
    std::fs::write(&bad_cfg, "target = \"nope\"\n").unwrap();
    let appdata = d.path().join("appdata");
    std::fs::create_dir_all(appdata.join("sdc")).unwrap();
    std::fs::write(appdata.join("sdc/config.toml"), "target = \"nope\"\n").unwrap();
    let bad_toml_s = bad_toml.to_str().unwrap();
    let bad_cfg_s = bad_cfg.to_str().unwrap();

    for input in [&dds_dir, &empty] {
        // Valid options: exit 0.
        let o = sdc().arg("inspect").arg(input).output().unwrap();
        assert_eq!(code(&o), 0, "{}", text(&o.stderr));
        let cases: [(&str, Vec<&str>); 7] = [
            ("bad --set value", vec!["--set", "format=bc9"]),
            ("unparsable --set", vec!["--set", "garbage"]),
            ("unknown --allow code", vec!["--allow", "NOT-A-CODE"]),
            ("unknown --preset", vec!["--preset", "no-such-preset"]),
            ("invalid --preset-file", vec!["--preset-file", bad_toml_s]),
            ("invalid --config", vec!["--config", bad_cfg_s]),
            ("invalid --preset file", vec!["--preset", bad_toml_s]),
        ];
        for (what, args) in &cases {
            let o = sdc().arg("inspect").args(args).arg(input).output().unwrap();
            assert_eq!(
                code(&o),
                2,
                "{what} {}: {}",
                input.display(),
                text(&o.stderr)
            );
            assert!(o.stdout.is_empty(), "{what}: {}", text(&o.stdout));
        }
        let o = sdc()
            .env("APPDATA", &appdata)
            .arg("inspect")
            .arg(input)
            .output()
            .unwrap();
        assert_eq!(
            code(&o),
            2,
            "user config {}: {}",
            input.display(),
            text(&o.stderr)
        );
        assert!(o.stdout.is_empty(), "{}", text(&o.stdout));
    }
    // A folder's own sdc.toml is its project config.
    std::fs::write(dds_dir.join("sdc.toml"), "target = \"nope\"\n").unwrap();
    let o = sdc().arg("inspect").arg(&dds_dir).output().unwrap();
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    assert!(o.stdout.is_empty(), "{}", text(&o.stdout));
}

/// A 4x4 BC7 (DX10 `BC7_UNORM`) file of one mode-6 block whose every texel decodes to RGB 128 (or 129) and alpha
/// `(a7 << 1) | p`.
fn bc7_flat_alpha_file(dir: &Path, name: &str, a7: u128, p: u128) -> PathBuf {
    bc7_blocks_file(dir, name, 4, &[(a7, p)])
}

/// A `side` x `side` BC7 file (a multiple of 4) of mode-6 blocks in row order, each `(a7, p)` as in
/// [`bc7_flat_alpha_file`]; blocks past the list repeat its last entry.
fn bc7_blocks_file(dir: &Path, name: &str, side: usize, blocks: &[(u128, u128)]) -> PathBuf {
    let n = (side / 4) * (side / 4);
    let mut b = vec![0u8; 128 + 20 + 16 * n];
    let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    b[0..4].copy_from_slice(b"DDS ");
    put(&mut b, 4, 124);
    put(&mut b, 8, 0x8_1007); // CAPS | HEIGHT | WIDTH | PIXELFORMAT | LINEARSIZE
    put(&mut b, 12, side as u32);
    put(&mut b, 16, side as u32);
    put(&mut b, 20, 16 * n as u32);
    put(&mut b, 76, 32);
    put(&mut b, 80, 4); // DDPF_FOURCC
    b[84..88].copy_from_slice(b"DX10");
    put(&mut b, 108, 0x1000); // TEXTURE
    put(&mut b, 128, 98); // DXGI_FORMAT_BC7_UNORM
    put(&mut b, 132, 3); // TEXTURE2D
    put(&mut b, 140, 1); // array size
    for i in 0..n {
        let (a7, p) = blocks[i.min(blocks.len() - 1)];
        // Mode 6: endpoints R0 R1 G0 G1 B0 B1 A0 A1 (7 bits each) from bit 7, p-bits at 63 and 64, indices 0.
        let mut block: u128 = 1 << 6;
        for (k, v) in [64u128, 64, 64, 64, 64, 64, a7, a7].into_iter().enumerate() {
            block |= v << (7 + 7 * k);
        }
        block |= (p << 63) | (p << 64);
        b[148 + 16 * i..164 + 16 * i].copy_from_slice(&block.to_le_bytes());
    }
    let path = dir.join(name);
    std::fs::write(&path, b).unwrap();
    path
}
/// Codex-CLI 3: standalone `validate` does not hold a third-party file to `alpha.exact_opaque`, which only
/// sdc's own encoder promises (the presets turn it on for `envmask`, `complex_material`, `pbr_subsurface` and
/// `pbr_fuzz`). A clean BC7 `_m` whose
/// alpha decodes to 254 passes; `--exact-opaque` asks for the 255 guarantee.
#[test]
fn validate_does_not_inherit_exact_opaque_unless_asked() {
    let d = tempfile::tempdir().unwrap();
    let dds = bc7_flat_alpha_file(d.path(), "rock_m.dds", 127, 0);
    for target in ["cs", "vanilla"] {
        let o = validate(&["--target", target, "--json"], &dds);
        assert_eq!(code(&o), 0, "{target}: {}", text(&o.stdout));
        let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
        assert_eq!(v["subtype"], "envmask", "{v}");
        assert_eq!(v["alpha_policy"], "remove", "{v}");
        let codes: Vec<&str> = v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["code"].as_str().unwrap())
            .collect();
        assert!(!codes.contains(&"VAL-ALPHA-GUARANTEE"), "{v}");

        let o = validate(&["--target", target, "--exact-opaque", "--json"], &dds);
        assert_eq!(code(&o), 4, "{target}: {}", text(&o.stdout));
        let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
        assert!(
            v["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["code"] == "VAL-ALPHA-GUARANTEE"
                    && w["message"].as_str().unwrap().contains("guarantee 255")),
            "{v}"
        );
    }
}

/// Codex-CLI 5 (DECISIONS Note L): for sub-type inference a stored alpha whose minimum is 251 or more is opaque,
/// one at 250 is varying. Under `cs` that is the difference between `envmask` and `complex_material` for `_m`.
#[test]
fn validate_infers_varying_alpha_below_the_note_l_cutoff() {
    let d = tempfile::tempdir().unwrap();
    for (name, a7, p, want) in [
        ("a250_m.dds", 125, 0, "complex_material"),
        ("a251_m.dds", 125, 1, "envmask"),
    ] {
        let dds = bc7_flat_alpha_file(d.path(), name, a7, p);
        let o = validate(&["--json"], &dds);
        let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
        assert_eq!(v["subtype"], want, "{name}: {v}");
    }
}

/// Note FM34: the CLI reads a stored alpha the way the engine's analysis does. A 128 x 128 `_m` whose only low
/// alpha is one 4 x 4 block (16 texels, under 0.1 % and not over 16 connected) is an `envmask`; two adjacent low
/// blocks (32 connected texels) are `complex_material`.
#[test]
fn validate_treats_stray_low_alpha_texels_as_opaque() {
    let d = tempfile::tempdir().unwrap();
    let blocks = |low: usize| {
        let mut v = vec![(125u128, 0u128); low];
        v.push((127, 1));
        v
    };
    for (name, low, want) in [
        ("one_m.dds", 1, "envmask"),
        ("two_m.dds", 2, "complex_material"),
    ] {
        let dds = bc7_blocks_file(d.path(), name, 128, &blocks(low));
        let o = validate(&["--json"], &dds);
        let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
        assert_eq!(v["subtype"], want, "{name}: {v}");
    }
}
#[test]
fn inspect_prints_the_packing_recipes_of_a_set() {
    let d = tempfile::tempdir().unwrap();
    ImageBuffer::from_fn(16, 16, |x, _| Luma([x as u8 * 16]))
        .save(d.path().join("iron_roughness.png"))
        .unwrap();
    let o = sdc()
        .args(["inspect", "--verbose"])
        .arg(d.path())
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert!(out.contains("pack iron_rmaos.dds (rmaos) run"), "{out}");
    assert!(
        out.contains("R source:iron_roughness.png:R")
            && out.contains("G default:0")
            && out.contains("A default:1"),
        "{out}"
    );
}

#[test]
fn inspect_reports_nonfinite_samples_of_an_image() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("hot.tif");
    image::DynamicImage::ImageRgb32F(ImageBuffer::from_fn(4, 4, |x, _| {
        Rgb([if x == 0 { f32::NAN } else { 0.5 }, 0.5, 0.5])
    }))
    .save(&p)
    .unwrap();
    let o = sdc()
        .args(["inspect", "--set", "subtype=generic_data"])
        .arg(&p)
        .output()
        .unwrap();
    let all = format!("{}{}", text(&o.stdout), text(&o.stderr));
    assert!(all.contains("IN-NONFINITE"), "{all}");
}

/// Controller ruling (Task 6): an sdc RGBA16F output is judged by `validate` and passes. This does not guard the
/// `is_hdr()` tag-n/a inference in `verbs.rs` (a revert to BC6H-only would still pass): validate reads the tag only
/// through `srgb_tag`, which is false for both `n/a` and `unorm`.
#[test]
fn validate_judges_an_rgba16f_output_with_tag_na() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    std::fs::create_dir_all(&src).unwrap();
    image::DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, _| {
        Rgb([x as f32 / 4.0, 0.5, 0.25])
    }))
    .save(src.join("lamp_g.tif"))
    .unwrap();
    let out = d.path().join("out");
    let o = sdc()
        .args([
            "convert",
            "--accept-suggestions",
            "high",
            "--set",
            "format=rgba16f",
            "--set",
            "color.tag=n/a",
            "-o",
        ])
        .arg(&out)
        .arg(src.join("lamp_g.tif"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let o = validate(
        &["--json", "--subtype", "pbr_emissive"],
        &out.join("lamp_g.dds"),
    );
    assert_eq!(code(&o), 0, "{}", text(&o.stdout));
    let v: serde_json::Value = serde_json::from_str(text(&o.stdout).trim()).unwrap();
    assert_eq!(
        (v["judged"].as_bool(), v["passed"].as_bool()),
        (Some(true), Some(true)),
        "{v}"
    );
    let exe = custom_validator(d.path());
    let path = d.path().join("targets/test.toml");
    let cs = std::fs::read_to_string(&path)
        .unwrap()
        .replace("vanilla", "cs");
    for (level, expected) in [("bc7", 4), ("bc5", 4), ("bc6h", 0)] {
        std::fs::write(&path, cs.replace("bc3", level)).unwrap();
        let o = std::process::Command::new(&exe)
            .args([
                "validate",
                "--target",
                "test",
                "--subtype",
                "pbr_emissive",
                "--json",
            ])
            .arg(out.join("lamp_g.dds"))
            .output()
            .unwrap();
        assert_eq!(code(&o), expected, "{level}: {}", text(&o.stdout));
    }
}

/// DECISIONS S5: sdc's own uncompressed output is judged fully by `validate`, not header-only.
#[test]
fn validate_judges_an_uncompressed_sdc_output_in_full() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in");
    std::fs::create_dir_all(&src).unwrap();
    ImageBuffer::from_fn(16, 16, |x, y| Rgb([x as u8 * 16, y as u8 * 16, 128]))
        .save(src.join("wall.png"))
        .unwrap();
    let out = d.path().join("out");
    let o = sdc()
        .args([
            "convert",
            "--set",
            "subtype=diffuse",
            "--set",
            "format=rgba8",
            "-o",
        ])
        .arg(&out)
        .arg(src.join("wall.png"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let o = sdc()
        .args(["validate", "--json"])
        .arg(out.join("wall.dds"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let v: serde_json::Value =
        serde_json::from_str(text(&o.stdout).lines().next().unwrap()).unwrap();
    assert_eq!(
        (v["judged"].as_bool(), v["passed"].as_bool()),
        (Some(true), Some(true)),
        "{v}"
    );
}

/// DECISIONS S6: `inspect --set reencode=true` reports a DDS once, by its header, even next to images.
#[test]
fn inspect_reports_an_opted_in_dds_once() {
    let d = tempfile::tempdir().unwrap();
    let dds = converted_normal(d.path());
    let dir = dds.parent().unwrap();
    ImageBuffer::from_fn(8, 8, |_, _| Rgb([128u8, 128, 255]))
        .save(dir.join("rock_n.png"))
        .unwrap();
    let o = sdc()
        .args(["inspect", "--json", "--set", "reencode=true"])
        .arg(dir)
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let lines: Vec<serde_json::Value> = text(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let about_dds = |kind: &str| {
        lines
            .iter()
            .filter(|v| v["kind"] == kind && v.to_string().contains("wall_n.dds"))
            .count()
    };
    assert_eq!((about_dds("dds_info"), about_dds("file_planned")), (1, 0));
    assert_eq!(
        lines.iter().filter(|v| v["kind"] == "file_planned").count(),
        1
    ); // rock_n.png
}

#[test]
fn inspect_prints_the_set_shader_and_its_warnings() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("in/textures/a");
    std::fs::create_dir_all(&a).unwrap();
    ImageBuffer::from_fn(16, 16, |_, _| Rgb([120u8, 90, 60]))
        .save(a.join("wall.png"))
        .unwrap();
    ImageBuffer::from_fn(16, 16, |_, _| Rgb([128u8, 128, 255]))
        .save(a.join("wall_n.png"))
        .unwrap();
    let o = sdc()
        .args([
            "inspect",
            "--verbose",
            "--recursive",
            "--target",
            "vanilla",
            "--set",
            "set:wall.shader=glow",
        ])
        .arg(d.path().join("in"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert!(out.contains("shader glow (set)"), "{out}");
    assert!(out.contains("SHADER-MISSING-MAP"), "{out}");
}

#[test]
fn a_bad_set_scope_is_a_usage_error() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("in")).unwrap();
    let o = sdc()
        .args(["inspect", "--set", "set:wall.shader=nope"])
        .arg(d.path().join("in"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 2);
    assert!(
        text(&o.stderr).contains("unknown shader"),
        "{}",
        text(&o.stderr)
    );
}

/// Task 5 fix: a bad user-folder preset is reported by `inspect` on every path, exactly once (DDS-only and empty
/// inputs return before any plan; an image input plans and the plan reports it).
#[test]
fn inspect_reports_a_skipped_user_preset_once_on_every_path() {
    let d = tempfile::tempdir().unwrap();
    let appdata = d.path().join("appdata");
    std::fs::create_dir_all(appdata.join("sdc/presets")).unwrap();
    std::fs::write(
        appdata.join("sdc/presets/bad.toml"),
        "schema_version = 1\nid = \"bad\"\nversion = \"1\"\nbase = \"nope\"\n",
    )
    .unwrap();
    let dds_only = d.path().join("dds_only");
    std::fs::create_dir_all(&dds_only).unwrap();
    std::fs::write(dds_only.join("junk.dds"), b"not a dds").unwrap();
    let empty = d.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let image = d.path().join("image");
    std::fs::create_dir_all(&image).unwrap();
    ImageBuffer::from_fn(8, 8, |x, y| Rgb([x as u8, y as u8, 1]))
        .save(image.join("a.png"))
        .unwrap();
    for (input, name) in [
        (&dds_only, "dds-only"),
        (&empty, "empty"),
        (&image, "image"),
    ] {
        for json in [true, false] {
            let mut c = sdc();
            c.env("APPDATA", &appdata).arg("inspect");
            if json {
                c.arg("--json");
            }
            let o = c.arg(input).output().unwrap();
            let out = text(&o.stdout);
            assert_eq!(
                out.matches("CFG-PRESET-SKIPPED").count(),
                1,
                "{name} json={json}: {out}\n{}",
                text(&o.stderr)
            );
        }
    }
}

/// Final review Minor 4: the skipped user presets of one `inspect --json` run share one batch id.
#[test]
fn inspect_json_reports_every_skipped_preset_under_one_batch_id() {
    let d = tempfile::tempdir().unwrap();
    let appdata = d.path().join("appdata");
    std::fs::create_dir_all(appdata.join("sdc/presets")).unwrap();
    for name in ["bad1", "bad2"] {
        std::fs::write(
            appdata.join(format!("sdc/presets/{name}.toml")),
            format!("schema_version = 1\nid = \"{name}\"\nversion = \"1\"\nbase = \"nope\"\n"),
        )
        .unwrap();
    }
    let empty = d.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let o = sdc()
        .env("APPDATA", &appdata)
        .args(["inspect", "--json"])
        .arg(&empty)
        .output()
        .unwrap();
    let skips: Vec<serde_json::Value> = text(&o.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["code"] == "CFG-PRESET-SKIPPED")
        .collect();
    assert_eq!(skips.len(), 2, "{}", text(&o.stdout));
    assert_eq!(skips[0]["batch"], skips[1]["batch"], "{skips:?}");
    assert_ne!(skips[0]["seq"], skips[1]["seq"], "{skips:?}");
}

#[test]
fn inspect_prints_no_rnm_lines_for_old_layer_files() {
    let d = tempfile::tempdir().unwrap();
    for n in [
        "iron_n.png",
        "iron_detailnorm2.png",
        "iron_detailnormmask2.png",
    ] {
        ImageBuffer::from_fn(16, 16, |x, y| Rgb([x as u8 * 16, y as u8 * 16, 200]))
            .save(d.path().join(n))
            .unwrap();
    }
    let o = sdc()
        .args(["inspect", "--verbose"])
        .arg(d.path())
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert!(out.contains("iron_n.png"), "{out}");
    assert!(!out.contains("rnm "), "{out}");
}

/// Audit left-out: a folder is a usage error naming it, not "Access is denied".
#[test]
fn validate_given_a_folder_is_a_usage_error() {
    let d = tempfile::tempdir().unwrap();
    let o = sdc().arg("validate").arg(d.path()).output().unwrap();
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    assert!(
        text(&o.stderr).contains("is a folder"),
        "{}",
        text(&o.stderr)
    );
}

/// Audit REPORT #1 (Note BC): a reader that closes the pipe early (`| head -n1`) is not a crash. stdout is closed
/// before sdc writes a line, so every print fails; the exit is the report's own (0 or 4), never 3.
#[test]
fn a_closed_stdout_pipe_is_not_an_internal_error() {
    let d = tempfile::tempdir().unwrap();
    let dds = converted_normal(d.path());
    let mut child = sdc()
        .args(["validate", "--json"])
        .arg(&dds)
        .arg(&dds)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let o = child.wait_with_output().unwrap();
    assert!(
        matches!(code(&o), 0 | 4),
        "exit {}: {}",
        code(&o),
        text(&o.stderr)
    );
}

/// Trace-debug #18 (Note BQ): a closed stderr is not a crash. `validate --json` still checks every file and exits 1
/// for the unreadable ones, not Rust's 101.
#[test]
fn validate_json_with_closed_stderr_exits_1_and_checks_all_files() {
    use std::io::Read as _;
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (d.path().join("a.dds"), d.path().join("b.dds"));
    std::fs::write(&a, b"not a dds").unwrap();
    std::fs::write(&b, b"not a dds").unwrap();
    let mut child = sdc()
        .args(["validate", "--json"])
        .arg(&a)
        .arg(&b)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stderr.take());
    let mut out = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    let st = child.wait().unwrap();
    assert_eq!(st.code(), Some(1), "{out}");
    assert_eq!(out.lines().count(), 2, "{out}");
}

#[test]
fn convert_logs_the_set_shader_warnings() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("in/textures/a");
    std::fs::create_dir_all(&a).unwrap();
    ImageBuffer::from_fn(16, 16, |_, _| Rgb([120u8, 90, 60]))
        .save(a.join("wall.png"))
        .unwrap();
    ImageBuffer::from_fn(16, 16, |_, _| Rgb([128u8, 128, 255]))
        .save(a.join("wall_n.png"))
        .unwrap();
    let o = sdc()
        .args(["convert", "--accept-suggestions", "high", "--recursive"])
        .args(["--target", "vanilla", "--set", "set:wall.shader=glow"])
        .arg("--verbose")
        .arg("-o")
        .arg(d.path().join("out"))
        .arg(d.path().join("in"))
        .output()
        .unwrap();
    let err = text(&o.stderr);
    assert_eq!(code(&o), 0, "{err}");
    assert_eq!(err.matches("wall: SHADER-MISSING-MAP").count(), 1, "{err}");
}

/// N-8, N-9 (Note JS4): convert and inspect list no SHADER code for the plain _n; the set's real "needs _rmaos" stays.
#[test]
fn a_plain_normal_in_a_pbr_set_is_silent_in_convert_and_inspect() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("in/textures/a");
    std::fs::create_dir_all(&a).unwrap();
    ImageBuffer::from_fn(64, 64, |_, _| Rgb([120u8, 90, 60]))
        .save(a.join("wall.png"))
        .unwrap();
    ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, 255]))
        .save(a.join("wall_n.png"))
        .unwrap();
    let sets = [
        "--set",
        "set:wall.shader=pbr",
        "--set",
        "file:**/wall.png.subtype=pbr_albedo",
        "--set",
        "file:**/wall_n.png.subtype=normal",
    ];
    let o = sdc()
        .args(["convert", "--accept-suggestions", "high", "--recursive"])
        .args(["--target", "cs", "--verbose"])
        .args(sets)
        .arg("-o")
        .arg(d.path().join("out"))
        .arg(d.path().join("in"))
        .output()
        .unwrap();
    let err = text(&o.stderr);
    assert_eq!(code(&o), 0, "{err}");
    // The anchor: the set's real warning (it has no _rmaos) is still logged, so this is the log FX1 prints.
    assert!(
        err.contains("wall: SHADER-MISSING-MAP the pbr shader needs _rmaos"),
        "{err}"
    );
    assert!(!err.contains("needs _n"), "{err}");
    assert!(!err.contains("SHADER-EXTRA-MAP"), "{err}");

    let o = sdc()
        .args(["inspect", "--verbose", "--recursive", "--target", "cs"])
        .args(sets)
        .arg(d.path().join("in"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert!(!out.contains("SHADER-EXTRA-MAP"), "{out}");
    // No shader code names the plain _n: the only SHADER line is the _rmaos one.
    assert!(
        out.lines()
            .filter(|l| l.contains("SHADER-"))
            .all(|l| l.contains("SHADER-MISSING-MAP")),
        "{out}"
    );
    assert!(!out.contains("needs _n"), "{out}");

    let o = sdc()
        .args(["inspect", "--json", "--recursive", "--target", "cs"])
        .args(sets)
        .arg(d.path().join("in"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let codes: Vec<String> = text(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|v| v["kind"] == "set_resolved")
        .flat_map(|v| v["warnings"].as_array().cloned().unwrap_or_default())
        .filter_map(|w| w["code"].as_str().map(str::to_string))
        .collect();
    assert!(
        codes.iter().any(|c| c == "SHADER-MISSING-MAP"),
        "the _rmaos one: {codes:?}"
    );
    assert!(!codes.iter().any(|c| c == "SHADER-EXTRA-MAP"), "{codes:?}");
    // Any other SHADER code on the set (an info about the plain _n) would fail here too.
    assert!(
        codes
            .iter()
            .filter(|c| c.starts_with("SHADER-"))
            .all(|c| c == "SHADER-MISSING-MAP"),
        "{codes:?}"
    );
}

/// Note NW5: `inspect` reports a failed recipe's `file_failed` under its set.
#[test]
fn inspect_names_the_set_of_a_failed_recipe() {
    let dir = tempfile::tempdir().unwrap();
    let pk = dir.path().join("in");
    std::fs::create_dir_all(&pk).unwrap();
    for name in ["boomiron.png", "boomiron_roughness.png", "boomiron_ao.png"] {
        ImageBuffer::from_fn(16, 16, |x, _| Luma([x as u8 * 8]))
            .save(pk.join(name))
            .unwrap();
    }
    let o = sdc()
        .env("SDC_TEST_PANIC_ON_PLAN", "boomiron_rmaos.dds@load")
        .args(["inspect", "--json"])
        .arg(dir.path().join("in"))
        .output()
        .unwrap();
    let failed: Vec<serde_json::Value> = text(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .filter(|v: &serde_json::Value| v["kind"] == "file_failed")
        .collect();
    assert_eq!(failed.len(), 1, "{} {}", text(&o.stdout), text(&o.stderr));
    let set = failed[0]["set"].as_str().unwrap_or_default();
    assert!(set.ends_with("boomiron"), "{set:?}");
}

#[test]
fn validate_checks_the_actual_format_and_header_against_the_target_file() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let exe = custom_validator(root);
    for (name, fmt, form, exit) in [
        ("opaque", "bc1", "auto", 0),
        ("wrong", "bc1", "dx10", 4),
        ("excluded", "bc7", "auto", 4),
        ("bgra", "rgba8", "legacy", 0),
    ] {
        let dds = converted_rgba(
            root,
            name,
            |_, _| 255,
            &[
                "--set",
                "subtype=diffuse",
                "--set",
                &format!("format={fmt}"),
                "--set",
                &format!("header={form}"),
            ],
        );
        let o = std::process::Command::new(&exe)
            .args(["validate", "--target", "test", "--subtype", "diffuse"])
            .arg(dds)
            .output()
            .unwrap();
        assert_eq!(code(&o), exit, "{} {}", text(&o.stdout), text(&o.stderr));
        assert_eq!(text(&o.stdout).contains("FMT-TARGET-FORBIDS"), exit == 4);
    }
}

fn custom_validator(root: &Path) -> PathBuf {
    let exe = root.join("sdc.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_sdc"), &exe).unwrap();
    std::fs::create_dir(root.join("targets")).unwrap();
    std::fs::write(
        root.join("targets/test.toml"),
        r#"schema_version=1
name="Test"
based_on="vanilla"
newest_format="bc3"
"#,
    )
    .unwrap();
    exe
}

#[test]
fn named_target_show_prints_nothing_when_a_later_type_fails() {
    let d = tempfile::tempdir().unwrap();
    let exe = custom_validator(d.path());
    let preset = d.path().join("check.toml");
    std::fs::write(
        &preset,
        r#"schema_version=1
id="check"
version="1.0.0"
base="vanilla-quality"
[suffix_aliases]
wallultra="n"
[subtypes.gray]
format="l16"
alpha={policy="data"}
"#,
    )
    .unwrap();
    let o = std::process::Command::new(exe)
        .args(["presets", "--preset-file"])
        .arg(preset)
        .args(["show", "check", "--target", "test"])
        .output()
        .unwrap();
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("gray"), "{}", text(&o.stderr));
    assert!(
        o.stdout.is_empty(),
        "{}",
        text(&o.stdout).lines().next().unwrap()
    );
}

#[test]
fn a_target_refusal_is_a_judgement_even_for_third_party_formats() {
    let d = tempfile::tempdir().unwrap();
    let exe = custom_validator(d.path());
    let bc2 = bc2_file(d.path(), "stone.dds", false);
    for json in [true, false] {
        let mut cmd = std::process::Command::new(&exe);
        cmd.args(["validate", "--target", "test", "--subtype", "diffuse"]);
        if json {
            cmd.arg("--json");
        }
        let o = cmd.arg(&bc2).output().unwrap();
        let out = text(&o.stdout);
        assert_eq!(code(&o), 4, "{out}");
        assert!(
            out.contains("FMT-TARGET-FORBIDS") && !out.contains("not judged"),
            "{out}"
        );
        if json {
            let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
            assert_eq!(v["judged"], true);
            assert_eq!(v["passed"], false);
        }
    }
}

#[test]
fn bc7_leaves_third_party_formats_to_the_base_validator() {
    let d = tempfile::tempdir().unwrap();
    let exe = custom_validator(d.path());
    let path = d.path().join("targets/test.toml");
    let file = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, file.replace("bc3", "bc7")).unwrap();
    let bc2 = bc2_file(d.path(), "stone.dds", false);
    let o = std::process::Command::new(&exe)
        .args([
            "validate",
            "--target",
            "test",
            "--subtype",
            "diffuse",
            "--json",
        ])
        .arg(bc2)
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stdout));
    let report: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(report["judged"], false);
}

#[test]
fn a_custom_target_accepts_legacy_rgba_in_red_first_order() {
    let d = tempfile::tempdir().unwrap();
    let exe = custom_validator(d.path());
    let rgba = rgba8_file(d.path(), "stone.dds", 16);
    let o = std::process::Command::new(&exe)
        .args([
            "validate",
            "--target",
            "test",
            "--subtype",
            "diffuse",
            "--json",
        ])
        .arg(rgba)
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stdout));
}

#[test]
fn group_endings_in_validate_have_one_meaning_or_need_a_type() {
    let d = tempfile::tempdir().unwrap();
    let exe = custom_validator(d.path());
    std::fs::write(d.path().join("targets/test.toml"),r#"schema_version=1
name="Moon"
based_on="cs"
newest_format="bc6h"
[[group]]
id="stone"
name="Carved stone"
slots=[{suffix="",type="gray"},{suffix="_n",type="gray",required=true},{suffix="_detail_n",type="diffuse"}]
[[group]]
id="wood"
name="Painted wood"
slots=[{suffix="",type="gray"},{suffix="_n",type="normal",required=true}]
"#).unwrap();
    let run = |file: &str, args: &[&str]| {
        std::process::Command::new(&exe)
            .args(["validate", "--target", "test", "--json"])
            .args(args)
            .arg(rgba8_file(d.path(), file, 16))
            .output()
            .unwrap()
    };
    let o = run("wall_N.dds", &[]);
    assert_eq!(code(&o), 2, "{}", text(&o.stdout));
    assert!(text(&o.stderr).contains("--subtype"), "{}", text(&o.stderr));
    let o = run("wall_DETAIL_n.dds", &[]);
    assert_eq!(code(&o), 2, "{}", text(&o.stdout));
    assert!(text(&o.stderr).contains("--subtype"));
    for (name, args, st) in [
        ("wall_n.dds", &["--subtype", "gray"][..], "gray"),
        ("wall.dds", &["--subtype", "gray"][..], "gray"),
        (
            "wall_DETAIL_n.dds",
            &["--subtype", "diffuse"][..],
            "diffuse",
        ),
        ("wall_g.dds", &[][..], "glow"),
    ] {
        let o = run(name, args);
        let row: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(row["subtype"], st, "{name}: {row}");
    }
}

fn group_validator(root: &Path, slots: &str) -> PathBuf {
    let exe = custom_validator(root);
    std::fs::write(root.join("targets/test.toml"),format!("schema_version=1\nname='Test'\nbased_on='cs'\nnewest_format='bc6h'\n[[group]]\nid='stone'\nname='Stone'\nslots={slots}\n")).unwrap();
    exe
}
const STONE_GRAY: &str = "[{suffix='',type='gray'},{suffix='_n',type='gray',required=true}]";

#[test]
fn round2_cube_header_wins_over_a_group_bare_slot() {
    use engine::dds::{dds_bytes_cube, DdsDesc, ResolvedHeader};
    let d = tempfile::tempdir().unwrap();
    let exe = group_validator(d.path(), STONE_GRAY);
    let desc = DdsDesc {
        width: 4,
        height: 4,
        format: engine::config::Format::Rgba8,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let path = d.path().join("sky.dds");
    let levels = (0..6)
        .flat_map(|_| [16, 4, 1].map(|n| [80, 90, 100, 255].repeat(n)))
        .collect::<Vec<_>>();
    std::fs::write(&path, dds_bytes_cube(&desc, &levels).unwrap()).unwrap();
    let o = std::process::Command::new(exe)
        .args(["validate", "--target", "test", "--json"])
        .arg(path)
        .output()
        .unwrap();
    let row: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(row["subtype"], "cubemap", "{row}");
    assert_eq!(code(&o), 0, "{row}");
}

#[test]
fn round2_builtin_and_group_must_agree() {
    let d = tempfile::tempdir().unwrap();
    let exe = group_validator(d.path(), STONE_GRAY);
    let normal = d.path().join("rock_n.dds");
    std::fs::copy(converted_normal(d.path()), &normal).unwrap();
    for path in [normal, rgba8_file(d.path(), "wall.dds", 16)] {
        let o = std::process::Command::new(&exe)
            .args(["validate", "--target", "test", "--json"])
            .arg(path)
            .output()
            .unwrap();
        assert_eq!(code(&o), 2, "{}", text(&o.stdout));
        assert!(text(&o.stderr).contains("--subtype"));
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&o.stdout).unwrap()["kind"],
            "error"
        );
    }
}

#[test]
fn round2_validate_checks_all_names_before_printing() {
    let d = tempfile::tempdir().unwrap();
    let exe=group_validator(d.path(),"[{suffix='',type='diffuse'},{suffix='_n',type='gray',required=true}]\n[[group]]\nid='wood'\nname='Wood'\nslots=[{suffix='_n',type='normal',required=true}]");
    let files = [
        rgba8_file(d.path(), "wall.dds", 16),
        rgba8_file(d.path(), "wall_n.dds", 16),
    ];
    for json in [false, true] {
        let mut cmd = std::process::Command::new(&exe);
        cmd.args(["validate", "--target", "test"]).args(&files);
        if json {
            cmd.arg("--json");
        }
        let o = cmd.output().unwrap();
        assert_eq!(code(&o), 2, "{}", text(&o.stderr));
        assert!(text(&o.stderr).contains("wall_n.dds"));
        if json {
            // Note PT: the sole record on a usage error is the error itself.
            let error: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
            assert_eq!(error["kind"], "error");
            assert_eq!(error["exit_code"], 2);
        } else {
            assert!(o.stdout.is_empty(), "{}", text(&o.stdout));
        }
        assert!(!text(&o.stderr).contains("wall.dds"));
    }
}

#[test]
fn round2_unknown_shader_lists_only_the_modes_choices() {
    let d = tempfile::tempdir().unwrap();
    let exe = custom_validator(d.path());
    let file = d.path().join("targets/test.toml");
    let mut content = std::fs::read_to_string(&file).unwrap();
    content.push_str(
        "[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='_x',type='gray',required=true}]\n",
    );
    std::fs::write(file, content).unwrap();
    let input = d.path().join("wall.png");
    image::RgbImage::new(8, 8).save(&input).unwrap();
    for target in ["vanilla", "test"] {
        let o = std::process::Command::new(&exe)
            .args([
                "inspect",
                "--target",
                target,
                "--set",
                "set:wall.shader=missing",
            ])
            .arg(&input)
            .output()
            .unwrap();
        let msg = text(&o.stderr);
        assert_eq!(code(&o), 2, "{msg}");
        assert!(
            msg.contains("missing") && msg.contains("default") && msg.contains("hair"),
            "{msg}"
        );
        assert!(
            !msg.contains("pbr") && !msg.contains("advanced_skin"),
            "{msg}"
        );
        assert_eq!(msg.contains("Stone (stone)"), target == "test", "{msg}");
    }
}

#[test]
fn round2_validate_keeps_a_new_ending_and_an_agreed_builtin() {
    let d = tempfile::tempdir().unwrap();
    let exe = group_validator(
        d.path(),
        "[{suffix='_n',type='normal',required=true},{suffix='_grain',type='gray'}]",
    );
    for (name, st) in [("wall_grain.dds", "gray"), ("wall_n.dds", "normal")] {
        let o = std::process::Command::new(&exe)
            .args(["validate", "--target", "test", "--json"])
            .arg(rgba8_file(d.path(), name, 16))
            .output()
            .unwrap();
        let row: serde_json::Value =
            serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{}", text(&o.stderr)));
        assert_eq!(row["subtype"], st);
    }
}
