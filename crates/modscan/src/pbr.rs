//! The PBR JSON of an MO2 instance: PGPatcher's `PBRNifPatcher` and Community Shaders' `PBRTextureSets` and
//! `PBRMaterialObjects`. The winning loose copy of each file, its content as it stands, and what could not be read.
//! JSON packed in an archive is not read.
use crate::mo2::{loose_origins, Instance};
use crate::ScanError;
pub use pgpsim::Named;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One winning JSON file.
#[derive(Debug, Clone, PartialEq)]
pub struct PbrJson {
    /// Data-relative with `\`, as the winning copy spells it.
    pub file: String,
    pub path: PathBuf,
    /// The mod's name, `Data` or `overwrite`.
    pub origin: String,
    /// The file's text without a BOM.
    pub text: String,
    /// `text` parsed: every key, unknown ones too, arrays in file order (object keys are not in file order).
    pub content: Value,
}

impl PbrJson {
    /// The file name without its extension: the editor ID a Community Shaders file is for.
    pub fn edid(&self) -> &str {
        let name = self.file.rsplit('\\').next().unwrap_or(&self.file);
        name.rsplit_once('.').map_or(name, |x| x.0)
    }

    /// A PGPatcher file's entries and its `default` (`Value::Null` for a bare list), as they stand: not merged.
    /// Empty for another file.
    pub fn entries(&self) -> (&[Value], &Value) {
        const NULL: &Value = &Value::Null;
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

/// Something that is there and could not be used: no JSON, the wrong shape, or a file or folder that can't be read.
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
    read(inst, "PBRNifPatcher", true, |v| match v {
        Value::Array(_) => None,
        Value::Object(o) if o.get("entries").is_some_and(Value::is_array) => {
            (!o.contains_key("default")).then_some("no `default` beside `entries`")
        }
        _ => Some("neither a list of entries nor an object with `default` and `entries`"),
    })
}

/// `PBRTextureSets\*.json`, as Community Shaders reads it: that folder only, the extension in lower case.
pub fn texture_set_files(inst: &Instance) -> Result<PbrRead, ScanError> {
    read(inst, "PBRTextureSets", false, not_an_object)
}

/// `PBRMaterialObjects\*.json`, as [`texture_set_files`].
pub fn material_object_files(inst: &Instance) -> Result<PbrRead, ScanError> {
    read(inst, "PBRMaterialObjects", false, not_an_object)
}

fn not_an_object(v: &Value) -> Option<&'static str> {
    (!v.is_object()).then_some("not a JSON object")
}

/// The winning copy of each JSON under `folder`. `deep`: subfolders too, any case of `.json`. `wrong`: why a parsed
/// file has the wrong shape.
fn read(
    inst: &Instance,
    folder: &str,
    deep: bool,
    wrong: impl Fn(&Value) -> Option<&'static str>,
) -> Result<PbrRead, ScanError> {
    let (origins, _) = loose_origins(inst)?;
    let mut found: HashMap<String, (i32, String, PathBuf, String)> = HashMap::new();
    let mut out = PbrRead::default();
    for o in &origins {
        let mut problem = |path: &Path, e: std::io::Error| {
            out.problems.push(PbrProblem {
                path: path.to_path_buf(),
                origin: o.name.clone(),
                reason: e.to_string(),
            })
        };
        let mut dirs: Vec<(PathBuf, String)> = list(&o.root, &mut problem)
            .into_iter()
            .filter(|(t, name, _)| t.is_dir() && name.eq_ignore_ascii_case(folder))
            .map(|(_, name, path)| (path, name))
            .collect();
        while let Some((d, rel)) = dirs.pop() {
            // `file_type` does not follow links: a link or junction (a loop, or a path out of the mod) is skipped.
            for (t, name, path) in list(&d, &mut problem) {
                let r = format!("{rel}\\{name}");
                let json = |x: &std::ffi::OsStr| match deep {
                    true => x.eq_ignore_ascii_case("json"),
                    false => x == "json",
                };
                if t.is_dir() && deep {
                    dirs.push((path, r));
                } else if t.is_file() && path.extension().is_some_and(json) {
                    // origins come lowest priority first: a later one is the winning copy
                    let key = r.to_ascii_lowercase();
                    found.insert(key, (o.priority, r, path, o.name.clone()));
                }
            }
        }
    }
    let mut files: Vec<_> = found.into_iter().collect();
    // shortcut: MO2 priority stands in for PGPatcher's own mod priority (modrules.json, 01 §1.5); read that file if the owner's orders differ.
    files.sort_by(|(ka, a), (kb, b)| b.0.cmp(&a.0).then_with(|| ka.cmp(kb)));
    for (_, (_, file, path, origin)) in files {
        let parsed = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|b| String::from_utf8(b).map_err(|_| "not UTF-8".to_string()))
            .and_then(|t| {
                let text = t.trim_start_matches('\u{feff}').to_string();
                let v: Value = serde_json::from_str(&text).map_err(|e| format!("not JSON: {e}"))?;
                match wrong(&v) {
                    Some(why) => Err(why.to_string()),
                    None => Ok((text, v)),
                }
            });
        match parsed {
            Ok((text, content)) => out.files.push(PbrJson {
                file,
                path,
                origin,
                text,
                content,
            }),
            Err(reason) => out.problems.push(PbrProblem {
                path,
                origin,
                reason,
            }),
        }
    }
    Ok(out)
}

/// (type, name, path) of `dir`'s entries; a folder that is not there has none.
fn list(
    dir: &Path,
    problem: &mut impl FnMut(&Path, std::io::Error),
) -> Vec<(std::fs::FileType, String, PathBuf)> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                problem(dir, e);
            }
            return vec![];
        }
    };
    let mut out = vec![];
    for entry in rd {
        match entry.and_then(|e| Ok((e.file_type()?, e))) {
            Ok((t, e)) => out.push((t, e.file_name().to_string_lossy().into_owned(), e.path())),
            Err(e) => problem(dir, e),
        }
    }
    out
}
