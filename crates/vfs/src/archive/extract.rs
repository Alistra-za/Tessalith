//! Which stored names an extract may write and which entries it would write (Note IL2). Nothing here touches the
//! destination.
use super::Archive;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UnsafeName {
    #[error("an empty path part")]
    Empty,
    #[error("a `.` or `..` part")]
    Dots,
    #[error("starts with a separator")]
    Rooted,
    #[error("a separator in the file name")]
    Separator,
    #[error("one of < > : \" | ? *")]
    Reserved,
    #[error("a control character")]
    Control,
    #[error("a part ends with a dot or a space")]
    Trailing,
    #[error("`{0}` is a Windows device name")]
    Device(String),
    #[error("a part longer than 255 characters")]
    TooLong,
}

/// The parts of a stored name, or the first refusal. Each kind is checked over all parts before the next kind, so
/// the refusal does not depend on where in the path the fault sits.
fn parts<'a>(folder: &'a str, name: &'a str) -> Result<Vec<&'a str>, UnsafeName> {
    if name.contains(['\\', '/']) {
        return Err(UnsafeName::Separator);
    }
    if folder.starts_with(['\\', '/']) {
        return Err(UnsafeName::Rooted);
    }
    let mut parts: Vec<&str> = folder.split(['\\', '/']).collect();
    parts.push(name);
    let first = |bad: fn(&str) -> bool| parts.iter().any(|p| bad(p));
    if first(|p| p.is_empty()) {
        return Err(UnsafeName::Empty);
    }
    if first(|p| p == "." || p == "..") {
        return Err(UnsafeName::Dots);
    }
    if first(|p| p.contains(['<', '>', ':', '"', '|', '?', '*'])) {
        return Err(UnsafeName::Reserved);
    }
    if first(|p| p.chars().any(|c| c < '\u{20}' || c == '\u{7F}')) {
        return Err(UnsafeName::Control);
    }
    if first(|p| p.ends_with(['.', ' '])) {
        return Err(UnsafeName::Trailing);
    }
    if let Some(p) = parts.iter().find(|p| is_device(p)) {
        return Err(UnsafeName::Device((*p).to_string()));
    }
    if first(|p| p.chars().count() > 255) {
        return Err(UnsafeName::TooLong);
    }
    Ok(parts)
}

/// `CON`, `PRN`, `AUX`, `NUL`, `COM1`..`COM9`, `LPT1`..`LPT9` (also with `¹ ² ³`) before the first dot, with or
/// without an extension and trailing spaces, in any ASCII case. Not Pack's `is_device_name`, which misses forms.
fn is_device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").trim_end_matches(' ');
    let up = stem.to_ascii_uppercase();
    if matches!(up.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    match up.strip_prefix("COM").or_else(|| up.strip_prefix("LPT")) {
        Some(rest) => {
            let mut it = rest.chars();
            matches!(
                (it.next(), it.next()),
                (Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None)
            )
        }
        None => false,
    }
}

/// The path below the destination for a stored folder and file name, or why there is none.
pub fn safe_rel(folder: &str, name: &str) -> Result<PathBuf, UnsafeName> {
    Ok(parts(folder, name)?.into_iter().collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub len: u64,
    pub modified: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    All,
    Folder(String),
    Items(Vec<usize>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// A different file is there.
    Exists(Seen),
    /// A file appeared there during this run.
    Appeared,
    Unsafe(UnsafeName),
    /// An earlier entry extracts to this path; its stored name.
    SamePath(String),
    /// The full sentence: what is in the way.
    Blocked(String),
    /// The entry could not be read.
    Corrupt(String),
    Io(String),
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::Exists(_) => f.write_str("a different file is there"),
            Why::Appeared => f.write_str("a file appeared there during this run"),
            Why::Unsafe(e) => write!(f, "the stored name is not safe to write ({e})"),
            Why::SamePath(s) => write!(f, "{s} extracts to the same path"),
            Why::Blocked(t) | Why::Corrupt(t) | Why::Io(t) => f.write_str(t),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotWritten {
    pub item: usize,
    pub stored: String,
    pub rel: Option<PathBuf>,
    pub why: Why,
}

/// One entry the run will try to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub item: usize,
    pub rel: PathBuf,
}

/// Stored folder or scope text as a game path: ASCII lower case, `/` read as `\`.
fn game_path(s: &str) -> String {
    s.to_ascii_lowercase().replace('/', "\\")
}

/// The entries in scope, settled without touching the destination: what to write, in record order, and what not to.
pub fn plan_extract(
    archive: &Archive,
    scope: &Scope,
) -> Result<(Vec<Claim>, Vec<NotWritten>), String> {
    let items = archive.items();
    let in_scope: Vec<usize> = match scope {
        Scope::All => (0..items.len()).collect(),
        Scope::Folder(f) => {
            let want = game_path(f);
            let under = format!("{want}\\");
            let hit: Vec<usize> = (0..items.len())
                .filter(|&i| {
                    let have = game_path(&archive.folders()[items[i].folder as usize]);
                    have == want || have.starts_with(&under)
                })
                .collect();
            if hit.is_empty() {
                return Err(format!("no files under {f}"));
            }
            hit
        }
        Scope::Items(v) => {
            if v.is_empty() {
                return Err("no entries chosen".to_string());
            }
            let mut v = v.clone();
            v.sort_unstable();
            v.dedup();
            if let Some(&i) = v.iter().find(|&&i| i >= items.len()) {
                return Err(format!("no entry {i}"));
            }
            v
        }
    };
    // Lower-cased path of a claimed file -> its stored name; lower-cased path of a folder a claim needs -> the stored
    // name of the first claim that needs it.
    let mut files: HashMap<String, String> = HashMap::new();
    let mut dirs: HashMap<String, String> = HashMap::new();
    let (mut claims, mut refused) = (vec![], vec![]);
    for i in in_scope {
        let it = &items[i];
        let stored = archive.stored_name(i);
        let folder = &archive.folders()[it.folder as usize];
        let ps = match parts(folder, &it.name) {
            Ok(ps) => ps,
            Err(e) => {
                refused.push(NotWritten {
                    item: i,
                    stored,
                    rel: None,
                    why: Why::Unsafe(e),
                });
                continue;
            }
        };
        let rel: PathBuf = ps.iter().collect();
        // keys[k] is the key of the first k+1 parts
        let mut keys: Vec<String> = Vec::with_capacity(ps.len());
        for p in &ps {
            let mut k = keys.last().cloned().unwrap_or_default();
            if !k.is_empty() {
                k.push('\\');
            }
            k.push_str(&p.to_lowercase());
            keys.push(k);
        }
        let (file_key, folder_keys) = keys.split_last().unwrap();
        let why = if let Some(first) = files.get(file_key) {
            Some(Why::SamePath(first.clone()))
        } else if let Some(first) = folder_keys.iter().find_map(|k| files.get(k)) {
            Some(Why::Blocked(format!(
                "{first} is a file where this entry needs a folder"
            )))
        } else {
            dirs.get(file_key).map(|first| {
                Why::Blocked(format!("{first} needs a folder where this entry is a file"))
            })
        };
        if let Some(why) = why {
            refused.push(NotWritten {
                item: i,
                stored,
                rel: Some(rel),
                why,
            });
            continue;
        }
        for k in folder_keys {
            dirs.entry(k.clone()).or_insert_with(|| stored.clone());
        }
        files.insert(file_key.clone(), stored);
        claims.push(Claim { item: i, rel });
    }
    Ok((claims, refused))
}
