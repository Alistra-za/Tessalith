//! `sdc nif` (Note OA): Skyrim meshes from the command line, read, changed and drawn by the hidden `tessalith.exe`.
use crate::hidden::HiddenError;
use crate::nif_args::{request, NifArgs};
use crate::summary::plural;
use crate::{cancel, errors, hidden};
use engine::api::{CancelToken, EngineError};
use engine::command_wire::{Command, CommandResult, FromProgram, MAX_REQUEST};
use engine::nearest::did_you_mean;
use engine::nif_wire::{
    BlockChange, BlockRow, Done, DumpField, ExtraInfo, Finding, InfoRow, Named, NifCommand,
    NifRequest, NifResult, PictureRow, Row, SetState, ShapeInfo, Usage,
};
use engine::reports::REPORT_SCHEMA;
use serde_json::json;
use std::fmt::Write as _;
use std::io::Write;

pub fn run(a: NifArgs) -> Result<i32, EngineError> {
    let cancel = CancelToken::default();
    if let Err(e) = cancel::install(cancel.clone(), cancel::FILES_NOTE) {
        err!(
            "warning: could not install the Ctrl-C handler ({e}); Ctrl-C will end sdc immediately"
        );
    }
    let cwd = std::env::current_dir()
        .map_err(|e| EngineError::Usage(format!("The current folder can't be used: {e}")))?;
    let (request, json) = request(a.cmd, cwd).map_err(EngineError::Usage)?;
    sendable(&request).map_err(EngineError::Usage)?;
    let program = hidden::find().map_err(EngineError::Usage)?;
    let ask = |command, on: &mut dyn FnMut(FromProgram)| hidden::run(program, command, &cancel, on);
    let (out, err) = (std::io::stdout(), std::io::stderr());
    report(request, json, out, err, &cancel, ask)
}

/// Whether the program can read it, or why not.
fn sendable(r: &NifRequest) -> Result<(), String> {
    let line = serde_json::to_vec(r).map_err(|_| {
        "The name of a file or of the current folder is not valid Unicode. Rename it".to_string()
    })?;
    // The rest is for what the message adds around it.
    match line.len() + 200 <= MAX_REQUEST {
        true => Ok(()),
        false => Err("The command is too long. Name a folder instead of its files".into()),
    }
}

const CANCELLED: &str = "The command was cancelled before it began";

/// Asks for `request` with `ask` and prints the answer: what the files hold and became on `out`, the totals on `err`. With
/// `json` each row is a line of `out` and the result the last one; an `Err` has none, and `main` prints its object. Sets
/// `cancel` when nobody reads `out` any more and the command does nothing else.
fn report(
    request: NifRequest,
    json: bool,
    mut out: impl Write,
    mut err: impl Write,
    cancel: &CancelToken,
    ask: impl FnOnce(Command, &mut dyn FnMut(FromProgram)) -> Result<CommandResult, HiddenError>,
) -> Result<i32, EngineError> {
    let reads = matches!(
        request.command,
        NifCommand::Info(_)
            | NifCommand::Check { .. }
            | NifCommand::Diff { .. }
            | NifCommand::Dump { .. }
    );
    let mut unfound = Unfound::default();
    // A reader that is gone is no failure of the command.
    let got = ask(Command::Nif(Box::new(request)), &mut |said| {
        let FromProgram::Nif(mut row) = said else {
            return;
        };
        let told = match json {
            true => match serde_json::to_string(&row) {
                Ok(line) => writeln!(out, "{line}"),
                Err(e) => writeln!(err, "a line can't be written as JSON: {e}"),
            },
            false => {
                unfound.take(&mut row);
                lines(&row)
                    .iter()
                    .try_for_each(|l| writeln!(out, "{}", plain(l)))
            }
        };
        if told.is_err() && reads {
            cancel.cancel();
        }
    });
    if let Some(line) = unfound.line() {
        let _ = writeln!(out, "{}", plain(&line));
    }
    let r = match got {
        Ok(CommandResult::Nif(r)) => *r,
        Ok(other) => {
            let why = other.message().unwrap_or("it ran another command");
            return Err(EngineError::Fatal(format!(
                "tessalith.exe gave no result: {why}"
            )));
        }
        Err(HiddenError::Cancelled) => {
            let _ = writeln!(err, "sdc: {CANCELLED}");
            if json {
                let _ = writeln!(out, "{}", errors::object(1, CANCELLED));
            }
            return Ok(1);
        }
        Err(HiddenError::Unusable(why)) => return Err(EngineError::Usage(why)),
        Err(e) => return Err(EngineError::Fatal(e.to_string())),
    };
    let done = match r {
        NifResult {
            done: Some(done), ..
        } => done,
        NifResult {
            error, exit_code, ..
        } => {
            let why = said(&error.unwrap_or_default());
            return Err(match exit_code {
                2 => EngineError::Usage(why),
                _ => EngineError::Fatal(why),
            });
        }
    };
    let _ = writeln!(err, "{}", totals(&done));
    if json {
        let Done {
            exit_code,
            files,
            failed,
            kept,
            cancelled,
        } = done;
        let last = json!({
            "schema": REPORT_SCHEMA, "kind": "result", "exit_code": exit_code, "files": files, "failed": failed,
            "kept": kept, "cancelled": cancelled,
        });
        let _ = writeln!(out, "{last}");
    }
    Ok(done.exit_code)
}

/// As text, the meshes whose bones weren't checked for want of a file get one line at the end: without `--mo2` that is
/// nearly every animated mesh of a mod.
#[derive(Default)]
struct Unfound {
    rows: usize,
    meshes: usize,
    /// The path and the note of the first.
    first: (String, String),
}

impl Unfound {
    /// Takes the note out of `row`.
    fn take(&mut self, row: &mut Row) {
        self.rows += 1;
        if let Row::Check {
            path,
            notes,
            unfound: true,
            ..
        } = row
        {
            let note = std::mem::take(notes).concat();
            self.meshes += 1;
            if self.meshes == 1 {
                self.first = (path.clone(), note);
            }
        }
    }

    fn line(&self) -> Option<String> {
        let (path, note) = &self.first;
        match self.meshes {
            0 => None,
            // Its own row is the last one printed: the note stands below it as ever.
            1 if self.rows == 1 => Some(format!("  note: {note}")),
            // One mesh keeps its note, here with its name.
            1 => Some(format!("{path}: {note}")),
            n => {
                let why = note.split_once(": ").map_or("", |n| n.1);
                Some(format!(
                    "the bones of {n} meshes weren't checked; the first: {why}"
                ))
            }
        }
    }
}

fn said(e: &Usage) -> String {
    let hint = did_you_mean(&e.word, e.known.iter().map(String::as_str));
    // The text can list the names itself.
    plain(&format!("{}{hint}", e.text))
}

/// `line` with what a console would act on replaced: a name in a mesh can hold anything.
fn plain(line: &str) -> String {
    let safe = |c: char| if c.is_control() { '\u{FFFD}' } else { c };
    line.chars().map(safe).collect()
}

fn totals(d: &Done) -> String {
    let mut t = plural(d.files, "file");
    if d.failed > 0 {
        let _ = write!(t, ", {} failed", d.failed);
    }
    if d.kept > 0 {
        let _ = write!(t, ", {} kept as it was", d.kept);
    }
    if d.cancelled {
        t += ", cancelled";
    }
    t
}

fn name(n: Option<&str>) -> String {
    n.map_or("without a name".into(), |n| format!("\"{n}\""))
}

/// What became of a file, with where it is or why it isn't.
fn state(path: &str, out: &str, s: &SetState) -> String {
    match s {
        SetState::Written => format!("written: {out}"),
        SetState::WouldWrite => format!("would write: {out}"),
        SetState::Unchanged => format!("unchanged, so not written: {path}"),
        SetState::Kept(why) => format!("kept: {out}: {why}"),
        SetState::Refused(why) => format!("refused: {path}: {why}"),
    }
}

/// A row as text. What belongs to a file is indented below it.
fn lines(row: &Row) -> Vec<String> {
    let mut t = vec![];
    match row {
        Row::Info(i) => info(&mut t, i),
        Row::Check {
            path,
            findings,
            notes,
            ..
        } => {
            let word = match findings.is_empty() {
                true => "nothing found",
                false => "",
            };
            t.push(format!("{path}: {word}").trim_end().to_string());
            after(&mut t, notes, findings);
        }
        Row::Diff {
            old,
            new,
            blocks,
            strings_added,
            strings_removed,
            notes,
        } => {
            let same = blocks.is_empty()
                && strings_added.is_empty()
                && strings_removed.is_empty()
                && notes.is_empty();
            let word = if same { ": no difference" } else { "" };
            t.push(format!("{old} -> {new}{word}"));
            t.extend(blocks.iter().flat_map(block));
            for (word, all) in [("added", strings_added), ("removed", strings_removed)] {
                t.extend(all.iter().map(|s| format!("  text {word}: \"{s}\"")));
            }
            t.extend(notes.iter().map(|n| format!("  {n}")));
        }
        Row::Set {
            path,
            out,
            state: s,
            changes,
            skipped,
            notes,
            findings,
        } => {
            t.push(state(path, out, s));
            if !matches!(s, SetState::Kept(_)) {
                t.extend(changes.iter().flat_map(block));
            }
            t.extend(skipped.iter().map(|s| format!("  left out: {s}")));
            after(&mut t, notes, findings);
        }
        Row::Block {
            block,
            kind,
            raw,
            fields,
            ..
        } => {
            t.push(format!("#{block} {kind}"));
            t.extend(raw.iter().map(|why| format!("  can't be read: {why}")));
            fields.iter().for_each(|f| field(&mut t, f, 1));
        }
        Row::Blocks {
            path,
            out,
            state: s,
            removed,
            added,
            notes,
            findings,
        } => {
            t.push(state(path, out, s));
            let done = [("removed", removed), ("added", added)].into_iter();
            for (word, all) in done.filter(|_| !matches!(s, SetState::Kept(_))) {
                t.extend(all.iter().map(|(n, kind)| format!("  {word} #{n} {kind}")));
            }
            after(&mut t, notes, findings);
        }
        Row::Export {
            path,
            out,
            state: s,
            shapes,
            skipped,
            notes,
        } => {
            t.push(state(path, out, s));
            t.extend(shapes.iter().map(|s| {
                let (v, f) = (s.vertices, s.triangles);
                format!("  {}: #{}, {v} vertices, {f} triangles", s.name, s.block)
            }));
            t.extend(skipped.iter().map(|s| format!("  left out: {s}")));
            after(&mut t, notes, &[]);
        }
        Row::Clips {
            path,
            out,
            state: s,
            clips,
            notes,
        } => {
            t.push(match s {
                SetState::Unchanged => format!("no clips: {path}"),
                s => state(path, out, s),
            });
            t.extend(clips.iter().map(|c| {
                let other = match c.other_tracks {
                    0 => String::new(),
                    n => format!(", {n} for something else than nodes, not in the text"),
                };
                format!("  {}: {}{other}", c.name, plural(c.tracks, "track"))
            }));
            t.extend(notes.iter().map(|n| format!("  note: {n}")));
        }
        Row::Convert {
            path,
            out,
            state: s,
            head_part,
            notes,
            findings,
        } => {
            t.push(match s {
                // An archive that stood in a folder.
                SetState::Unchanged if out.is_empty() => format!("not opened: {path}"),
                SetState::Unchanged => format!("for Skyrim SE already, so not written: {path}"),
                s => state(path, out, s),
            });
            t.extend(head_part.map(|h| {
                let what = if h { "head parts" } else { "plain meshes" };
                format!("  its skinned shapes are {what}")
            }));
            after(&mut t, notes, findings);
        }
        Row::Picture(p) => picture(&mut t, p),
        Row::Failed { path, why } => t.push(format!("failed: {path}: {why}")),
    }
    t
}

fn after(t: &mut Vec<String>, notes: &[String], findings: &[Finding]) {
    t.extend(notes.iter().map(|n| format!("  note: {n}")));
    t.extend(findings.iter().flat_map(finding));
}

fn finding(f: &Finding) -> Vec<String> {
    let word = if f.error { "error" } else { "warning" };
    let place = match (&f.shape, f.block) {
        (Some(s), Some(b)) => format!(" \"{s}\" #{b}"),
        (Some(s), None) => format!(" \"{s}\""),
        (None, Some(b)) => format!(" #{b}"),
        (None, None) => String::new(),
    };
    let mut t = vec![format!("  {word}{place}: {}", f.text)];
    t.extend(f.fix.iter().map(|fix| format!("    fix: {fix}")));
    t
}

fn block(b: &BlockRow) -> Vec<String> {
    let head = format!("  #{} {}", b.block, b.kind);
    let value = |v: &Option<String>| v.clone().unwrap_or("nothing".into());
    match &b.change {
        BlockChange::Added => vec![format!("{head}: added")],
        BlockChange::Removed => vec![format!("{head}: removed")],
        BlockChange::Kind { was } => vec![format!("{head}: was a {was}")],
        BlockChange::Bytes { was, now } if was == now => {
            vec![format!("{head}: other content, {now} bytes as before")]
        }
        BlockChange::Bytes { was, now } => {
            vec![format!("{head}: other content, {was} bytes and now {now}")]
        }
        BlockChange::Geometry {
            vertices: [v, now_v],
            triangles: [t, now_t],
            arrays,
        } => {
            let head = format!(
                "{head}: geometry differs, {v} -> {now_v} vertices, {t} -> {now_t} triangles"
            );
            let row = |a: &engine::nif_wire::ArrayRow| {
                let by = a.largest.map(|d| format!(", by {d} at most"));
                format!(
                    "    {}: {} values{}",
                    a.name,
                    a.values,
                    by.unwrap_or_default()
                )
            };
            std::iter::once(head)
                .chain(arrays.iter().map(row))
                .collect()
        }
        BlockChange::Fields(all) => {
            let row = |f: &engine::nif_wire::FieldRow| {
                format!("    {}: {} -> {}", f.name, value(&f.was), value(&f.now))
            };
            std::iter::once(head).chain(all.iter().map(row)).collect()
        }
    }
}

fn field(t: &mut Vec<String>, f: &DumpField, deep: usize) {
    let mut line = "  ".repeat(deep);
    line += match f.name.is_empty() {
        true => "-",
        false => &f.name,
    };
    if let Some(n) = f.len {
        let _ = write!(line, " [{n}]");
    }
    if let Some(v) = &f.value {
        let _ = write!(line, ": {v}");
    }
    t.push(line);
    f.fields.iter().for_each(|f| field(t, f, deep + 1));
    match f.len {
        Some(n) if (f.fields.len() as u64) < u64::from(n) && !f.fields.is_empty() => {
            let more = n as usize - f.fields.len();
            t.push(format!(
                "{}... {more} more (--full shows them)",
                "  ".repeat(deep + 1)
            ));
        }
        _ => {}
    }
}

fn values(t: &mut Vec<String>, all: &[Named]) {
    t.extend(all.iter().map(|f| format!("    {}={}", f.name, f.value)));
}

fn extra(e: &ExtraInfo) -> String {
    let value = e.value.as_ref().map(|v| format!(": {v}"));
    let value = value.unwrap_or_default();
    format!("#{} {} \"{}\"{value}", e.block, e.kind, e.name)
}

fn info(t: &mut Vec<String>, i: &InfoRow) {
    let le = if i.le { ", for Skyrim LE" } else { "" };
    let root = match i.root.as_str() {
        "" => "no root",
        root => root,
    };
    t.push(format!("{}: {root}, {} blocks{le}", i.path, i.blocks));
    i.shapes.iter().for_each(|s| shape(t, s));
    for n in &i.nodes {
        let under = n.parent.map(|p| format!(", under #{p}"));
        let collision = n.collision.as_ref().map(|c| format!(", collision ({c})"));
        t.push(format!(
            "  #{} {} {}{}{}",
            n.block,
            n.kind,
            name(n.name.as_deref()),
            under.unwrap_or_default(),
            collision.unwrap_or_default()
        ));
        values(t, &n.fields);
    }
    let collision: Vec<String> = i.collision.iter().map(|b| format!("#{b}")).collect();
    match collision.is_empty() {
        true if i.nodes.is_empty() => {}
        true => t.push("  no collision".into()),
        false => t.push(format!("  collision on: {}", collision.join(", "))),
    }
    t.extend(i.extra.iter().map(|e| format!("  {}", extra(e))));
    if !i.clips.is_empty() {
        t.push(format!("  clips: {}", i.clips.join(", ")));
    }
    t.extend(i.problems.iter().map(|p| format!("  can't be read: {p}")));
}

fn shape(t: &mut Vec<String>, s: &ShapeInfo) {
    let count = |n: Option<u32>, what: &str| n.map(|n| format!(", {n} {what}")).unwrap_or_default();
    t.push(format!(
        "  #{} {} {}{}{}{}{}",
        s.block,
        s.kind,
        name(s.name.as_deref()),
        count(s.vertices, "vertices"),
        count(s.triangles, "triangles"),
        if s.skinned { ", skinned" } else { "" },
        s.index3d
            .map(|n| format!(", 3D index {n}"))
            .unwrap_or_default(),
    ));
    t.extend(s.shader.iter().map(|k| format!("    {k}")));
    values(t, &s.fields);
    t.extend(s.extra.iter().map(|e| format!("    {}", extra(e))));
    t.extend(s.controllers.iter().map(|c| format!("    animated: {c}")));
}

fn picture(t: &mut Vec<String>, p: &PictureRow) {
    t.push(state(&p.paths.join(" + "), &p.out, &p.state));
    t.extend(p.problems.iter().map(|w| format!("  not as in game: {w}")));
    let missing = p.missing_textures.iter();
    t.extend(missing.map(|m| format!("  missing texture: {m}")));
    t.extend(p.notes.iter().map(|n| format!("  note: {n}")));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Cli, Command as Verb};
    use crate::hidden::tests::{good, tell};
    use clap::Parser;
    use engine::nif_wire::{ClipRow, ExportShape, FieldRow, NodeInfo};
    use serde_json::Value;

    fn asked(rest: &[&str]) -> Result<(NifRequest, bool), String> {
        let all = ["sdc", "nif"].iter().chain(rest);
        match Cli::try_parse_from(all).map_err(|e| e.to_string())?.cmd {
            Verb::Nif(a) => request(a.cmd, "here".into()),
            _ => unreachable!(),
        }
    }

    #[test]
    fn shape_takes_one_target() {
        let words = [
            "shape", "m.nif", "--from", "a.npz", "--like", "A", "--under", "B", "--name", "n",
            "-o", "out",
        ];
        let want = NifCommand::Shape {
            file: "m.nif".into(),
            shape: engine::nif_wire::ShapeRequest {
                from: "a.npz".into(),
                name: Some("n".into()),
                replace: None,
                like: Some("A".into()),
                under: "B".into(),
            },
        };
        assert_eq!(asked(&words).unwrap().0.command, want);
        let head = ["shape", "m.nif", "--from", "a.npz", "-o", "out"];
        let bad: [&[&str]; 3] = [
            &[],
            &["--replace", "A", "--like", "B"],
            &["--replace", "A", "--under", "B"],
        ];
        for more in bad {
            let words: Vec<&str> = head.iter().chain(more).copied().collect();
            assert!(asked(&words).is_err(), "{more:?}");
        }
    }

    fn done(exit_code: i32) -> Done {
        Done {
            exit_code,
            files: 2,
            failed: 0,
            kept: 0,
            cancelled: false,
        }
    }

    fn failed() -> Row {
        Row::Failed {
            path: "a.nif".into(),
            why: "no\u{1b}[2Jgood".into(),
        }
    }

    /// `report` with the program's `rows` and `result`: what it ends with, stdout and stderr.
    fn told(
        json: bool,
        rows: Vec<Row>,
        result: NifResult,
    ) -> (Result<i32, EngineError>, String, String) {
        let code = result.exit_code;
        let mut says: Vec<_> = rows
            .into_iter()
            .map(|r| FromProgram::Nif(Box::new(r)))
            .collect();
        says.push(FromProgram::Result(Box::new(CommandResult::Nif(Box::new(
            result,
        )))));
        let (mut out, mut err) = (vec![], vec![]);
        let request = asked(&["info", "a.nif"]).unwrap().0;
        let go = CancelToken::default();
        let got = report(request, json, &mut out, &mut err, &go, |_, on| {
            tell(good(says, code), || {}, on)
        });
        let text = |b| String::from_utf8(b).unwrap();
        (got, text(out), text(err))
    }

    fn ran(d: Done) -> NifResult {
        NifResult {
            exit_code: d.exit_code,
            done: Some(d),
            error: None,
        }
    }

    #[test]
    fn meshes_whose_bones_were_not_checked_get_one_line() {
        let row = |path: &str, why: &str| Row::Check {
            path: path.into(),
            findings: vec![],
            notes: vec![format!("the bones weren't checked: {why}")],
            unfound: true,
        };
        let two = || vec![row("a.nif", "x isn't found"), row("b.nif", "y isn't found")];
        let (_, out, _) = told(false, two(), ran(done(0)));
        assert_eq!(
            out,
            "a.nif: nothing found\nb.nif: nothing found\nthe bones of 2 meshes weren't checked; the first: x isn't \
             found\n"
        );
        // One mesh alone keeps its note.
        let (_, out, _) = told(false, vec![row("a.nif", "x isn't found")], ran(done(0)));
        assert_eq!(
            out,
            "a.nif: nothing found\n  note: the bones weren't checked: x isn't found\n"
        );
        // And so does one among many, with its name.
        let among = vec![failed(), row("b.nif", "y isn't found")];
        let (_, out, _) = told(false, among, ran(done(1)));
        assert!(
            out.ends_with("b.nif: the bones weren't checked: y isn't found\n"),
            "{out}"
        );
        let (_, out, _) = told(true, two(), ran(done(0)));
        assert!(
            out.contains("x isn't found") && out.contains("y isn't found"),
            "{out}"
        );
    }

    #[test]
    fn rows_go_to_stdout_and_the_totals_to_stderr() {
        let d = Done {
            failed: 1,
            kept: 1,
            cancelled: true,
            ..done(1)
        };
        let (code, out, err) = told(false, vec![failed()], ran(d));
        assert_eq!(code.unwrap(), 1);
        assert_eq!(out, "failed: a.nif: no\u{fffd}[2Jgood\n");
        let kept = "1 kept as it was";
        assert_eq!(err, format!("2 files, 1 failed, {kept}, cancelled\n"));
        let (_, _, err) = told(false, vec![], ran(done(0)));
        assert_eq!(err, "2 files\n");
    }

    #[test]
    fn json_has_a_line_for_each_row_and_the_result_last() {
        let (code, out, _) = told(true, vec![failed(), failed()], ran(done(4)));
        assert_eq!(code.unwrap(), 4);
        let lines: Vec<Value> = out
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let row = json!({"row": "failed", "path": "a.nif", "why": "no\u{1b}[2Jgood"});
        let last = json!({
            "schema": 1, "kind": "result", "exit_code": 4, "files": 2, "failed": 0, "kept": 0, "cancelled": false,
        });
        assert_eq!(lines, [row.clone(), row, last]);
    }

    /// `main` prints an `Err`, with `--json` as the one object. Catches one that is printed here too.
    #[test]
    fn a_command_that_did_not_start_says_why() {
        let no = |exit_code, word: &str| NifResult {
            exit_code,
            done: None,
            error: Some(Usage {
                text: "sset\u{7}: no field".into(),
                word: word.into(),
                known: vec!["set".into()],
            }),
        };
        for json in [false, true] {
            let (got, out, err) = told(json, vec![], no(2, "sset"));
            assert_eq!((out, err), (String::new(), String::new()));
            let Err(EngineError::Usage(why)) = got else {
                panic!("{got:?}");
            };
            assert_eq!(why, "sset\u{fffd}: no field; did you mean 'set'?");
        }
        let (got, ..) = told(false, vec![], no(3, ""));
        assert!(matches!(got, Err(EngineError::Fatal(why)) if why == "sset\u{fffd}: no field"));
    }

    #[test]
    fn a_program_that_did_not_run_it_is_no_success() {
        let run = |json, end: fn() -> Result<CommandResult, HiddenError>| {
            let (mut out, mut err) = (vec![], vec![]);
            let request = asked(&["info", "a.nif"]).unwrap().0;
            let go = CancelToken::default();
            let got = report(request, json, &mut out, &mut err, &go, |_, _| end());
            let text = |b| String::from_utf8(b).unwrap();
            (got, text(out), text(err))
        };
        let (got, out, err) = run(true, || Err(HiddenError::Cancelled));
        assert_eq!((got.unwrap(), err), (1, format!("sdc: {CANCELLED}\n")));
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            (&v["exit_code"], &v["message"]),
            (&json!(1), &json!(CANCELLED))
        );
        assert_eq!(run(false, || Err(HiddenError::Cancelled)).1, "");
        let (got, ..) = run(false, || Err(HiddenError::Unusable("no exe".into())));
        assert!(matches!(got, Err(EngineError::Usage(why)) if why == "no exe"));
        let (got, ..) = run(false, || Err(HiddenError::Broken("fell over".into())));
        assert!(matches!(got, Err(EngineError::Fatal(why)) if why == "tessalith.exe fell over"));
        let (got, ..) = run(false, || Ok(CommandResult::NoCommand("too new".into())));
        let says = "tessalith.exe gave no result: too new";
        assert!(matches!(got, Err(EngineError::Fatal(why)) if why == says));
    }

    fn named(name: &str, value: &str) -> Named {
        Named {
            name: name.into(),
            value: value.into(),
        }
    }

    fn extra_of(value: Option<&str>) -> ExtraInfo {
        ExtraInfo {
            block: 6,
            kind: "NiStringExtraData".into(),
            name: "Prn".into(),
            value: value.map(Into::into),
        }
    }

    fn finding_of(error: bool, block: Option<u32>, shape: Option<&str>) -> Finding {
        Finding {
            error,
            block,
            shape: shape.map(Into::into),
            text: "is bad".into(),
            fix: error.then(|| "slot1=".into()),
        }
    }

    fn changed() -> Vec<BlockRow> {
        let row = |change| BlockRow {
            block: 3,
            kind: "NiNode".into(),
            change,
        };
        let field = |was: Option<&str>, now: Option<&str>| FieldRow {
            name: "scale".into(),
            was: was.map(Into::into),
            now: now.map(Into::into),
        };
        vec![
            row(BlockChange::Added),
            row(BlockChange::Removed),
            row(BlockChange::Kind {
                was: "NiSwitchNode".into(),
            }),
            row(BlockChange::Bytes { was: 4, now: 8 }),
            row(BlockChange::Bytes { was: 8, now: 8 }),
            row(BlockChange::Fields(vec![
                field(Some("1"), Some("2")),
                field(None, Some("2")),
                field(Some("1"), None),
            ])),
        ]
    }

    const CHANGED: &str = "
  #3 NiNode: added
  #3 NiNode: removed
  #3 NiNode: was a NiSwitchNode
  #3 NiNode: other content, 4 bytes and now 8
  #3 NiNode: other content, 8 bytes as before
  #3 NiNode
    scale: 1 -> 2
    scale: nothing -> 2
    scale: 1 -> nothing";

    #[track_caller]
    fn shows(row: Row, want: &str) {
        assert_eq!(lines(&row).join("\n"), want);
    }

    #[test]
    fn what_a_mesh_holds() {
        let shape = ShapeInfo {
            block: 5,
            index3d: Some(0),
            name: Some("Door".into()),
            kind: "BSTriShape".into(),
            skinned: true,
            vertices: Some(4),
            triangles: Some(2),
            shader: Some("BSLightingShaderProperty".into()),
            fields: vec![named("slot1", "a.dds")],
            extra: vec![extra_of(None)],
            controllers: vec!["alpha".into()],
        };
        let bare = ShapeInfo {
            index3d: None,
            name: None,
            skinned: false,
            vertices: None,
            triangles: None,
            shader: None,
            fields: vec![],
            extra: vec![],
            controllers: vec![],
            ..shape.clone()
        };
        let row = InfoRow {
            path: "a.nif".into(),
            le: true,
            root: "NiNode".into(),
            blocks: 9,
            shapes: vec![shape, bare],
            nodes: vec![NodeInfo {
                block: 0,
                name: Some("Root".into()),
                kind: "NiNode".into(),
                parent: Some(3),
                collision: Some("bhkCollisionObject".into()),
                fields: vec![named("scale", "1")],
            }],
            collision: vec![0],
            extra: vec![extra_of(Some("WeaponBack"))],
            clips: vec!["Open".into(), "Close".into()],
            problems: vec!["block 7".into()],
        };
        let want = r#"a.nif: NiNode, 9 blocks, for Skyrim LE
  #5 BSTriShape "Door", 4 vertices, 2 triangles, skinned, 3D index 0
    BSLightingShaderProperty
    slot1=a.dds
    #6 NiStringExtraData "Prn"
    animated: alpha
  #5 BSTriShape without a name
  #0 NiNode "Root", under #3, collision (bhkCollisionObject)
    scale=1
  collision on: #0
  #6 NiStringExtraData "Prn": WeaponBack
  clips: Open, Close
  can't be read: block 7"#;
        shows(Row::Info(Box::new(row.clone())), want);
        let empty = InfoRow {
            le: false,
            root: String::new(),
            blocks: 0,
            shapes: vec![],
            nodes: vec![],
            collision: vec![],
            extra: vec![],
            clips: vec![],
            problems: vec![],
            ..row
        };
        shows(Row::Info(Box::new(empty)), "a.nif: no root, 0 blocks");
    }

    #[test]
    fn what_is_wrong_with_a_mesh() {
        let check = |findings| Row::Check {
            path: "a.nif".into(),
            findings,
            notes: vec![],
            unfound: false,
        };
        shows(check(vec![]), "a.nif: nothing found");
        let noted = Row::Check {
            path: "a.nif".into(),
            findings: vec![],
            notes: vec!["why".into()],
            unfound: false,
        };
        shows(noted, "a.nif: nothing found\n  note: why");
        let all = vec![
            finding_of(true, Some(4), Some("Door")),
            finding_of(false, Some(4), None),
            finding_of(false, None, Some("Door")),
            finding_of(false, None, None),
        ];
        let want = r#"a.nif:
  error "Door" #4: is bad
    fix: slot1=
  warning #4: is bad
  warning "Door": is bad
  warning: is bad"#;
        shows(check(all), want);
    }

    #[test]
    fn how_two_meshes_differ() {
        let diff = |blocks, added: &[&str], removed: &[&str]| {
            let texts = |all: &[&str]| all.iter().map(|s| s.to_string()).collect();
            Row::Diff {
                old: "a.nif".into(),
                new: "b.nif".into(),
                blocks,
                strings_added: texts(added),
                strings_removed: texts(removed),
                notes: vec![],
            }
        };
        shows(diff(vec![], &[], &[]), "a.nif -> b.nif: no difference");
        let want = "a.nif -> b.nif\n  text added: \"x\"\n  text removed: \"y\"";
        shows(diff(vec![], &["x"], &["y"]), want);
        shows(
            diff(changed(), &[], &[]),
            &format!("a.nif -> b.nif{CHANGED}"),
        );
    }

    #[test]
    fn a_block_shows_its_fields() {
        let field = |name: &str, value: Option<&str>, len, fields| DumpField {
            name: name.into(),
            kind: "uint".into(),
            at: 0,
            value: value.map(Into::into),
            len,
            fields,
        };
        let block = |raw: Option<&str>, fields| Row::Block {
            path: "a.nif".into(),
            block: 2,
            kind: "NiNode".into(),
            raw: raw.map(Into::into),
            fields,
        };
        shows(
            block(Some("too short"), vec![]),
            "#2 NiNode\n  can't be read: too short",
        );
        let one = || field("", Some("7"), None, vec![]);
        let fields = vec![
            field("Name", Some("Root"), None, vec![]),
            field("Children", None, Some(3), vec![one(), one()]),
            field("Effects", None, Some(1), vec![one()]),
            field("Data", None, Some(9), vec![]),
        ];
        let want = "#2 NiNode
  Name: Root
  Children [3]
    -: 7
    -: 7
    ... 1 more (--full shows them)
  Effects [1]
    -: 7
  Data [9]";
        shows(block(None, fields), want);
    }

    /// Each state, on the row of `set`.
    #[test]
    fn what_became_of_a_file() {
        let set = |state, changes| Row::Set {
            path: "in.nif".into(),
            out: "out.nif".into(),
            state,
            changes,
            skipped: vec![],
            notes: vec![],
            findings: vec![],
        };
        for (state, want) in [
            (SetState::Written, "written: out.nif"),
            (SetState::WouldWrite, "would write: out.nif"),
            (SetState::Unchanged, "unchanged, so not written: in.nif"),
            (
                SetState::Kept("it is there".into()),
                "kept: out.nif: it is there",
            ),
            (SetState::Refused("no".into()), "refused: in.nif: no"),
        ] {
            shows(set(state, vec![]), want);
        }
        shows(
            set(SetState::Written, changed()),
            &format!("written: out.nif{CHANGED}"),
        );
        // What would have changed is no news of a file that stays.
        shows(
            set(SetState::Kept("it is there".into()), changed()),
            "kept: out.nif: it is there",
        );
        let row = Row::Set {
            path: "in.nif".into(),
            out: "out.nif".into(),
            state: SetState::Written,
            changes: vec![],
            skipped: vec!["Glass".into()],
            notes: vec!["look".into()],
            findings: vec![finding_of(true, None, None)],
        };
        let after = "\n  note: look\n  error: is bad\n    fix: slot1=";
        shows(row, &format!("written: out.nif\n  left out: Glass{after}"));
        let row = Row::Blocks {
            path: "in.nif".into(),
            out: "out.nif".into(),
            state: SetState::Written,
            removed: vec![(1, "NiNode".into())],
            added: vec![(2, "BSTriShape".into())],
            notes: vec!["look".into()],
            findings: vec![finding_of(true, None, None)],
        };
        let want = "written: out.nif\n  removed #1 NiNode\n  added #2 BSTriShape";
        shows(row, &format!("{want}{after}"));
        for (head_part, want) in [
            (Some(true), "\n  its skinned shapes are head parts"),
            (Some(false), "\n  its skinned shapes are plain meshes"),
            (None, ""),
        ] {
            let row = Row::Convert {
                path: "in.nif".into(),
                out: "out.nif".into(),
                state: SetState::Written,
                head_part,
                notes: vec!["look".into()],
                findings: vec![finding_of(true, None, None)],
            };
            shows(row, &format!("written: out.nif{want}{after}"));
        }
        let row = Row::Convert {
            path: "in.nif".into(),
            out: "out.nif".into(),
            state: SetState::Unchanged,
            head_part: None,
            notes: vec![],
            findings: vec![],
        };
        shows(row, "for Skyrim SE already, so not written: in.nif");
        // An archive in a folder: nobody has looked into it.
        let row = Row::Convert {
            path: "Old.bsa".into(),
            out: String::new(),
            state: SetState::Unchanged,
            head_part: None,
            notes: vec!["an archive".into()],
            findings: vec![],
        };
        shows(row, "not opened: Old.bsa\n  note: an archive");
        let row = Row::Blocks {
            path: "in.nif".into(),
            out: "out.nif".into(),
            state: SetState::Kept("it is there".into()),
            removed: vec![(1, "NiNode".into())],
            added: vec![(2, "BSTriShape".into())],
            notes: vec![],
            findings: vec![],
        };
        shows(row, "kept: out.nif: it is there");
    }

    #[test]
    fn arrays_clips_and_pictures() {
        let row = Row::Export {
            path: "in.nif".into(),
            out: "out.npz".into(),
            state: SetState::Written,
            shapes: vec![ExportShape {
                name: "Door".into(),
                block: 5,
                vertices: 4,
                triangles: 2,
            }],
            skipped: vec!["Smoke".into()],
            notes: vec![],
        };
        let want = "written: out.npz\n  Door: #5, 4 vertices, 2 triangles\n  left out: Smoke";
        shows(row, want);
        let clip = |tracks, other_tracks| ClipRow {
            name: "Open".into(),
            tracks,
            other_tracks,
        };
        let clips = |state, clips| Row::Clips {
            path: "in.nif".into(),
            out: "out.json".into(),
            state,
            clips,
            notes: vec![],
        };
        let want = "written: out.json
  Open: 1 track
  Open: 2 tracks, 3 for something else than nodes, not in the text";
        shows(clips(SetState::Written, vec![clip(1, 0), clip(2, 3)]), want);
        let mut noted = clips(SetState::Written, vec![]);
        if let Row::Clips { notes, .. } = &mut noted {
            notes.push("keys".into());
        }
        shows(noted, "written: out.json\n  note: keys");
        shows(clips(SetState::Unchanged, vec![]), "no clips: in.nif");
        let row = PictureRow {
            paths: vec!["body.nif".into(), "armour.nif".into()],
            view: "front".into(),
            camera: None,
            at: None,
            out: "a_front.png".into(),
            state: SetState::Refused("no texture".into()),
            light: "studio".into(),
            adapter: None,
            missing_textures: vec!["a.dds".into()],
            problems: vec!["no fur".into()],
            notes: vec!["look".into()],
        };
        let want = "refused: body.nif + armour.nif: no texture
  not as in game: no fur
  missing texture: a.dds
  note: look";
        shows(Row::Picture(Box::new(row)), want);
    }

    /// Every option that one command has and another could get by mistake.
    #[test]
    fn each_argument_reaches_its_field() {
        let to = |o: &str, dry_run, overwrite, allow_errors| engine::nif_wire::WriteTo {
            out: o.into(),
            dry_run,
            overwrite,
            allow_errors,
        };
        let (r, json) = asked(&[
            "remove",
            "a.nif",
            "--block",
            "3",
            "-o",
            "out",
            "--dry-run",
            "--data",
            "one",
            "--data",
            "two",
            "--mo2",
            "m",
            "--profile",
            "p",
            "--json",
        ])
        .unwrap();
        assert!(json);
        assert_eq!(r.cwd, std::path::Path::new("here"));
        assert_eq!(r.to, to("out", true, false, false));
        let l = r.lookup;
        assert_eq!(l.data, ["one", "two"].map(std::path::PathBuf::from));
        assert_eq!((l.mo2, l.profile), (Some("m".into()), Some("p".into())));
        let block = NifCommand::Remove {
            file: "a.nif".into(),
            block: 3,
        };
        assert_eq!(r.command, block);
        for (args, want) in [
            (
                &["convert", "a", "-o", "x", "--overwrite"][..],
                to("x", false, true, false),
            ),
            (
                &["convert", "a", "-o", "x", "--allow-errors"],
                to("x", false, false, true),
            ),
            (
                &["export", "a", "-o", "x", "--overwrite"],
                to("x", false, true, false),
            ),
            (
                &["export", "a", "-o", "x", "--dry-run"],
                to("x", true, false, false),
            ),
            (&["info", "a"], to("", false, false, false)),
        ] {
            let (r, json) = asked(args).unwrap();
            assert_eq!((r.to, json), (want, false), "{args:?}");
        }
    }

    #[test]
    fn a_command_with_its_own_arguments() {
        let command = |args: &[&str]| asked(args).unwrap().0.command;
        let value = |args: &[&str]| serde_json::to_value(command(args)).unwrap();
        let files = json!({"paths": ["a", "b"], "recursive": true});
        for name in ["info", "check"] {
            assert_eq!(
                value(&[name, "a", "b", "--recursive"]),
                json!({name: files})
            );
        }
        for name in ["clips", "export"] {
            let got = value(&[name, "a", "b", "--recursive", "-o", "x"]);
            assert_eq!(got, json!({name: files}));
        }
        assert_eq!(
            value(&["diff", "a", "b"]),
            json!({"diff": {"old": "a", "new": "b"}})
        );
        let full = json!({"dump": {"file": "a", "block": 4, "full": true}});
        assert_eq!(value(&["dump", "a", "--block", "4", "--full"]), full);
        for (flag, want) in [
            (None, json!(null)),
            (Some("--head-part"), json!(true)),
            (Some("--no-head-part"), json!(false)),
        ] {
            let args = ["convert", "a", "-o", "x"].into_iter().chain(flag);
            let got = value(&args.collect::<Vec<_>>());
            assert_eq!(got["convert"]["head_part"], want, "{flag:?}");
        }
        let got = value(&["copy", "a", "b", "--block", "4", "--under", "N", "-o", "x"]);
        let want = json!({"copy": {"from": "a", "into": "b", "block": 4, "under": "N"}});
        assert_eq!(got, want);
        let got = value(&["new", "a.nif", "--name", "N", "-o", "x"]);
        let want = json!({"new": {"file": "a.nif", "kind": "BSFadeNode", "name": "N"}});
        assert_eq!(got, want);
        let got = value(&[
            "node",
            "a",
            "--name",
            "N",
            "--under",
            "U",
            "--at",
            "-1,2,0.5",
            "--holds",
            "p",
            "--holds",
            "q",
            "--kind",
            "NiSwitchNode",
            "-o",
            "x",
        ]);
        let node = json!({
            "kind": "NiSwitchNode", "name": "N", "under": "U", "at": [-1.0, 2.0, 0.5], "holds": ["p", "q"],
        });
        assert_eq!(got, json!({"node": {"file": "a", "node": node}}));
        let got = value(&["node", "a", "--name", "N", "-o", "x"]);
        let node =
            json!({"kind": "NiNode", "name": "N", "under": "", "at": [0.0, 0.0, 0.0], "holds": []});
        assert_eq!(got["node"]["node"], node);
        let got = value(&[
            "move", "a", "--block", "p", "--block", "#3", "--under", "U", "-o", "x",
        ]);
        let moves =
            json!({"blocks": ["p", "#3"], "under": "U", "keep_local": false, "as_skeleton": false});
        assert_eq!(got, json!({"move": {"file": "a", "moves": moves}}));
        let got = value(&["move", "a", "--as-skeleton", "-o", "x"]);
        assert_eq!(got["move"]["moves"]["as_skeleton"], true);
        let got = value(&["order", "a", "p", "q", "--node", "N", "-o", "x"]);
        let want = json!({"order": {"file": "a", "node": "N", "children": ["p", "q"]}});
        assert_eq!(got, want);
        let got = value(&[
            "collision",
            "a",
            "--node",
            "N",
            "--use",
            "clutter",
            "--hull",
            "h",
            "--box",
            "b",
            "--box",
            "c",
            "--sphere",
            "s",
            "--capsule",
            "k",
            "--corners",
            "9",
            "--material",
            "WOOD",
            "--material",
            "b=STONE",
            "--mass",
            "2.5",
            "--from",
            "f.npz",
            "--replace",
            "-o",
            "x",
        ]);
        let want = json!({
            "node": "N", "for_use": "clutter", "corners": 9, "materials": ["WOOD", "b=STONE"], "mass": 2.5,
            "from": "f.npz", "replace": true,
            "shapes": [["box", "b"], ["box", "c"], ["sphere", "s"], ["capsule", "k"], ["hull", "h"]],
        });
        assert_eq!(got["collision"]["collision"], want);
        let got = value(&[
            "collision",
            "a",
            "--use",
            "static",
            "--mesh",
            "all",
            "-o",
            "x",
        ]);
        assert_eq!(
            got["collision"]["collision"]["shapes"],
            json!([["mesh", "all"]])
        );
    }

    #[test]
    fn a_picture_with_its_arguments() {
        let render = |args: &[&str]| match asked(args).unwrap().0.command {
            NifCommand::Render(_, r) => *r,
            other => panic!("{other:?}"),
        };
        let plain = render(&["render", "a", "-o", "x"]);
        assert_eq!(plain, Default::default());
        let r = render(&[
            "render",
            "a",
            "-o",
            "x",
            "--view",
            "front",
            "--view",
            "up=0,90,1",
            "--look-at",
            "S",
            "--together",
            "--pose",
            "p.hkx",
            "--skeleton",
            "s.hkx",
            "--at",
            "0,0.5",
            "--at",
            "-1",
            "--collision",
            "only",
            "--hdri",
            "h.hdr",
            "--turn",
            "-30",
            "--background",
            "ffffff",
            "--show",
            "normal",
            "--size",
            "9x8",
            "--no-effects",
            "--allow-missing",
        ]);
        assert_eq!(r.views, ["front", "up=0,90,1"]);
        assert_eq!(r.look_at.as_deref(), Some("S"));
        assert_eq!(
            (r.together, r.no_effects, r.allow_missing),
            (true, true, true)
        );
        assert_eq!(
            (r.pose, r.skeleton),
            (Some("p.hkx".into()), Some("s.hkx".into()))
        );
        assert_eq!((r.at, r.turn), (vec![0.0, 0.5, -1.0], -30.0));
        assert_eq!(r.collision.as_deref(), Some("only"));
        assert_eq!(r.hdri, Some("h.hdr".into()));
        assert_eq!(r.background.as_deref(), Some("ffffff"));
        assert_eq!(
            (r.show.as_deref(), r.size.as_deref()),
            (Some("normal"), Some("9x8"))
        );
        let r = render(&[
            "render",
            "a",
            "-o",
            "x",
            "--clip",
            "Open",
            "--collision",
            "over",
        ]);
        assert_eq!(
            (r.clip.as_deref(), r.collision.as_deref()),
            (Some("Open"), Some("over"))
        );
        for flag in ["--no-effects", "--allow-missing", "--together"] {
            let r = render(&["render", "a", "-o", "x", flag]);
            let got = [r.no_effects, r.allow_missing, r.together];
            let want = ["--no-effects", "--allow-missing", "--together"].map(|f| f == flag);
            assert_eq!(got, want);
        }
    }

    /// A file can have a `=` in its name, and a value can look like one.
    #[test]
    fn files_and_values_stand_together() {
        let d = tempfile::tempdir().unwrap();
        let odd = d.path().join("a=b.nif");
        std::fs::write(&odd, "").unwrap();
        let odd = odd.to_str().unwrap();
        let set = |rest: &[&str]| {
            let all = [&["set"], rest, &["-o", "x"]].concat();
            asked(&all).map(|(r, _)| r.command)
        };
        let got = set(&[
            "a.nif",
            "slot1=x.dds",
            odd,
            "scale=2",
            "--recursive",
            "--shape",
            "S",
            "--node",
            "N",
        ]);
        let NifCommand::Set(r) = got.unwrap() else {
            panic!();
        };
        assert_eq!(r.inputs, ["a.nif", odd].map(std::path::PathBuf::from));
        assert_eq!(r.assignments, ["slot1=x.dds", "scale=2"]);
        assert_eq!(
            (r.recursive, r.shapes, r.nodes),
            (true, vec!["S".into()], vec!["N".into()])
        );
        let NifCommand::Set(r) = set(&["a", "--block", "4", "--npz", "n.npz"]).unwrap() else {
            panic!();
        };
        assert_eq!(
            (r.recursive, r.block, r.npz),
            (false, Some(4), Some("n.npz".into()))
        );
        // Not on disk, but no field has a folder in its name.
        for file in [r"Mod.bsa\meshes\a=b.nif", "x/a=c.nif"] {
            let NifCommand::Set(r) = set(&[file, r"slot1=textures\a.dds"]).unwrap() else {
                panic!();
            };
            assert_eq!(r.inputs, [std::path::PathBuf::from(file)]);
            assert_eq!(r.assignments, [r"slot1=textures\a.dds"]);
        }
        let clips = NifCommand::SetClips {
            file: "a".into(),
            from: "c.json".into(),
        };
        assert_eq!(set(&["a", "--clips", "c.json"]).unwrap(), clips);
        let why = |rest: &[&str]| set(rest).unwrap_err();
        let name = "Name a .nif file or a folder. b=a.nif is taken for a value";
        assert_eq!(why(&["b=a.nif"]), name);
        assert_eq!(why(&["a", "b", "--clips", "c"]), "--clips is for one file");
        let both = "--clips takes no other change, and scale=2 is one";
        assert_eq!(why(&["a", "scale=2", "--clips", "c"]), both);
    }

    /// JSON has no word for them: the program would refuse the whole request.
    #[test]
    fn a_number_is_a_number() {
        let more: &[(&str, &[&str])] = &[
            ("--turn", &["render", "a", "-o", "x"]),
            ("--at", &["render", "a", "-o", "x"]),
            ("--at", &["node", "a", "--name", "N", "-o", "x"]),
            ("--mass", &["collision", "a", "--use", "clutter", "-o", "x"]),
        ];
        for (flag, args) in more {
            for bad in ["nan", "inf", "1e99", "x"] {
                let why = asked(&[args, &[*flag, bad][..]].concat()).unwrap_err();
                assert!(why.contains("not a number"), "{flag} {bad}: {why}");
            }
        }
        let why = asked(&["node", "a", "--name", "N", "-o", "x", "--at", "1,2"]).unwrap_err();
        assert_eq!(why, "--at is the place of the node: x,y,z");
    }

    /// An option that would do nothing is an error.
    #[test]
    fn what_a_command_cannot_use_is_refused() {
        let new = ["new", "a.nif", "--name", "A", "-o", "x"];
        assert!(asked(&new).is_ok());
        for more in [&["--data", "d"][..], &["--mo2", "m"], &["--allow-errors"]] {
            let why = asked(&[&new[..], more].concat()).unwrap_err();
            assert!(why.contains("unexpected argument"), "{more:?}: {why}");
        }
        for more in [["--npz", "n"], ["--clips", "c"], ["--block", "1"]] {
            let set = ["set", "a", "-o", "x", "--recursive"];
            let why = asked(&[&set[..], &more].concat()).unwrap_err();
            assert!(why.contains("cannot be used with"), "{more:?}: {why}");
        }
    }

    /// `sdc nif info <folder> | select -First 1`: nobody reads the rest. What writes files goes on.
    #[test]
    fn a_reader_that_is_gone_ends_a_command_that_only_reads() {
        struct Gone;
        impl Write for Gone {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        for (args, ends) in [
            (&["info", "a"][..], true),
            (&["check", "a"], true),
            (&["dump", "a"], true),
            (&["set", "a", "scale=2", "-o", "x"], false),
            (&["export", "a", "-o", "x"], false),
        ] {
            for json in [false, true] {
                let cancel = CancelToken::default();
                let request = asked(args).unwrap().0;
                let says = vec![
                    FromProgram::Nif(Box::new(failed())),
                    FromProgram::Result(Box::new(CommandResult::Nif(Box::new(ran(done(0)))))),
                ];
                let got = report(request, json, Gone, vec![], &cancel, |_, on| {
                    tell(good(says, 0), || {}, on)
                });
                assert_eq!(got.unwrap(), 0);
                assert_eq!(cancel.is_cancelled(), ends, "{args:?}");
            }
        }
    }

    /// Each has a clear error here; the program could only say that it can't read the request.
    #[test]
    fn a_request_that_cannot_be_sent() {
        use std::os::windows::ffi::OsStringExt;
        let fine = asked(&["info", "a"]).unwrap().0;
        assert!(sendable(&fine).is_ok());
        let odd = std::ffi::OsString::from_wide(&[0xd800]);
        let cwd = NifRequest {
            cwd: odd.clone().into(),
            ..fine.clone()
        };
        let mut file = fine.clone();
        file.command = NifCommand::Info(engine::nif_wire::Inputs {
            paths: vec![odd.into()],
            recursive: false,
        });
        for r in [cwd, file] {
            let why = sendable(&r).unwrap_err();
            assert!(why.contains("not valid Unicode"), "{why}");
        }
        let mut long = fine;
        long.lookup.data = vec!["\\".repeat(engine::command_wire::MAX_REQUEST / 2).into()];
        let why = sendable(&long).unwrap_err();
        assert!(why.contains("too long"), "{why}");
    }
}
