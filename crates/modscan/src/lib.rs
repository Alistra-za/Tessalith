pub mod archives;
pub mod facts;
pub mod mo2;
pub mod pbr;
pub mod pgp;
pub mod plugin_store;
pub mod plugins;
pub mod qtini;
pub mod resolve;
pub mod scan;
pub mod store;
#[cfg(windows)]
pub mod win;

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("no MO2 instance: {0}")]
    NoInstance(String),
    #[error("MO2 settings: {0}")]
    Ini(String),
    #[error("scan cancelled")]
    Cancelled,
    #[error("PGPatcher is running")]
    PgpRunning,
    /// The scan stopped for this reason before it touched the store, which is as it was (Note CW2).
    #[error(transparent)]
    NotStarted(Box<ScanError>),
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
    /// `Store::open_read_only` found another schema version; only a scan (read-write open) rebuilds it.
    #[error(
        "scan database version {found}, this build reads {want}: scan again in the Meshes view"
    )]
    SchemaVersion { found: i64, want: i64 },
    /// Another scan holds `scan.lock` next to this store.
    #[error("another scan is already running on this scan database")]
    Busy,
    /// `Store::open` found no database, or an empty file, beside a `-wal` that may hold committed frames (Note KA):
    /// nothing was moved, opened or created. `Store::open_read_only` reports the empty-file case the same way.
    #[error(
        "the scan database is missing or empty but {} remain, so nothing was changed: put the database back or move these away, then scan again",
        join_paths(.0)
    )]
    Interrupted(Vec<std::path::PathBuf>),
}

impl ScanError {
    /// `self` from before the store was touched: [`ScanError::NotStarted`], but `Busy` stays, since the scan that
    /// holds the lock is changing the store.
    fn untouched(self) -> ScanError {
        match self {
            ScanError::Busy => self,
            e => ScanError::NotStarted(Box::new(e)),
        }
    }
}

fn join_paths(p: &[std::path::PathBuf]) -> String {
    p.iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Reads a game text file: a UTF-8 BOM is dropped and each line decodes on its own, as UTF-8 when valid and as
/// Windows-1252 otherwise, so one ANSI name does not garble a UTF-8 one (Notes DA, OI1).
pub(crate) fn read_text(p: &std::path::Path) -> std::io::Result<String> {
    let b = std::fs::read(p)?;
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b);
    let mut out = String::with_capacity(b.len());
    for line in b.split_inclusive(|&c| c == b'\n') {
        match std::str::from_utf8(line) {
            Ok(s) => out.push_str(s),
            Err(_) => out.push_str(&nif::text::lossy(line)),
        }
    }
    Ok(out)
}
