//! Which files a NIF command works on.
use super::out::usage;
use super::rows::{Row, Usage};
use super::sources::Sources;
use crate::model::meshes::edit_doc::doc_path;
use engine::publish::{is_reparse_point, link_at};
use nif::path::{canon_mesh, canon_model};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use vfs::archive::{check_exclude, excluded, rule_key, safe_rel, Archive};

#[derive(Clone)]
pub struct Input {
    /// What the rows show. A packed one is the archive with the name in it.
    pub path: PathBuf,
    /// Its path below the folder that was given; the file name for a file that was named itself, and the game path for
    /// one from an archive or a load order.
    pub rel: PathBuf,
    /// The archive that holds it, and which of its files it is.
    pub packed: Option<(Rc<Archive>, usize)>,
    /// It was looked up in a load order.
    pub found: bool,
}

impl Input {
    fn named(path: PathBuf, rel: PathBuf) -> Input {
        Input {
            path,
            rel,
            packed: None,
            found: false,
        }
    }

    pub(super) fn found(path: PathBuf, rel: PathBuf) -> Input {
        Input {
            found: true,
            ..Input::named(path, rel)
        }
    }

    /// File `i` of an archive; the path and the reason of a [`Row::Failed`] for a stored name that can't be a path below the output folder.
    pub(super) fn packed(archive: &Rc<Archive>, i: usize) -> Result<Input, (String, String)> {
        let item = &archive.items()[i];
        let rel = safe_rel(&archive.folders()[item.folder as usize], &item.name);
        // Not `join`: such a name may have a drive.
        let shown = || format!("{}\\{}", archive.path().display(), archive.stored_name(i));
        let rel = rel.map_err(|e| {
            let why = format!("its name in the archive isn't a path: {e}");
            (shown(), why)
        })?;
        Ok(Input {
            packed: Some((archive.clone(), i)),
            ..Input::named(archive.path().join(archive.stored_name(i)), rel)
        })
    }

    pub fn read(&self) -> Result<Vec<u8>, String> {
        match &self.packed {
            None => std::fs::read(&self.path).map_err(|e| e.to_string()),
            Some((archive, i)) => archive.read(*i).map_err(|e| e.to_string()),
        }
    }

    /// The file of the same name with the ending `ext`: beside this one, else by its game path in the load order.
    pub(super) fn beside(&self, ext: &str, sources: &Sources) -> Result<Option<Input>, String> {
        let game = PathBuf::from(self.game_path()).with_extension(ext);
        let game = game.to_string_lossy();
        if !self.found {
            match &self.packed {
                None => {
                    let path = self.path.with_extension(ext);
                    if path.is_file() {
                        return Ok(Some(Input::named(path, self.rel.with_extension(ext))));
                    }
                }
                Some((archive, _)) => {
                    let mut all = 0..archive.items().len();
                    let same = |i: &usize| canon_mesh(&archive.stored_name(*i)) == *game;
                    if let Some(i) = all.find(same) {
                        return Input::packed(archive, i).map(Some).map_err(|e| e.1);
                    }
                }
            }
        }
        let meshes = |p: Component| p.as_os_str().eq_ignore_ascii_case("meshes");
        let full = std::path::absolute(&self.path);
        let inside = full.is_ok_and(|p| p.components().any(meshes));
        match sources.any() && inside {
            true => sources.find(&game),
            false => Ok(None),
        }
    }

    /// As the game names it, lower case with `/`; it starts with `meshes/` when any folder above it is named so.
    pub fn game_path(&self) -> String {
        // Named from inside its folder, a file doesn't say where it is.
        let full = std::path::absolute(&self.path).unwrap_or_else(|_| self.path.clone());
        canon_model(full.to_string_lossy().as_bytes())
    }
}

/// Which files of an archive or a load order are meant: a name, or a rule as `sdc bsa create --exclude` takes them.
pub struct Pick {
    /// Empty for every file.
    text: String,
    rule: Option<String>,
}

impl Pick {
    pub fn new(text: &str) -> Result<Pick, String> {
        let rule = is_rule(text)
            .then(|| check_exclude(text).and_then(|()| rule_key(text)))
            .transpose()?;
        Ok(Pick {
            text: canon_mesh(text),
            rule,
        })
    }

    /// The folder that holds all it can take, as it was written: the parts before the first wildcard and the last part.
    pub fn folder(text: &str) -> PathBuf {
        let parts: Vec<&str> = text.split(['/', '\\']).collect();
        let wild = parts.iter().position(|p| p.contains(['*', '?']));
        let last = parts.len() - 1;
        parts[..wild.unwrap_or(last).min(last)].iter().collect()
    }

    /// `key` is a [`canon_mesh`].
    pub fn takes(&self, key: &str) -> bool {
        match &self.rule {
            Some(rule) => {
                let rule = std::slice::from_ref(rule);
                // A rule is ASCII and counts bytes: a letter with an accent is one place too.
                let plain = |c: char| match c {
                    '/' => '\\',
                    c if c.is_ascii() => c,
                    _ => '\u{1}',
                };
                let key: String = key.chars().map(plain).collect();
                excluded(rule, &[], &[], &key)
            }
            None => self.text.is_empty() || self.text == key,
        }
    }
}

/// A name with a wildcard, or a folder with its separator behind it.
fn is_rule(text: &str) -> bool {
    text.contains(['*', '?']) || text.ends_with(['\\', '/'])
}

/// `p` without doubled separators and `.` parts; a separator at the end stays.
fn tidy(p: &Path) -> String {
    let clean: PathBuf = p.components().collect();
    let mut clean = clean.to_string_lossy().into_owned();
    if p.to_string_lossy().ends_with(['\\', '/']) && !clean.ends_with('\\') {
        clean.push('\\');
    }
    clean
}

/// The archive in `arg`, and what follows it: a name or rule in it, or nothing.
fn in_archive(arg: &Path) -> Option<(PathBuf, String)> {
    let bsa = |p: &&Path| {
        let named = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bsa"));
        named && p.is_file()
    };
    let whole = tidy(arg);
    let whole = Path::new(whole.trim_end_matches('\\'));
    let archive = whole.ancestors().find(bsa)?;
    let rest = whole.strip_prefix(archive).ok()?;
    let mut rest = rest.to_string_lossy().into_owned();
    // The parts of a path don't keep it.
    if !rest.is_empty() && arg.to_string_lossy().ends_with(['\\', '/']) {
        rest.push('\\');
    }
    Some((archive.to_path_buf(), rest))
}

/// A path below the game's Data folder.
fn is_game(arg: &Path) -> bool {
    let first = arg.components().next();
    first.is_some_and(|c| c.as_os_str().eq_ignore_ascii_case("meshes"))
}

pub(super) fn is_nif(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif"))
}

/// The `.nif` files of `inputs` in the order given, a folder's own files before those of the folders below it, each by
/// name; and a [`Row::Failed`] for each folder that couldn't be read. Links to folders are not followed below an input.
/// An input can be an archive, or a name or rule in one; what isn't on disk and starts with `meshes` is looked up in
/// the load order (Note KS).
pub fn collect(
    inputs: &[PathBuf],
    recursive: bool,
    sources: &Sources,
) -> Result<(Vec<Input>, Vec<Row>), Usage> {
    if inputs.is_empty() {
        return usage("name a .nif file or a folder".into());
    }
    let (mut files, mut failed) = (vec![], vec![]);
    for input in inputs {
        let shown = input.display();
        if let Some((archive, name)) = in_archive(input) {
            unpacked(&archive, &name, &mut files, &mut failed)?;
            continue;
        }
        match std::fs::metadata(input) {
            Err(_) if is_game(input) => match looked_up(input, sources) {
                Ok((found, bad)) => {
                    files.extend(found);
                    failed.extend(bad);
                }
                Err(e) => return usage(format!("{shown}: {e}")),
            },
            Err(_)
                if tidy(input)
                    .trim_start_matches(r"\\?\")
                    .contains(['*', '?']) =>
            {
                return usage(format!(
                    "{shown}: not found; a wildcard works in an archive and in the load order, and a folder takes --recursive"
                ))
            }
            Err(e) => return usage(format!("{shown}: {e}")),
            Ok(m) if m.is_dir() => below(input, Path::new(""), recursive, &mut files, &mut failed),
            Ok(_) if !is_nif(input) => return usage(format!("{shown}: not a .nif file")),
            Ok(_) => {
                let rel = input.file_name().map(PathBuf::from).unwrap_or_default();
                files.push(Input::named(input.clone(), rel));
            }
        }
    }
    if files.is_empty() && failed.is_empty() {
        let hint = match recursive {
            true => "",
            false => "; --recursive looks in the folders below too",
        };
        return usage(format!("no .nif file found{hint}"));
    }
    Ok((files, failed))
}

fn unpacked(
    file: &Path,
    name: &str,
    files: &mut Vec<Input>,
    failed: &mut Vec<Row>,
) -> Result<(), Usage> {
    let shown = file.display();
    // Of an earlier argument.
    let open = files.iter().filter_map(|f| f.packed.as_ref());
    let open = open.map(|p| &p.0).find(|a| a.path() == file).cloned();
    let archive = match open {
        Some(a) => a,
        None => Rc::new(Archive::open(file).map_err(|e| Usage {
            text: format!("{shown}: {e}"),
            ..Usage::default()
        })?),
    };
    let pick = Pick::new(name).or_else(|e| usage(format!("{shown}: {e}")))?;
    let before = files.len() + failed.len();
    let (mut below, mut other) = (false, false);
    let folder = format!("{}/", pick.text);
    for i in 0..archive.items().len() {
        let key = canon_mesh(&archive.stored_name(i));
        below |= key.starts_with(&folder);
        if !pick.takes(&key) {
            continue;
        }
        if !is_nif(Path::new(&key)) {
            other = true;
            continue;
        }
        match Input::packed(&archive, i) {
            Ok(f) => files.push(f),
            Err((path, why)) => failed.push(Row::Failed { path, why }),
        }
    }
    if files.len() + failed.len() > before {
        return Ok(());
    }
    usage(match name {
        "" => format!("{shown}: no .nif file in it"),
        _ if other && pick.rule.is_none() => format!("{shown}: {name} is not a .nif file"),
        _ if below => format!("{shown}: {name} is a folder in it; write {name}\\**"),
        _ => format!("{shown}: no mesh {name} in it"),
    })
}

fn looked_up(arg: &Path, sources: &Sources) -> Result<(Vec<Input>, Vec<Row>), String> {
    if !sources.any() {
        return Err("not found; --data or --mo2 names the load order to look in".into());
    }
    let name = tidy(arg);
    if !is_rule(&name) {
        if !is_nif(arg) {
            return Err(format!("not a .nif file; a folder is {name}\\**"));
        }
        let hit = sources.find(&name)?.ok_or("not in the load order")?;
        return Ok((vec![hit], vec![]));
    }
    let all = sources.matching(&name)?;
    match all.0.is_empty() && all.1.is_empty() {
        true => Err("no such mesh in the load order".into()),
        false => Ok(all),
    }
}

/// One file of any kind: on disk, in an archive, or by its game path in the load order.
pub(super) fn any_file(arg: &Path, sources: &Sources) -> Result<Input, Usage> {
    let shown = arg.display();
    let bad = |e: String| Usage {
        text: format!("{shown}: {e}"),
        ..Usage::default()
    };
    if let Some((file, name)) = in_archive(arg) {
        if name.is_empty() {
            return Err(bad("an archive; name a file in it".into()));
        }
        let archive = Archive::open(&file).map_err(|e| bad(e.to_string()))?;
        let key = canon_mesh(&name);
        let mut all = 0..archive.items().len();
        let at = all.find(|i| canon_mesh(&archive.stored_name(*i)) == key);
        let at = at.ok_or_else(|| bad("no such file in the archive".into()))?;
        return Input::packed(&Rc::new(archive), at).map_err(|e| bad(e.1));
    }
    match std::fs::metadata(arg) {
        Ok(m) if m.is_dir() => Err(bad("a folder; name a file".into())),
        Ok(_) => {
            let rel = arg.file_name().map(PathBuf::from).unwrap_or_default();
            Ok(Input::named(arg.into(), rel))
        }
        Err(_) if is_game(arg) && !sources.any() => Err(bad(
            "not found; --data or --mo2 names the load order to look in".into(),
        )),
        Err(_) if is_game(arg) => {
            let hit = sources.find(&tidy(arg)).map_err(bad)?;
            hit.ok_or_else(|| bad("not in the load order".into()))
        }
        Err(e) => Err(bad(e.to_string())),
    }
}

/// For a command that takes one file alone.
pub(super) fn one(arg: &Path, sources: &Sources) -> Result<Input, Usage> {
    let shown = arg.display();
    if arg.is_dir() {
        return usage(format!("{shown}: a folder; name a .nif file"));
    }
    let name = match in_archive(arg) {
        Some((_, name)) if name.is_empty() => {
            return usage(format!("{shown}: an archive; name a .nif file in it"))
        }
        Some((_, name)) => name,
        None if is_game(arg) => arg.to_string_lossy().into_owned(),
        None => String::new(),
    };
    if is_rule(&name) {
        return usage(format!(
            "{shown}: this command takes one file, not a wildcard"
        ));
    }
    let (mut files, failed) = collect(&[arg.to_path_buf()], false, sources)?;
    match (files.pop(), files.is_empty(), failed.first()) {
        (Some(f), true, None) => Ok(f),
        (_, _, Some(Row::Failed { why, .. })) => usage(format!("{shown}: {why}")),
        _ => usage(format!("{shown}: the archive holds it twice")),
    }
}

fn below(dir: &Path, rel: &Path, recursive: bool, files: &mut Vec<Input>, failed: &mut Vec<Row>) {
    let entries = std::fs::read_dir(dir).and_then(|d| {
        d.map(|e| e.and_then(|e| Ok((e.file_name(), e.metadata()?))))
            .collect::<Result<Vec<_>, _>>()
    });
    let mut entries = match entries {
        Ok(v) => v,
        Err(e) => {
            return failed.push(Row::Failed {
                path: dir.display().to_string(),
                why: e.to_string(),
            })
        }
    };
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut dirs = vec![];
    // `DirEntry::metadata` doesn't follow a link, so `is_dir` is false for a link to a folder.
    for (name, m) in entries {
        let path = dir.join(&name);
        if m.is_dir() {
            if recursive && !is_reparse_point(&m) {
                dirs.push(name);
            }
        } else if is_nif(&path) && !path.is_dir() {
            let rel = rel.join(&name);
            files.push(Input::named(path, rel));
        }
    }
    for name in dirs {
        below(&dir.join(&name), &rel.join(&name), recursive, files, failed);
    }
}

/// `p` as an absolute path with the links of its existing part resolved; the rest needn't exist. A link that leads
/// nowhere is an error: nobody can tell what would be written there.
pub(super) fn resolved(p: &Path) -> std::io::Result<PathBuf> {
    let full = std::path::absolute(p)?;
    for a in full.ancestors() {
        if let Ok(real) = std::fs::canonicalize(a) {
            let rest = full.strip_prefix(a).expect("an ancestor is a prefix");
            // `join` with an empty path would add a separator.
            return Ok(match rest.as_os_str().is_empty() {
                true => real,
                false => real.join(rest),
            });
        }
        if link_at(a).is_ok_and(|l| l) {
            let text = format!("the link {} leads nowhere", a.display());
            return Err(std::io::Error::other(text));
        }
    }
    Ok(full)
}

/// The first folder between `out` and `dest` that is a link. `out` itself is resolved already.
pub(super) fn linked_below(out: &Path, dest: &Path) -> Option<PathBuf> {
    let folders = dest.ancestors().skip(1).take_while(|a| *a != out);
    let linked = folders.filter(|a| link_at(a).is_ok_and(|l| l));
    linked.last().map(Path::to_path_buf)
}

/// The record of a NIF edit that Tessalith exported to `dest`, in any folder above it. `dest` is resolved: a record
/// lies in the real export folder.
pub(super) fn record_of(dest: &Path) -> Option<PathBuf> {
    dest.ancestors().skip(1).find_map(|root| {
        let below = dest.strip_prefix(root).ok()?.to_str()?;
        let record = doc_path(root, below).ok()?;
        record.is_file().then_some(record)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wildcard doesn't walk the folders it can't match in.
    #[test]
    fn a_rule_names_its_folder() {
        for (rule, folder) in [
            ("meshes\\**", "meshes"),
            ("meshes\\", "meshes"),
            ("Meshes/A/b?/c.nif", "Meshes\\A"),
            ("meshes\\a\\*.nif", "meshes\\a"),
            ("meshes\\a\\b\\", "meshes\\a\\b"),
        ] {
            assert_eq!(Pick::folder(rule), PathBuf::from(folder), "{rule}");
        }
    }
}
