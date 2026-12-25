//! Note RG6: a slot path that no output of the project is written to, while the project writes one file of that name
//! somewhere else. The set editor offers that file, and Problems too once a scan shows that nothing is at the path.
use super::cs_pbr::Supply;
use super::sets::{member_output_key, output_roots, projected_slot, views};
use super::txst_map::slot_path_key;
use super::{cached, AppModel};
use engine::manifest::Manifest;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, PathBuf};
use std::sync::Arc;

/// The one file of the project with the name a slot's path ends in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathHint {
    /// The item that writes it, its file name, and the game path it is written to.
    pub item: String,
    pub name: String,
    pub now: String,
    /// A finished scan has no file at the slot's path, and neither has the export.
    pub missing: bool,
}

/// The hints by set id and game slot.
pub type PathHints = BTreeMap<String, BTreeMap<u8, PathHint>>;

/// The hints of the current plan, scan and export (built with `problems`, so an unchanged frame builds nothing).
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
        let exported = || in_export(m, &roots, &norm);
        let missing = match m.scan_supply(&norm) {
            Supply::Unknown => false,
            Supply::Nothing => !exported(),
            // The one loose copy can be this project's own, from an export since cleaned up.
            Supply::Loose(_) if exported() => false,
            Supply::Loose(root) if !root.join(&norm).is_file() => true,
            Supply::Loose(_) | Supply::Other => continue,
        };
        let hint = PathHint {
            item: item.to_string(),
            name: file_name(now).to_string(),
            now: now.clone(),
            missing,
        };
        out.entry(v.id.clone()).or_default().insert(n, hint);
    }
    out
}

/// Whether a file is at game path `norm` in an output folder: under it, under a mod folder in it that an export wrote to
/// (`mod_a\textures\…`), or in it when it is itself a `textures` folder.
fn in_export(m: &AppModel, roots: &[PathBuf; 2], norm: &str) -> bool {
    let inner = norm.strip_prefix("textures/").unwrap_or(norm);
    let at = |root: &PathBuf| root.join(norm).is_file() || root.join(inner).is_file();
    // An export that runs is still writing, and its record with it.
    m.export.running.is_some()
        || roots.iter().any(at)
        || (mod_folders(m, roots).iter()).any(|f| f.join(norm).is_file())
}

/// The output folders of one revision of the export, and `mod_folders`' answer for them.
pub(super) type ModFolders = (u64, PathBuf, [PathBuf; 2], Arc<BTreeSet<PathBuf>>);

/// The folders in `roots` that hold the `textures` folder of an exported file, by the exports' own record: a file is
/// written under each `mod_a\textures` its source is under. Read once per export: the record holds every output.
fn mod_folders(m: &AppModel, roots: &[PathBuf; 2]) -> Arc<BTreeSet<PathBuf>> {
    let (revision, prefix) = (m.export.revision, m.plan_prefix());
    if let Some((r, p, at, found)) = &*m.export_mods.borrow() {
        if (*r, p, at) == (revision, &prefix, roots) {
            return found.clone();
        }
    }
    let mut found = BTreeSet::new();
    for root in roots {
        let base = root.join(&prefix);
        let written = Manifest::at(&base).read().unwrap_or_default();
        for e in written.values() {
            let file = prefix.join(&e.output);
            let is_textures = |c: &Component| c.as_os_str().eq_ignore_ascii_case("textures");
            let above = file.components().take_while(|c| !is_textures(c)).count();
            if above > 0 && above < file.components().count() {
                found.insert(root.join(file.components().take(above).collect::<PathBuf>()));
            }
        }
    }
    let found = Arc::new(found);
    let key = (revision, prefix, roots.clone(), found.clone());
    *m.export_mods.borrow_mut() = Some(key);
    found
}
