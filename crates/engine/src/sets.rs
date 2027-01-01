//! GUI set edits and output paths (M3b spec §2.1, DECISIONS P1–P2). Applied after the automatic grouping: edits
//! first (set keys are fixed from then on), output paths second, then outputs are compared for duplicates again.
//! The CLI never sets either.
use crate::discover::InputFile;
use crate::group::{fold, join_key, member_split, TextureSet};
use crate::overrides::KeyIndex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One change to the automatic grouping. Sets are named by id (the set key without the output root in front),
/// files by their `[files]` key (project-relative, compared case-insensitively).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SetEdit {
    /// A new, empty set.
    Create {
        set: String,
    },
    /// The set keeps its members under a new id.
    Rename {
        from: String,
        to: String,
    },
    /// The file leaves its set and joins `to`.
    Move {
        file: String,
        to: String,
    },
    /// The file leaves its set and becomes a set of its own.
    Remove {
        file: String,
    },
    /// The file leaves its set and becomes a set of its own that writes nothing (Note HF1). It groups as `Remove`
    /// does; `prepare` also leaves it out of the `IN-DUPLICATE` comparison.
    NoSet {
        file: String,
    },
    // Note HH1: set `to` also reads the file as one of its helpers; the file stays a member of its own set.
    Share {
        file: String,
        to: String,
    },
}

/// An edit that could not apply: it names a file or set that is not there (it is reported, never fatal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleEdit {
    pub edit: SetEdit,
    pub reason: String,
}

/// The id of a set: its key without the output root in front (`landscape/rock01`). A key not under the root is
/// returned whole.
pub fn set_id(output_root: &Path, key: &str) -> String {
    let root = fold(output_root);
    let root = root.trim_end_matches('/');
    key.strip_prefix(root)
        .and_then(|r| r.strip_prefix('/'))
        .map_or_else(|| key.to_string(), str::to_string)
}

/// A set id as set keys hold it: '/'-separated, Unicode lower case, no leading or trailing '/'.
pub fn fold_id(id: &str) -> String {
    #[cfg(feature = "test-hooks")]
    ID_FOLDS.with(|n| n.set(n.get() + 1));
    id.replace('\\', "/")
        .to_lowercase()
        .trim_matches('/')
        .to_string()
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static ID_FOLDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Tests: the ids folded on this thread so far, two for each comparison.
#[cfg(feature = "test-hooks")]
pub fn id_folds() -> u64 {
    ID_FOLDS.with(std::cell::Cell::get)
}

/// Whether two set ids (or `[files]` keys) name the same thing, as the engine compares them.
pub fn same_id(a: &str, b: &str) -> bool {
    if !a.is_ascii() || !b.is_ascii() {
        return fold_id(a) == fold_id(b);
    }
    #[cfg(feature = "test-hooks")]
    ID_FOLDS.with(|n| n.set(n.get() + 2));
    fn folded(s: &str) -> impl Iterator<Item = u8> + '_ {
        s.trim_matches(['/', '\\']).bytes().map(|b| match b {
            b'\\' => b'/',
            _ => b.to_ascii_lowercase(),
        })
    }
    folded(a).eq(folded(b))
}

/// The key of the set with id `id`: lower-case, '/'-separated, under the output root (as `group_sets_with` builds
/// keys).
pub fn set_key(output_root: &Path, id: &str) -> String {
    join_key(&fold(output_root), &fold_id(id))
}

fn stem_lower(f: &InputFile) -> String {
    f.rel
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

/// Apply `edits` in order. Returns the edits that named something missing; they change nothing. Sets left with no
/// members are dropped (the GUI shows an empty created set from its own file). The result is sorted by key, as
/// `group_sets_with` returns it.
pub fn apply_set_edits(
    sets: &mut Vec<TextureSet>,
    files: &[InputFile],
    root: Option<&Path>,
    output_root: &Path,
    aliases: &BTreeMap<String, String>,
    edits: &[SetEdit],
) -> Vec<StaleEdit> {
    edit_members(sets, files, root, output_root, aliases, edits, None)
}

#[derive(Default)]
pub(crate) struct Changes {
    pub touched: BTreeSet<String>,
    pub moved: BTreeSet<usize>,
    pub renames: Vec<(String, String)>,
}

pub(crate) fn edit_members(
    sets: &mut Vec<TextureSet>,
    files: &[InputFile],
    root: Option<&Path>,
    output_root: &Path,
    aliases: &BTreeMap<String, String>,
    edits: &[SetEdit],
    mut changes: Option<&mut Changes>,
) -> Vec<StaleEdit> {
    if edits.is_empty() {
        return vec![];
    }
    let index = root.map(|root| KeyIndex::new(root, files));
    let file_of = |k: &str| -> Option<usize> { index.as_ref()?.hits(k).first().copied() };
    let pos = |sets: &Vec<TextureSet>, id: &str| {
        let key = set_key(output_root, id);
        sets.iter().position(|s| s.key == key)
    };
    let mut touched: BTreeSet<String> = BTreeSet::new();
    let mut stale = vec![];
    // Note HH3: each share that applied and its set, so a set left with no member of its own reports it.
    let mut shared: Vec<(usize, &SetEdit)> = vec![];
    for e in edits {
        let r: Result<(), String> = match e {
            SetEdit::Create { set } => {
                // Idempotent: a created set whose name the automatic grouping also produced (e.g. after Duplicate
                // source wrote `<set>_rough.png`) is that set.
                if pos(sets, set).is_some() {
                    Ok(())
                } else {
                    sets.push(TextureSet {
                        key: set_key(output_root, set),
                        members: vec![],
                        suffixes: BTreeSet::new(),
                        shared_skin: false,
                        shares: vec![],
                    });
                    Ok(())
                }
            }
            SetEdit::Rename { from, to } => match (pos(sets, from), pos(sets, to)) {
                (None, _) => Err(format!("no set '{from}'")),
                (Some(_), Some(_)) => Err(format!("a set '{to}' already exists")),
                (Some(i), None) => {
                    let name = set_key(output_root, to);
                    if let Some(ch) = changes.as_deref_mut() {
                        ch.renames.push((sets[i].key.clone(), name.clone()));
                    }
                    sets[i].key = name;
                    touched.insert(sets[i].key.clone());
                    Ok(())
                }
            },
            SetEdit::Move { file, to } => match (file_of(file), pos(sets, to)) {
                (None, _) => Err(format!("no file '{file}'")),
                (_, None) => Err(format!("no set '{to}'")),
                (Some(f), Some(t)) => {
                    for s in sets.iter_mut() {
                        if s.members.contains(&f) {
                            touched.insert(s.key.clone());
                            s.members.retain(|&m| m != f);
                        }
                    }
                    if let Some(ch) = changes.as_deref_mut() {
                        ch.moved.insert(f);
                    }
                    sets[t].members.push(f);
                    touched.insert(sets[t].key.clone());
                    Ok(())
                }
            },
            SetEdit::Remove { file } | SetEdit::NoSet { file } => {
                let hits = index.as_ref().map_or(&[][..], |i| i.hits(file));
                // HF2: a no-set key takes every file it names out of its set; Remove takes the first.
                let take = match e {
                    SetEdit::NoSet { .. } => hits.len(),
                    _ => 1,
                };
                for &f in hits.iter().take(take) {
                    if let Some(ch) = changes.as_deref_mut() {
                        ch.moved.insert(f);
                    }
                    for s in sets.iter_mut() {
                        if s.members.contains(&f) {
                            touched.insert(s.key.clone());
                            s.members.retain(|&m| m != f);
                        }
                    }
                    let dir = files[f].output.parent().map(fold).unwrap_or_default();
                    let base = join_key(&dir, &stem_lower(&files[f]));
                    let mut key = base.clone();
                    let mut n = 2;
                    while sets.iter().any(|s| s.key == key) {
                        key = format!("{base}~{n}");
                        n += 1;
                    }
                    touched.insert(key.clone());
                    sets.push(TextureSet {
                        key,
                        members: vec![f],
                        suffixes: BTreeSet::new(),
                        shared_skin: false,
                        shares: vec![],
                    });
                }
                if hits.is_empty() {
                    Err(format!("no file '{file}'"))
                } else {
                    Ok(())
                }
            }
            SetEdit::Share { file, to } => match (file_of(file), pos(sets, to)) {
                (None, _) => Err(format!("no file '{file}'")),
                (_, None) => Err(format!("no set '{to}'")),
                (Some(f), Some(t)) => {
                    let s = &mut sets[t];
                    if !s.members.contains(&f) && !s.shares.contains(&f) {
                        s.shares.push(f);
                        touched.insert(s.key.clone());
                        shared.push((t, e));
                    }
                    Ok(())
                }
            },
        };
        if let Err(reason) = r {
            stale.push(StaleEdit {
                edit: e.clone(),
                reason,
            });
        }
    }
    // A touched set's suffixes come from its members, as `group_sets_with` derives them (a skin `_wet` or `_detail_n` member that
    // `join_skin_wet` / `join_skin_detail` joined keeps its `wet` / `detail_n`).
    // Note HH1: a shared file adds its role, as `predict_suffixes` reads it; one that later joined the set is a member.
    for s in sets.iter_mut().filter(|s| touched.contains(&s.key)) {
        refresh(s, files, aliases);
    }
    for (t, e) in shared {
        if let (true, SetEdit::Share { to, .. }) = (sets[t].members.is_empty(), e) {
            stale.push(StaleEdit {
                edit: e.clone(),
                reason: format!("set '{to}' has no texture of its own"),
            });
        }
    }
    sets.retain(|s| !s.members.is_empty());
    sets.sort_by(|a, b| a.key.cmp(&b.key));
    if let Some(ch) = changes {
        ch.touched = touched;
    }
    stale
}

/// The paths of the files `edits` mark `NoSet` (a key naming no file is the stale edit `apply_set_edits` reports).
pub(crate) fn no_set_paths(
    files: &[InputFile],
    root: Option<&Path>,
    edits: &[SetEdit],
) -> BTreeSet<PathBuf> {
    let Some(root) = root else {
        return BTreeSet::new();
    };
    // No index without a `NoSet` edit to look up.
    if !edits.iter().any(|e| matches!(e, SetEdit::NoSet { .. })) {
        return BTreeSet::new();
    }
    visit!(NoSetFiles, files.len());
    let index = KeyIndex::new(root, files);
    edits
        .iter()
        .filter_map(|e| match e {
            SetEdit::NoSet { file } => {
                Some(index.hits(file).iter().map(|&i| files[i].path.clone()))
            }
            _ => None,
        })
        .flatten()
        .collect()
}

/// Note HF1: whether `[project] no_set` key `key` names the file at project-relative path `rel`: the `[files]` rule
/// (the path, or the path without its last extension, case-insensitively). Every file a key names is in no set.
pub fn no_set_names(key: &str, rel: &str) -> bool {
    crate::overrides::KeyForms::of(rel).matches(key)
}

/// What an explicit output path applies to (DECISIONS P1).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputKey {
    /// A source file, by its `[files]` key.
    File(String),
    /// A packed output of a set: the set id and the recipe suffix (`rmaos`, `rfaos`, `p`, `m`).
    Packed { set: String, suffix: String },
}

/// Whether `rel` stays under the folder it is joined to: relative, with no `..`, root or drive part.
fn stays_under(rel: &Path) -> bool {
    use std::path::Component;
    !rel.is_absolute()
        && rel
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Give each file named by an `OutputKey::File` (`one_file`) the output `output_root/<path>`. Keys that match no file are
/// ignored (the GUI computes them from the previous plan; a vanished file is reported by its set edit, if any), and
/// so are paths that would leave the output root (absolute, or with `..`). Returns the output each file of `prefixed` had
/// before, by its input path (Note RL9).
pub fn apply_output_paths(
    files: &mut [InputFile],
    root: Option<&Path>,
    output_root: &Path,
    paths: &BTreeMap<OutputKey, PathBuf>,
    prefixed: &BTreeSet<OutputKey>,
) -> BTreeMap<PathBuf, PathBuf> {
    let mut before = BTreeMap::new();
    let Some(root) = root.filter(|_| !paths.is_empty()) else {
        return before;
    };
    let index = KeyIndex::new(root, files);
    for (k, rel) in paths.iter().filter(|(_, rel)| stays_under(rel)) {
        let OutputKey::File(key) = k else { continue };
        for &i in one_file(root, files, index.hits(key), key) {
            let from = std::mem::replace(&mut files[i].output, output_root.join(rel));
            if prefixed.contains(k) {
                before.insert(files[i].path.clone(), from);
            }
        }
    }
    before
}

/// Match changed Also keys exactly as `apply_output_paths` does, even for a removed prefix.
pub(crate) fn changed_files(
    files: &[InputFile],
    root: &Path,
    keys: &BTreeSet<String>,
) -> BTreeSet<usize> {
    let index = KeyIndex::new(root, files);
    keys.iter()
        .flat_map(|key| one_file(root, files, index.hits(key), key))
        .copied()
        .collect()
}

/// The file of `hits` whose project-relative path is `key`, else all of them. A key also names a file whose name without
/// its last extension it is (`wall_n.png` and `wall_n.png.tga`): one output path for both would make them duplicates.
fn one_file<'a>(root: &Path, files: &[InputFile], hits: &'a [usize], key: &str) -> &'a [usize] {
    let named = |i: &&usize| {
        let rel = crate::overrides::project_rel(root, &files[**i]);
        rel.is_some_and(|r| r.to_lowercase() == key.to_lowercase())
    };
    let exact = hits.iter().filter(|_| hits.len() > 1).find(named);
    exact.map_or(hits, std::slice::from_ref)
}

/// The packed-output paths by (set key, recipe suffix), absolute, for `plan_packing`: set keys under `output_root`,
/// paths under `paths_root` (Note HQ1: the export folder). A path that would leave it is ignored, as in
/// `apply_output_paths`.
pub fn packed_outputs(
    output_root: &Path,
    paths_root: &Path,
    paths: &BTreeMap<OutputKey, PathBuf>,
) -> BTreeMap<(String, String), PathBuf> {
    paths
        .iter()
        .filter(|(_, rel)| stays_under(rel))
        .filter_map(|(k, rel)| match k {
            OutputKey::Packed { set, suffix } => Some((
                (set_key(output_root, set), suffix.to_lowercase()),
                paths_root.join(rel),
            )),
            OutputKey::File(_) => None,
        })
        .collect()
}

pub(crate) fn refresh(s: &mut TextureSet, files: &[InputFile], aliases: &BTreeMap<String, String>) {
    s.members.sort_unstable();
    let members = &s.members;
    s.shares.retain(|i| !members.contains(i));
    let suffixes = s
        .members
        .iter()
        .filter_map(|&i| member_split(&stem_lower(&files[i]), s, aliases).suffix)
        .chain(
            s.shares
                .iter()
                .filter_map(|&i| crate::pack::plan::raw_role(&files[i]).map(|r| r.id().to_owned())),
        )
        .collect();
    s.suffixes = suffixes;
}
