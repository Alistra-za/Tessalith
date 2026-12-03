//! The folders no test tool may touch: `%APPDATA%\sdc` (gui.toml, presets) and `%LOCALAPPDATA%\sdc` (scan.db, logs).
//! A tool captures them first thing, before it redirects either variable, and checks every path the caller chose
//! before its first access to it (FS audit Important 10; included with `#[path]` by `replan_timing`, `doc_shots`
//! and `ui_drive`).
use std::path::{Component, Path, PathBuf};

pub struct ProtectedRoots(Vec<PathBuf>);

impl ProtectedRoots {
    /// Reads the two variables now. A tool that redirects them later still protects the real folders.
    pub fn capture() -> Self {
        let roots = ["APPDATA", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .filter(|v| !v.is_empty())
            .map(|v| resolve(&PathBuf::from(v).join("sdc")))
            .collect();
        Self(roots)
    }

    /// `Err` when `p` is a protected folder or inside one, whether or not `p` exists yet: the longest existing
    /// ancestor is canonicalised (so a junction or a `..` cannot hide it) and compared ASCII-case-folded.
    pub fn check(&self, p: &Path) -> Result<(), String> {
        let at = fold(&resolve(p));
        match self.0.iter().find(|r| at.starts_with(&fold(r))) {
            Some(root) => Err(format!(
                "{} is inside {}, which test tools never touch",
                p.display(),
                root.display()
            )),
            None => Ok(()),
        }
    }
}

fn fold(p: &Path) -> Vec<String> {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect()
}

/// `p` made absolute, with its longest existing prefix canonicalised and the rest applied lexically.
fn resolve(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| p.to_path_buf(), |c| c.join(p))
    };
    let parts: Vec<Component> = abs.components().collect();
    for n in (1..=parts.len()).rev() {
        let head: PathBuf = parts[..n].iter().collect();
        let Ok(mut out) = head.canonicalize() else {
            continue;
        };
        for c in &parts[n..] {
            match c {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                other => out.push(other),
            }
        }
        return out;
    }
    abs
}
