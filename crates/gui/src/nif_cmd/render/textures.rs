//! Where `render` finds a mesh's textures, the way the game does: a loose file before an archive, the higher mod before
//! the lower one, the later archive before the earlier one (Note KI).
use super::super::out::usage;
use super::super::rows::Usage;
use modscan::archives::active_bsas;
use modscan::mo2::{loose_origins, Instance};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use vfs::bsa::Bsa;

/// An archive and the place of each of its files, read when the first texture isn't loose.
struct Archive {
    path: PathBuf,
    index: OnceCell<Result<(Bsa, HashMap<String, usize>), String>>,
}

impl Archive {
    fn index(&self) -> &Result<(Bsa, HashMap<String, usize>), String> {
        self.index.get_or_init(|| {
            let b = Bsa::open(&self.path).map_err(|e| format!("{}: {e}", self.path.display()))?;
            let names = b.entries.iter().enumerate();
            let names = names.map(|(i, e)| (e.norm.clone(), i)).collect();
            Ok((b, names))
        })
    }
}

#[derive(Default)]
pub struct Textures {
    /// Folders laid out like the game's Data folder, the one that wins first.
    roots: Vec<PathBuf>,
    archives: Vec<Archive>,
    /// Neither a folder nor a profile was named: each mesh's own folder is used.
    own: bool,
}

impl Textures {
    pub fn new(
        data: &[PathBuf],
        mo2: Option<&Path>,
        profile: Option<&str>,
    ) -> Result<Textures, Usage> {
        if let Some(d) = data.iter().find(|d| !d.is_dir()) {
            return usage(format!("{}: not a folder", d.display()));
        }
        let mut t = Textures {
            roots: data.to_vec(),
            archives: vec![],
            own: data.is_empty() && mo2.is_none(),
        };
        let Some(mo2) = mo2 else {
            return match profile {
                Some(_) => usage("--profile needs --mo2".into()),
                None => Ok(t),
            };
        };
        let bad = |e: modscan::ScanError| Usage {
            text: format!("{}: {e}", mo2.display()),
            ..Usage::default()
        };
        let inst = Instance::load(mo2, profile).map_err(bad)?;
        let (loose, _) = loose_origins(&inst).map_err(bad)?;
        let (mut bsas, _) = active_bsas(&inst, &loose);
        // Both come with the one that wins last.
        t.roots.extend(loose.into_iter().rev().map(|o| o.root));
        bsas.sort_by_key(|b| std::cmp::Reverse(b.rank));
        t.archives.extend(bsas.into_iter().map(|b| Archive {
            path: b.path,
            index: OnceCell::new(),
        }));
        Ok(t)
    }

    /// The lookup for the meshes `nifs`; what can't be read goes to `problems`, each text once.
    ///
    /// shortcut: asks every folder for every texture; index the folders when a profile with thousands of mods is slow.
    pub fn of<'a>(
        &'a self,
        nifs: &[&Path],
        problems: &'a RefCell<Vec<String>>,
    ) -> impl Fn(&str) -> Option<Vec<u8>> + 'a {
        let own: Vec<PathBuf> = match self.own {
            true => nifs.iter().filter_map(|n| data_folder(n)).collect(),
            false => vec![],
        };
        let problem = |text: String| {
            let mut p = problems.borrow_mut();
            if !p.contains(&text) {
                p.push(text);
            }
        };
        move |norm: &str| {
            let rel = Path::new(norm);
            // A NIF comes from strangers: `textures/../..` would leave the folders.
            if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
                return None;
            }
            let loose = own.iter().chain(&self.roots).map(|r| r.join(rel));
            if let Some(file) = loose.into_iter().find(|p| p.is_file()) {
                let read = std::fs::read(&file);
                return read
                    .map_err(|e| problem(format!("{}: {e}", file.display())))
                    .ok();
            }
            for a in &self.archives {
                match a.index() {
                    Err(e) => problem(e.clone()),
                    Ok((b, names)) => {
                        if let Some(&i) = names.get(norm) {
                            let read = b.read(&b.entries[i]);
                            return read
                                .map_err(|e| {
                                    problem(format!("{norm} in {}: {e}", a.path.display()))
                                })
                                .ok();
                        }
                    }
                }
            }
            None
        }
    }
}

/// The folder that stands for the game's Data folder: the one that holds the mesh's `meshes` folder, else the nearest
/// one above the mesh that has a `textures` folder.
fn data_folder(nif: &Path) -> Option<PathBuf> {
    let full = std::path::absolute(nif).ok()?;
    let is_meshes = |a: &&Path| {
        a.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("meshes"))
    };
    let above = || full.ancestors().skip(1);
    above()
        .find(is_meshes)
        .and_then(Path::parent)
        .or_else(|| above().find(|a| a.join("textures").is_dir()))
        .map(Path::to_path_buf)
}
