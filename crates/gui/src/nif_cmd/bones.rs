//! What `check` says about a mesh that the game animates: each bone that is below another bone than in the skeleton
//! (Note OW).
use super::files::Input;
use super::pose::{listed, names, upward};
use super::read::behaviour;
use super::rows::Finding;
use super::sources::Sources;
use super::{guarded, rows::Lookup};
use nif::graph::read_graph;
use nif::header::Header;
use nif::hkx::{self, HkxError, Skeleton};
use nif::model::NifModel;
use nif::path::canon_model_str;
use nif::text::label;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

/// More differences than this are told as one.
const ONE_EACH: usize = 3;

/// Why there is no skeleton, and whether a file of the way to it wasn't found.
struct Lost {
    missing: bool,
    why: String,
}

impl From<String> for Lost {
    fn from(why: String) -> Lost {
        Lost {
            missing: false,
            why,
        }
    }
}

/// The skeleton and the name of its file, or why there is none.
type Found = Result<Rc<(String, Skeleton)>, Lost>;

/// The warnings, and the note with whether it is for a file that wasn't found.
type Checked = (Vec<Finding>, Option<(String, bool)>);

/// The skeletons of a run: each project is read once for all meshes of one data folder or archive.
#[derive(Default)]
pub(super) struct Bones(HashMap<(Option<PathBuf>, String), Found>);

/// The game compares names without their case.
fn key(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// The game path of the project that the mesh names. None without one, and for one below `AuxBones`: what is worn that
/// way (tails, SOS, TNG) is flat in the mesh and right.
pub(super) fn project(h: &Header, b: &[u8], m: &NifModel) -> Option<String> {
    let named = m.extras.values().find_map(|e| behaviour(h, b, e))?;
    // As a model path: some name it `Data\Meshes\...`.
    let named = canon_model_str(&named);
    let parts: Vec<&str> = named.split('/').filter(|p| !p.is_empty()).collect();
    (*parts.get(1)? != "auxbones").then(|| parts.join("\\"))
}

/// `rel` as a file that lies in `dir` names another: `..` goes up, never out of the Data folder.
fn join(dir: &[&str], rel: &str) -> Result<String, String> {
    let mut parts = dir.to_vec();
    for p in rel.split(['\\', '/']) {
        match p {
            "" | "." => {}
            ".." if parts.pop().is_some() => {}
            ".." => return Err(format!("{} leads out of the Data folder", label(rel))),
            p => parts.push(p),
        }
    }
    Ok(parts.join("\\"))
}

fn read<T>(
    mesh: &Input,
    sources: &Sources,
    game: &str,
    of: fn(&[u8]) -> Result<T, HkxError>,
) -> Result<T, Lost> {
    let shown = label(game);
    let file = sources.near(mesh, game);
    let file = file.map_err(|e| format!("{shown}: {e}"))?;
    let file = file.ok_or_else(|| Lost {
        missing: true,
        why: format!("{shown} isn't found"),
    })?;
    let read = file.read();
    let read = read.and_then(|b| guarded(|| of(&b).map_err(|e| e.to_string())));
    Ok(read.map_err(|e| format!("{}: {e}", label(&file.path.to_string_lossy())))?)
}

fn skeleton(mesh: &Input, sources: &Sources, project: &str) -> Found {
    let parts: Vec<&str> = project.split('\\').collect();
    let dir = &parts[..parts.len() - 1];
    let character = read(mesh, sources, project, hkx::character)?;
    let character = join(dir, &character)?;
    let mut rig = join(dir, &read(mesh, sources, &character, hkx::rig)?)?;
    // Some files name it as Havok's tools do.
    if rig.to_ascii_lowercase().ends_with(".hkt") {
        rig.truncate(rig.len() - 3);
        rig += "hkx";
    }
    let tree = read(mesh, sources, &rig, hkx::skeleton)?;
    let file = rig.rsplit('\\').next().unwrap_or_default().to_string();
    Ok(Rc::new((file, tree)))
}

impl Bones {
    /// The warnings for the mesh `file`; when its bones weren't checked though they should have been, the note that
    /// says why, and whether that is for a file that wasn't found.
    pub fn check(
        &mut self,
        file: &Input,
        b: &[u8],
        m: &NifModel,
        sources: &Sources,
        lookup: &Lookup,
    ) -> Result<Checked, String> {
        let h = Header::parse(b).map_err(|e| e.to_string())?;
        let Some(project) = project(&h, b, m) else {
            return Ok(Default::default());
        };
        let g = read_graph(&h, b);
        let names = names(&h, b, &g);
        // No bone can be below the wrong one with fewer than two.
        if names.len() < 2 {
            return Ok(Default::default());
        }
        let own = match &file.packed {
            None => super::sources::data_folder(&file.path),
            Some((archive, _)) => Some(archive.path().to_path_buf()),
        };
        let found = self
            .0
            .entry((own, key(&project)))
            .or_insert_with(|| skeleton(file, sources, &project));
        let (skeleton, tree) = match found {
            Ok(found) => (label(&found.0).into_owned(), &found.1),
            Err(lost) => {
                let mut note = format!("the bones weren't checked: {}", lost.why);
                if lost.missing && lookup.mo2.is_none() {
                    note += "; --mo2 <instance> looks in your load order too";
                }
                return Ok((vec![], Some((note, lost.missing))));
            }
        };
        let bones: Vec<String> = tree.bones.iter().map(|b| key(&b.name)).collect();
        if bones.len() < 2 {
            return Ok(Default::default());
        }
        let known: HashSet<&str> = bones.iter().map(String::as_str).collect();
        // The first of two nodes with one name; `names` is in block order.
        let mut node_of: HashMap<String, u32> = HashMap::new();
        for (n, name) in &names {
            if known.contains(key(name).as_str()) {
                node_of.entry(key(name)).or_insert(*n);
            }
        }
        let mut seen = HashSet::new();
        // Block, name, the finding's text.
        let mut wrong: Vec<(u32, &str, String)> = vec![];
        for (j, bone) in tree.bones.iter().enumerate() {
            if !seen.insert(&bones[j]) {
                continue;
            }
            let Some(&node) = node_of.get(&bones[j]) else {
                continue;
            };
            let mut want = bone.parent;
            while let Some(p) = want.filter(|&p| !node_of.contains_key(&bones[p])) {
                want = tree.bones[p].parent;
            }
            let above = || {
                let named = upward(&g, node).skip(1).filter_map(|n| names.get(&n));
                named.filter(|n| known.contains(key(n).as_str()))
            };
            let got = above().next();
            if got.map(|n| key(n)) == want.map(|p| bones[p].clone()) {
                continue;
            }
            let shown = |n: &str| format!("\"{}\"", label(n));
            let here = got.map_or("no bone".into(), |n| shown(n));
            let there = match want {
                Some(p) => format!("below {}", shown(&tree.bones[p].name)),
                None => "below none of this mesh's bones".into(),
            };
            let lost = want.filter(|&p| !above().any(|n| key(n) == bones[p]));
            let effect = match lost {
                Some(p) => format!("doesn't follow {}", shown(&tree.bones[p].name)),
                None => "doesn't move as the skeleton has it".into(),
            };
            let text = format!(
                "bone {} is below {here} here and {there} in {skeleton}: in game its part {effect}",
                shown(&bone.name)
            );
            wrong.push((node, &bone.name, text));
        }
        let warning = |block, text| Finding {
            error: false,
            block: Some(block),
            shape: None,
            text,
            fix: None,
        };
        let findings = if wrong.len() > ONE_EACH {
            let all: Vec<String> = wrong.iter().map(|w| w.1.to_string()).collect();
            let text = format!(
                "{} bones hang below other bones here than in {skeleton}, so they move differently in the game: {}",
                all.len(),
                listed(&all)
            );
            vec![warning(wrong[0].0, text)]
        } else {
            wrong.into_iter().map(|w| warning(w.0, w.2)).collect()
        };
        Ok((findings, None))
    }
}
