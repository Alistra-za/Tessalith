//! `sdc pack`: puts the `.dds` files under `textures\` of a folder into Skyrim SE BSAs (Note IK).
use crate::args::PackArgs;
use crate::cancel::{install, FILES_NOTE};
use crate::summary::plural;
use engine::api::{CancelToken, EngineError};
use std::fmt::Write as _;
use std::io::IsTerminal;
use std::sync::{mpsc, Mutex, PoisonError};
use std::time::Duration;
use vfs::pack::{default_name, pack, Loose, LooseReason, PackError, PackOptions, DEFAULT_MAX_SIZE};

/// How often the file count is printed to a terminal.
pub(crate) const PROGRESS_EVERY: Duration = Duration::from_secs(2);

/// The latest count Pack reported, read by the timer thread. Done and total sit under one lock, so a reader never
/// sees a new done beside an old total.
#[derive(Default)]
pub(crate) struct Counts(Mutex<(usize, usize)>);

impl Counts {
    pub(crate) fn set(&self, done: usize, total: usize) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = (done, total);
    }

    pub(crate) fn get(&self) -> (usize, usize) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Calls `emit("<word> <done>/<total>")` every `every` until `stop`'s sender is dropped.
pub(crate) fn report_every(
    stop: &mpsc::Receiver<()>,
    every: Duration,
    word: &str,
    counts: &Counts,
    mut emit: impl FnMut(String),
) {
    while let Err(mpsc::RecvTimeoutError::Timeout) = stop.recv_timeout(every) {
        let (done, total) = counts.get();
        emit(format!("{word} {done}/{total}"));
    }
}

/// Runs `work` and, when stderr is a terminal, prints `"<word> <done>/<total>"` every [`PROGRESS_EVERY`] from a timer
/// thread. The count is printed by a timer, not by the callback: a command reports a file only after its whole batch is
/// compressed, so a callback-driven line can stay silent for the slow part. `work` reports into the [`Counts`].
pub(crate) fn with_progress<R>(word: &str, work: impl FnOnce(&Counts) -> R) -> R {
    let counts = Counts::default();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    std::thread::scope(|s| {
        if std::io::stderr().is_terminal() {
            let counts = &counts;
            s.spawn(move || report_every(&stop_rx, PROGRESS_EVERY, word, counts, |l| err!("{l}")));
        }
        let r = work(&counts);
        drop(stop_tx);
        r
    })
}

/// The exit code and the stderr text of a failed Pack. 1: nothing published (cancelled), or publishing stopped part
/// way (the text lists what was already replaced, installed or removed); 2: refused before anything was published; 3:
/// an I/O or compress error.
pub(crate) fn map_error(e: &PackError) -> (i32, String) {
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
        | PackError::OtherRecipe(_)
        | PackError::BadRecord(..)
        | PackError::Busy(_) => (2, e.to_string()),
        PackError::Io { .. } | PackError::Compress { .. } => (3, e.to_string()),
    }
}

/// How many loose files the archives could not store: a bad name or a file over the reader limit. Excluded, at-root and
/// not-a-texture files are left out on purpose and never count (Note IW4).
pub(crate) fn unstored_count(loose: &[Loose]) -> usize {
    loose
        .iter()
        .filter(|l| {
            matches!(
                l.reason,
                LooseReason::Name(_) | LooseReason::OverReaderLimit
            )
        })
        .count()
}

/// The stderr line for those files; the exit code stays 0 (Note IW4).
pub(crate) fn unstored_warning(loose: &[Loose]) -> Option<String> {
    let n = unstored_count(loose);
    let (noun, verb) = if n == 1 {
        ("file", "was")
    } else {
        ("files", "were")
    };
    (n != 0).then(|| {
        format!("sdc: warning: {n} {noun} could not be stored and {verb} left loose (see the loose: list)")
    })
}

/// Exit codes: 0 written; 1 cancelled, or publishing stopped part way (the message lists what was already done); 2 a usage
/// error or a refusal before publishing; 3 an I/O or compress error, and the second Ctrl-C.
pub fn run(a: PackArgs) -> Result<i32, EngineError> {
    let cancel = CancelToken::default();
    if let Err(e) = install(cancel.clone(), FILES_NOTE) {
        err!(
            "sdc: warning: could not install the Ctrl-C handler ({e}); Ctrl-C will end sdc immediately"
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
    let result = with_progress("packing", |counts| {
        pack(&opts, &|| cancel.is_cancelled(), &mut |p| {
            counts.set(p.files_done, p.files_total);
        })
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
            "{}  {}  {}",
            ar.file_name,
            vfs::human(ar.bytes),
            plural(ar.files, "file")
        );
    }
    for p in &rep.plugins {
        out!("wrote {p}");
    }
    for r in &rep.removed {
        out!("removed {r}");
    }
    out!("loose: {}", plural(rep.loose.len(), "file"));
    for l in &rep.loose {
        out!("  {} ({})", l.rel.display(), l.reason);
    }
    if let Some(line) = rep.saving_line() {
        out!("{line}");
    }
    if let Some(line) = unstored_warning(&rep.loose) {
        err!("{line}");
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
    use std::time::Instant;
    use vfs::pack::Op;

    #[test]
    fn only_a_bad_name_or_an_over_limit_file_counts_as_unstored() {
        let at = |reason| Loose {
            rel: PathBuf::from("x"),
            reason,
        };
        let loose = [
            at(LooseReason::OverReaderLimit),
            at(LooseReason::Excluded),
            at(LooseReason::AtRoot),
            at(LooseReason::NotTexture),
        ];
        assert_eq!(unstored_count(&loose), 1);
        assert_eq!(unstored_count(&loose[1..]), 0);
        assert_eq!(unstored_warning(&loose[1..]), None);
    }

    #[test]
    fn publish_stopped_is_exit_1_and_names_what_was_written() {
        let e = PackError::PublishStopped {
            path: PathBuf::from(r"out\X1 - Textures.bsa"),
            kept_at: None,
            restored: false,
            not_back: None,
            written: vec![("X - Textures.bsa".into(), Op::Replaced)],
        };
        let (code, text) = map_error(&e);
        assert_eq!(code, 1);
        assert!(text.contains("X1 - Textures.bsa"), "{text}");
        assert!(
            text.contains(r#"Already replaced: ["X - Textures.bsa"]"#),
            "{text}"
        );
    }

    /// Counts above `u32::MAX` come back whole: a snapshot is never cut to 32 bits.
    #[test]
    fn counts_keep_values_past_u32() {
        let counts = Counts::default();
        counts.set(5_000_000_000, 6_000_000_001);
        let (done, total) = counts.get();
        assert_eq!(format!("{done}/{total}"), "5000000000/6000000001");
    }

    /// A tick prints the latest count with no file completing in between, and the loop ends when Pack returns.
    #[test]
    fn progress_ticks_without_a_completed_file_and_stops_with_pack() {
        let counts = Counts::default();
        counts.set(0, 7);
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (line_tx, line_rx) = mpsc::channel::<String>();
        std::thread::scope(|s| {
            let counts = &counts;
            let t = s.spawn(move || {
                report_every(&stop_rx, Duration::from_millis(5), "packing", counts, |l| {
                    let _ = line_tx.send(l);
                })
            });
            assert_eq!(
                line_rx.recv_timeout(Duration::from_secs(10)).unwrap(),
                "packing 0/7"
            );
            counts.set(3, 7);
            // One deadline for the whole wait: a reporter stuck on the old count fails here, within it, instead of
            // renewing a timeout on every line. Earlier queued ticks may still say 0.
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                assert!(
                    Instant::now() < deadline,
                    "no `packing 3/7` within the deadline"
                );
                let left = deadline.saturating_duration_since(Instant::now());
                if line_rx.recv_timeout(left).is_ok_and(|l| l == "packing 3/7") {
                    break;
                }
            }
            drop(stop_tx);
            t.join().unwrap();
        });
    }
}
