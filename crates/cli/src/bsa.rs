//! `sdc bsa`: lists or extracts the files of a Skyrim SE BSA (Note IL3). A thin caller of `vfs::archive`.
use crate::args::{BsaArgs, BsaCmd};
use crate::pack::{install_ctrlc, report_every, Counts, PROGRESS_EVERY};
use engine::api::{CancelToken, EngineError};
use std::collections::{HashMap, HashSet};
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::mpsc;
use vfs::archive::{
    archive_flags_text, extract, file_flags_text, Archive, ExtractError, ExtractOptions,
    ExtractReport, Overwrite, Scope, Why,
};
use vfs::VfsError;

macro_rules! out {
    ($($t:tt)*) => {{
        let _ = writeln!(std::io::stdout().lock(), $($t)*);
    }};
}

const MIB: f64 = 1024.0 * 1024.0;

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

/// Two archive names are the same game path when they are equal after ASCII lower casing, `/` read as `\`.
fn game_path(s: &str) -> String {
    s.to_ascii_lowercase().replace('/', "\\")
}

/// Exit codes: 0 everything written or unchanged; 1 cancelled, or anything not written, or a `list` read failure; 2 a
/// usage error (not a version-105 archive, the destination is a file, `--folder` or `--file` matches nothing); 3 an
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
    }
}

fn open(path: &Path) -> Result<Archive, EngineError> {
    Archive::open(path).map_err(|e| match e {
        VfsError::Io(io) => EngineError::Fatal(format!("{}: {io}", path.display())),
        e => EngineError::Usage(format!("{}: {e}", path.display())),
    })
}

/// Exit 3 for a listing that cannot be written. A closed pipe is not an error: the reader went away, so the listing
/// stops quietly, as every other command here ignores a closed stdout.
fn list(path: &Path, sha: bool) -> Result<i32, EngineError> {
    let ar = open(path)?;
    let cancel = CancelToken::default();
    if let Err(e) = install_ctrlc(cancel.clone()) {
        err!(
            "sdc: warning: could not install the Ctrl-C handler ({e}); Ctrl-C will end sdc immediately"
        );
    }
    let mut o = std::io::BufWriter::new(std::io::stdout().lock());
    let mut code = 0;
    match list_lines(&ar, path, sha, &cancel, &mut o, &mut code) {
        Ok(()) => Ok(code),
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(code),
        Err(e) => Err(EngineError::Fatal(format!("cannot write the listing: {e}"))),
    }
}

fn list_lines(
    ar: &Archive,
    path: &Path,
    sha: bool,
    cancel: &CancelToken,
    o: &mut impl Write,
    code: &mut i32,
) -> std::io::Result<()> {
    let f = ar.facts();
    writeln!(
        o,
        "{}  v{}  flags {}  file flags {}  {} files  {} folders  {:.1} MiB",
        path.file_name().unwrap_or_default().to_string_lossy(),
        f.version,
        archive_flags_text(f.archive_flags),
        file_flags_text(f.file_flags),
        f.files,
        f.folders,
        f.len as f64 / MIB
    )?;
    let mut order: Vec<(String, usize)> = (0..f.files)
        .map(|i| (ar.stored_name(i).to_ascii_lowercase(), i))
        .collect();
    order.sort_unstable();
    for (_, i) in order {
        if cancel.is_cancelled() {
            o.flush()?;
            err!("sdc: cancelled");
            *code = 1;
            return Ok(());
        }
        let name = shown(&ar.stored_name(i));
        let kind = if ar.items()[i].compressed {
            "lz4"
        } else {
            "stored"
        };
        let (decoded, stored, hash) = match ar.sizes(i) {
            Err(e) => {
                warn(o, &name, &e)?;
                *code = 1;
                ("-".to_string(), "-".to_string(), "-".to_string())
            }
            Ok(s) => {
                let hash = if sha {
                    match ar.sha256(i) {
                        Ok(h) => h,
                        Err(e) => {
                            warn(o, &name, &e)?;
                            *code = 1;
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
    o.flush()
}

/// A warning on stderr, after the lines already written to stdout. The error text holds the entry's name, so it is
/// escaped like the name.
fn warn(o: &mut impl Write, name: &str, e: &VfsError) -> std::io::Result<()> {
    o.flush()?;
    err!("sdc: warning: {}", shown(&format!("{name}: {e}")));
    Ok(())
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
        Some(f) => Scope::Folder(f),
        None if files.is_empty() => Scope::All,
        None => Scope::Items(items_named(&ar, files)?),
    };
    let cancel = CancelToken::default();
    if let Err(e) = install_ctrlc(cancel.clone()) {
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
    let counts = Counts::default();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let tty = std::io::stderr().is_terminal();
    let result = std::thread::scope(|s| {
        if tty {
            let counts = &counts;
            s.spawn(move || {
                report_every(&stop_rx, PROGRESS_EVERY, "extracting", counts, |l| {
                    err!("{l}")
                });
            });
        }
        let r = extract(&ar, &opts, &|| cancel.is_cancelled(), &mut |p| {
            counts.set(p.files_done, p.files_total);
        });
        drop(stop_tx);
        r
    });
    match result {
        Ok(rep) => {
            summary(&rep, dest);
            Ok(i32::from(not_written(&rep, dest)))
        }
        Err(ExtractError::Cancelled(rep)) => {
            summary(&rep, dest);
            not_written(&rep, dest);
            err!("sdc: cancelled");
            Ok(1)
        }
        Err(ExtractError::Usage(t)) => Err(EngineError::Usage(t)),
        Err(e @ ExtractError::Io { .. }) => Err(EngineError::Fatal(e.to_string())),
    }
}

fn summary(rep: &ExtractReport, dest: &Path) {
    out!(
        "extracted {} files ({:.1} MiB) to {}",
        rep.written + rep.replaced,
        rep.bytes as f64 / MIB,
        dest.display()
    );
    if rep.replaced != 0 {
        out!("replaced: {}", rep.replaced);
    }
    if rep.unchanged != 0 {
        out!("unchanged: {}", rep.unchanged);
    }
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
