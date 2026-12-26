//! Where a command finds a mesh by its game path, and `render` the textures of one: the way the game does, a loose
//! file before an archive, the higher mod before the lower one, the later archive before the earlier one (Notes KJ, KS).
use super::files::{is_nif, Input, Pick};
use super::out::usage;
use super::rows::Usage;
use engine::publish::{is_reparse_point, path_key};
use modscan::archives::active_bsas;
use modscan::mo2::{loose_origins, Instance};
use nif::path::canon_mesh;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

/// Its files by [`canon_mesh`] of the stored name; the last of two with one name.
type Index = (Rc<vfs::archive::Archive>, HashMap<String, usize>);

/// The load order that a command looks in; the default is none.
#[derive(Debug, Clone, Default)]
pub struct Lookup {
    /// Folders laid out like the game's Data folder, the one that wins first.
    pub data: Vec<PathBuf>,
    /// An MO2 instance, looked in after `data`.
    pub mo2: Option<PathBuf>,
    pub profile: Option<String>,
}

/// An archive and the place of each of its files, read when the first file isn't loose.
struct Archive {
    path: PathBuf,
    index: OnceCell<Result<Index, String>>,
}

impl Archive {
    fn at(path: PathBuf) -> Archive {
        let index = OnceCell::new();
        Archive { path, index }
    }

    fn index(&self) -> &Result<Index, String> {
        self.index.get_or_init(|| {
            let a = vfs::archive::Archive::open(&self.path);
            let a = a.map_err(|e| format!("{}: {e}", self.path.display()))?;
            let names = (0..a.items().len()).map(|i| (canon_mesh(&a.stored_name(i)), i));
            let names = names.collect();
            Ok((Rc::new(a), names))
        })
    }
}

#[derive(Default)]
pub struct Sources {
    /// Folders laid out like the game's Data folder, the one that wins first.
    roots: Vec<PathBuf>,
    archives: Vec<Archive>,
    /// Neither a folder nor a profile was named: each mesh's own folder is used.
    own: bool,
}

impl Sources {
    pub fn new(lookup: &Lookup) -> Result<Sources, Usage> {
        let (data, mo2) = (&lookup.data, lookup.mo2.as_deref());
        let profile = lookup.profile.as_deref();
        if let Some(d) = data.iter().find(|d| !d.is_dir()) {
            return usage(format!("{}: not a folder", d.display()));
        }
        let mut t = Sources {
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
        t.archives
            .extend(bsas.into_iter().map(|b| Archive::at(b.path)));
        Ok(t)
    }

    /// Whether a load order was named.
    pub fn any(&self) -> bool {
        !self.own
    }

    /// What the game loads for `game`, a path that starts with `meshes`. An archive that can't be read is an error: it
    /// may hold the file.
    pub fn find(&self, game: &str) -> Result<Option<Input>, String> {
        let key = canon_mesh(game);
        let rel: PathBuf = Path::new(&game.replace('/', "\\")).components().collect();
        if !inside(&rel) {
            return Err("it leads out of the Data folder".into());
        }
        if let Some(root) = self.roots.iter().find(|r| r.join(&rel).is_file()) {
            let path = root.join(&rel);
            return Ok(Some(Input::found(path, rel)));
        }
        for a in &self.archives {
            let (archive, names) = a.index().as_ref().map_err(String::clone)?;
            if let Some(&i) = names.get(&key) {
                let hit = Input::packed(archive, i)?;
                return Ok(Some(Input { found: true, ..hit }));
            }
        }
        Ok(None)
    }

    /// Every mesh whose game path `pick` takes, once, from where the game loads it; by game path.
    pub fn matching(&self, pick: &Pick) -> Result<Vec<Input>, String> {
        let mut all: BTreeMap<String, Input> = BTreeMap::new();
        for root in &self.roots {
            let dir = root.join("meshes");
            if !dir.is_dir() {
                continue;
            }
            let seen = vec![real(&dir)?];
            walk(&dir, Path::new("meshes"), &seen, &mut |path, rel| {
                let key = canon_mesh(&rel.to_string_lossy());
                if pick.takes(&key) {
                    all.entry(key).or_insert_with(|| Input::found(path, rel));
                }
            })?;
        }
        for a in &self.archives {
            let (archive, names) = a.index().as_ref().map_err(String::clone)?;
            let hits = names.iter().filter(|(key, _)| {
                key.starts_with("meshes/") && is_nif(Path::new(key)) && pick.takes(key)
            });
            for (key, i) in hits {
                if !all.contains_key(key) {
                    let hit = Input::packed(archive, *i)?;
                    all.insert(key.clone(), Input { found: true, ..hit });
                }
            }
        }
        Ok(all.into_values().collect())
    }

    /// The loose folder of the load order that `out` is, or is below. `out` is resolved.
    pub fn holds(&self, out: &Path) -> Option<&Path> {
        let out = format!("{}/", path_key(out).trim_end_matches('/'));
        let holds = |r: &&PathBuf| {
            let key = std::fs::canonicalize(r).map(|r| path_key(&r));
            key.is_ok_and(|k| out.starts_with(&format!("{}/", k.trim_end_matches('/'))))
        };
        self.roots.iter().find(holds).map(PathBuf::as_path)
    }

    /// The lookup for the meshes `nifs`; what can't be read goes to `problems`, each text once.
    ///
    /// shortcut: asks every folder for every texture; index the folders when a profile with thousands of mods is slow.
    pub fn of<'a>(
        &'a self,
        nifs: &[Input],
        problems: &'a RefCell<Vec<String>>,
    ) -> impl Fn(&str) -> Option<Vec<u8>> + 'a {
        let (mut own, mut beside) = (vec![], vec![]);
        for n in nifs.iter().filter(|_| self.own) {
            match &n.packed {
                None => own.extend(data_folder(&n.path)),
                Some((a, _)) => {
                    let file = a.path();
                    own.extend(file.parent().map(Path::to_path_buf));
                    let mut name = file.file_stem().unwrap_or_default().to_os_string();
                    name.push(" - Textures.bsa");
                    let textures = file.with_file_name(name);
                    beside.push(Archive::at(file.to_path_buf()));
                    if textures.is_file() {
                        beside.push(Archive::at(textures));
                    }
                }
            }
        }
        let problem = |text: String| {
            let mut p = problems.borrow_mut();
            if !p.contains(&text) {
                p.push(text);
            }
        };
        move |norm: &str| {
            let rel = Path::new(norm);
            // A NIF comes from strangers: `textures/../..` would leave the folders.
            if !inside(rel) {
                return None;
            }
            let loose = own.iter().chain(&self.roots).map(|r| r.join(rel));
            if let Some(file) = loose.into_iter().find(|p| p.is_file()) {
                let read = std::fs::read(&file);
                return read
                    .map_err(|e| problem(format!("{}: {e}", file.display())))
                    .ok();
            }
            for a in beside.iter().chain(&self.archives) {
                match a.index() {
                    Err(e) => problem(e.clone()),
                    Ok((archive, names)) => {
                        if let Some(&i) = names.get(norm) {
                            let read = archive.read(i);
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

/// Every part names a file or folder: none leads up or to a drive.
fn inside(rel: &Path) -> bool {
    rel.components().all(|c| matches!(c, Component::Normal(_)))
}

fn real(p: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// `f` for every `.nif` below `dir`, links to folders included, because mod managers deploy with them. `seen` has the
/// real place of each linked folder on the way here: a circle ends.
fn walk(
    dir: &Path,
    rel: &Path,
    seen: &[PathBuf],
    f: &mut dyn FnMut(PathBuf, PathBuf),
) -> Result<(), String> {
    let bad = |e: std::io::Error| format!("{}: {e}", dir.display());
    for e in std::fs::read_dir(dir).map_err(bad)? {
        let e = e.map_err(bad)?;
        let (path, rel) = (e.path(), rel.join(e.file_name()));
        let own = e.metadata().map_err(bad)?;
        let link = is_reparse_point(&own);
        // A link that leads nowhere holds nothing.
        if own.is_dir() || (link && path.is_dir()) {
            let mut seen = seen.to_vec();
            if link {
                let to = real(&path)?;
                let here = real(dir)?;
                if here.starts_with(&to) || seen.contains(&to) {
                    continue;
                }
                seen.push(to);
            }
            walk(&path, &rel, &seen, f)?;
        } else if is_nif(&path) && path.is_file() {
            f(path, rel);
        }
    }
    Ok(())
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
