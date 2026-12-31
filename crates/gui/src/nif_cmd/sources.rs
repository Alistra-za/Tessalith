//! Where a command finds a mesh by its game path, and `render` the textures of one: the way the game does, a loose
//! file before an archive, the higher mod before the lower one, the later archive before the earlier one (Notes KJ, KS).
use super::files::{is_nif, resolved, Input, Pick};
use super::out::usage;
use super::rows::{Lookup, Row, Usage};
use crate::model::viewport3d::{oversized, DETAIL_MAX};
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
    /// Archives of packed meshes and the ones that belong to them, opened once for all pictures.
    beside: RefCell<HashMap<PathBuf, Rc<Archive>>>,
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
            beside: RefCell::default(),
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
        let (mut bsas, ..) = active_bsas(&inst, &loose).map_err(|e| bad(e.into()))?;
        // Both come with the one that wins last.
        t.roots.extend(loose.into_iter().rev().map(|o| o.root));
        bsas.sort_by_key(|b| std::cmp::Reverse(b.rank));
        t.archives
            .extend(bsas.into_iter().map(|b| Archive::at(b.path)));
        Ok(t)
    }

    /// A load order that is known, each part with the one that wins first.
    #[cfg(feature = "physics")]
    pub fn ordered((roots, archives): (Vec<PathBuf>, Vec<PathBuf>)) -> Sources {
        Sources {
            roots,
            archives: archives.into_iter().map(Archive::at).collect(),
            ..Sources::default()
        }
    }

    /// Whether a load order was named.
    pub fn any(&self) -> bool {
        !self.own
    }

    /// What the game loads for `game`, a path that starts with `meshes`, without doubled separators. An archive that can't be read is an error: it
    /// may hold the file.
    pub fn find(&self, game: &str) -> Result<Option<Input>, String> {
        let key = canon_mesh(game);
        let rel = PathBuf::from(game);
        in_data(&rel)?;
        if let Some(root) = self.roots.iter().find(|r| r.join(&rel).is_file()) {
            let path = root.join(&rel);
            return Ok(Some(Input::found(path, rel)));
        }
        for a in &self.archives {
            let (archive, names) = a.index().as_ref().map_err(String::clone)?;
            if let Some(&i) = names.get(&key) {
                return match Input::packed(archive, i) {
                    Ok(hit) => Ok(Some(Input { found: true, ..hit })),
                    Err((path, why)) => Err(format!("{path}: {why}")),
                };
            }
        }
        Ok(None)
    }

    /// What the game path `game` names for the mesh `mesh`: what [`Sources::find`] gets, as in the game, and else what
    /// its own data folder or archive has, for a mod that isn't switched on.
    pub fn near(&self, mesh: &Input, game: &str) -> Result<Option<Input>, String> {
        if let Some(hit) = self.find(game)? {
            return Ok(Some(hit));
        }
        let rel = PathBuf::from(game);
        let loose = own_folder(mesh)
            .map(|f| f.join(&rel))
            .filter(|p| p.is_file());
        if let Some(path) = loose {
            return Ok(Some(Input::found(path, rel)));
        }
        let Some((a, _)) = &mesh.packed else {
            return Ok(None);
        };
        let own = self.opened(a.path());
        let (archive, names) = own.index().as_ref().map_err(String::clone)?;
        match names.get(&canon_mesh(game)) {
            Some(&i) => Input::packed(archive, i).map(Some).map_err(|e| e.1),
            None => Ok(None),
        }
    }

    /// The folders `game` of the load order and of the mesh's own mod, the one that wins last.
    #[cfg(feature = "physics")]
    pub fn folders(&self, mesh: &Input, game: &str) -> Vec<PathBuf> {
        let own = own_folder(mesh).filter(|o| !self.roots.contains(o));
        let all = own.iter().chain(self.roots.iter().rev());
        use std::io::ErrorKind;
        // One that can't be looked at stays, so that reading it says why.
        let there = |f: &PathBuf| match std::fs::metadata(f) {
            Ok(m) => m.is_dir(),
            Err(e) => !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
        };
        all.map(|r| r.join(game)).filter(there).collect()
    }

    /// The archive at `path`, opened once for the run.
    fn opened(&self, path: &Path) -> Rc<Archive> {
        let mut all = self.beside.borrow_mut();
        let new = || Rc::new(Archive::at(path.to_path_buf()));
        all.entry(path.to_path_buf()).or_insert_with(new).clone()
    }

    /// Every mesh whose game path `rule` takes, once, from where the game loads it, by game path; and the rows of those
    /// whose names are no paths.
    pub fn matching(&self, rule: &str) -> Result<(Vec<Input>, Vec<Row>), String> {
        let (pick, folder) = (Pick::new(rule)?, Pick::folder(rule));
        in_data(&folder)?;
        let mut all: BTreeMap<String, Result<Input, (String, String)>> = BTreeMap::new();
        for root in &self.roots {
            let dir = root.join(&folder);
            if !dir.is_dir() {
                continue;
            }
            // The folders above it too: one may be a link that something below leads back to.
            let above = folder.ancestors().filter(|a| !a.as_os_str().is_empty());
            let seen = above
                .map(|a| real(&root.join(a)))
                .collect::<Result<Vec<_>, _>>()?;
            walk(&dir, &folder, &seen, &mut |path, rel| {
                let key = canon_mesh(&rel.to_string_lossy());
                if pick.takes(&key) {
                    all.entry(key)
                        .or_insert_with(|| Ok(Input::found(path, rel)));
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
                    let hit = Input::packed(archive, *i);
                    let hit = hit.map(|hit| Input { found: true, ..hit });
                    all.insert(key.clone(), hit);
                }
            }
        }
        let (mut files, mut failed) = (vec![], vec![]);
        for f in all.into_values() {
            match f {
                Ok(f) => files.push(f),
                Err((path, why)) => failed.push(Row::Failed { path, why }),
            }
        }
        Ok((files, failed))
    }

    /// The loose folder of the load order that `out` is, or is below, or that gets its meshes through a link.
    pub fn holds(&self, out: &Path) -> Option<&Path> {
        let key = |p: PathBuf| {
            let real = resolved(&p).unwrap_or(p);
            format!("{}/", path_key(&real).trim_end_matches('/'))
        };
        let with_meshes = |p: &Path| [key(p.to_path_buf()), key(p.join("meshes"))];
        let outs = with_meshes(out);
        let holds = |r: &&PathBuf| {
            let roots = with_meshes(r);
            outs.iter().any(|o| roots.iter().any(|r| o.starts_with(r)))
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
        let (mut own, mut beside) = (vec![], Vec::<Rc<Archive>>::new());
        for n in nifs.iter().filter(|_| self.own) {
            match &n.packed {
                None => own.extend(data_folder(&n.path)),
                Some((a, _)) => {
                    let file = a.path();
                    if beside.iter().any(|b| b.path == file) {
                        continue;
                    }
                    own.extend(file.parent().map(Path::to_path_buf));
                    let mut name = file.file_stem().unwrap_or_default().to_os_string();
                    name.push(" - Textures.bsa");
                    let textures = file.with_file_name(name);
                    beside.push(self.opened(file));
                    if textures.is_file() {
                        beside.push(self.opened(&textures));
                    }
                }
            }
        }
        let tell = |text: String| {
            let mut p = problems.borrow_mut();
            if !p.contains(&text) {
                p.push(text);
            }
        };
        move |norm: &str| {
            // Note OT: Community Shaders' skin detail map is optional; failing to read it is no problem of the
            // picture's.
            let problem = |text| {
                if norm != nif::path::CS_SKIN_DETAIL {
                    tell(text);
                }
            };
            let rel = Path::new(norm);
            // A NIF comes from strangers: `textures/../..` would leave the folders.
            if !inside(rel) {
                return None;
            }
            let loose = own.iter().chain(&self.roots).map(|r| r.join(rel));
            if let Some(file) = loose.into_iter().find(|p| p.is_file()) {
                if norm == nif::path::CS_SKIN_DETAIL && oversized(&file, DETAIL_MAX) {
                    return None;
                }
                let read = std::fs::read(&file);
                return read
                    .map_err(|e| problem(format!("{}: {e}", file.display())))
                    .ok();
            }
            let near = beside.iter().map(Rc::as_ref);
            for a in near.chain(&self.archives) {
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

/// The Data folder of the mod that `mesh` is in.
fn own_folder(mesh: &Input) -> Option<PathBuf> {
    match &mesh.packed {
        None => data_folder(&mesh.path),
        Some((a, _)) => a.path().parent().map(Path::to_path_buf),
    }
}

/// Every part names a file or folder: none leads up or to a drive.
fn inside(rel: &Path) -> bool {
    rel.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Windows drops a dot or space at the end of a name, so the file it finds has another path than the one named.
fn in_data(rel: &Path) -> Result<(), String> {
    let dropped = |c: Component| c.as_os_str().to_string_lossy().ends_with(['.', ' ']);
    match inside(rel) && !rel.components().any(dropped) {
        true => Ok(()),
        false => Err("not a path below the Data folder".into()),
    }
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
        } else if is_nif(&path) && (!link || path.is_file()) {
            f(path, rel);
        }
    }
    Ok(())
}

/// The folder that stands for the game's Data folder: the one that holds the mesh's `meshes` folder, else the nearest
/// one above the mesh that has a `textures` folder.
pub(super) fn data_folder(nif: &Path) -> Option<PathBuf> {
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
