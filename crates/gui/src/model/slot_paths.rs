//! Note RG6: a slot path that no output of the project is written to, while the project writes one file of that name
//! somewhere else. The set editor offers that file, and Problems too once a scan shows that nothing is at the path.
use super::cs_pbr::Supply;
use super::sets::{member_output_key, output_roots, projected_slot, views};
use super::txst_map::slot_path_key;
use super::{cached, AppModel};
use engine::manifest::Manifest;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// The one file of the project with the name a slot's path ends in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathHint {
    /// The item that writes it, its file name, and the game path it is written to.
    pub item: String,
    pub name: String,
    pub now: String,
    /// The path the slot has.
    pub stored: String,
    /// Proven: a scan of this session that read every folder and archive has no file at the slot's path, and neither has
    /// the export.
    pub missing: bool,
}

/// The hints by set id and game slot.
pub type PathHints = BTreeMap<String, BTreeMap<u8, PathHint>>;

/// The hints of the current plan, scan and export (built with `problems`, so an unchanged frame builds nothing). A file
/// put at a path or taken away outside Tessalith shows after the next of the three; `still_offered` looks again.
pub fn path_hints(m: &AppModel) -> Arc<PathHints> {
    let inner = super::bottom::problems_inner(m);
    cached(
        m,
        |c| {
            let (k, h) = c.path_hints.as_ref()?;
            (*k == inner).then(|| h.clone())
        },
        |c, h| c.path_hints = Some((inner, h)),
        || Arc::new(build(m)),
    )
}

/// Whether what `offer` said of slot `n` of `set` when its row was drawn is still so, looked up anew. What does not hold
/// any more is forgotten, so the rows are made again.
pub(super) fn still_offered(m: &AppModel, set: &str, n: u8, offer: &PathHint) -> bool {
    let now = build(m).remove(set).and_then(|mut s| s.remove(&n));
    let holds = now.is_some_and(|h| {
        PathHint {
            missing: h.missing && offer.missing,
            ..h
        } == *offer
    });
    if !holds {
        for cache in [&m.views, &m.whole_views] {
            let mut c = cache.borrow_mut();
            c.path_hints = None;
            c.problems = None;
            c.flagged = None;
        }
        m.whole_cache.take();
    }
    holds
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn build(m: &AppModel) -> PathHints {
    let views = views(m);
    let mut out = PathHints::new();
    let mut texts = (views.iter())
        .flat_map(|v| v.linked.iter().map(move |(n, l)| (v, *n, l)))
        .filter(|(_, _, l)| l.item.is_none() && l.broken.is_none())
        .peekable();
    if texts.peek().is_none() {
        return out;
    }
    let roots = output_roots(m);
    // By folded file name: the output, or `None` when two items write that name.
    let mut by_name: HashMap<String, Option<(&str, String)>> = HashMap::new();
    for v in views.iter() {
        for it in v.members.iter().filter_map(|k| m.item(k)) {
            let Some(p) = projected_slot(m, &roots, it, member_output_key(v, it).as_ref()) else {
                continue;
            };
            by_name
                .entry(file_name(&p).to_ascii_lowercase())
                .and_modify(|e| {
                    if e.as_ref().is_some_and(|(k, _)| *k != it.key) {
                        *e = None;
                    }
                })
                .or_insert_with(|| Some((&it.key, p)));
        }
    }
    for (v, n, l) in texts {
        let one = by_name.get(&file_name(&l.path).to_ascii_lowercase());
        let Some(Some((item, now))) = one else {
            continue;
        };
        let norm = slot_path_key(&l.path).replace('\\', "/");
        let gone = || m.scan_read_all() && in_export(m, &roots, &norm) == Some(false);
        let missing = match m.scan_supply(&norm) {
            Supply::Unknown => false,
            Supply::Nothing => gone(),
            Supply::Loose(root) => match file_at(&root.join(&norm)) {
                // The one loose copy can be this project's own, from an earlier export.
                Some(true) if in_export(m, &roots, &norm) == Some(true) => false,
                Some(true) => continue,
                Some(false) => gone(),
                None => false,
            },
            Supply::Other => continue,
        };
        let hint = PathHint {
            item: item.to_string(),
            name: file_name(now).to_string(),
            now: now.clone(),
            stored: l.path.clone(),
            missing,
        };
        out.entry(v.id.clone()).or_default().insert(n, hint);
    }
    out
}

/// Whether the scan behind `report` read every mod and archive for its textures. `problems` has no kinds: a mesh that
/// would not parse is named by its game path (`meshes/…`) and hides no texture, anything else is a folder or an archive
/// that could not be opened.
pub(super) fn read_everything(report: &modscan::scan::Report) -> bool {
    let mesh = |(at, _): &(String, String)| at.starts_with("meshes/");
    !report.tainted && report.missing_mods.is_empty() && report.problems.iter().all(mesh)
}

/// Whether a file is at `path`; `None` when the system can't say, which proves nothing.
fn file_at(path: &Path) -> Option<bool> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    match std::fs::metadata(path) {
        Ok(at) => Some(at.is_file()),
        Err(e) => matches!(e.kind(), NotFound | NotADirectory).then_some(false),
    }
}

/// Whether a file is at game path `norm` in an output folder: under it, under a mod folder in it that an export wrote to
/// (`mod_a\textures\…`), or in it when it is itself a `textures` folder. `None` when that can't be told.
fn in_export(m: &AppModel, roots: &[PathBuf; 2], norm: &str) -> Option<bool> {
    // An export that runs is still writing, and its record with it.
    if m.export.running.is_some() {
        return None;
    }
    let inner = norm.strip_prefix("textures/").unwrap_or(norm);
    let mut known = true;
    let mut at = |path: PathBuf| {
        let found = file_at(&path);
        known &= found.is_some();
        found == Some(true)
    };
    let found = (roots.iter()).any(|r| at(r.join(norm)) || at(r.join(inner)))
        || mod_folders(m, roots)?.iter().any(|f| at(f.join(norm)));
    (found || known).then_some(found)
}

/// The output folders of one revision of the export, and `mod_folders`' answer for them.
pub(super) type ModFolders = (u64, PathBuf, [PathBuf; 2], Option<Arc<BTreeSet<PathBuf>>>);

/// The folders in `roots` that hold the `textures` folder of an exported file, by the exports' own record: a file is
/// written under each `mod_a\textures` its source is under. Read once per export: the record holds every output. `None`
/// when a record can't be read.
fn mod_folders(m: &AppModel, roots: &[PathBuf; 2]) -> Option<Arc<BTreeSet<PathBuf>>> {
    let (revision, prefix) = (m.export.revision, m.plan_prefix());
    if let Some((r, p, at, found)) = &*m.export_mods.borrow() {
        if (*r, p, at) == (revision, &prefix, roots) {
            return found.clone();
        }
    }
    let found = recorded_folders(&prefix, roots).ok().map(Arc::new);
    let key = (revision, prefix, roots.clone(), found.clone());
    *m.export_mods.borrow_mut() = Some(key);
    found
}

/// `mod_folders`, read; `prefix` is the plan's folder between an output folder and its record.
fn recorded_folders(prefix: &Path, roots: &[PathBuf; 2]) -> std::io::Result<BTreeSet<PathBuf>> {
    let mut found = BTreeSet::new();
    for root in roots {
        let written = Manifest::at(&root.join(prefix)).read()?;
        for e in written.values() {
            let file = prefix.join(&e.output);
            let is_textures = |c: &Component| c.as_os_str().eq_ignore_ascii_case("textures");
            let above = file.components().take_while(|c| !is_textures(c)).count();
            if above > 0 && above < file.components().count() {
                found.insert(root.join(file.components().take(above).collect::<PathBuf>()));
            }
        }
    }
    Ok(found)
}
