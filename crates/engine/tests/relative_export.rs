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
    export_into(Path::new("out"), at)
}

fn export_into(out: &Path, at: &str) -> BatchSummary {
    export_from(SOURCE, "gate_n.png", out, at)
}

fn export_from(source: &str, file: &str, out: &Path, at: &str) -> BatchSummary {
    let mut req = BatchRequest::new(vec![source.into()], out.into(), Target::Cs);
    let root = out.join(source.strip_prefix("src/").unwrap());
    assert_eq!(req.output_root, root, "premise");
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.output_paths
        .insert(OutputKey::File(file.into()), at.into());
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let rep = Reporter::new(Arc::new(VecSink::default()), "t");
    let plan = engine.plan(req, &rep, &cancel).unwrap();
    engine.run(plan, &rep, &cancel).unwrap()
}

/// Rewrites the one record of the output root `root` as 3.6.0 wrote it for the file at `at`: a file beside the output root had its path
/// as typed, one inside had it relative to that root.
fn as_3_6_0(root: &str, at: &str) {
    let path = Path::new(root).join("_sdc/manifest.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    v["engine_version"] = "3.6.0".into();
    v["output"] = at.into();
    std::fs::write(&path, format!("{v}\n")).unwrap();
}

/// Alone in its thread too: one test, because the working directory is the process's.
#[test]
fn a_record_owns_only_the_file_it_was_written_for() {
    a_record_in_the_output_root_owns_no_file_beside_it();
    an_old_record_that_could_name_two_files_owns_neither();
    an_old_record_that_ends_like_its_source_owns_neither();
}

/// The same with a source below a second `textures` folder, whose own folders the relative export folder repeats: the
/// record of the file beside the output root ends as its source's path does.
fn an_old_record_that_ends_like_its_source_owns_neither() {
    let d = tempfile::tempdir().unwrap();
    std::env::set_current_dir(d.path()).unwrap();
    let (source, file) = ("src/textures/all", "a/b/textures/arch/gate_n.png");
    let picture = Path::new(source).join(file);
    std::fs::create_dir_all(picture.parent().unwrap()).unwrap();
    let paint = |rgb| {
        let img = image::RgbImage::from_pixel(64, 64, image::Rgb(rgb));
        img.save(&picture).unwrap();
    };
    paint([128, 128, 255]);
    let out = Path::new("a/b");
    let beside = "textures/arch/gate_n.dds";
    assert_eq!(export_from(source, file, out, beside).converted, 1);
    as_3_6_0("a/b/textures/all", "a/b/textures/arch/gate_n.dds");

    let inside = "textures/all/a/b/textures/arch/gate_n.dds";
    let theirs = out.join(inside);
    std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    std::fs::copy(out.join(beside), &theirs).unwrap();
    let bytes = std::fs::read(&theirs).unwrap();
    paint([150, 128, 250]);
    let second = export_from(source, file, out, inside);
    assert!(std::fs::read(&theirs).unwrap() == bytes, "nested: replaced");
    assert_eq!((second.converted, second.not_written.len()), (0, 1));
    std::env::set_current_dir(std::env::temp_dir()).unwrap();
}

/// 3.6.0 recorded a file beside the output root of a relative export folder by the path as typed, which is also the
/// record of a file inside that root. Somebody else's file there with the same bytes is kept and listed.
fn an_old_record_that_could_name_two_files_owns_neither() {
    let beside = "textures/pbr/arch/gate_n.dds";
    // The export folder as the first export had it, which is in front of the recorded path, and its name by the second one.
    for (typed, now, absolute) in [
        ("out", "out", false),
        ("out", "out", true),
        ("mods/out", "mods/out", true),
        (".", ".", false),
        ("out", "finished", false),
        ("mods/out", "shared/done", true),
    ] {
        let d = tempfile::tempdir().unwrap();
        std::env::set_current_dir(d.path()).unwrap();
        std::fs::create_dir_all(SOURCE).unwrap();
        paint([128, 128, 255]);
        let out = Path::new(typed);
        assert_eq!(export_into(out, beside).converted, 1);
        let recorded = Path::new(typed).join(beside);
        let recorded = recorded.to_str().unwrap().replace('\\', "/");
        let recorded = recorded.trim_start_matches("./");
        as_3_6_0(&format!("{typed}/textures/arch"), recorded);
        let out = Path::new(now);
        if now != typed {
            std::fs::create_dir_all(out.parent().unwrap()).unwrap();
            std::fs::rename(typed, now).unwrap();
        }

        let inside = format!("textures/arch/{recorded}");
        let theirs = out.join(&inside);
        std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        std::fs::copy(out.join(beside), &theirs).unwrap();
        let bytes = std::fs::read(&theirs).unwrap();
        paint([150, 128, 250]);
        let again = if absolute {
            d.path().join(now)
        } else {
            out.to_path_buf()
        };
        let second = export_into(&again, &inside);
        let what = format!("{typed} {now} {absolute}");
        assert!(std::fs::read(&theirs).unwrap() == bytes, "{what}: replaced");
        assert_eq!(
            (second.converted, second.not_written.len()),
            (0, 1),
            "{what}"
        );

        // An old record that can name one file only still owns it.
        std::fs::remove_file(&theirs).unwrap();
        let usual = "textures/arch/gate_n.dds";
        assert_eq!(export_into(&again, usual).converted, 1, "{what}");
        let manifest = out.join("textures/arch/_sdc/manifest.jsonl");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(&manifest, text.lines().last().unwrap()).unwrap();
        as_3_6_0(&format!("{now}/textures/arch"), "gate_n.dds");
        paint([128, 150, 250]);
        assert_eq!(export_into(&again, usual).converted, 1, "{what}");
        std::env::set_current_dir(std::env::temp_dir()).unwrap();
    }
}

/// The first export's file lies in the output root at `out/textures/pbr/arch/gate_n.dds`, the text the second one's path
/// has as a whole. Its record owns nothing there, also when the file there has the same bytes.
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
