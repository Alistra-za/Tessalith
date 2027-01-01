//! The files that a worn mesh's physics needs, found as the game finds them (Note QF). No command of `sdc nif` uses it.
use super::files::{any_file, Input};
use super::sources::Sources;
use std::path::{Path, PathBuf};

pub struct File {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

/// Not `Send`: make it on the thread that asks. A file that isn't loose can open most of the load order's archives.
pub struct Worn {
    mesh: Input,
    sources: Sources,
}

impl Worn {
    /// `mesh`: on disk, or `X.bsa\inner\path`. `order`: the mod folders and the archives, each with the one that wins first.
    pub fn new(mesh: &Path, order: (Vec<PathBuf>, Vec<PathBuf>)) -> Result<Worn, String> {
        let sources = Sources::ordered(order);
        let mesh = any_file(mesh, &sources).map_err(|e| e.text)?;
        Ok(Worn { mesh, sources })
    }

    /// What the game loads for `game`, else what the mesh's own mod has. None: neither has it.
    /// A loose file of more than `most` bytes is not read.
    pub fn find(&self, game: &str, most: usize) -> Result<Option<File>, String> {
        let bad = |e: String| format!("{game}: {e}");
        let parts: Vec<&str> = game.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
        let Some(hit) = self
            .sources
            .near(&self.mesh, &parts.join("\\"))
            .map_err(bad)?
        else {
            return Ok(None);
        };
        let bytes = match hit.packed {
            None => smp_sim::limits::read(&hit.path, most),
            Some(_) => hit.read(),
        };
        let bytes = bytes.map_err(|e| format!("{}: {e}", hit.path.display()))?;
        Ok(Some(File {
            path: hit.path,
            bytes,
        }))
    }

    /// The loose folders `game` of all mods, the one that wins last.
    pub fn folders(&self, game: &str) -> Vec<PathBuf> {
        self.sources.folders(&self.mesh, game)
    }
}
