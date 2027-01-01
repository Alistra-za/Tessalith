//! Note PX: the messages between `sdc` and the hidden program. A message is compared after it was written as a line and
//! read back.
mod also_support;
use also_support::*;
use engine::also::{AlsoSummary, Phase, SetNote};
use engine::api::*;
use engine::codes::Code;
use engine::command_wire::*;
use engine::events::*;
use engine::inventory::{OutputState, Owner};
use engine::outcome::{FileKind, FileOutcome, FileState, Omission};
use engine::pack::plan::{key_stem, name_path};
use engine::policy::ResolvedJob;
use engine::publish::{NotWritten, NotWrittenReason};
use engine::sets::SetEdit;
use engine::unmade::{Unmade, Why};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

fn line(message: &impl Serialize) -> String {
    let mut out = vec![];
    write_frame(&mut out, message).unwrap();
    String::from_utf8(out).unwrap()
}

fn back<T: Serialize + DeserializeOwned>(message: &T) -> T {
    let line = line(message);
    assert_eq!(line.find('\n'), Some(line.len() - 1), "one line");
    read_frame(&mut line.as_bytes(), None).unwrap().unwrap()
}

/// A summary with another value in every field; `at` makes its paths.
fn summary(at: &dyn Fn(&str) -> PathBuf) -> BatchSummary {
    let refused = |f: &str, reason, staged: Option<PathBuf>| NotWritten {
        path: at(f),
        reason,
        disk_sha256: staged.is_some().then(|| "ab12".into()),
        staged_left: staged,
    };
    BatchSummary {
        converted: 1,
        copied: 2,
        up_to_date: 3,
        checked: 4,
        checked_failed: 5,
        kept_older_encode: 6,
        kept_lower_target: 7,
        skipped: 8,
        skipped_intentional: 9,
        failed: 10,
        validation_failed: 11,
        cancelled: vec![at("a.png"), at("b.png")],
        cancelled_to: vec![(at("b.png"), at("b.dds"))],
        not_written: vec![
            refused("c.dds", NotWrittenReason::Link, None),
            refused(
                "d.dds",
                NotWrittenReason::Unreadable("in use".into()),
                Some(at("d.tmp")),
            ),
        ],
        unmade: vec![unmade(at)],
        invalid: vec![(at("e.png"), at("e.dds"))],
        ready: 12,
    }
}

fn unmade(at: &dyn Fn(&str) -> PathBuf) -> Unmade {
    Unmade {
        why: Why::NotConverted,
        input: Some(at("f.png")),
        output: Some(at("f.dds")),
        code: Some(Code::InDuplicate),
        reason: "two inputs".into(),
    }
}

/// An error in the CM folder, after a clean PBR one.
fn also_summary(at: &dyn Fn(&str) -> PathBuf) -> AlsoSummary {
    AlsoSummary {
        phases: vec![
            (Phase::Pbr, summary(at)),
            (Phase::Vanilla, BatchSummary::default()),
        ],
        copied: 13,
        sets: vec![SetNote {
            id: "a/rock".into(),
            why: "no albedo".into(),
        }],
        folders: ["P", "V", "C"].map(at),
        notes: vec!["a note".into()],
        helper_lines: vec!["a helper line".into()],
        cancelled_after: Some(Phase::Vanilla),
        error: Some((Phase::Cm, "no space".into(), 2)),
        unmade: vec![unmade(at)],
        not_run: vec![Phase::Cm],
    }
}

/// A result with something in every field.
fn result(run: RunTotals, at: &dyn Fn(&str) -> PathBuf) -> ExportResult {
    let issue = |text: &str| Issue {
        sets: vec!["a/rock".into(), "a/stone".into()],
        text: text.into(),
        fix: "set `id`".into(),
    };
    let owner = Owner {
        set: "a/stone".into(),
        source: at("s.tga"),
        not_written: Some("excluded".into()),
    };
    ExportResult {
        target: None,
        target_name: None,
        schema: RESULT_SCHEMA,
        command: "export".into(),
        exit_code: 3,
        message: Some("stopped".into()),
        project: at("project"),
        roots: vec![at("P"), at("V")],
        dry_run: true,
        validated: true,
        run,
        blocks: vec![issue("a block")],
        questions: vec![issue("a question")],
        files: vec![FileOutcome::new(
            FileKind::Hair,
            Some("a/rock"),
            &at("h.json"),
            FileState::Kept,
        )
        .because("changed")],
        omissions: vec![Omission::failure(FileKind::PgPatcher, "a/rock", "no scan")],
        record_failures: vec![RecordFailure {
            path: at("generated.json"),
            why: "locked".into(),
        }],
        planned: vec![PlannedFile {
            kind: FileKind::Dds,
            phase: Phase::Vanilla,
            set: Some("a/rock".into()),
            source: Some(at("r.png")),
            root: at("V"),
            output: at("r.dds"),
            state: OutputState::Duplicate(vec![owner]),
        }],
        entries: vec![EntryPreview {
            set: "a/rock".into(),
            entry: Some(json!({"match": "rock", "slots": [1, null]})),
            why: Some("new".into()),
            failed: true,
        }],
        choices: vec![Choice {
            key: "a/rock_n.png".into(),
            field: "subtype".into(),
            value: Some(json!("normal")),
        }],
        settings: vec![],
        skipped_settings: vec!["colour".into()],
        notes: vec!["said".into()],
        recovery: vec![at("one.toml")],
        recovery_unread: vec![at("two.toml")],
        nif_drafts: vec![at("a.nif")],
        scan: ScanState::From {
            modified: "2026-12-25T10:00:00Z".into(),
        },
        changed_on_disk: vec![at("sdc.toml")],
    }
}

fn plain_path(f: &str) -> PathBuf {
    Path::new("x").join(f)
}

fn sent(result: ExportResult) -> FromProgram {
    FromProgram::Result(Box::new(CommandResult::Export(Box::new(result))))
}

/// Every message and every variant, with the names an older or newer reader relies on.
#[test]
fn every_message_makes_the_round_trip() {
    let request = |out: Option<&str>| ToProgram::Request {
        protocol: PROTOCOL,
        command: Command::Export(Box::new(ExportRequest {
            folder: "p q".into(),
            out: out.map(PathBuf::from),
            dry_run: true,
            accept_questions: false,
            overwrite_foreign: true,
            ev: true,
            files: vec![],
            manual: None,
            save: false,
            flags: Default::default(),
            settings: Default::default(),
        })),
    };
    let mut json = serde_json::to_value(request(Some("o"))).unwrap();
    let mode = serde_json::json!({"ignore_suffixes":true});
    json["request"]["command"]["export"]["manual"] = mode.clone();
    let manual: ToProgram = serde_json::from_value(json).unwrap();
    assert_eq!(
        serde_json::to_value(back(&manual)).unwrap()["request"]["command"]["export"]["manual"],
        mode
    );
    assert_eq!(
        line(&request(Some("o"))),
        concat!(
            r#"{"request":{"protocol":3,"command":{"export":{"folder":"p q","files":[],"save":false,"out":"o","dry_run":true,"#,
            r#""accept_questions":false,"overwrite_foreign":true,"ev":true,"#,
            r#""flags":{"jobs":0,"mem_budget":0,"validate":false,"property":[]},"#,
            r#""settings":{"target":null,"preset":null,"set":[]}}}}}"#,
            "\n"
        )
    );
    assert_eq!(line(&ToProgram::Cancel), "\"cancel\"\n");
    for m in [request(Some("o")), request(None), ToProgram::Cancel] {
        assert_eq!(back(&m), m);
    }

    let hello = FromProgram::Hello {
        protocol: PROTOCOL,
        version: "3.7.0".into(),
    };
    assert_eq!(
        line(&hello),
        "{\"hello\":{\"protocol\":3,\"version\":\"3.7.0\"}}\n"
    );
    let mut all = vec![hello];
    use RunPhase::*;
    for (phase, name) in [
        (Opening, "opening"),
        (Checking, "checking"),
        (Converting, "converting"),
        (Finishing, "finishing"),
    ] {
        all.push(FromProgram::Progress {
            phase,
            done: 1,
            total: 2,
        });
        assert!(line(&all[all.len() - 1]).contains(name));
    }
    let plain = RunTotals::Plain {
        summary: summary(&plain_path).into(),
        lines: vec!["a line".into()],
    };
    for run in [
        RunTotals::None,
        plain,
        RunTotals::Also(also_summary(&plain_path).into()),
        stopped(None),
    ] {
        all.push(sent(result(run, &plain_path)));
    }
    for scan in [ScanState::None, ScanState::OtherVersion] {
        all.push(sent(ExportResult {
            scan,
            ..result(RunTotals::None, &plain_path)
        }));
    }
    let none = CommandResult::NoCommand("a message is cut off".into());
    assert_eq!(
        (none.exit_code(), none.message()),
        (3, Some("a message is cut off"))
    );
    all.push(FromProgram::Result(Box::new(none)));
    assert_eq!(
        line(&all[all.len() - 1]),
        "{\"result\":{\"no_command\":\"a message is cut off\"}}\n"
    );
    // One after the other in one stream, as they come through the pipe.
    let stream: String = all.iter().map(line).collect();
    let mut reader = stream.as_bytes();
    for m in &all {
        assert_eq!(read_frame(&mut reader, None).unwrap().as_ref(), Some(m));
    }
    assert_eq!(
        read_frame::<FromProgram>(&mut reader, None).unwrap(),
        None,
        "the end"
    );

    let newer = r#"{"hello":{"protocol":1,"version":"9","build":"x"}}"#.to_owned() + "\n";
    let newer: Option<FromProgram> = read_frame(&mut newer.as_bytes(), None).unwrap();
    assert!(newer.is_some(), "an unknown field is ignored");
}

fn stopped(also: Option<AlsoSummary>) -> RunTotals {
    RunTotals::Stopped {
        exit_code: 3,
        message: "internal error".into(),
        unmade: vec![unmade(&plain_path)],
        lines: vec!["a line of the plan".into()],
        also: also.map(Into::into),
    }
}

/// A panic in the walk of the Also folders (3) comes after their totals, which can hold an error of their own (2): both
/// are sent. The code and the message are the result's, whatever the run inside says.
#[test]
fn a_failure_after_the_run_keeps_its_totals() {
    let also = also_summary(&plain_path);
    assert_eq!(also.exit_code(), 2);
    let run = stopped(Some(also));
    for (code, message) in [
        (3, Some("internal error")),
        (0, None),
        (1, Some("cancelled")),
        (2, None),
        (4, Some("not valid")),
    ] {
        let sent = sent(ExportResult {
            exit_code: code,
            message: message.map(Into::into),
            ..result(run.clone(), &plain_path)
        });
        let FromProgram::Result(got) = back(&sent) else {
            panic!();
        };
        assert_eq!((got.exit_code(), got.message()), (code, message));
        let CommandResult::Export(got) = *got else {
            panic!("{got:?}");
        };
        assert_eq!(got.run, run);
    }
}

/// The reader takes no byte past the limit, which counts the newline.
#[test]
fn a_cut_or_oversized_line_is_refused() {
    let whole = line(&ToProgram::Request {
        protocol: PROTOCOL,
        command: Command::Export(Box::new(ExportRequest {
            folder: "p".into(),
            out: None,
            dry_run: false,
            accept_questions: false,
            overwrite_foreign: false,
            ev: false,
            files: vec![],
            manual: None,
            save: false,
            flags: Default::default(),
            settings: Default::default(),
        })),
    });
    let read = |bytes: &[u8], limit| {
        let mut left = bytes;
        let got = read_frame::<ToProgram>(&mut left, limit);
        (
            got.map(|m| m.is_some()).map_err(|e| e.kind()),
            bytes.len() - left.len(),
        )
    };
    let n = whole.len();
    let two = whole.repeat(2);
    assert_eq!(read(two.as_bytes(), Some(n)), (Ok(true), n));
    assert_eq!(
        read(two.as_bytes(), Some(n - 1)),
        (Err(ErrorKind::InvalidData), n - 1)
    );
    let endless = vec![b'x'; 3 * MAX_REQUEST];
    assert_eq!(
        read(&endless, Some(MAX_REQUEST)),
        (Err(ErrorKind::InvalidData), 65_536)
    );

    assert_eq!(read(b"", Some(n)), (Ok(false), 0));
    let cut = &whole.as_bytes()[..n - 1];
    for limit in [None, Some(n)] {
        let got = read(cut, limit);
        assert_eq!(got.0, Err(ErrorKind::UnexpectedEof), "{limit:?}");
    }
    for bad in [
        &b"\n"[..],
        b"{}\n",
        b"\"stop\"\n",
        b"\"cancel\" 1\n",
        b"\"\xff\"\n",
    ] {
        assert!(read(bad, None).0.is_err(), "{bad:?}");
    }
}

/// `sdc export --json` prints the events with the sink `convert --json` uses.
fn json_lines(events: &[EngineEvent]) -> String {
    let mut out = vec![];
    let sink = JsonLinesSink::new(&mut out);
    events.iter().for_each(|e| sink.emit(e));
    String::from_utf8(out).unwrap()
}

fn through(events: Vec<EngineEvent>) -> Vec<EngineEvent> {
    let send = |e| match back(&FromProgram::Event(Box::new(e))) {
        FromProgram::Event(e) => *e,
        other => panic!("{other:?}"),
    };
    events.into_iter().map(send).collect()
}

/// An Also export with a file packed from raw maps, derived ones, a renamed output (Note RE), one kept as not
/// Tessalith's, one that can't be read and one that waits for a type.
#[test]
fn an_event_line_is_byte_identical_after_the_round_trip() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        cup(m);
        plate(m);
        let at = |f: &str| m.join("textures").join(f);
        gradient(&at("pbr/rock.png"));
        png(&at("pbr/rock_roughness.png"), 16, 16, [128, 128, 128, 255]);
        gradient(&at("clutter/lamp_zork.png"));
        std::fs::write(at("clutter/bowl.png"), b"broken").unwrap();
    });
    let (req, sp) = (request(&m, &loc), spec(&loc, BOTH));
    let mut events = also(req.clone(), &sp).1;
    let at = |f: &str| m.join("textures/clutter").join(f);
    std::fs::rename(at("cup.png"), at("mug.png")).unwrap();
    std::fs::write(loc.join("Mod PBR/textures/clutter/cup_n.dds"), b"mine").unwrap();
    events.extend(also(req, &sp).1);

    let want = json_lines(&events);
    let jobs = || {
        events.iter().filter_map(|e| match &e.kind {
            EventKind::FilePlanned { job } => Some(job),
            _ => None,
        })
    };
    assert!(jobs().any(|j| j.pack.is_some()) && jobs().any(|j| j.derive.is_some()));
    for part in [
        "\"copied_from\":\"",
        "\"copied\":1",
        "\"not_written\":[{",
        "\"kind\":\"file_failed\"",
        "\"kind\":\"progress\"",
        "\"SUG-LOW-CONFIDENCE\"",
    ] {
        assert!(want.contains(part), "guard: {part}");
    }
    assert_eq!(want.lines().count(), events.len());
    let got = json_lines(&through(events));
    for (got, want) in got.lines().zip(want.lines()) {
        assert_eq!(got, want);
    }
    assert_eq!(got.len(), want.len());
}

/// A setting too large for a channel's number makes it infinite, in a packed file and in the ones made from the set. Such a
/// file is refused, but its event is sent like any other, and JSON has only `null` for the number.
#[test]
fn an_event_with_an_infinite_number_comes_back() {
    let (_d, m, loc) = project(|m| {
        cup(m);
        let at = |f: &str| m.join("textures/pbr").join(f);
        gradient(&at("rock.png"));
        png(&at("rock_metallic.png"), 16, 16, [9, 9, 9, 255]);
        gradient(&at("stone.png"));
        png(&at("stone_n.png"), 16, 16, [128, 128, 255, 255]);
        let toml = "[defaults]\npacking.roughness_default = 1e40\n";
        std::fs::write(m.join("sdc.toml"), toml).unwrap();
    });
    let events = also(request(&m, &loc), &spec(&loc, BOTH)).1;
    let made_from = |events: &[EngineEvent]| -> Vec<_> {
        let of = |e: &EngineEvent| match &e.kind {
            EventKind::FilePlanned { job } => Some((job.pack.clone(), job.derive.clone())),
            _ => None,
        };
        events.iter().filter_map(of).collect()
    };
    let (want, lines) = (made_from(&events), json_lines(&events));
    let infinite = |job: &dyn std::fmt::Debug| format!("{job:?}").contains("value: inf");
    assert!(want.iter().any(|(pack, _)| infinite(pack)), "guard");
    assert!(want.iter().any(|(_, derive)| infinite(derive)), "guard");
    assert!(lines.contains("\"value\":null"), "guard");
    let got = through(events);
    assert_eq!(made_from(&got), want);
    assert_eq!(json_lines(&got), lines);
}

/// `sdc`'s summary names the `[files]` key of a planned file from its job, and shows its warnings. A packed file whose
/// first source is in another folder has a name its JSON leaves out (Note PY7).
#[test]
fn key_stem_and_warnings_survive_the_round_trip() {
    let (_d, m, loc) = project(|m| {
        steel(m);
        let at = |f: &str| m.join("textures/pbr").join(f);
        gradient(&at("src/rock.png"));
        png(
            &at("maps/stone_roughness.png"),
            16,
            16,
            [128, 128, 128, 255],
        );
    });
    let mut req = request(&m, &loc);
    req.set_edits = vec![SetEdit::Move {
        file: "textures/pbr/maps/stone_roughness.png".into(),
        to: "textures/pbr/src/rock".into(),
    }];
    req.dry_run = true;
    let events = also(req, &spec(&loc, BOTH)).1;
    let read = |events: &[EngineEvent]| -> Vec<_> {
        let of = |job: &ResolvedJob| {
            let key = key_stem(job).map(|s| name_path(job).with_file_name(s));
            (key, job.named.clone(), job.warnings.clone())
        };
        let job = |e: &EngineEvent| match &e.kind {
            EventKind::FilePlanned { job } => Some(of(job)),
            _ => None,
        };
        events.iter().filter_map(job).collect()
    };
    let want = read(&events);
    let keyed = |f: &str| want.iter().any(|(k, _, _)| *k == Some(m.join(f)));
    assert!(keyed("textures/pbr/src/rock_rmaos"), "guard: {want:#?}");
    assert!(keyed("textures/pbr/arm/steel_m"), "guard: {want:#?}");
    assert!(want.iter().any(|(_, _, w)| !w.is_empty()), "guard");
    let mut names = want.iter().filter_map(|(_, named, _)| named.as_ref());
    assert!(names.any(|n| n.key != n.rel), "guard: {want:#?}");
    assert_eq!(read(&through(events)), want);
}

/// `BatchSummary` has equality; an Also summary is compared by its `Debug` text, which has every field.
#[test]
fn totals_lose_no_field() {
    let want = summary(&plain_path);
    let got: BatchTotals = back(&BatchTotals::from(want.clone()));
    assert_eq!(BatchSummary::from(got), want);
    let want = also_summary(&plain_path);
    let got: AlsoTotals = back(&AlsoTotals::from(want.clone()));
    assert_eq!(format!("{:?}", AlsoSummary::from(got)), format!("{want:?}"));
}

fn not_unicode() -> std::ffi::OsString {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[0xD800])
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(vec![0xff])
    }
}

/// A result says such a path with a stand-in for what is no character. A request can't: it would name another folder.
#[test]
fn a_path_that_is_not_unicode_can_be_sent() {
    let odd = |f: &str| {
        let mut name = not_unicode();
        name.push(f);
        PathBuf::from(name)
    };
    let shown = |f: &str| PathBuf::from(odd(f).to_string_lossy().into_owned());
    let plain = |at: &dyn Fn(&str) -> PathBuf| RunTotals::Plain {
        summary: summary(at).into(),
        lines: vec![],
    };
    let failed = |at: &dyn Fn(&str) -> PathBuf| RunTotals::Stopped {
        exit_code: 3,
        message: "internal error".into(),
        unmade: vec![unmade(at)],
        lines: vec![],
        also: Some(also_summary(at).into()),
    };
    type Run<'a> = &'a dyn Fn(&dyn Fn(&str) -> PathBuf) -> RunTotals;
    for run in [&plain as Run, &failed] {
        let got = back(&sent(result(run(&odd), &odd)));
        assert_eq!(got, sent(result(run(&shown), &shown)));
    }

    let request = ToProgram::Request {
        protocol: PROTOCOL,
        command: Command::Export(Box::new(ExportRequest {
            folder: odd("project"),
            out: None,
            dry_run: false,
            accept_questions: false,
            overwrite_foreign: false,
            ev: false,
            files: vec![],
            manual: None,
            save: false,
            flags: Default::default(),
            settings: Default::default(),
        })),
    };
    let mut out = vec![];
    let refused = write_frame(&mut out, &request).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidData);
    assert!(out.is_empty(), "no half line");
}

/// serde_json reads 128 levels. A PGPatcher entry has a few, a NIF's dump up to 24 structs, each in a list and a name.
#[test]
fn a_deep_value_has_room_in_a_result() {
    let deep = (0..120).fold(json!(1), |v, _| json!([v]));
    let mut r = result(RunTotals::None, &plain_path);
    r.entries[0].entry = Some(deep);
    let want = sent(r);
    assert_eq!(back(&want), want);
}

/// The summary's own JSON, without the fields that are for text only. A path that is not valid Unicode is an error there:
/// only a message says it with a stand-in.
#[test]
fn batch_summary_json_is_unchanged() {
    let at = |f: &str| PathBuf::from(f);
    let want = concat!(
        r#"{"converted":1,"copied":2,"up_to_date":3,"checked":4,"checked_failed":5,"kept_older_encode":6,"#,
        r#""kept_lower_target":7,"skipped":8,"skipped_intentional":9,"failed":10,"validation_failed":11,"#,
        r#""cancelled":["a.png","b.png"],"not_written":[{"path":"c.dds","reason":"Link","disk_sha256":null},"#,
        r#"{"path":"d.dds","reason":{"Unreadable":"in use"},"disk_sha256":"ab12","staged_left":"d.tmp"}]}"#
    );
    assert_eq!(serde_json::to_string(&summary(&at)).unwrap(), want);
    for odd in ["c.dds", "d.tmp"] {
        let at = |f: &str| match f == odd {
            true => not_unicode().into(),
            false => PathBuf::from(f),
        };
        assert!(serde_json::to_string(&summary(&at)).is_err(), "{odd}");
    }
}
