//! Note RL8: the record of an output beside the output root, with an export folder given as a relative path. Alone in its
//! binary, because it changes the working directory.
use engine::api::{BatchRequest, BatchSummary, CancelToken, Engine};
use engine::config::Target;
use engine::events::{Reporter, VecSink};
use engine::policy::AcceptSuggestions;
use engine::sets::OutputKey;
use std::path::Path;
use std::sync::Arc;

const SOURCE: &str = "src/textures/arch";

fn paint(rgb: [u8; 3]) {
    let at = Path::new(SOURCE).join("gate_n.png");
    image::RgbImage::from_pixel(64, 64, image::Rgb(rgb))
        .save(at)
        .unwrap();
}

/// Exports the normal to `at`, a path under the export folder `out`.
fn export(at: &str) -> BatchSummary {
    let mut req = BatchRequest::new(vec![SOURCE.into()], "out".into(), Target::Cs);
    assert_eq!(req.output_root, Path::new("out/textures/arch"), "premise");
    req.accept = AcceptSuggestions::High;
    req.output_paths
        .insert(OutputKey::File("gate_n.png".into()), at.into());
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let rep = Reporter::new(Arc::new(VecSink::default()), "t");
    let plan = engine.plan(req, &rep, &cancel).unwrap();
    engine.run(plan, &rep, &cancel).unwrap()
}

/// The first export's file lies in the output root at `out/textures/pbr/arch/gate_n.dds`, the text the second one's path
/// has as a whole. Its record owns nothing there, also when the file there has the same bytes.
#[test]
fn a_record_in_the_output_root_owns_no_file_beside_it() {
    let d = tempfile::tempdir().unwrap();
    std::env::set_current_dir(d.path()).unwrap();
    std::fs::create_dir_all(SOURCE).unwrap();
    paint([128, 128, 255]);
    let beside = "textures/pbr/arch/gate_n.dds";
    let inside = format!("textures/arch/out/{beside}");
    assert_eq!(export(&inside).converted, 1);
    let theirs = Path::new("out").join(beside);
    std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    std::fs::copy(Path::new("out").join(&inside), &theirs).unwrap();
    let bytes = std::fs::read(&theirs).unwrap();
    paint([150, 128, 250]);
    let second = export(beside);
    assert!(std::fs::read(&theirs).unwrap() == bytes, "somebody else's");
    assert_eq!((second.converted, second.not_written.len()), (0, 1));

    // Its own files there are known again.
    std::fs::remove_file(&theirs).unwrap();
    assert_eq!(export(beside).converted, 1);
    assert_eq!(export(beside).up_to_date, 1);
    paint([128, 150, 250]);
    assert_eq!(export(beside).converted, 1);
    std::env::set_current_dir(std::env::temp_dir()).unwrap();
}
