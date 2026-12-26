//! Note PX: `sdc export` stopped on its way, with the staged exes. Whatever stops it, nothing of it runs on, every file under
//! its own name is whole, and the next export finishes the work.
use crate::command_run::records;
use crate::export_parity::{also, reached, result, Pair};
use crate::support::exes::Started;
use engine::outcome::{FileKind, FileState};
use engine::publish::sha256_hex;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// How long anything may run on after a stop.
const SOON: Duration = Duration::from_secs(5);
const OUT: [&str; 2] = ["-o", "out"];

#[derive(Clone, Copy, PartialEq)]
enum Stop {
    Once,
    Twice,
    Killed,
    Closed,
}

/// Two copies of an Also project; `w` has the export that nobody disturbed.
fn pair() -> Pair {
    let p = Pair::new(also);
    assert_eq!(result(p.command("w", &OUT).output().unwrap()).exit_code, 0);
    p
}

/// The files in the export folder of `h` but for Tessalith's own, by their place in it: those under their own names, and the
/// unfinished ones. The export may be under way.
fn there(p: &Pair) -> (BTreeSet<String>, BTreeSet<String>) {
    let out = p.out("h");
    let all = walkdir::WalkDir::new(&out)
        .into_iter()
        .filter_map(Result::ok);
    let all = all.filter(|e| e.file_type().is_file());
    let name = |e: walkdir::DirEntry| {
        let name = e.path().strip_prefix(&out).unwrap().to_str().unwrap();
        name.replace('\\', "/")
    };
    let own = all.map(name).filter(|f| !f.contains("_sdc/"));
    own.partition(|f| !Path::new(f).extension().is_some_and(|e| e == "tmp"))
}

/// What the stopped export left: files with the bytes of the undisturbed one, a manifest that reads, and unfinished files
/// only under names of their own, which are given back.
#[track_caller]
fn whole(p: &Pair) -> BTreeSet<String> {
    let (done, part) = there(p);
    for f in &part {
        let name = f.rsplit('/').next().unwrap();
        assert!(name.starts_with(".sdc-"), "{f}");
    }
    for f in &done {
        let [ours, theirs] = ["h", "w"].map(|side| std::fs::read(p.out(side).join(f)).unwrap());
        assert!(ours == theirs, "{f} is not whole");
    }
    if p.out("h").exists() {
        // It reads every line.
        records(&p.out("h"));
    }
    part
}

/// Every file of the export so far has its hash in a manifest or in the project's records.
#[track_caller]
fn recorded(p: &Pair) {
    let json = p.root("h").join("_sdc/generated.json");
    let mut all = std::fs::read_to_string(json).unwrap_or_default();
    let done = there(p).0;
    if !done.is_empty() {
        for (_, record, _) in records(&p.out("h")) {
            all += &record.to_string();
        }
    }
    for f in done {
        let hash = sha256_hex(&std::fs::read(p.out("h").join(&f)).unwrap());
        assert!(all.contains(&hash), "{f} has no record");
    }
}

/// The export of `h`, held at `place`.
#[track_caller]
fn held(p: &Pair, place: &str, start: fn(&mut Command) -> Started) -> Started {
    let hooks = p.at.join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    let mut c = p.command("h", &OUT);
    c.env("SDC_TEST_HOLD", format!("{place}:{}", hooks.display()));
    let held = start(&mut c);
    reached(&hooks);
    held
}

/// The export of `h` stopped at `place`. `finished`: which files are there by then.
#[track_caller]
fn stopped(place: &str, stop: Stop, finished: fn(&str) -> bool) -> Pair {
    let p = pair();
    // But for the one cancel, the program would go on as if nothing had been said.
    let deaf = if stop == Stop::Once { "" } else { "!" };
    let start = match stop {
        Stop::Closed => Started::in_a_console,
        _ => Started::new,
    };
    let mut held = held(&p, &format!("{place}{deaf}"), start);
    match stop {
        Stop::Once => held.ctrl_break(),
        Stop::Twice => {
            held.ctrl_break();
            held.ctrl_break();
        }
        Stop::Killed => held.kill(),
        Stop::Closed => held.close_console(),
    }
    let o = held.gone_within(SOON);
    match stop {
        Stop::Once => {
            let r = result(o);
            let said = r.message.as_deref();
            assert_eq!((r.exit_code, said), (1, Some("The export was cancelled")));
        }
        Stop::Twice => assert_eq!(o.status.code(), Some(3)),
        // Windows picks the code.
        Stop::Killed | Stop::Closed => {}
    }
    let mut want = p.made("w");
    want.retain(|f| finished(f));
    assert_eq!(there(&p).0, want);
    assert!(whole(&p).is_empty(), "nothing was being written");
    recorded(&p);
    p
}

/// The next export has nothing in its way, and both folders are the same after it.
#[track_caller]
fn finishes(p: &Pair) {
    let r = p.export(&OUT);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    p.same();
}

/// One test for each stop, so that they run beside each other: its name, where, how, and the files that are there by then.
macro_rules! stops {
    ($($name:ident: $place:literal, $stop:ident, $finished:expr;)*) => {
        $(#[test]
        fn $name() {
            finishes(&stopped($place, Stop::$stop, $finished));
        })*
    };
}

// Catches a program that runs on, a cancel that starts the next step or loses a record, and a second Ctrl+C that waits.
stops! {
    one_ctrl_break_before_the_textures: "convert", Once, |_| false;
    one_ctrl_break_before_the_json_files: "finish", Once, |f| f.ends_with(".dds");
    one_ctrl_break_before_the_look_at_the_folders: "walk", Once, |_| true;
    two_ctrl_breaks_before_the_textures: "convert", Twice, |_| false;
    two_ctrl_breaks_before_the_json_files: "finish", Twice, |f| f.ends_with(".dds");
    sdc_killed_before_the_textures: "convert", Killed, |_| false;
    sdc_killed_before_the_json_files: "finish", Killed, |f| f.ends_with(".dds");
    the_console_closed_before_the_textures: "convert", Closed, |_| false;
    the_console_closed_before_the_json_files: "finish", Closed, |f| f.ends_with(".dds");
}

/// Everything is written, recorded and checked by then (PX35). Catches a finished export that is called cancelled.
#[test]
fn a_ctrl_break_after_the_end_changes_nothing() {
    let p = pair();
    let mut held = held(&p, "result", Started::new);
    held.ctrl_break();
    let r = result(held.gone_within(SOON));
    assert_eq!((r.exit_code, &r.message), (0, &None), "{r:#?}");
    p.same();
}

/// `sdc` is killed each time another file is there, so files are being written then. A DDS file whose record the kill cut off
/// is the one thing the next export keeps (Notes K, LY7): the engine looks at a file before it encodes, so it can't tell
/// that the bytes are its own. `--overwrite-foreign` settles that. Catches a file that is written under its own name, a
/// manifest that no longer reads, and leftovers that disturb the next export.
#[test]
fn sdc_killed_while_it_writes() {
    let p = pair();
    let mut kills = 0;
    let r = loop {
        let had = there(&p).0;
        let mut run = Started::new(&mut p.command("h", &OUT));
        while run.is_running() && there(&p).0.is_subset(&had) {
            std::thread::yield_now();
        }
        if !run.is_running() {
            break result(run.ended());
        }
        run.kill();
        run.gone_within(SOON);
        whole(&p);
        kills += 1;
    };
    assert!(kills > 1, "guard: {kills} kills");
    let kept: Vec<_> = r
        .files
        .iter()
        .filter(|f| f.state == FileState::Kept)
        .collect();
    for f in &kept {
        let why = f.why.as_deref();
        let unrecorded = Some("exists, and Tessalith has no record of writing it");
        assert_eq!((f.kind, why), (FileKind::Dds, unrecorded), "{f:?}");
    }
    assert_eq!(r.exit_code, i32::from(!kept.is_empty()), "{r:#?}");
    let r = p.export(&["-o", "out", "--overwrite-foreign"]);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    whole(&p);
    assert_eq!(there(&p).0, p.made("w"));
    let r = p.export(&OUT);
    assert!(r.files.iter().all(|f| f.state == FileState::Current));
}

/// Between the stop and the next export someone changes one file and puts one where a JSON file is due. Those two are kept,
/// and nothing else. Catches a next run that takes all it finds for its own, or nothing.
#[test]
fn only_what_was_changed_since_is_kept() {
    let p = stopped("finish", Stop::Killed, |f| f.ends_with(".dds"));
    let theirs = [
        "Mod PBR/textures/clutter/cup.dds",
        "Mod PBR/PBRNIFPatcher/Mod.json",
    ]
    .map(String::from);
    for f in &theirs {
        let f = p.out("h").join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, "mine").unwrap();
    }
    let r = p.export(&OUT);
    assert_eq!(r.exit_code, 1, "{r:#?}");
    let kept = r.files.iter().filter(|f| f.state == FileState::Kept);
    assert_eq!(
        p.below(kept.map(|f| &f.path)),
        BTreeSet::from(theirs.clone())
    );
    for f in &theirs {
        assert_eq!(std::fs::read(p.out("h").join(f)).unwrap(), b"mine");
    }
    let r = p.export(&["-o", "out", "--overwrite-foreign"]);
    assert_eq!(r.exit_code, 0, "{r:#?}");
    // The replaced file has a second record.
    p.same_files(true);
}
