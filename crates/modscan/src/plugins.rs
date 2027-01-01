//! The plugin pass (esp scanner spec §2.2): active plugins found through the MO2 origins, load-order FormIDs.
use crate::archives::{top_level_files, ActivePlugin};
use crate::facts::MissingKind;
use crate::mo2::LooseOrigin;
use crate::plugin_store::{PluginFile, PluginRow};
use crate::scan::{md_mtime, Progress};
use crate::store::Store;
use crate::ScanError;
use esp::PluginFacts;
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Top-level `.esm/.esp/.esl` files of every loose origin, by lowercase name → (path, file name as on disk); the
/// highest-priority origin wins (overwrite > mods by priority > game Data).
pub fn plugin_files(loose: &[LooseOrigin]) -> HashMap<String, (PathBuf, String)> {
    top_level_files(loose, &[".esm", ".esp", ".esl"], |_, _| {})
        .into_iter()
        .map(|(k, (p, n, _))| (k, (p, n)))
        .collect()
}

/// (base, mask) of each plugin's own FormIDs, in load order (ruling R2): full `LL << 24` / 0xFFFFFF with LL = the
/// count of earlier full plugins; light `0xFE000000 | LLL << 12` / 0xFFF with LLL = the count of earlier light ones.
/// `None` past the game's limits (254 full, 4096 light).
pub fn prefixes(light: &[bool]) -> Vec<Option<(u32, u32)>> {
    let (mut full, mut lite) = (0u32, 0u32);
    light
        .iter()
        .map(|&l| {
            if l {
                let i = lite;
                lite += 1;
                (i < 0x1000).then_some((0xFE00_0000 | (i << 12), 0xFFF))
            } else {
                let i = full;
                full += 1;
                (i < 0xFE).then_some((i << 24, 0x00FF_FFFF))
            }
        })
        .collect()
}

/// The local FormID with a master index past the master list read as the plugin itself, as the game reads it.
pub fn clamp_local(local: u32, n_masters: usize) -> u32 {
    let idx = (local >> 24) as usize;
    if idx > n_masters {
        ((n_masters.min(0xFF) as u32) << 24) | (local & 0x00FF_FFFF)
    } else {
        local
    }
}

/// A light plugin: the ESL header flag, or the `.esl` extension.
pub fn is_light(name: &str, flags: u32) -> bool {
    flags & esp::FLAG_ESL != 0 || name.to_ascii_lowercase().ends_with(".esl")
}

/// Plugins parsed per progress step and cancel check.
const CHUNK: usize = 64;
/// Marker error of a read skipped because the scan was cancelled; never stored.
const CANCELLED: &str = "cancelled";

/// The plugin pass's numbers for the scan details line and the timing entry (ruling R6).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginStats {
    /// Active plugins found on disk.
    pub n: usize,
    /// Of those, kept from the store (same path, size, mtime).
    pub cached: usize,
    /// Record copies stored for the active plugins.
    pub records: usize,
    pub ms: u64,
    /// (plugin, message): not found, parse errors, missing masters, load-order limits. Every scan, cached or not.
    pub problems: Vec<(String, String)>,
}

/// Metadata reads of `scan_plugins`'s active-plugin step on this thread (not `plugin_files`, not the BSA walk).
#[cfg(feature = "test-hooks")]
pub fn plugin_stats() -> usize {
    test_hooks::STATS.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
mod test_hooks {
    thread_local! {
        pub(super) static STATS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    pub(super) fn count_stat() {
        STATS.with(|c| c.set(c.get() + 1));
    }
}

/// The one metadata read of the active-plugin step (counted by `plugin_stats`); any other read there goes through it too.
fn plugin_metadata(p: &std::path::Path) -> std::io::Result<std::fs::Metadata> {
    #[cfg(feature = "test-hooks")]
    test_hooks::count_stat();
    std::fs::metadata(p)
}

/// An active plugin found on disk.
struct Found {
    name: String,
    path: PathBuf,
    size: u64,
    mtime: i64,
}

fn read_plugin(a: &Found, cancel: &AtomicBool) -> Result<PluginFacts, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(CANCELLED.into());
    }
    let bytes = std::fs::read(&a.path).map_err(|e| format!("read failed: {e}"))?;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| esp::parse(&a.name, &bytes)))
        .map_err(|_| "plugin parser panic".to_string())
}

/// What is said of an active plugin that no folder provides.
pub(crate) const NOT_FOUND: &str = "not found in the game Data folder or any enabled mod";

/// The plugin pass (spec §2.2): find the active plugins through the MO2 origins, parse the changed ones in parallel
/// (one plugin per rayon task), drop the ones that left, then resolve load-order FormIDs and winners (ruling R1).
pub fn scan_plugins(
    order: &[ActivePlugin],
    loose: &[LooseOrigin],
    store: &mut Store,
    cancel: &AtomicBool,
    progress: &dyn Fn(Progress),
) -> Result<PluginStats, ScanError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ScanError::Cancelled);
    }
    let t = Instant::now();
    let mut st = PluginStats::default();
    let files = plugin_files(loose);
    let mut active: Vec<Found> = vec![];
    for p in order {
        let Some((path, name)) = files.get(&p.name) else {
            if !p.optional {
                store.add_missing(MissingKind::Plugin, &p.name, NOT_FOUND)?;
                st.problems.push((p.name.clone(), NOT_FOUND.into()));
            }
            continue;
        };
        match plugin_metadata(path) {
            Ok(md) => active.push(Found {
                name: name.clone(),
                path: path.clone(),
                size: md.len(),
                mtime: md_mtime(&md),
            }),
            Err(e) => {
                store.add_missing(MissingKind::Plugin, name, &e.to_string())?;
                st.problems.push((name.clone(), e.to_string()));
            }
        }
    }
    st.n = active.len();

    let before = store.plugin_rows()?;
    let work: Vec<usize> = (0..active.len())
        .filter(|&i| {
            let a = &active[i];
            before.get(&a.name.to_ascii_lowercase()).is_none_or(|r| {
                r.path != a.path.to_string_lossy() || r.size != Some(a.size) || r.mtime != a.mtime
            })
        })
        .collect();
    st.cached = active.len() - work.len();
    // A kill during the reads must not leave the old record winners. `scan::run` has unloaded them already; this
    // covers a direct call.
    if !work.is_empty() {
        store.unload_plugins()?;
    }
    for (k, chunk) in work.chunks(CHUNK).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(ScanError::Cancelled);
        }
        progress(Progress {
            phase: "plugins",
            done: k * CHUNK,
            total: work.len(),
        });
        let read: Vec<(usize, Result<PluginFacts, String>)> = chunk
            .par_iter()
            .map(|&i| (i, read_plugin(&active[i], cancel)))
            .collect();
        if cancel.load(Ordering::Relaxed) {
            return Err(ScanError::Cancelled);
        }
        for (i, r) in read {
            let a = &active[i];
            let (facts, size) = match r {
                Ok(f) => (f, Some(a.size)),
                // A failed read is never cached, so it is tried, and said, again.
                Err(e) => (
                    PluginFacts {
                        name: a.name.clone(),
                        errors: vec![e],
                        ..Default::default()
                    },
                    None,
                ),
            };
            let path = a.path.display().to_string();
            store.write_plugin(
                &PluginFile {
                    name: &a.name,
                    path: &path,
                    size,
                    mtime: a.mtime,
                },
                &facts,
            )?;
        }
    }
    progress(Progress {
        phase: "plugins",
        done: work.len(),
        total: work.len(),
    });

    if cancel.load(Ordering::Relaxed) {
        return Err(ScanError::Cancelled);
    }
    let names: Vec<String> = active.iter().map(|a| a.name.clone()).collect();
    store.retain_plugins(&names)?;
    let rows = store.plugin_rows()?;
    let order: Vec<&PluginRow> = names
        .iter()
        .filter_map(|n| rows.get(&n.to_ascii_lowercase()))
        .collect();
    let pre = prefixes(&order.iter().map(|r| r.light).collect::<Vec<_>>());
    let index: HashMap<String, usize> = order
        .iter()
        .enumerate()
        .map(|(i, r)| (r.name.to_ascii_lowercase(), i))
        .collect();
    let mut map: Vec<[i64; 4]> = vec![];
    for (i, r) in order.iter().enumerate() {
        for e in r.error_text.iter().flat_map(|t| t.lines()) {
            st.problems.push((r.name.clone(), e.to_string()));
        }
        // Read, but the read failed (no size kept).
        if r.size.is_none() {
            let why = r.error_text.as_deref().unwrap_or("not read");
            store.add_missing(MissingKind::Plugin, &r.name, why)?;
        }
        let Some((base, mask)) = pre[i] else {
            let why = "past the load-order limit (254 full / 4096 light plugins): its records are not mapped";
            store.add_missing(MissingKind::Plugin, &r.name, why)?;
            st.problems.push((r.name.clone(), why.into()));
            continue;
        };
        for (idx, m) in r.masters.iter().enumerate() {
            match index.get(&m.to_ascii_lowercase()) {
                Some(&j) => match pre[j] {
                    Some((b, k)) => map.push([r.id, idx as i64, i64::from(b), i64::from(k)]),
                    None => {
                        let of = format!("a master of {}, past the load-order limit", r.name);
                        store.add_missing(MissingKind::Master, m, &of)?;
                        st.problems.push((
                            r.name.clone(),
                            format!("master {m} is past the load-order limit"),
                        ));
                    }
                },
                None => {
                    store.add_missing(
                        MissingKind::Master,
                        m,
                        &format!("a master of {}", r.name),
                    )?;
                    st.problems
                        .push((r.name.clone(), format!("missing master {m}")));
                }
            }
        }
        map.push([
            r.id,
            r.masters.len() as i64,
            i64::from(base),
            i64::from(mask),
        ]);
    }
    let lo: Vec<(i64, i64)> = order
        .iter()
        .enumerate()
        .map(|(i, r)| (r.id, i as i64))
        .collect();
    store.resolve_plugins(&lo, &map)?;
    st.records = store.plugin_record_count()?;
    st.ms = t.elapsed().as_millis() as u64;
    Ok(st)
}
