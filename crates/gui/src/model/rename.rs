//! M6 Track F3b (spec §4, §5, §7): the rename dialog's model. Inputs mode gives files an `[inputs]` alias in
//! `sdc.toml` (the file on disk is never touched); Outputs mode gives CS PBR sets a new output base name or path
//! (their PGPatcher `rename`, Note HJ). One pure plan, `plan_rename`, feeds both the preview and Apply.
use super::items::{ItemKind, TextureItem};
use super::sets::{
    item_output_key_in, member_tail, output_candidates, packed_owners, rename_value,
    renamed_prefix, slot_of, views, SetView, Tails,
};
use super::txst_map::record_entries;
use super::{AppModel, Dialog};
use crate::pgp::prefix::{check_file_name, prefix_of, strip_lead};
use crate::project::{keys_of, without_ext, AliasEdit};
use crate::sets_doc::SetMoves;
use engine::discover::{canonicalise_outputs, read_as_name, InputFile, InputKind};
use engine::sets::{fold_id, OutputKey};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenameMode {
    /// `[inputs]` aliases: the files are read under the new names.
    #[default]
    Inputs,
    /// Output base names per set.
    Outputs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Case {
    #[default]
    Keep,
    Lower,
    Upper,
}

/// What the dialog does to each base name, in this order: find and replace, prefix, suffix, case (D4).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Recipe {
    pub find: String,
    pub replace: String,
    /// `find` is a regular expression (the `regex` crate: linear time, `$1` and `${name}` in `replace`).
    pub regex: bool,
    pub prefix: String,
    pub suffix: String,
    pub case: Case,
    /// The recipe runs over the folders and the base name, not the base name alone (the map suffix and the extension
    /// still stay). Outputs: over the set's output base path, which a PGPatcher `rename` path moves (HJ5).
    pub path: bool,
}

impl Recipe {
    fn compile(&self) -> Result<Option<Regex>, String> {
        if !self.regex || self.find.is_empty() {
            return Ok(None);
        }
        Regex::new(&self.find)
            .map(Some)
            .map_err(|e| format!("pattern: {e}"))
    }

    /// `base` after the recipe, and whether Find matched it (always true with an empty Find).
    fn apply(&self, re: Option<&Regex>, base: &str) -> (String, bool) {
        let (replaced, matched) = match re {
            Some(re) => (
                re.replace_all(base, self.replace.as_str()).into_owned(),
                re.is_match(base),
            ),
            None if self.find.is_empty() => (base.to_string(), true),
            None => (
                base.replace(&self.find, &self.replace),
                base.contains(&self.find),
            ),
        };
        let joined = format!("{}{replaced}{}", self.prefix, self.suffix);
        let out = match self.case {
            Case::Keep => joined,
            Case::Lower => joined.to_lowercase(),
            Case::Upper => joined.to_uppercase(),
        };
        (out, matched)
    }
}

/// The open dialog: what it renames and how.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenameDialog {
    pub mode: RenameMode,
    /// Item keys (Inputs) or set ids (Outputs), in the selection's order.
    pub keys: Vec<String>,
    pub recipe: Recipe,
    /// Rows left out of Apply.
    pub exclude: BTreeSet<String>,
    /// Rows typed by hand: a whole project-relative path (Inputs) or a base name or base path (Outputs).
    pub typed: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameRow {
    /// The item key (Inputs) or the set id (Outputs).
    pub key: String,
    /// Inputs: the path the file is read as now. Outputs: the set's output base path now, under the export folder
    /// (`textures/pbr/armor/wall`, HJ9).
    pub old: String,
    pub new: String,
    /// Inputs: the name's map suffix before and after ("colour" for none), so a newly read `_n` shows.
    pub kind: Option<(String, String)>,
    /// The output after Apply (Outputs: the first one, with how many more).
    pub output: String,
    pub included: bool,
    /// Find matched this row's base name.
    pub matched: bool,
    /// Why this row cannot be applied; any on an included row blocks Apply.
    pub problem: Option<String>,
    pub warning: Option<String>,
    /// Why this row is never written ("skipped (locked)").
    pub skipped: Option<String>,
}

impl RenameRow {
    /// The row's last column: why it is skipped, else, while it is ticked, its problem or its warning.
    pub fn note(&self) -> Option<&str> {
        let ticked = self.problem.as_deref().or(self.warning.as_deref());
        self.skipped.as_deref().or(ticked.filter(|_| self.included))
    }

    /// Apply writes this row.
    pub fn writes(&self) -> bool {
        self.included && self.skipped.is_none() && self.problem.is_none() && self.new != self.old
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenamePlan {
    pub rows: Vec<RenameRow>,
    /// Nothing applies: the recipe is wrong (an invalid pattern, no rows) or a file the rename writes is read-only
    /// (rows kept; Note NW9).
    pub error: Option<String>,
    /// Some row shows a note (`RenameRow::note`); kept here, as the dialog asks each frame.
    pub has_notes: bool,
}

impl RenamePlan {
    /// "N of M matched", over the rows that can change.
    pub fn matched(&self) -> (usize, usize) {
        let live = self.rows.iter().filter(|r| r.skipped.is_none());
        let (mut n, mut m) = (0, 0);
        for r in live {
            m += 1;
            n += usize::from(r.matched);
        }
        (n, m)
    }

    /// Apply is enabled: no recipe error, no problem on an included row, and something to write.
    pub fn can_apply(&self) -> bool {
        self.error.is_none()
            && self
                .rows
                .iter()
                .all(|r| !r.included || r.skipped.is_some() || r.problem.is_none())
            && self.rows.iter().any(RenameRow::writes)
    }
}

/// The plan the dialog last drew, with what it was made from (`AppModel::rename_plan_cached`).
pub(crate) struct PlanCache {
    key: (super::ViewKey, u64),
    dialog: RenameDialog,
    plan: Arc<RenamePlan>,
    selection: super::Selection,
    selection_rev: u64,
    outputs: bool,
}

const PACKED: &str = "skipped (a packed output has no file of its own)";
const LOCKED: &str = "skipped (locked)";

/// The tail a name ends in, as the kind column shows it: `_n`, `_normal`, a skin set's `_wet`, or "colour".
fn role_of(stem: &str, tails: Tails, aliases: &BTreeMap<String, String>) -> String {
    match member_tail(stem, tails, aliases) {
        "" => "colour".into(),
        t => t.to_string(),
    }
}

pub(crate) fn split_path(p: &str) -> (&str, &str) {
    match p.rfind('/') {
        Some(i) => (&p[..i + 1], &p[i + 1..]),
        None => ("", p),
    }
}

pub(crate) fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i + 1..]),
        _ => (name, ""),
    }
}

pub(super) fn lower(p: &str) -> String {
    p.replace('\\', "/").to_lowercase()
}

/// The key of `found`, those of `file` in the engine's order, that gives it the name `read` it is read under.
fn key_in_use<'a>(
    found: &[&'a (String, Option<String>)],
    read: Option<&String>,
    file: &str,
) -> Option<&'a String> {
    let read = Path::new(read?);
    let gives = |alias: &Option<String>| {
        let name = alias.as_ref().and_then(|a| read_as_name(a, file).ok());
        name.is_some_and(|n| Path::new(&n) == read)
    };
    found.iter().find(|(_, a)| gives(a)).map(|(k, _)| k)
}

/// A file read as `rel`, for the engine's own naming rules.
fn input_file(rel: &str) -> InputFile {
    InputFile {
        path: PathBuf::from(rel),
        rel: PathBuf::from(rel),
        game_path: String::new(),
        output: PathBuf::from(rel).with_extension("dds"),
        kind: InputKind::Image,
        real_rel: None,
    }
}

/// The output path the engine gives a file read as `rel` (Skyrim suffix names and the preset's `aliases` applied).
pub(crate) fn input_output(rel: &str, aliases: &BTreeMap<String, String>) -> String {
    let mut f = [input_file(rel)];
    canonicalise_outputs(&mut f, aliases);
    f[0].output.to_string_lossy().replace('\\', "/")
}

thread_local! {
    // Per thread: tests run side by side, each drawing on its own thread.
    static PLANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How often this thread ran `plan_rename` (tests: the dialog plans once per change, not once per frame).
#[cfg(feature = "test-hooks")]
pub fn plan_calls() -> usize {
    PLANS.get()
}

/// F3b spec §4: every row of the dialog for `d`, with its checks. Pure: reads the model, writes nothing.
pub fn plan_rename(m: &AppModel, d: &RenameDialog) -> RenamePlan {
    #[cfg(feature = "test-hooks")]
    PLANS.set(PLANS.get() + 1);
    let re = match d.recipe.compile() {
        Ok(re) => re,
        Err(e) => {
            return RenamePlan {
                rows: vec![],
                error: Some(e),
                has_notes: false,
            }
        }
    };
    let include = |rows: &mut Vec<RenameRow>| {
        for r in rows {
            r.included = !d.exclude.contains(&r.key);
        }
    };
    let sets_read_only = m.sets_doc.as_ref().is_some_and(|s| s.read_only());
    let project_read_only = m.toml_unusable();
    let rows = match d.mode {
        RenameMode::Inputs => {
            let mut rows = input_rows(m, d, re.as_ref());
            include(&mut rows);
            renamed_slots(m, &mut rows);
            input_collisions(m, &mut rows);
            rows
        }
        RenameMode::Outputs => {
            let views = views(m);
            let owned = output_candidates(m, &views);
            let (mut rows, paths) = output_rows(m, d, re.as_ref(), &views, &owned);
            include(&mut rows);
            output_collisions(m, &mut rows, &paths, &views, &owned);
            rows
        }
    };
    // Note NW9: the rows stay, so the user sees what would change; Apply is off and the dialog says why.
    let error = match (project_read_only, sets_read_only) {
        (true, true) => Some("sdc.toml and sdc-project.toml are read-only".to_string()),
        (true, false) => Some("sdc.toml is read-only".to_string()),
        (false, true) => Some(super::sets::READ_ONLY.to_string()),
        (false, false) => m.renaming().map(String::from),
    };
    RenamePlan {
        has_notes: rows.iter().any(|r| r.note().is_some()),
        rows,
        error,
    }
}

fn row(key: &str, old: String) -> RenameRow {
    RenameRow {
        key: key.to_string(),
        new: old.clone(),
        old,
        kind: None,
        output: String::new(),
        included: true,
        matched: false,
        problem: None,
        warning: None,
        skipped: None,
    }
}

/// A pin also protects a loose image when the output is packed.
fn locked_slots<'a>(m: &AppModel, views: &'a [SetView]) -> std::collections::HashSet<&'a str> {
    let mut out = std::collections::HashSet::new();
    for v in views
        .iter()
        .filter(|v| !v.locks.is_empty() || v.extras.is_some())
    {
        for k in &v.members {
            let Some(item) = m.item(k) else {
                continue;
            };
            if item
                .extra
                .map(super::sets::SlotKind::Extra)
                .or_else(|| slot_of(item))
                .is_some_and(|kind| v.locked(kind))
            {
                out.insert(k.as_str());
            }
        }
    }
    out
}

/// The index of the first set per folded id (`same_id`'s fold); the first one wins, as a front-to-back search did.
fn first_by_id(views: &[SetView]) -> HashMap<String, usize> {
    let mut out = HashMap::with_capacity(views.len());
    for (i, v) in views.iter().enumerate() {
        out.entry(fold_id(&v.id)).or_insert(i);
    }
    out
}

fn group_role(suffix: Option<&str>) -> String {
    match suffix {
        Some("") => "the bare file".into(),
        Some(s) => s.into(),
        None => "extra map".into(),
    }
}
fn renamed_slots(m: &AppModel, rows: &mut [RenameRow]) {
    let endings = if m.has_target_slots() && rows.iter().any(RenameRow::writes) {
        match m.renamed_endings(rows) {
            Ok(endings) => endings,
            Err(why) => {
                for r in rows.iter_mut().filter(|r| r.writes()) {
                    r.problem = Some(why.clone());
                }
                return;
            }
        }
    } else {
        BTreeMap::new()
    };
    for r in rows {
        let Some((old, new)) = &mut r.kind else {
            continue;
        };
        if let Some(end) = endings.get(&r.key) {
            let (dir, name) = split_path(&r.new);
            let stem = split_ext(name).0;
            if let Some(base) = stem.get(..stem.len().saturating_sub(end.len())) {
                *new = group_role(Some(end));
                r.output = format!("{dir}{base}{end}.dds");
            }
        }
        if r.problem.is_none() && old != new {
            r.warning = Some(format!("read as {new} now (was {old})"));
        }
    }
}
fn input_rows(m: &AppModel, d: &RenameDialog, re: Option<&Regex>) -> Vec<RenameRow> {
    let views = views(m);
    let locked = locked_slots(m, &views);
    // The members of skin and landscape sets: their `_wet` and `_detail_n` are tails (`member_tail`).
    let groups = m.has_shader_groups().then(|| m.view_index());
    let tails_of: HashMap<&str, Tails> = views
        .iter()
        .filter(|v| v.tails() != Tails::Plain)
        .flat_map(|v| v.members.iter().map(|k| (k.as_str(), v.tails())))
        .collect();
    let mut out = vec![];
    for key in &d.keys {
        let tails = tails_of.get(key.as_str()).copied().unwrap_or(Tails::Plain);
        let Some(it) = m.item(key) else { continue };
        let current = m
            .read_as_of(key)
            .map_or_else(|| key.clone(), |a| a.replace('\\', "/"));
        let mut r = row(key, current.clone());
        if it.kind == ItemKind::Packed {
            r.skipped = Some(PACKED.into());
            out.push(r);
            continue;
        }
        if locked.contains(key.as_str()) {
            r.skipped = Some(LOCKED.into());
        }
        let real_ext = split_ext(split_path(key).1).1.to_string();
        let (dir, name) = split_path(&current);
        let stem = split_ext(name).0;
        let group = groups
            .as_ref()
            .and_then(|idx| idx.of_member(key))
            .filter(|v| v.is_group());
        let suffix = it
            .extra_tail(m, stem)
            .or_else(|| group.and_then(|v| v.group_suffix(v.incoming(m, it)?)))
            .filter(|end| {
                stem.get(stem.len().saturating_sub(end.len())..)
                    .is_some_and(|s| s.eq_ignore_ascii_case(end))
            });
        let tail = suffix.map_or_else(
            || member_tail(stem, tails, &m.suffix_aliases),
            |end| &stem[stem.len() - end.len()..],
        );
        let base = &stem[..stem.len() - tail.len()];
        let new = match d.typed.get(key) {
            Some(t) => {
                let t = t.trim().replace('\\', "/");
                let t = t.trim_start_matches("./").to_string();
                let (_, tname) = split_path(&t);
                if split_ext(tname).1.is_empty() && !real_ext.is_empty() {
                    format!("{t}.{real_ext}")
                } else {
                    t
                }
            }
            None if d.recipe.path => {
                let (p, matched) = d.recipe.apply(re, &format!("{dir}{base}"));
                r.matched = matched;
                format!("{p}{tail}.{real_ext}")
            }
            None => {
                let (b, matched) = d.recipe.apply(re, base);
                r.matched = matched;
                format!("{dir}{b}{tail}.{real_ext}")
            }
        };
        if d.typed.contains_key(key) {
            r.matched = true;
        }
        let new_stem = split_ext(split_path(&new).1).0.to_string();
        let aliases = &m.suffix_aliases;
        let old = if group.is_some() || it.extra.is_some() {
            group_role(suffix)
        } else {
            role_of(stem, tails, aliases)
        };
        r.kind = Some((old, role_of(&new_stem, tails, aliases)));
        r.output = input_output(&new, aliases);
        r.problem = input_problem(&new, &real_ext);
        r.new = new;
        out.push(r);
    }
    out
}

fn input_problem(new: &str, real_ext: &str) -> Option<String> {
    if new.starts_with('/') || new.as_bytes().get(1) == Some(&b':') {
        return Some("a path relative to the folder holding sdc.toml".into());
    }
    for part in new.split('/') {
        if part == ".." {
            return Some("cannot leave the folder holding sdc.toml (..)".into());
        }
        if let Err(e) = check_file_name(part, "name") {
            return Some(e.0);
        }
    }
    let ext = split_ext(split_path(new).1).1;
    if !ext.eq_ignore_ascii_case(real_ext) {
        return Some(format!(
            "keeps the file's own extension (.{real_ext}, not .{ext})"
        ));
    }
    if split_ext(split_path(new).1).0.is_empty() {
        return Some("names no file".into());
    }
    None
}

/// Two files read under one name, or a name another file has on disk, block (the engine would refuse the alias).
fn input_collisions(m: &AppModel, rows: &mut [RenameRow]) {
    let changing: BTreeSet<String> = rows
        .iter()
        .filter(|r| r.writes())
        .map(|r| r.key.clone())
        .collect();
    // Real paths of every file, and the current name of every file this batch leaves alone.
    let mut taken: BTreeMap<String, String> = BTreeMap::new();
    for it in m.items.iter().filter(|i| i.kind != ItemKind::Packed) {
        taken.insert(lower(&it.key), it.key.clone());
        if !changing.contains(&it.key) {
            if let Some(a) = m.read_as_of(&it.key) {
                taken.insert(lower(&a), it.key.clone());
            }
        }
    }
    // A raw twin (Note HE7) and a kept DDS write nothing. A duplicate has no job either, but the engine counts its
    // output.
    let writes_output = |i: &TextureItem| !i.job_key.is_empty() && !i.kept_dds();
    // #19: outputs of every file this batch leaves alone (an `output_name` can point one anywhere).
    let writes: BTreeMap<String, String> = m
        .items
        .iter()
        .filter(|i| writes_output(i) && !changing.contains(&i.key))
        .map(|i| (lower(&i.job_key.replace('\\', "/")), i.key.clone()))
        .collect();
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut seen_out: BTreeMap<String, String> = BTreeMap::new();
    for r in rows.iter_mut().filter(|r| r.writes()) {
        let l = lower(&r.new);
        // A file that writes nothing can have any free name, whoever writes that output.
        let writer = m.item(&r.key).is_some_and(writes_output);
        if let Some(other) = taken.get(&l).filter(|o| **o != r.key) {
            r.problem = Some(format!("{other} already has this name"));
        } else if let Some(other) = writes.get(&lower(&r.output)).filter(|_| writer) {
            r.problem = Some(format!("{other} already writes {}", r.output));
        } else if let Some(other) = seen.get(&l) {
            r.problem = Some(format!("{other} is renamed to this name too"));
        } else if !writer {
            // Its name is still taken; it shares no output.
            seen.insert(l, r.key.clone());
        } else if let Some(other) = seen_out.get(&lower(&r.output)) {
            // Different names (a.png, b.tga), one output (x.dds).
            r.problem = Some(format!("{other} is renamed to write {} too", r.output));
        } else {
            seen.insert(l, r.key.clone());
            seen_out.insert(lower(&r.output), r.key.clone());
        }
    }
}

/// Outputs mode (Note HJ5, HJ9): every row in the export folder's frame. The old value is the set's prefix with `/`;
/// the new one is the recipe over its last component, or over the whole path with Whole path ticked; its outputs are
/// that prefix with each suffix the set writes; `new` is the prefix it resolves to, so a no-op path writes nothing. A
/// set whose own `rename` is refused shows it with the refusal, and is planned from its unrenamed prefix so a new
/// name repairs it. Also returns each row's new output paths, for `output_collisions`.
fn output_rows(
    m: &AppModel,
    d: &RenameDialog,
    re: Option<&Regex>,
    views: &[SetView],
    owned: &[(String, OutputKey, PathBuf)],
) -> (Vec<RenameRow>, Vec<Vec<String>>) {
    let index = first_by_id(views);
    // The rows' sets whose `rename` is refused, planned without it (a set with no prefix has no outputs).
    let refused: Vec<usize> = d
        .keys
        .iter()
        .filter_map(|id| index.get(&fold_id(id)).copied())
        .filter(|&i| views[i].prefix.is_none() && views[i].own_prefix)
        .collect();
    let unrenamed = (!refused.is_empty()).then(|| {
        let u: Vec<SetView> = views
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let mut v = v.clone();
                if refused.contains(&i) && v.settings.remove("rename").is_some() {
                    v.prefix = prefix_of(&v.settings, v.path_match()).ok();
                }
                v
            })
            .collect();
        let o = output_candidates(m, &u);
        (u, o)
    });
    let (tv, to) = match &unrenamed {
        Some((u, o)) => (u.as_slice(), o.as_slice()),
        None => (views, owned),
    };
    let tails = output_tails(tv, to);
    let (mut out, mut paths) = (vec![], vec![]);
    for id in &d.keys {
        let Some(&at) = index.get(&fold_id(id)) else {
            continue;
        };
        let v = &views[at];
        let (Some(prefix), Some(tails)) = (&tv[at].prefix, tails.get(v.id.as_str())) else {
            let mut r = row(&v.id, String::new());
            r.skipped = Some(match &v.prefix_error {
                Some(e) => format!("skipped ({e})"),
                None => "skipped (the set writes no output)".into(),
            });
            out.push(r);
            paths.push(vec![]);
            continue;
        };
        let old = prefix.replace('\\', "/");
        let mut r = row(&v.id, old.clone());
        if let (None, Some(e)) = (&v.prefix, &v.prefix_error) {
            // Shown as stored, so Apply writes even an unchanged name over it.
            r.old = v
                .settings
                .get("rename")
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .replace('\\', "/");
            r.warning = Some(format!("its rename is refused now: {e}"));
        }
        let (dir, base) = split_path(&old);
        let new = match d.typed.get(&v.id) {
            Some(t) => {
                r.matched = true;
                let t = t.trim().replace('\\', "/");
                if t.contains('/') {
                    t
                } else {
                    format!("{dir}{t}")
                }
            }
            None if d.recipe.path => {
                let (n, matched) = d.recipe.apply(re, &old);
                r.matched = matched;
                n
            }
            None => {
                let (n, matched) = d.recipe.apply(re, base);
                r.matched = matched;
                format!("{dir}{n}")
            }
        };
        let renamed: Vec<String> = match renamed_prefix(v, &new) {
            Ok(p) => {
                r.new = p.replace('\\', "/");
                tails.iter().map(|t| format!("{}{t}", r.new)).collect()
            }
            Err(e) => {
                r.problem = Some(e);
                r.new = new;
                vec![]
            }
        };
        r.output = match renamed.len() {
            0 => String::new(),
            1 => renamed[0].clone(),
            n => format!("{} (+{} more)", renamed[0], n - 1),
        };
        out.push(r);
        paths.push(renamed);
    }
    (out, paths)
}

/// Per set id, what follows the prefix in each output `output_candidates` gives it (`.dds`, `_n.dds`…), the diffuse
/// first. A shared helper's recipe output is the sharing set's (HJ10).
fn output_tails<'a>(
    views: &'a [SetView],
    owned: &[(String, OutputKey, PathBuf)],
) -> HashMap<&'a str, Vec<String>> {
    let prefixes: HashMap<&str, String> = views
        .iter()
        .filter_map(|v| Some((v.id.as_str(), v.prefix.as_ref()?.replace('\\', "/"))))
        .collect();
    let mut out: HashMap<&str, Vec<String>> = HashMap::new();
    for (owner, _, rel) in owned {
        // A candidate's owner always has a prefix (`output_candidates` skips the others).
        let Some((&id, p)) = prefixes.get_key_value(owner.as_str()) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        // `output_rel(prefix, suffix)` starts with the prefix by construction.
        debug_assert!(rel.starts_with(p.as_str()), "{rel} under {p}");
        out.entry(id)
            .or_default()
            .push(rel.get(p.len()..).unwrap_or_default().to_string());
    }
    for t in out.values_mut() {
        t.sort_by_key(|t| t != ".dds");
    }
    out
}

/// A renamed output another set writes (an owned, record or mirrored path, as `pbr_export::path_collisions` compares
/// them), or two sets renamed onto one path, block.
fn output_collisions(
    m: &AppModel,
    rows: &mut [RenameRow],
    paths: &[Vec<String>],
    views: &[SetView],
    owned: &[(String, OutputKey, PathBuf)],
) {
    let changing: HashSet<String> = rows
        .iter()
        .filter(|r| r.writes())
        .map(|r| fold_id(&r.key))
        .collect();
    let record = record_entries(m, views);
    let explicit: HashSet<&OutputKey> = owned.iter().chain(&record).map(|(_, k, _)| k).collect();
    let mut taken: HashMap<String, String> = HashMap::new();
    for (owner, _, p) in owned.iter().chain(&record) {
        if !changing.contains(&fold_id(owner)) {
            taken
                .entry(lower(&p.to_string_lossy()))
                .or_insert_with(|| owner.clone());
        }
    }
    let owners = packed_owners(views);
    for it in m
        .items
        .iter()
        .filter(|i| i.job.is_some() && !i.job_key.is_empty())
    {
        if !item_output_key_in(&owners, it).is_some_and(|k| explicit.contains(&k)) {
            taken
                .entry(m.export_key(&it.job_key))
                .or_insert_with(|| it.key.clone());
        }
    }
    // Renamed path → the set renamed onto it.
    let mut seen: HashMap<String, String> = HashMap::new();
    for (r, paths) in rows.iter_mut().zip(paths) {
        if !r.writes() {
            continue;
        }
        for p in paths {
            let l = lower(p);
            if let Some(other) = taken.get(&l) {
                r.problem = Some(format!("{other} already writes {p}"));
                break;
            }
            if let Some(id) = seen.get(&l).filter(|id| **id != r.key) {
                r.problem = Some(format!("{id} is renamed onto {p} too"));
                break;
            }
            seen.insert(l, r.key.clone());
        }
    }
}

impl AppModel {
    /// How many sets the selection covers: the selected sets, or the distinct sets of the selected textures (the
    /// total the Outputs entry's count is compared with).
    pub fn selected_set_total(&self) -> usize {
        if matches!(self.selection, super::Selection::SetId(_)) {
            return 1;
        }
        let sets = self.selected_sets().len();
        if sets > 0 {
            return sets;
        }
        let mut remaining: HashSet<_> = self.selected_items().into_iter().collect();
        let views = views(self);
        let mut ids: HashSet<&str> = HashSet::new();
        for v in views.iter() {
            if remaining.is_empty() {
                break;
            }
            #[cfg(feature = "test-hooks")]
            super::hot(super::Hot::SetTotalVisits);
            // Only the first set of a shared texture counts, including sets with no output rename.
            for k in &v.members {
                if remaining.remove(k) {
                    ids.insert(&v.id);
                }
            }
        }
        ids.len()
    }

    /// The textures or sets a rename in `mode` covers, from the selection (spec §6): Inputs takes the selected
    /// textures, or every member of the selected sets; Outputs takes the selected PGPatcher PBR sets (HJ1; empty
    /// when none qualify), or the PBR sets of the selected textures.
    pub fn rename_keys(&self, mode: RenameMode) -> Vec<String> {
        #[cfg(feature = "test-hooks")]
        if mode == RenameMode::Outputs {
            super::hot(super::Hot::OutputKeyBuilds);
        }
        let views = views(self);
        let sets = self.selected_set_views(&views);
        let items = self.selected_items();
        // `out` is the answer and keeps the order; `seen` only answers "already in `out`?".
        let mut out: Vec<String> = vec![];
        let mut seen: HashSet<String> = HashSet::new();
        let mut push = |k: &str| {
            if seen.insert(k.to_string()) {
                out.push(k.to_string());
            }
        };
        match mode {
            RenameMode::Inputs if sets.is_empty() => items.iter().for_each(|k| push(k)),
            RenameMode::Inputs => sets.iter().flat_map(|v| &v.members).for_each(|k| push(k)),
            RenameMode::Outputs if sets.is_empty() => {
                let mut set_of: HashMap<&str, &str> = HashMap::new();
                for v in views.iter().filter(|v| self.renames_outputs(v)) {
                    for k in &v.members {
                        set_of.entry(k).or_insert(&v.id);
                    }
                }
                for k in &items {
                    if let Some(id) = set_of.get(k.as_str()) {
                        push(id);
                    }
                }
            }
            RenameMode::Outputs => sets
                .iter()
                .filter(|v| self.renames_outputs(v))
                .for_each(|v| push(&v.id)),
        }
        out
    }

    /// Open the rename dialog in `mode` over the selection, with the last recipe of this session.
    pub fn open_rename(&mut self, mode: RenameMode) {
        // As `set_rename_mode`: Inputs is offered over texture selections only.
        if mode == RenameMode::Inputs && !self.inputs_rename_offered() {
            return;
        }
        let keys = self.rename_keys(mode);
        if keys.is_empty() {
            return;
        }
        if let Some(why) = self.renaming() {
            self.status_line = why.into();
            return;
        }
        self.dialog = Some(Dialog::Rename(RenameDialog {
            mode,
            keys,
            recipe: self.last_recipe.clone(),
            ..RenameDialog::default()
        }));
    }

    /// Note RJ15: F2 on sets, or with nothing to rename: the Rename dialog of the one selected set, or a passing message
    /// that says why there is none.
    pub fn ask_set_rename(&mut self) {
        let views = views(self);
        let asked = match (
            self.sets_read_only_reason(),
            &self.selected_set_views(&views)[..],
        ) {
            (Some(why), _) => Err(why),
            (None, [v]) => Ok(v.id.clone()),
            _ => Err("Select one set to rename it".into()),
        };
        match asked {
            Ok(id) => self.rename_set = Some(id),
            Err(why) => self.messages.notify(super::messages::Severity::Info, why),
        }
    }

    /// The preview and whether the dialog offers Outputs. The view key covers items, sets, target and scan,
    /// the project revision covers aliases, and the selection decides which sets can be renamed.
    /// Apply always plans for itself.
    pub fn rename_plan_cached(&self, d: &RenameDialog) -> (Arc<RenamePlan>, bool) {
        let key = (
            self.view_key(),
            self.project.as_ref().map_or(0, |p| p.rev()),
        );
        if let Some(c) = self.rename_cache.borrow().as_ref() {
            if c.key == key
                && c.dialog == *d
                && c.selection == self.selection
                && c.selection_rev == self.multi.selection_rev
            {
                return (c.plan.clone(), c.outputs);
            }
        }
        let plan = Arc::new(plan_rename(self, d));
        // Outputs follows the live selection even while Inputs keeps its original rows.
        let outputs =
            d.mode == RenameMode::Outputs || !self.rename_keys(RenameMode::Outputs).is_empty();
        *self.rename_cache.borrow_mut() = Some(PlanCache {
            key,
            dialog: d.clone(),
            plan: plan.clone(),
            selection: self.selection.clone(),
            selection_rev: self.multi.selection_rev,
            outputs,
        });
        (plan, outputs)
    }

    /// Drop the cached plan (the dialog closed); nothing reads a stale one, the key is checked on every use.
    pub fn clear_rename_cache(&self) {
        self.rename_cache.take();
    }

    /// Note LJ3: Rename inputs is a Textures-view command; a set selection (either kind) is not offered it.
    pub fn inputs_rename_offered(&self) -> bool {
        !matches!(
            self.selection,
            super::Selection::Set(_) | super::Selection::SetId(_)
        )
    }

    /// Switch the open dialog's mode; the recipe stays, the keys follow the selection. A set selection never goes
    /// to Inputs (Note LJ3).
    pub fn set_rename_mode(&mut self, mode: RenameMode) {
        if mode == RenameMode::Inputs && !self.inputs_rename_offered() {
            return;
        }
        let keys = self.rename_keys(mode);
        if let Some(Dialog::Rename(d)) = self.dialog.as_mut() {
            if d.mode != mode && !keys.is_empty() {
                d.mode = mode;
                d.keys = keys;
                d.exclude.clear();
                d.typed.clear();
            }
        }
    }

    /// Apply the open dialog (spec §7): every writable row in one undo step and one plan. Nothing happens while
    /// Apply would be disabled. True when it applied.
    pub fn apply_rename(&mut self) -> bool {
        let Some(Dialog::Rename(d)) = self.dialog.clone() else {
            return false;
        };
        // Review I1: the aliases cannot be written, so nothing (not even the set entries) may move.
        if d.mode == RenameMode::Inputs
            && (self.project.as_ref().is_some_and(|p| p.read_only())
                || self.sets_doc.as_ref().is_some_and(|s| s.read_only()))
        {
            return false;
        }
        let plan = plan_rename(self, &d);
        if !plan.can_apply() {
            return false;
        }
        self.last_recipe = d.recipe.clone();
        let rows: Vec<RenameRow> = plan.rows.into_iter().filter(RenameRow::writes).collect();
        let n = rows.len();
        let label = match d.mode {
            RenameMode::Inputs => format!("Rename {n} input{}", if n == 1 { "" } else { "s" }),
            RenameMode::Outputs => {
                format!("Rename outputs of {n} set{}", if n == 1 { "" } else { "s" })
            }
        };
        // AB1, SL1: each set whose files take new names takes its sdc-project.toml entry to its new automatic id.
        let (retargets, packed, mut left) = match d.mode {
            RenameMode::Inputs => {
                let names = rows.iter().map(|r| (r.key.as_str(), r.new.as_str()));
                match self.auto_retargets(&names.collect()) {
                    Ok(f) => (f.moves, f.packed, f.left),
                    Err(why) => {
                        self.status_line = format!("Nothing was renamed: {why}");
                        return false;
                    }
                }
            }
            RenameMode::Outputs => (vec![], vec![], vec![]),
        };
        self.dialog = None;
        self.clear_rename_cache();
        let (retargets, moves) = self.settle_retargets(retargets, &mut left);
        self.rename_edit(&label, moves, left, |m| {
            let names = rows.iter().map(|r| (r.key.as_str(), r.new.as_str()));
            if d.mode == RenameMode::Outputs {
                m.set_output_names(names);
                return;
            }
            // Slot locks still belong to the old set ids when the normal is judged (TY3).
            m.read_files_as(&label, names, &packed);
            // In one pass over the whole mapping, so a chain moves each set and Also opt-out once (Notes FT1, NW2).
            m.edit_docs(&label, None, true, |p, d| {
                p.rename_skips_also(&d.retarget_autos(&retargets));
            });
        })
    }

    /// `set_output_name` for every set of the dialog, from one build of the views: an edit per set would build the
    /// views of all of them again for each.
    fn set_output_names<'a>(&mut self, names: impl Iterator<Item = (&'a str, &'a str)>) {
        // As `set_output_name`: a read-only sdc-project.toml is left as it is.
        if !self.sets_editable() {
            return;
        }
        let views = views(self);
        let index = first_by_id(&views);
        let values: Vec<(String, Value)> = names
            .filter_map(|(set, name)| {
                let v = &views[*index.get(&fold_id(set))?];
                let value = rename_value(v, strip_lead(name)).ok()?;
                self.renames_outputs(v)
                    .then(|| (v.id.clone(), Value::String(value)))
            })
            .collect();
        self.edit_docs("Rename outputs", None, true, move |_, d| {
            for (id, value) in values {
                d.set_value(&id, "rename", Some(value));
                d.set_output_name(&id, None);
            }
        });
    }

    /// The pairs of `retargets` that move (`split_kept_entries`, which puts the others in `left`), and the visible ids
    /// those change.
    fn settle_retargets(
        &mut self,
        retargets: Vec<(String, String)>,
        left: &mut Vec<(String, String)>,
    ) -> (SetMoves, SetMoves) {
        let (moving, kept) = self.split_kept_entries(retargets, left);
        left.extend(kept);
        let moves = self.id_moves(&moving);
        (moving, moves)
    }

    /// The name the engine reads file `key` under, as `sdc.toml` is now; `None` without an alias it applies.
    pub(super) fn applied_name(&self, key: &str) -> Option<String> {
        let p = self.project.as_ref()?;
        p.read_as_first(key)?;
        let mut cache = self.own_cache.borrow_mut();
        cache.sync(self.items_rev(), p.rev());
        let read = cache.read_names.get_or_init(|| self.read_names());
        read.get(key).cloned()
    }

    /// The files the landed plan read, by the lower-cased `[files]` and `[inputs]` keys that name them.
    fn named_files(&self) -> HashMap<String, Vec<String>> {
        let mut named: HashMap<String, Vec<String>> = HashMap::new();
        for file in self.landed_files() {
            let lower = file.to_lowercase();
            for form in [Some(lower.as_str()), without_ext(&lower)]
                .into_iter()
                .flatten()
            {
                named.entry(form.into()).or_default().push(file.clone());
            }
        }
        named
    }

    fn landed_files(&self) -> Vec<String> {
        let items = self.items.iter().filter(|i| i.kind != ItemKind::Packed);
        let mut files: Vec<String> = items.map(|i| i.key.clone()).collect();
        // A six-face cube has one item for all six files.
        let faces = self
            .cube_face_keys()
            .into_iter()
            .flat_map(|(_, faces)| faces);
        files.extend(faces.filter(|f| self.item(f).is_none()));
        files
    }

    /// The name the engine reads each file with an alias under, as `sdc.toml` is now: another file of the landed plan can
    /// have the name, or take it first (`discover::apply_read_as`).
    fn read_names(&self) -> HashMap<String, String> {
        use engine::discover::apply_read_as;
        let (Some(p), Some(root)) = (self.project.as_ref(), self.root.as_deref()) else {
            return HashMap::new();
        };
        let file = |key: String| InputFile {
            path: root.join(&key),
            ..input_file(&key)
        };
        let mut files: Vec<InputFile> = self.landed_files().into_iter().map(file).collect();
        apply_read_as(&mut files, root, root, &p.read_as_all());
        let text = |p: PathBuf| p.to_string_lossy().replace('\\', "/");
        (files.into_iter())
            .filter_map(|f| Some((text(f.real_rel?), text(f.rel))))
            .collect()
    }

    /// What the new names of files (`names`, by item key; its own to clear the alias) change in `[inputs]`: each file the
    /// key the engine reads for it, else one of its own (Note NW3). Refused where that key gives a file that isn't in
    /// `names` its name (Note RO4), so it is asked before the first write.
    pub(super) fn alias_edits(
        &self,
        names: &HashMap<&str, &str>,
    ) -> Result<Vec<AliasEdit>, String> {
        let Some(p) = self.project.as_ref() else {
            return Ok(vec![]);
        };
        let mut cache = self.own_cache.borrow_mut();
        cache.sync(self.items_rev(), p.rev());
        let named = cache.named.get_or_init(|| self.named_files());
        let read = cache.read_names.get_or_init(|| self.read_names());
        let keys = p.input_keys();
        let mut files: Vec<(&str, &str)> = names.iter().map(|(k, n)| (*k, *n)).collect();
        // A key can be one file's full name and another's without its extension: the first has it, the longer one gets its
        // own.
        files.sort_by_key(|(file, _)| file.to_lowercase());
        let mut done: HashSet<&str> = HashSet::new();
        let mut edits = vec![];
        for (file, new) in files {
            let mut found = keys_of(&keys, file);
            found.retain(|(k, _)| !done.contains(k.as_str()));
            let others = |k: &str| {
                let named = named.get(&k.to_lowercase()).into_iter().flatten();
                named.filter(|f| *f != file).collect::<Vec<_>>()
            };
            let used = key_in_use(&found, read.get(file), file);
            found.retain(|(k, _)| Some(k) == used || others(k).is_empty());
            let write = (new != file).then(|| {
                let own = used.or(found.first().map(|(k, _)| k));
                own.map_or(file, String::as_str)
            });
            let holder = |k: &str| {
                others(k).into_iter().find(|f| {
                    let theirs = key_in_use(&keys_of(&keys, f), read.get(*f), f);
                    !names.contains_key(f.as_str()) && theirs.is_some_and(|t| t == k)
                })
            };
            let mut key = write.or(used.map(String::as_str));
            if let Some((k, other)) = key.and_then(|k| Some((k, holder(k)?))) {
                let stem = without_ext(file).filter(|s| used.is_none() && others(s).is_empty());
                if stem.is_none() {
                    return Err(format!(
                        "[inputs.\"{k}\"] in sdc.toml also renames {other}. Change both together, or give each file an \
                         entry of its own there."
                    ));
                }
                key = stem;
            }
            let mut edit = AliasEdit::default();
            if write.is_some() {
                edit.write = key.map(|k| (k.to_string(), new.to_string()));
                done.extend(key);
            } else {
                edit.drop = found.iter().map(|(k, _)| k.clone()).collect();
                done.extend(found.iter().map(|(k, _)| k.as_str()));
            }
            edits.push(edit);
        }
        Ok(edits)
    }

    /// The selected textures that have an `[inputs]` alias.
    pub fn aliased_selection(&self) -> Vec<String> {
        let Some(p) = self.project.as_ref() else {
            return vec![];
        };
        self.rename_keys(RenameMode::Inputs)
            .into_iter()
            .filter(|k| p.read_as(k).is_some())
            .collect()
    }

    /// Why aliases cannot be cleared now: the set entries follow them, so either file read-only stops the change, and
    /// the set keys it reads are the last plan's, so a pending plan does too (Note NW2).
    pub(crate) fn alias_write_blocked(&self) -> Option<&'static str> {
        if self.project.as_ref().is_some_and(|p| p.read_only())
            || self.sets_doc.as_ref().is_some_and(|s| s.read_only())
        {
            return Some("sdc.toml or sdc-project.toml is read-only; the alias was not cleared.");
        }
        (self.plan_wait() || self.renaming().is_some())
            .then_some("Planning: the alias was not cleared; try again once the plan has finished.")
    }

    /// Remove the `[inputs]` aliases of `keys`: one undo step and one plan. Each set whose automatic id changes with that
    /// (Note SL1) takes its sdc-project.toml entry back to the automatic id, as `apply_rename` does (Note NW2); a set whose
    /// original id already has an entry keeps its entry and references (`split_kept_entries`). False, with nothing
    /// changed, while `sdc.toml` or `sdc-project.toml` is read-only or a plan is pending.
    pub fn clear_input_alias(&mut self, keys: &[String]) -> bool {
        if self.alias_write_blocked().is_some() {
            return false;
        }
        let n = keys.len();
        let label = format!("Clear {n} input alias{}", if n == 1 { "" } else { "es" });
        let names = keys.iter().map(|k| (k.as_str(), k.as_str())).collect();
        let (retargets, packed, mut left) = match self.auto_retargets(&names) {
            Ok(f) => (f.moves, f.packed, f.left),
            Err(why) => {
                self.status_line = format!("The alias was not cleared: {why}");
                return false;
            }
        };
        let (retargets, moves) = self.settle_retargets(retargets, &mut left);
        self.rename_edit(&label, moves, left, |m| {
            let names = keys.iter().map(|k| (k.as_str(), k.as_str()));
            m.read_files_as(&label, names, &packed);
            m.edit_docs(&label, None, true, |p, d| {
                p.rename_skips_also(&d.retarget_autos(&retargets));
            });
        })
    }

    /// The name texture `key` is read as, when an `[inputs]` alias renames it: with its extension, which the alias may
    /// leave out. An alias the engine refuses is as written.
    pub fn read_as_of(&self, key: &str) -> Option<String> {
        let p = self.project.as_ref()?;
        let (alias, several) = p.read_as_first(key)?;
        if several {
            let mut cache = self.own_cache.borrow_mut();
            cache.sync(self.items_rev(), p.rev());
            let read = cache.read_names.get_or_init(|| self.read_names());
            if let Some(name) = read.get(key) {
                return Some(name.clone());
            }
        }
        Some(read_as_name(&alias, key).unwrap_or(alias))
    }
}
