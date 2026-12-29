//! `sdc bsa`: lists or extracts the files of a Skyrim SE BSA (Note IL3). A thin caller of `vfs::archive`.
use crate::args::{BsaArgs, BsaCmd};
use crate::cancel::{install, FILES_NOTE};
use crate::pack::{map_error, unstored_warning, with_progress};
use engine::api::{CancelToken, EngineError};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;
use vfs::archive::{
    archive_flags_text, create, extract, file_flags_text, game_path, Archive, CreateError,
    CreateOptions, ExtractError, ExtractOptions, ExtractReport, Mode, Overwrite, Scope, Why,
};
use vfs::pack::{default_name, too_big_needs, Fate, ForeignFile, PackError, DEFAULT_MAX_SIZE};
use vfs::{human, local_date_time, VfsError};

/// A stored name for one line of output: a byte below 0x20 or 0x7F is `\xNN`, so a name never breaks a line or a
/// column.
fn shown(name: &str) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(name.len());
    for c in name.chars() {
        if c < '\u{20}' || c == '\u{7F}' {
            let _ = write!(s, "\\x{:02X}", c as u32);
        } else {
            s.push(c);
        }
    }
    s
}

/// Exit codes: 0 everything written or unchanged; 1 cancelled, or anything not written, or a `list` read failure; 2 a
/// usage error (not a version-105 archive, a folder given as the archive, the destination is a file, `--folder` or `--file` matches nothing); 3 an
/// I/O error, and the second Ctrl-C.
pub fn run(a: BsaArgs) -> Result<i32, EngineError> {
    match a.cmd {
        BsaCmd::List { archive, sha256 } => list(&archive, sha256),
        BsaCmd::Extract {
            archive,
            out,
            folder,
            file,
            overwrite,
        } => extract_cmd(&archive, &out, folder, &file, overwrite),
        BsaCmd::Create {
            folder,
            name,
            out,
            max_size,
            uncompressed,
            loader_plugin,
            overwrite,
            exclude,
            except,
        } => create_cmd(
            CreateOptions {
                name: name.unwrap_or_else(|| default_name(&folder)),
                input: folder,
                dest: out,
                max_size: max_size.unwrap_or(DEFAULT_MAX_SIZE),
                mode: if uncompressed {
                    Mode::Stored
                } else {
                    Mode::Lz4
                },
                loader_plugin,
                exclude,
                exclude_except: except,
                exclude_files: vec![],
            },
            overwrite,
        ),
    }
}

fn open(path: &Path) -> Result<Archive, EngineError> {
    Archive::open(path).map_err(|e| match e {
        VfsError::Io(_) if path.is_dir() => {
            EngineError::Usage(format!("{}: is a folder, not an archive", path.display()))
        }
        VfsError::Io(io) => EngineError::Fatal(format!("{}: {io}", path.display())),
        e => EngineError::Usage(format!("{}: {e}", path.display())),
    })
}

/// Exit 3 for a listing that cannot be written. A closed pipe is not an error: the reader went away, so the listing
/// stops quietly, as every other command here ignores a closed stdout.
fn list(path: &Path, sha: bool) -> Result<i32, EngineError> {
    let ar = open(path)?;
    let cancel = CancelToken::default();
    if let Err(e) = install(cancel.clone(), FILES_NOTE) {
        err!(
            "sdc: warning: could not install the Ctrl-C handler ({e}); Ctrl-C will end sdc immediately"
        );
    }
    let mut o = std::io::BufWriter::new(std::io::stdout().lock());
    let mut code = 0;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let r = list_lines(
        &ar,
        &name,
        sha,
        &|| cancel.is_cancelled(),
        &mut o,
        &mut code,
        &mut |l| err!("{l}"),
    );
    match r {
        Ok(()) => Ok(code),
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(code),
        Err(e) => Err(EngineError::Fatal(format!("cannot write the listing: {e}"))),
    }
}

/// Writes the listing to `o`; every diagnostic line goes to `diag`. A failure to read a file sets `code` to 1 and
/// reaches `diag` before any write or flush that can fail, so a closed stdout never hides it. `cancelled` is polled
/// before each entry and once more after the last.
fn list_lines(
    ar: &Archive,
    file_name: &str,
    sha: bool,
    cancelled: &dyn Fn() -> bool,
    o: &mut impl Write,
    code: &mut i32,
    diag: &mut dyn FnMut(&str),
) -> std::io::Result<()> {
    let f = ar.facts();
    writeln!(
        o,
        "{file_name}  v{}  flags {}  file flags {}  {} files  {} folders  {}",
        f.version,
        archive_flags_text(f.archive_flags),
        file_flags_text(f.file_flags),
        f.files,
        f.folders,
        human(f.len)
    )?;
    let mut order: Vec<(String, usize)> = (0..f.files)
        .map(|i| (ar.stored_name(i).to_ascii_lowercase(), i))
        .collect();
    order.sort_unstable();
    // A read failure: record it, then flush what was listed, then say so on stderr, in that order.
    let mut say = |o: &mut dyn Write, code: &mut i32, line: String| {
        *code = 1;
        let flushed = o.flush();
        diag(&line);
        flushed
    };
    let warning =
        |name: &str, e: &VfsError| format!("sdc: warning: {}", shown(&format!("{name}: {e}")));
    for (_, i) in order {
        if cancelled() {
            return say(o, code, "sdc: cancelled".into());
        }
        let name = shown(&ar.stored_name(i));
        let kind = if ar.items()[i].compressed {
            "lz4"
        } else {
            "stored"
        };
        let (decoded, stored, hash) = match ar.sizes(i) {
            Err(e) => {
                say(o, code, warning(&name, &e))?;
                ("-".to_string(), "-".to_string(), "-".to_string())
            }
            Ok(s) => {
                let hash = if sha {
                    match ar.sha256(i) {
                        Ok(h) => h,
                        Err(e) => {
                            say(o, code, warning(&name, &e))?;
                            "-".to_string()
                        }
                    }
                } else {
                    String::new()
                };
                (s.decoded.to_string(), s.stored.to_string(), hash)
            }
        };
        if sha {
            writeln!(o, "{hash}\t{decoded}\t{stored}\t{kind}\t{name}")?;
        } else {
            writeln!(o, "{decoded}\t{stored}\t{kind}\t{name}")?;
        }
    }
    // A Ctrl-C that came while the last entry was read counts too.
    if cancelled() {
        return say(o, code, "sdc: cancelled".into());
    }
    o.flush()
}
/// The items `--file` names, or a usage error naming the first name that matches nothing.
fn items_named(ar: &Archive, names: &[String]) -> Result<Vec<usize>, EngineError> {
    let wanted: HashSet<String> = names.iter().map(|n| game_path(n)).collect();
    let mut hits: HashMap<String, Vec<usize>> = HashMap::new();
    for i in 0..ar.items().len() {
        let key = game_path(&ar.stored_name(i));
        if wanted.contains(&key) {
            hits.entry(key).or_default().push(i);
        }
    }
    let mut items = vec![];
    for n in names {
        match hits.get(&game_path(n)) {
            Some(v) => items.extend(v),
            None => {
                return Err(EngineError::Usage(format!(
                    "no file named {n} in the archive"
                )))
            }
        }
    }
    Ok(items)
}

fn extract_cmd(
    path: &Path,
    dest: &Path,
    folder: Option<String>,
    files: &[String],
    overwrite: bool,
) -> Result<i32, EngineError> {
    let ar = open(path)?;
    // One absolute destination, so the paths in "Not written" and the reasons name the same files.
    let dest = std::path::absolute(dest)
        .map_err(|e| EngineError::Fatal(format!("{}: {e}", dest.display())))?;
    let dest = dest.as_path();
    let scope = match folder {
        // Note IW1: a trailing separator names the folder; the library matches the text exactly.
        Some(f) => match f.trim_end_matches(['\\', '/']) {
            "" if !f.is_empty() => {
                return Err(EngineError::Usage(format!("no files under {f}")));
            }
            t => Scope::Folder(t.to_string()),
        },
        None if files.is_empty() => Scope::All,
        None => Scope::Items(items_named(&ar, files)?),
    };
    let cancel = CancelToken::default();
    if let Err(e) = install(cancel.clone(), FILES_NOTE) {
        err!(
            "sdc: warning: could not install the Ctrl-C handler ({e}); Ctrl-C will end sdc immediately"
        );
    }
    let opts = ExtractOptions {
        dest: dest.to_path_buf(),
        scope,
        overwrite: if overwrite {
            Overwrite::Any
        } else {
            Overwrite::No
        },
    };
    let result = with_progress("extracting", |counts| {
        extract(&ar, &opts, &|| cancel.is_cancelled(), &mut |p| {
            counts.set(p.files_done, p.files_total);
        })
    });
    match result {
        Ok(rep) => {
            let written = print_summary(&rep, dest);
            let kept = not_written(&rep, dest);
            written?;
            Ok(i32::from(kept))
        }
        Err(ExtractError::Cancelled(rep)) => {
            let written = print_summary(&rep, dest);
            not_written(&rep, dest);
            err!("sdc: cancelled");
            written?;
            Ok(1)
        }
        Err(ExtractError::Usage(t)) => Err(EngineError::Usage(t)),
        Err(e @ ExtractError::Io { .. }) => Err(EngineError::Fatal(e.to_string())),
    }
}

/// `sdc bsa create`: the summary goes to stdout, warnings to stderr. Exit 0 written; 1 cancelled or a publish that
/// stopped part way; 2 nothing to pack, a file in an archive's way, or a refusal before anything was published; 3 an
/// I/O or compress error.
fn create_cmd(opts: CreateOptions, overwrite: bool) -> Result<i32, EngineError> {
    let cancel = CancelToken::default();
    if let Err(e) = install(cancel.clone(), FILES_NOTE) {
        err!(
            "sdc: warning: could not install the Ctrl-C handler ({e}); Ctrl-C will end sdc immediately"
        );
    }
    let result = with_progress("packing", |counts| {
        create(
            &opts,
            &|| cancel.is_cancelled(),
            &mut |p| {
                counts.set(p.files_done, p.files_total);
            },
            &mut |files| {
                if overwrite {
                    for file in files {
                        err!("planned to replace or remove: {}", create_row(file));
                    }
                }
                overwrite
            },
        )
    });
    let rep = match result {
        Ok(r) => r,
        Err(e) => {
            let (code, text) = create_error_text(&e);
            return match (e, code) {
                (CreateError::Pack(_), 2) => Err(EngineError::Usage(text)),
                (CreateError::Pack(_), 3) => Err(EngineError::Fatal(text)),
                _ => {
                    err!("{text}");
                    Ok(code)
                }
            };
        }
    };
    let pack = &rep.pack;
    for ar in &pack.archives {
        out!(
            "{}  {}  {} ({} LZ4, {} stored)  flags 0x{:X}  file flags 0x{:X}",
            ar.file_name,
            human(ar.bytes),
            files(ar.files),
            ar.lz4,
            ar.stored,
            ar.archive_flags,
            ar.file_flags
        );
    }
    for p in &pack.plugins {
        out!("wrote {p}");
    }
    for r in &rep.replaced {
        out!("replaced {r}");
    }
    for r in &pack.removed {
        out!("removed {r}");
    }
    out!("loose: {}", files(pack.loose.len()));
    for l in &pack.loose {
        out!(
            "{}",
            shown(&format!("  {} ({})", l.rel.display(), l.reason))
        );
    }
    if let Some(line) = rep.saving_line() {
        out!("{line}");
    }
    if let Some(line) = unstored_warning(&pack.loose) {
        err!("{line}");
    }
    for w in &pack.warnings {
        err!("sdc: warning: {}", shown(w));
    }
    Ok(0)
}

fn create_row(file: &ForeignFile) -> String {
    use std::fmt::Write as _;

    let metadata = file.seen.as_ref().map_or_else(
        || "-, -".to_owned(),
        |seen| {
            let time = seen
                .modified
                .and_then(local_date_time)
                .unwrap_or_else(|| "-".to_owned());
            format!("{} B, {time}", seen.len)
        },
    );
    let fate = match file.fate {
        Some(Fate::Replaced) => "will be replaced, ",
        Some(Fate::ReplacedOrRemoved) => "will be replaced or removed, ",
        None => "",
    };
    let mut row = format!("{} ({fate}{metadata}, {}", file.path.display(), file.why);
    if !file.also_listed_by.is_empty() {
        let _ = write!(row, "; also listed by {}", file.also_listed_by.join(", "));
    }
    row.push(')');
    shown(&row)
}

/// The exit code and diagnostic for a failed Create. Pack errors keep Pack's exit code and Create's recovery text.
pub(crate) fn create_error_text(e: &CreateError) -> (i32, String) {
    use std::fmt::Write as _;

    match e {
        CreateError::Foreign(files) => {
            let mut text = "Not written: these files are in the way:".to_owned();
            for f in files {
                let row = shown(&format!("{}: {}", f.path.display(), f.why));
                let _ = write!(text, "\n  {row}");
            }
            text.push_str("\nmove them out of the way and run again");
            (2, text)
        }
        CreateError::Declined(files) => {
            let mut text = "Not written: these archives are already there:".to_owned();
            for file in files {
                let _ = write!(text, "\n  {}", create_row(file));
            }
            text.push_str("\nrun again with --overwrite to replace or remove them");
            (2, text)
        }
        CreateError::NothingToPack {
            loose, warnings, ..
        } => {
            let mut text = format!("sdc: {}", shown(&e.to_string()));
            for l in loose {
                let row = shown(&format!("{} ({})", l.rel.display(), l.reason));
                let _ = write!(text, "\n  {row}");
            }
            for w in warnings {
                let _ = write!(text, "\nsdc: warning: {}", shown(w));
            }
            (2, text)
        }
        CreateError::Moved { cause, .. } => {
            let mut cause = cause.as_ref();
            let code = loop {
                match cause {
                    CreateError::Pack(inner) => break map_error(inner).0,
                    CreateError::NothingToPack { .. }
                    | CreateError::Foreign(_)
                    | CreateError::Declined(_) => break 2,
                    CreateError::Moved { cause: source, .. } => cause = source,
                }
            };
            let text = e
                .to_string()
                .lines()
                .map(shown)
                .collect::<Vec<_>>()
                .join("\n");
            (code, text)
        }
        CreateError::Pack(PackError::TooBig { name, packed, .. }) => {
            // A name is third-party input; any character a shell treats as syntax stays out of the pasteable text.
            let plain = name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || " _-.\\/".contains(c));
            let k = too_big_needs(name, *packed).div_ceil(1024);
            let tail = if !plain {
                "exclude that file with --exclude".to_string()
            } else if name.contains(' ') {
                format!("--exclude \"{name}\"")
            } else {
                format!("--exclude {name}")
            };
            (2, format!("{e}\nuse --max-size {k}K or more, or {tail}"))
        }
        CreateError::Pack(inner) => {
            let code = map_error(inner).0;
            let text = if code == 1 {
                format!("sdc: {e}")
            } else {
                e.to_string()
            };
            (code, text)
        }
    }
}

fn files(n: usize) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

/// Writes the summary to stdout. A closed pipe is the reader going away and is ignored, as in `list`; any other
/// failure is exit 3. The caller prints its stderr rows before returning this error.
fn print_summary(rep: &ExtractReport, dest: &Path) -> Result<(), EngineError> {
    match summary(rep, dest, &mut std::io::stdout().lock()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
            Err(EngineError::Fatal(format!("cannot write the summary: {e}")))
        }
        _ => Ok(()),
    }
}

fn summary(rep: &ExtractReport, dest: &Path, o: &mut impl Write) -> std::io::Result<()> {
    writeln!(
        o,
        "extracted {} ({}) to {}",
        files(rep.written + rep.replaced),
        human(rep.bytes),
        dest.display()
    )?;
    if rep.replaced != 0 {
        writeln!(o, "replaced: {}", rep.replaced)?;
    }
    if rep.unchanged != 0 {
        writeln!(o, "unchanged: {}", rep.unchanged)?;
    }
    Ok(())
}

/// Prints file safety's shape on stderr (survey E4) and says whether anything was not written.
fn not_written(rep: &ExtractReport, dest: &Path) -> bool {
    if rep.not_written.is_empty() {
        return false;
    }
    // Sorted by the path or stored name first, then the reason: `a` before `a.dds`, whatever follows the label.
    let mut rows: Vec<(String, String)> = rep
        .not_written
        .iter()
        .map(|n| {
            let label = match &n.rel {
                Some(rel) => dest.join(rel).display().to_string(),
                None => n.stored.clone(),
            };
            (label, n.why.to_string())
        })
        .collect();
    rows.sort();
    err!("Not written ({}):", rows.len());
    for (label, why) in &rows {
        err!("{}", shown(&format!("  {label}: {why}")));
    }
    if rep
        .not_written
        .iter()
        .any(|n| matches!(n.why, Why::Exists(_)))
    {
        err!("run again with --overwrite");
    }
    true
}

#[cfg(test)]
#[path = "../../vfs/tests/common/mod.rs"]
mod fixture;

#[cfg(test)]
mod tests {
    use super::fixture::{build, compressible, noise, Rec};
    use super::*;
    use std::cell::Cell;

    #[test]
    fn create_error_text_declined() {
        let (code, text) = create_error_text(&CreateError::Declined(vec![]));
        assert_eq!(
            text.lines().collect::<Vec<_>>(),
            [
                "Not written: these archives are already there:",
                "run again with --overwrite to replace or remove them",
            ]
        );
        assert_eq!(code, 2);
    }

    #[test]
    fn create_error_text_foreign() {
        use vfs::pack::{ForeignFile, ForeignWhy};

        let (code, text) = create_error_text(&CreateError::Foreign(vec![ForeignFile {
            fate: None,
            name: "x.bsa".into(),
            path: "release/x.bsa".into(),
            seen: None,
            why: ForeignWhy::NotAFile,
            also_listed_by: vec![],
        }]));
        assert_eq!(
            text.lines().collect::<Vec<_>>(),
            [
                "Not written: these files are in the way:",
                "  release/x.bsa: a link or a folder, not a file",
                "move them out of the way and run again",
            ]
        );
        assert_eq!(code, 2);
    }

    #[test]
    fn create_error_text_moved() {
        use vfs::pack::{OldFile, OldState, PackError};

        let (code, text) = create_error_text(&CreateError::Moved {
            cause: Box::new(CreateError::Pack(PackError::Cancelled)),
            old: vec![OldFile {
                name: "x.bsa".into(),
                live: "release/x.bsa".into(),
                state: OldState::PutBack {
                    kept_at: "release/_sdc/displaced/run/x.bsa".into(),
                },
                also_listed_by: vec!["pack-peer.json".into()],
            }],
            unrepaired: vec!["x1.bsa".into(), "x2.bsa".into()],
            record_name: "pack-x.json".into(),
        });
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 7, "{text}");
        assert!(lines[0].contains("cancelled"), "{text}");
        assert!(lines[1].contains("release/x.bsa"), "{text}");
        assert!(
            lines[1].contains("release/_sdc/displaced/run/x.bsa"),
            "{text}"
        );
        assert_eq!(
            lines[2],
            "Archives possibly still recorded although not installed: x1.bsa, x2.bsa."
        );
        assert_eq!(lines[3], "x.bsa is no longer recorded in pack-x.json.");
        assert_eq!(lines[4], "pack-peer.json still lists it (x.bsa).");
        assert_eq!(
            lines[5],
            "A retry asks about unrecorded archives it writes."
        );
        assert_eq!(lines[6], "Run the same create again to finish.");
        assert_eq!(code, 1);

        // The code is the cause's own, not the one a cancel has.
        let (code, text) = create_error_text(&CreateError::Moved {
            cause: Box::new(CreateError::Pack(PackError::Io {
                path: "release/x.bsa".into(),
                source: std::io::ErrorKind::PermissionDenied.into(),
            })),
            old: vec![],
            unrepaired: vec![],
            record_name: "pack-x.json".into(),
        });
        assert_eq!(code, 3, "{text}");
    }

    fn rec<'a>(file: &'a [u8], data: &'a [u8], lz4: bool) -> Rec<'a> {
        Rec {
            folder: b"meshes",
            file,
            data,
            lz4,
        }
    }

    /// An archive in a temp folder: `z.nif` is fine, `bad.nif` has an offset past the end of the file.
    fn archive_with_a_bad_entry() -> (tempfile::TempDir, Archive) {
        let (a, b) = (compressible(300, 1), noise(40, 2));
        let mut bytes = build(
            &[rec(b"z.nif", &a, true), rec(b"bad.nif", &b, false)],
            false,
            false,
            1,
        );
        // One folder: header 36, folder record 24, folder name 8; the second file record's offset is its last 4 bytes.
        let at = 68 + 16 + 12;
        bytes[at..at + 4].copy_from_slice(&0x7FFF_FFF0u32.to_le_bytes());
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.bsa");
        std::fs::write(&p, bytes).unwrap();
        let ar = Archive::open(&p).unwrap();
        (d, ar)
    }

    /// Takes every write and refuses every flush, as a pipe whose reader has gone does.
    struct ClosedPipe(Vec<u8>);

    impl Write for ClosedPipe {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.extend_from_slice(b);
            Ok(b.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
    }

    #[test]
    fn a_read_failure_survives_a_closed_stdout() {
        let (_d, ar) = archive_with_a_bad_entry();
        let (mut code, mut said) = (0, vec![]);
        let r = list_lines(
            &ar,
            "t.bsa",
            false,
            &|| false,
            &mut ClosedPipe(vec![]),
            &mut code,
            &mut |l| said.push(l.to_string()),
        );
        assert_eq!(r.unwrap_err().kind(), std::io::ErrorKind::BrokenPipe);
        assert_eq!(code, 1);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].starts_with(r"sdc: warning: meshes\bad.nif: "),
            "{said:?}"
        );
    }

    /// The token trips while the last entry is hashed: the polls before each entry all saw false.
    #[test]
    fn a_cancel_during_the_last_entry_is_still_a_cancel() {
        let (_d, ar) = archive_with_a_bad_entry();
        let polls = Cell::new(0);
        let (mut code, mut said, mut out) = (0, vec![], vec![]);
        let r = list_lines(
            &ar,
            "t.bsa",
            true,
            // two entries: polls 1 and 2 come before them, poll 3 after the last
            &|| {
                polls.set(polls.get() + 1);
                polls.get() > 2
            },
            &mut out,
            &mut code,
            &mut |l| said.push(l.to_string()),
        );
        r.unwrap();
        assert_eq!(polls.get(), 3);
        assert_eq!(code, 1);
        assert_eq!(
            said.last().map(String::as_str),
            Some("sdc: cancelled"),
            "{said:?}"
        );
        assert_eq!(String::from_utf8(out).unwrap().lines().count(), 3);
    }
}
