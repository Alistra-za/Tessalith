//! Renames shapes and nodes together with what names them in the same file (Note KD).
use crate::blocks::{all_links, name_of, Refused};
use crate::header::Header;
use crate::schema::{self, is_a, leaves, read, SetError};
use crate::text::lossy;
use crate::write::NifDoc;
use crate::NifError;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq)]
pub struct Renamed {
    pub bytes: Vec<u8>,
    pub notes: Vec<NameNote>,
}

/// What the author must know, though the file is right.
#[derive(Debug, Clone, PartialEq)]
pub enum NameNote {
    /// More than one shape or node has the new name.
    Twice(String),
    /// A skin uses the block as a bone or skeleton root, which the game finds by name in the actor's skeleton.
    Bone { name: String, skin: u32 },
    /// The file names another file, or holds a text, that may use the old name.
    Outside(String),
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum NameRefused {
    #[error(transparent)]
    File(#[from] Refused),
    #[error("block {0} is no shape or node")]
    NoObject(u32),
    #[error("the new name is empty")]
    Empty,
    #[error("block {by} ({field}) uses the name {name:?}, which more than one shape or node has")]
    Shared {
        by: u32,
        field: String,
        name: String,
    },
    #[error(transparent)]
    Set(#[from] SetError),
}

/// The block types that go by the names of shapes and nodes.
const GO_BY_NAME: [&str; 4] = [
    "NiSequence",
    "NiDefaultAVObjectPalette",
    "BSBoneLODExtraData",
    "NiLookAtInterpolator",
];

/// Gives the shapes and nodes `blocks` the name `new`, also where sequences, palettes, bone LOD lists and look-at
/// interpolators name them. Refused when one of those uses a name that a block that isn't chosen has too: nobody can
/// say which one it means.
pub fn rename(b: &[u8], blocks: &[u32], new: &str) -> Result<Renamed, NameRefused> {
    if new.is_empty() {
        return Err(NameRefused::Empty);
    }
    let nif = |e: NifError| NameRefused::File(e.into());
    let h = Header::parse(b).map_err(nif)?;
    // A block that can't be read may hold the name.
    let links = all_links(&h, b, false)?;
    let objects: Vec<bool> = (0..links.len())
        .map(|i| is_a(h.kind(i), "NiAVObject"))
        .collect();
    for &i in blocks {
        match objects.get(i as usize) {
            None => return Err(Refused::NoBlock(i).into()),
            Some(false) => return Err(NameRefused::NoObject(i)),
            Some(true) => {}
        }
    }
    let texts = |i: usize| {
        let v = read(&h, b, i, usize::MAX).map_err(SetError::from)?;
        Ok::<_, NameRefused>(leaves(&h.strings, &v))
    };
    let name = |i: usize| lossy(&name_of(&h, b, i));
    // Block and old name; empty for a block without one, which nothing can go by.
    let renamed: Vec<(usize, String)> = blocks
        .iter()
        .map(|&i| (i as usize, name(i as usize)))
        .filter(|x| x.1 != new)
        .collect();
    if renamed.is_empty() {
        return Ok(Renamed {
            bytes: b.to_vec(),
            notes: vec![],
        });
    }
    let chosen = |i: usize| blocks.contains(&(i as u32));
    let old: BTreeSet<&String> = renamed
        .iter()
        .map(|x| &x.1)
        .filter(|n| !n.is_empty())
        .collect();
    let stays: BTreeSet<String> = (0..links.len())
        .filter(|&i| objects[i] && !chosen(i))
        .map(name)
        .collect();

    let mut places: Vec<(usize, String)> =
        renamed.iter().map(|x| (x.0, "Name".to_string())).collect();
    for i in (0..links.len()).filter(|&i| GO_BY_NAME.iter().any(|k| is_a(h.kind(i), k))) {
        let all = texts(i)?;
        for (path, text) in all.iter().filter(|x| old.contains(&x.1)) {
            let pointer = match path.rsplit('.').next() {
                Some("Node Name" | "Accum Root Name" | "Bone Name") => None,
                Some("Look At Name") => Some("Look At".to_string()),
                Some("Name") if path.starts_with("Objs[") => {
                    Some(path.replace(".Name", ".AV Object"))
                }
                // A sequence's own name, or a text of an animation.
                _ => continue,
            };
            // A pointer says which block is meant, a name alone doesn't.
            let to = pointer.and_then(|p| all.iter().find(|x| x.0 == p)?.1.parse().ok());
            match to {
                Some(to) if chosen(to) => {}
                Some(_) => continue,
                None if stays.contains(text) => {
                    return Err(NameRefused::Shared {
                        by: i as u32,
                        field: path.clone(),
                        name: text.clone(),
                    })
                }
                None => {}
            }
            places.push((i, path.clone()));
        }
    }
    let mut doc = NifDoc::open(b).map_err(nif)?;
    for (i, path) in places {
        schema::set(&mut doc, i as u32, &path, new)?;
    }

    let mut notes = vec![];
    if stays.contains(new) || blocks.iter().collect::<BTreeSet<_>>().len() > 1 {
        notes.push(NameNote::Twice(new.to_string()));
    }
    let mut bones = BTreeSet::new();
    for i in (0..links.len()).filter(|&i| is_a(h.kind(i), "NiSkinInstance")) {
        let named = links[i]
            .refs
            .iter()
            .filter(|r| r.field == "Bones" || r.field == "Skeleton Root");
        for r in named {
            let hit = renamed.iter().find(|x| i32::try_from(x.0) == Ok(r.to));
            bones.extend(
                hit.filter(|x| !x.1.is_empty())
                    .map(|x| (x.1.clone(), i as u32)),
            );
        }
    }
    notes.extend(
        bones
            .into_iter()
            .map(|(name, skin)| NameNote::Bone { name, skin }),
    );
    for i in 0..links.len() {
        let graph = is_a(h.kind(i), "BSBehaviorGraphExtraData");
        if !graph && !is_a(h.kind(i), "NiStringExtraData") {
            continue;
        }
        let field = if graph {
            "Behaviour Graph File"
        } else {
            "String Data"
        };
        let text = texts(i)?.into_iter().find(|x| x.0 == field).map(|x| x.1);
        let text = text.unwrap_or_default();
        let lower = text.to_ascii_lowercase();
        let file = graph || lower.ends_with(".xml") || lower.ends_with(".hkx");
        if !text.is_empty() && (file || old.iter().any(|n| text.contains(*n))) {
            notes.push(NameNote::Outside(text));
        }
    }
    Ok(Renamed {
        bytes: doc.bytes(),
        notes,
    })
}
