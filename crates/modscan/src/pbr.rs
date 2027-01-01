//! The PBR JSON of an MO2 instance: PGPatcher's `PBRNifPatcher` and Community Shaders' `PBRTextureSets` and
//! `PBRMaterialObjects`. The winning loose copy of each file, its content as it stands, and what could not be read.
//! JSON packed in an archive is not read. A link below a mod folder, to a file or a folder, is not followed (a mod folder that is itself a link is): it takes its place among the
//! copies and is a problem, so no copy below it is given out in its place.
use crate::mo2::{loose_origins, Instance};
use crate::ScanError;
pub use pgpsim::Named;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Which of the three folders a file is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PbrKind {
    /// `PBRNifPatcher`.
    Patcher,
    /// `PBRTextureSets`.
    TextureSet,
    /// `PBRMaterialObjects`.
    MaterialObject,
}

/// One winning JSON file.
#[derive(Debug, Clone, PartialEq)]
pub struct PbrJson {
    pub kind: PbrKind,
    /// Data-relative with `\`, as the winning copy spells it.
    pub file: String,
    pub path: PathBuf,
    /// The mod's name, `Data` or `overwrite`.
    pub origin: String,
    /// The file's text without a BOM.
    pub text: String,
    /// `text` parsed: every key, unknown ones too, arrays in file order (object keys are not in file order). A key
    /// that an object repeats has its last value here, and in [`PbrJson::entries`] and [`PbrJson::named`]; `text`
    /// keeps every occurrence. Values are not checked: a Community Shaders file may hold a field of the wrong type.
    pub content: Value,
}

impl PbrJson {
    /// The file name without its extension: the editor ID a Community Shaders file is for.
    pub fn edid(&self) -> &str {
        let name = self.file.rsplit('\\').next().unwrap_or(&self.file);
        name.rsplit_once('.').map_or(name, |x| x.0)
    }

    /// A PGPatcher file's entries and its `default` (`Value::Null` for a bare list), as they stand: not merged.
    /// Empty for a Community Shaders file, whatever keys it holds.
    pub fn entries(&self) -> (&[Value], &Value) {
        const NULL: &Value = &Value::Null;
        if self.kind != PbrKind::Patcher {
            return (&[], NULL);
        }
        match &self.content {
            Value::Array(a) => (a, NULL),
            Value::Object(o) => match (o.get("entries"), o.get("default")) {
                (Some(Value::Array(a)), Some(d)) => (a, d),
                _ => (&[], NULL),
            },
            _ => (&[], NULL),
        }
    }

    /// The textures each entry of a PGPatcher file names, as (entry index, name), by pgpsim's rules, `default`
    /// merged in. Community Shaders files name none: they are for the texture set or material object with the editor
    /// ID [`PbrJson::edid`] (whose textures are in `Store::record_textures`).
    pub fn named(&self) -> Vec<(usize, Named)> {
        let (entries, default) = self.entries();
        entries
            .iter()
            .enumerate()
            .flat_map(|(i, e)| {
                let names = pgpsim::named_textures(&pgpsim::prepare(e, default));
                names.into_iter().map(move |n| (i, n))
            })
            .collect()
    }
}

/// Something that is there and could not be used: no JSON, the wrong shape, a link, or a file or folder that can't
/// be read. A PGPatcher file with some unusable entries, or an unusable `default`, is also in [`PbrRead::files`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PbrProblem {
    pub path: PathBuf,
    pub origin: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PbrRead {
    /// Highest MO2 priority first, then path A to Z.
    pub files: Vec<PbrJson>,
    pub problems: Vec<PbrProblem>,
}

/// `PBRNifPatcher\**\*.json`. A file is a list of entries, or an object with `default` and `entries`.
pub fn patcher_files(inst: &Instance) -> Result<PbrRead, ScanError> {
    read(inst, PbrKind::Patcher, true)
}

/// [`patcher_files`] as Tessalith's window has always read them: a link is passed over, and the copy below it counts.
#[doc(hidden)]
pub fn patcher_files_past_links(inst: &Instance) -> Result<PbrRead, ScanError> {
    read(inst, PbrKind::Patcher, false)
}

/// `PBRTextureSets\*.json`, as Community Shaders reads it: that folder only, the winning name's extension in lower
/// case.
pub fn texture_set_files(inst: &Instance) -> Result<PbrRead, ScanError> {
    read(inst, PbrKind::TextureSet, true)
}

/// `PBRMaterialObjects\*.json`, as [`texture_set_files`].
pub fn material_object_files(inst: &Instance) -> Result<PbrRead, ScanError> {
    read(inst, PbrKind::MaterialObject, true)
}

/// Why a parsed file of `kind` can't be used at all.
fn wrong_shape(kind: PbrKind, v: &Value) -> Option<&'static str> {
    if kind != PbrKind::Patcher {
        return (!v.is_object()).then_some("not a JSON object");
    }
    match v {
        Value::Array(_) => None,
        Value::Object(o) if o.get("entries").is_some_and(Value::is_array) => {
            (!o.contains_key("default")).then_some("no `default` beside `entries`")
        }
        _ => Some("neither a list of entries nor an object with `default` and `entries`"),
    }
}

/// The parts of a usable PGPatcher file that name nothing.
fn unusable(f: &PbrJson) -> Vec<String> {
    let (entries, default) = f.entries();
    let bad: Vec<String> = (0..entries.len())
        .filter(|&i| !entries[i].is_object())
        .map(|i| i.to_string())
        .collect();
    let mut out = vec![];
    match &bad[..] {
        [] => {}
        [one] => out.push(format!("entry {one} is not an object")),
        more => out.push(format!("entries {} are not objects", more.join(", "))),
    }
    // Only a PGPatcher wrapper has a `default` to be wrong: a bare array has none.
    if f.kind == PbrKind::Patcher && !f.content.is_array() && !default.is_object() {
        out.push("`default` is not an object".into());
    }
    out
}

/// A copy of one file found in one origin.
struct Found {
    priority: i32,
    origin: String,
    file: String,
    path: PathBuf,
    link: bool,
}

/// The winning copy of each JSON of `kind`. `links_hide`: a link takes its place among the copies, else it is passed
/// over.
fn read(inst: &Instance, kind: PbrKind, links_hide: bool) -> Result<PbrRead, ScanError> {
    let (folder, deep) = match kind {
        PbrKind::Patcher => ("PBRNifPatcher", true),
        PbrKind::TextureSet => ("PBRTextureSets", false),
        PbrKind::MaterialObject => ("PBRMaterialObjects", false),
    };
    let json = |p: &Path| {
        p.extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("json"))
    };
    let (origins, missing) = loose_origins(inst)?;
    let mut found: HashMap<String, Found> = HashMap::new();
    // (priority, lowercase path with a trailing `\`) of each linked folder.
    let mut linked: Vec<(i32, String)> = vec![];
    let mut out = PbrRead::default();
    // A listed mod that is no folder is not there; one that can't be looked at may hold anything.
    for name in missing {
        let path = inst.mods.join(&name);
        if let Err(e) = std::fs::metadata(&path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                out.problems.push(PbrProblem {
                    path,
                    origin: name,
                    reason: e.to_string(),
                });
            }
        }
    }
    for o in &origins {
        let mut problem = |path: &Path, reason: String| {
            out.problems.push(PbrProblem {
                path: path.to_path_buf(),
                origin: o.name.clone(),
                reason,
            })
        };
        // (folder, its data-relative name); `None` for the origin's root, which need not be there.
        let mut dirs: Vec<(PathBuf, Option<String>)> = vec![(o.root.clone(), None)];
        while let Some((d, rel)) = dirs.pop() {
            for (t, name, path) in list(&d, rel.is_some(), &mut problem) {
                let r = match &rel {
                    Some(rel) => format!("{rel}\\{name}"),
                    None if name.eq_ignore_ascii_case(folder) => name,
                    None => continue,
                };
                // What a link leads to; a broken one leads nowhere that can be told.
                let (is_dir, broken) = match t.is_symlink() {
                    false => (t.is_dir(), None),
                    true => match std::fs::metadata(&path) {
                        Ok(m) => (m.is_dir(), None),
                        Err(e) => (!json(&path), Some(e.to_string())),
                    },
                };
                let wanted = match is_dir {
                    true => deep || rel.is_none(),
                    false => rel.is_some() && json(&path),
                };
                if !wanted {
                    continue;
                }
                if t.is_symlink() {
                    let reason = broken.unwrap_or_else(|| "a link, which is not followed".into());
                    problem(&path, reason);
                    if !links_hide {
                        continue;
                    }
                }
                if is_dir {
                    match t.is_symlink() {
                        true => linked.push((o.priority, format!("{}\\", r.to_ascii_lowercase()))),
                        false => dirs.push((path, Some(r))),
                    }
                } else if t.is_file() || t.is_symlink() {
                    // origins come lowest priority first: a later one is the winning copy
                    let key = r.to_ascii_lowercase();
                    found.insert(
                        key,
                        Found {
                            priority: o.priority,
                            origin: o.name.clone(),
                            file: r,
                            path,
                            link: t.is_symlink(),
                        },
                    );
                }
            }
        }
    }
    let mut files: Vec<(String, Found)> = found
        .into_iter()
        .filter(|(key, f)| {
            !f.link
                && !linked
                    .iter()
                    .any(|(p, under)| *p > f.priority && key.starts_with(under))
                // Community Shaders asks the winner's name for the extension, in lower case.
                && (kind == PbrKind::Patcher || f.file.ends_with(".json"))
        })
        .collect();
    // shortcut: MO2 priority stands in for PGPatcher's own mod priority (modrules.json, 01 §1.5); read that file if the owner's orders differ.
    files.sort_by(|(ka, a), (kb, b)| b.priority.cmp(&a.priority).then_with(|| ka.cmp(kb)));
    for (_, f) in files {
        let parsed = std::fs::read(&f.path)
            .map_err(|e| e.to_string())
            .and_then(|b| String::from_utf8(b).map_err(|_| "not UTF-8".to_string()))
            .and_then(|t| {
                let text = t.trim_start_matches('\u{feff}').to_string();
                let v: Value = serde_json::from_str(&text).map_err(|e| format!("not JSON: {e}"))?;
                match wrong_shape(kind, &v) {
                    Some(why) => Err(why.to_string()),
                    None => Ok((text, v)),
                }
            });
        match parsed {
            Ok((text, content)) => {
                let json = PbrJson {
                    kind,
                    file: f.file,
                    path: f.path,
                    origin: f.origin,
                    text,
                    content,
                };
                for reason in unusable(&json) {
                    out.problems.push(PbrProblem {
                        path: json.path.clone(),
                        origin: json.origin.clone(),
                        reason,
                    });
                }
                out.files.push(json);
            }
            Err(reason) => out.problems.push(PbrProblem {
                path: f.path,
                origin: f.origin,
                reason,
            }),
        }
    }
    Ok(out)
}

/// (type, name, path) of `dir`'s entries. `listed`: the folder was found in its parent, so one that is gone now is a
/// problem; otherwise a folder that is not there has none.
fn list(
    dir: &Path,
    listed: bool,
    problem: &mut impl FnMut(&Path, String),
) -> Vec<(std::fs::FileType, String, PathBuf)> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            if listed || e.kind() != std::io::ErrorKind::NotFound {
                problem(dir, e.to_string());
            }
            return vec![];
        }
    };
    let mut out = vec![];
    for entry in rd {
        match entry.and_then(|e| Ok((e.file_type()?, e))) {
            Ok((t, e)) => out.push((t, e.file_name().to_string_lossy().into_owned(), e.path())),
            Err(e) => problem(dir, e.to_string()),
        }
    }
    out
}
