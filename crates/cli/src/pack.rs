//! `sdc pack`: puts the `.dds` files under `textures\` of a folder into Skyrim SE BSAs (Note IK).
use crate::args::PackArgs;
use crate::cancel::on_interrupt;
use engine::api::{CancelToken, EngineError};
use std::fmt::Write as _;
use std::io::IsTerminal;
use std::sync::atomic::AtomicU32;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use vfs::pack::{default_name, pack, PackError, PackOptions, DEFAULT_MAX_SIZE};

macro_rules! out {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout().lock(), $($t)*);
    }};
}

/// The note a helper thread prints after the first Ctrl-C (never the handler).
const CANCELLING_NOTE: &str =
    "cancelling: finishing the current files... (Ctrl-C again to exit immediately)";

/// How often the file count is printed to a terminal.
const PROGRESS_EVERY: Duration = Duration::from_secs(2);

/// Installs this command's Ctrl-C handler, with `cancel.rs`'s rules: the handler does no I/O, the first Ctrl-C sets
/// the flag and wakes the thread that prints the note, a second one exits 3 at once.
fn install_ctrlc(cancel: CancelToken) -> Result<(), ctrlc::Error> {
    let (tx, rx) = mpsc::channel::<()>();
    // Without the helper thread the note is simply not printed; cancelling still works.
    let _ = std::thread::Builder::new()
        .name("sdc-ctrlc-note".into())
        .spawn(move || {
            if rx.recv().is_ok() {
                err!("{CANCELLING_NOTE}");
            }
        });
    let seen = Arc::new(AtomicU32::new(0));
    #[allow(
        clippy::exit,
        reason = "the second Ctrl-C ends the process at once, as in cancel.rs"
    )]
    let abort = |c| std::process::exit(c);
    ctrlc::set_handler(move || {
        on_interrupt(
            &seen,
            &cancel,
            || {
                // Never blocks (unbounded channel); an error only means the helper thread is gone.
                let _ = tx.send(());
            },
            abort,
        )
    })
}

/// The exit code and the stderr text of a failed Pack. 1: nothing published (cancelled), or publishing stopped part
/// way (the text lists what was written); 2: refused before anything was published; 3: an I/O or compress error.
fn map_error(e: &PackError) -> (i32, String) {
    match e {
        PackError::Cancelled
        | PackError::PublishStopped { .. }
        | PackError::PublishFailed { .. } => (1, e.to_string()),
        PackError::NothingToPack { loose, .. } => {
            let mut text = e.to_string();
            for l in loose {
                let _ = write!(text, "\n  {} ({})", l.rel.display(), l.reason);
            }
            (2, text)
        }
        PackError::Usage(_)
        | PackError::TooBig { .. }
        | PackError::Foreign(_)
        | PackError::BadRecord(..)
        | PackError::Busy(_) => (2, e.to_string()),
        PackError::Io { .. } | PackError::Compress { .. } => (3, e.to_string()),
    }
}

/// Exit codes: 0 written; 1 cancelled, or publishing stopped part way (the message lists what was written); 2 a usage
/// error or a refusal before publishing; 3 an I/O or compress error, and the second Ctrl-C.
pub fn run(a: PackArgs) -> Result<i32, EngineError> {
    let cancel = CancelToken::default();
    if let Err(e) = install_ctrlc(cancel.clone()) {
        err!(
            "warning: could not install the Ctrl-C handler ({e}); Ctrl-C will end sdc immediately"
        );
    }
    let opts = PackOptions {
        name: a.name.unwrap_or_else(|| default_name(&a.folder)),
        input: a.folder,
        dest: a.out,
        max_size: a.max_size.unwrap_or(DEFAULT_MAX_SIZE),
        keep_main_free: a.keep_main_bsa_free,
        loader_plugin: a.loader_plugin,
    };
    let tty = std::io::stderr().is_terminal();
    let mut last = Instant::now();
    let result = pack(&opts, &|| cancel.is_cancelled(), &mut |p| {
        if tty && last.elapsed() >= PROGRESS_EVERY {
            last = Instant::now();
            err!("packing {}/{}", p.files_done, p.files_total);
        }
    });
    let rep = match result {
        Ok(r) => r,
        Err(e) => {
            let (code, text) = map_error(&e);
            return match code {
                1 => {
                    err!("sdc: {text}");
                    Ok(1)
                }
                2 => Err(EngineError::Usage(text)),
                _ => Err(EngineError::Fatal(text)),
            };
        }
    };
    for ar in &rep.archives {
        out!(
            "{}  {:.1} MiB  {} files",
            ar.file_name,
            ar.bytes as f64 / (1024.0 * 1024.0),
            ar.files
        );
    }
    for p in &rep.plugins {
        out!("wrote {p}");
    }
    for r in &rep.removed {
        out!("removed {r}");
    }
    out!("loose: {} files", rep.loose.len());
    for l in &rep.loose {
        out!("  {} ({})", l.rel.display(), l.reason);
    }
    if let Some(line) = rep.saving_line() {
        out!("{line}");
    }
    for w in &rep.warnings {
        err!("sdc: warning: {w}");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn publish_stopped_is_exit_1_and_names_what_was_written() {
        let e = PackError::PublishStopped {
            path: PathBuf::from(r"out\X1 - Textures.bsa"),
            kept_at: None,
            restored: false,
            written: vec!["X - Textures.bsa".into()],
        };
        let (code, text) = map_error(&e);
        assert_eq!(code, 1);
        assert!(text.contains("X1 - Textures.bsa"), "{text}");
        assert!(text.contains("X - Textures.bsa"), "{text}");
        assert!(text.contains("Already written"), "{text}");
    }
}
