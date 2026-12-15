//! A cube job previewed through the worker: all six faces come back, decoded as one cross per mip.
use engine::api::{BatchRequest, CancelToken, Engine};
use engine::config::Target;
use engine::events::{Reporter, VecSink};
use engine::overrides::parse_set;
use engine::policy::AcceptSuggestions;
use sdc_gui::worker::{spawn_encode, WorkerMsg};
use std::sync::mpsc::channel;
use std::sync::Arc;

#[test]
fn a_cube_preview_decodes_a_cross_per_mip() {
    let out = cube_preview(4096);
    // Six faces, each a 16 -> 1 chain of 5 mips, face-major; one cross (4x3 faces) decoded per mip.
    assert_eq!(
        (out.result.faces, out.result.levels.len(), out.decoded.len()),
        (6, 30, 5)
    );
    assert_eq!(out.decoded_mip(0).unwrap().len(), 64 * 48);
    assert_eq!(out.decoded_mip(4).unwrap().len(), 4 * 3);
    // +X sits in cell (2, 1) of the cross, red; -X in cell (0, 1), grey.
    let at =
        |col: usize, row: usize| out.decoded_mip(0).unwrap()[(row * 16 + 8) * 64 + col * 16 + 8];
    assert!(at(2, 1)[0] > 0.9 && at(2, 1)[1] < 0.1, "+X is red");
    assert!(at(0, 1)[1] > 0.1, "-X is grey");
    assert_eq!(at(0, 0), [0.0; 4], "a corner cell is empty");
}

/// The cross obeys the 2D preview cap: under a cap of 32 a 16-px-face cube previews from the 8-px mip (a 32x24 cross).
#[test]
fn a_cube_preview_keeps_its_cross_within_the_cap() {
    let out = cube_preview(32);
    assert_eq!(out.result.source.first_level, 1);
    assert_eq!(out.decoded.len(), 4, "mips 8, 4, 2, 1");
    assert_eq!(
        out.decoded_mip(0).unwrap().len(),
        32 * 24,
        "the whole cross fits the cap"
    );
}

/// A one-level RGBA8 cube DDS whose header says `w` x `h` (the writer refuses a face that is not square, so the
/// header of a square one is patched; the six faces' data stay long enough for either shape).
fn cube_dds_file(
    dir: &std::path::Path,
    name: &str,
    (w, h): (u32, u32),
    header: engine::dds::ResolvedHeader,
) -> std::path::PathBuf {
    use engine::dds::{dds_bytes_cube, DdsDesc, Format};
    let side = w.max(h);
    let desc = DdsDesc {
        width: side,
        height: side,
        format: Format::Rgba8,
        srgb: false,
        header,
    };
    let faces: Vec<Vec<u8>> = (0..6u8)
        .map(|f| vec![40 * f; (side * side * 4) as usize])
        .collect();
    let mut bytes = dds_bytes_cube(&desc, &faces).unwrap();
    bytes[12..16].copy_from_slice(&h.to_le_bytes());
    bytes[16..20].copy_from_slice(&w.to_le_bytes());
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Note NW13: a cube DDS whose faces are not square is refused with a message (legacy and DX10 headers alike); a
/// square cube and an ordinary rectangular DDS still preview.
#[test]
fn a_cube_dds_that_is_not_square_is_refused() {
    use engine::dds::ResolvedHeader::{Dx10, Legacy};
    let d = tempfile::tempdir().unwrap();
    for header in [Legacy, Dx10] {
        for (w, h) in [(8, 4), (4, 8)] {
            let path = cube_dds_file(d.path(), &format!("c{w}x{h}.dds"), (w, h), header);
            let err = sdc_gui::model::preview::dds_preview(&path, 1024)
                .err()
                .unwrap_or_else(|| panic!("{w}x{h} previewed"));
            assert!(
                err.contains("square") && err.contains(&format!("{w}x{h}")),
                "{err}"
            );
        }
        let ok = cube_dds_file(d.path(), "c4x4.dds", (4, 4), header);
        assert!(sdc_gui::model::preview::dds_preview(&ok, 1024).is_ok());
    }
    let desc = engine::dds::DdsDesc {
        width: 8,
        height: 4,
        format: engine::dds::Format::Rgba8,
        srgb: false,
        header: Legacy,
    };
    let flat = engine::dds::dds_bytes(&desc, &[vec![90; 8 * 4 * 4]]).unwrap();
    let path = d.path().join("flat8x4.dds");
    std::fs::write(&path, flat).unwrap();
    assert!(sdc_gui::model::preview::dds_preview(&path, 1024).is_ok());
}
fn cube_preview(cap: u32) -> Arc<sdc_gui::model::preview::PreviewOut> {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    // 6:1 strip of 16-px faces: +X red, the rest grey.
    let strip = image::RgbImage::from_fn(96, 16, |x, _| {
        if x < 16 {
            image::Rgb([255, 0, 0])
        } else {
            image::Rgb([128, 128, 128])
        }
    });
    strip.save(dir.join("chrome_e.png")).unwrap();
    let mut r = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
    r.recursive = true;
    r.overrides = vec![parse_set("format=rgba8").unwrap()];
    r.accept = AcceptSuggestions::High;
    let rep = Reporter::new(Arc::new(VecSink::default()), "t");
    let plan = Engine::new()
        .unwrap()
        .plan(r, &rep, &CancelToken::default())
        .unwrap();
    let session = Arc::new(engine::session::Session::new().unwrap());
    let (tx, rx) = channel();
    spawn_encode(
        tx,
        session,
        plan.jobs[0].clone(),
        cap,
        CancelToken::default(),
        1,
        true,
    );
    let WorkerMsg::Encoded { result, .. } = rx.recv().unwrap() else {
        panic!("not an Encoded message")
    };
    result.expect("the preview must not fail")
}
