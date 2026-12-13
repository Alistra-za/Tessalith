//! Note NR9: `sdc convert` never reads scan.db for a mesh's clamp mode. With `mips.edge = auto` it plans the seam
//! ratio's edges even when the default scan.db clamps the texture; the same project with the GUI's recorded
//! `[files] mips.edge = "clamp"` plans (and writes) the clamp. The test points `LOCALAPPDATA` at a temp folder, so the
//! developer's real scan.db is never read.
use image::{ImageBuffer, Rgb};
use std::path::{Path, PathBuf};

mod common;
use common::sdc;

/// A 32x32 sine in both axes, three cycles: it tiles, so the seam ratio says wrap.
fn put_tiling(root: &Path) {
    let p = root.join("in/textures/a/wall.png");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let wave =
        |i: u32| (127.5 + 100.0 * (f64::from(i) * 3.0 * std::f64::consts::TAU / 32.0).sin()) as u8;
    ImageBuffer::from_fn(32, 32, |x, y| Rgb([wave(x), wave(y), wave(x + y)]))
        .save(p)
        .unwrap();
}

/// A scan.db where `textures/a/wall.dds` is slot 0 of one lighting shape whose clamp mode is 0 (clamp both axes).
fn put_scan(db: &Path) {
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let s = modscan::store::Store::open(db).unwrap();
    s.conn()
        .execute_batch(
            "INSERT INTO path(id, p) VALUES (1, 'textures/a/wall.dds'), (2, 'meshes/m.nif');
             INSERT INTO texset(id, n, t0) VALUES (1, 1, 1);
             INSERT INTO tex_use(tex_path_id, texset_id, slot) VALUES (1, 1, 0);
             INSERT INTO origin(id, kind, name, root, priority, enabled) VALUES (1, 1, 'A', 'A', 1, 1);
             INSERT INTO nif_copy(id, path_id, origin_id, parse_status, is_derived) VALUES (1, 2, 1, 0, 0);
             INSERT INTO shape(copy_id, block, kind, shader_kind, shader_type, slsf2, texset_id, params)
               VALUES (1, 0, 'BSTriShape', 1, 0, 0, 1, '{\"texture_clamp_mode\":0}');",
        )
        .unwrap();
}

/// `sdc convert` of the project (`auto` edge, tent filter, plus `extra` TOML) with `LOCALAPPDATA` at `local`; the DDS.
fn convert(root: &Path, out: &str, extra: &str, local: &Path) -> Vec<u8> {
    // `[files]` keys are relative to the folder that holds the config.
    let cfg = root.join("in").join(format!("{out}.toml"));
    std::fs::write(
        &cfg,
        format!("[defaults]\nmips = {{ edge = \"auto\", filter = \"tent\" }}\n{extra}"),
    )
    .unwrap();
    let o = sdc()
        .env("LOCALAPPDATA", local)
        .args([
            "convert",
            "--recursive",
            "--set",
            "subtype=diffuse",
            "--config",
        ])
        .arg(&cfg)
        .arg("-o")
        .arg(root.join(out))
        .arg(root.join("in"))
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    std::fs::read(root.join(out).join("textures/a/wall.dds")).unwrap()
}

#[test]
fn sdc_convert_follows_the_project_and_never_reads_the_scan() {
    let d = tempfile::tempdir().unwrap();
    put_tiling(d.path());
    let empty: PathBuf = d.path().join("local-empty");
    std::fs::create_dir_all(&empty).unwrap();
    let scanned: PathBuf = d.path().join("local-scanned");
    put_scan(&scanned.join("sdc/scan.db"));
    // The fixture says clamp on both axes, so an equal output below is the CLI not reading it.
    let store = modscan::store::Store::open_read_only(&scanned.join("sdc/scan.db")).unwrap();
    assert_eq!(
        store.clamp_evidence("textures/a/wall.dds").unwrap(),
        Some(modscan::store::ClampEvidence {
            u_wrap: Some(false),
            v_wrap: Some(false),
        })
    );
    drop(store);

    let ratio = convert(d.path(), "ratio", "", &empty);
    // The scan clamps the texture, and the CLI still plans the ratio's wrap.
    let with_scan = convert(d.path(), "scanned", "", &scanned);
    assert!(with_scan == ratio, "the CLI read the default scan.db");
    // The GUI's record of that verdict: the same project with an explicit edge plans the clamp.
    let recorded = convert(
        d.path(),
        "recorded",
        "[files.\"textures/a/wall.png\"]\nmips = { edge = \"clamp\" }\n",
        &empty,
    );
    assert!(
        recorded != ratio,
        "a recorded clamp wrote the ratio's bytes"
    );
}
