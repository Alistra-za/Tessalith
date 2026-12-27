//! `sdc nif` (Note OA): Skyrim meshes from the command line, read, changed and drawn by the hidden `tessalith.exe`.
use crate::hidden::HiddenError;
use crate::nif_args::{request, NifArgs};
use crate::summary::plural;
use crate::{cancel, errors, hidden};
use engine::api::{CancelToken, EngineError};
use engine::command_wire::{Command, CommandResult, FromProgram};
use engine::nearest::did_you_mean;
use engine::nif_wire::{
    BlockChange, BlockRow, Done, DumpField, ExtraInfo, Finding, InfoRow, Named, NifRequest,
    NifResult, PictureRow, Row, SetState, ShapeInfo, Usage,
};
use engine::reports::REPORT_SCHEMA;
use serde_json::json;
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
    // It would be sent as another folder.
    if request.cwd.to_str().is_none() {
        return Err(EngineError::Usage(
            "The name of the current folder is not valid Unicode. Rename it, or start in another"
                .into(),
        ));
    }
    let program = hidden::find().map_err(EngineError::Usage)?;
    let ask = |command, on: &mut dyn FnMut(FromProgram)| hidden::run(program, command, &cancel, on);
    report(request, json, std::io::stdout(), std::io::stderr(), ask)
}

const CANCELLED: &str = "The command was cancelled before it began";

/// Asks for `request` with `ask` and prints the answer: what the files hold and became on `out`, the totals on `err`. With
/// `json` each row is a line of `out` and the result the last one; an `Err` has none, and `main` prints its object.
fn report(
    request: NifRequest,
    json: bool,
    mut out: impl Write,
    mut err: impl Write,
    ask: impl FnOnce(Command, &mut dyn FnMut(FromProgram)) -> Result<CommandResult, HiddenError>,
) -> Result<i32, EngineError> {
    // A reader that is gone is no failure of the command.
    let got = ask(Command::Nif(Box::new(request)), &mut |said| {
        let FromProgram::Nif(row) = said else { return };
        let _ = match json {
            true => match serde_json::to_string(&row) {
                Ok(line) => writeln!(out, "{line}"),
                Err(e) => writeln!(err, "a line can't be written as JSON: {e}"),
            },
            false => lines(&row)
                .iter()
                .try_for_each(|l| writeln!(out, "{}", plain(l))),
        };
    });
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
        t += &format!(", {} failed", d.failed);
    }
    if d.kept > 0 {
        t += &format!(
            ", {} kept because a file is there (--overwrite replaces it)",
            d.kept
        );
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
        SetState::Unchanged => format!("unchanged: {path}"),
        SetState::Kept(why) => format!("kept: {out}: {why}"),
        SetState::Refused(why) => format!("refused: {path}: {why}"),
    }
}

/// A row as text. What belongs to a file is indented below it.
fn lines(row: &Row) -> Vec<String> {
    let mut t = vec![];
    match row {
        Row::Info(i) => info(&mut t, i),
        Row::Check { path, findings } => {
            let word = match findings.is_empty() {
                true => "nothing found",
                false => "",
            };
            t.push(format!("{path}: {word}").trim_end().to_string());
            t.extend(findings.iter().flat_map(finding));
        }
        Row::Diff {
            old,
            new,
            blocks,
            strings_added,
            strings_removed,
        } => {
            let same = blocks.is_empty() && strings_added.is_empty() && strings_removed.is_empty();
            let word = if same { ": no difference" } else { "" };
            t.push(format!("{old} -> {new}{word}"));
            t.extend(blocks.iter().flat_map(block));
            for (word, all) in [("added", strings_added), ("removed", strings_removed)] {
                t.extend(all.iter().map(|s| format!("  text {word}: \"{s}\"")));
            }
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
            t.extend(changes.iter().flat_map(block));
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
            for (word, all) in [("removed", removed), ("added", added)] {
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
        } => {
            t.push(state(path, out, s));
            t.extend(shapes.iter().map(|s| {
                let (v, f) = (s.vertices, s.triangles);
                format!("  {}: #{}, {v} vertices, {f} triangles", s.name, s.block)
            }));
            t.extend(skipped.iter().map(|s| format!("  left out: {s}")));
        }
        Row::Clips {
            path,
            out,
            state: s,
            clips,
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
        }
        Row::Convert {
            path,
            out,
            state: s,
            head_part,
            notes,
            findings,
        } => {
            t.push(state(path, out, s));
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
        BlockChange::Bytes { was, now } => {
            vec![format!("{head}: other content, {was} bytes and now {now}")]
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
        line += &format!(" [{n}]");
    }
    if let Some(v) = &f.value {
        line += &format!(": {v}");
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
    format!("{} \"{}\"{}", e.kind, e.name, value.unwrap_or_default())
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
        t.push(format!(
            "  #{} {} {}",
            n.block,
            n.kind,
            name(n.name.as_deref())
        ));
        values(t, &n.fields);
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
