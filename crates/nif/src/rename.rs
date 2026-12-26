//! Renames shapes and nodes together with what names them in the same file (Note KD).
use crate::blocks::{all_links, name_of, Refused};
use crate::header::Header;
use crate::schema::{self, is_a, leaves, read, Links, Node, SetError};
use crate::text::{lossy, win1252};
use crate::write::NifDoc;
use crate::NifError;
use std::collections::{BTreeMap, BTreeSet};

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
    let picked: BTreeSet<u32> = blocks.iter().copied().collect();
    let chosen = |i: usize| picked.contains(&(i as u32));
    let old: BTreeSet<&String> = renamed
        .iter()
        .map(|x| &x.1)
        .filter(|n| !n.is_empty())
        .collect();
    let stays: BTreeSet<String> = (0..links.len())
        .filter(|&i| objects[i] && !chosen(i))
        .map(name)
        .collect();

    let mut doc = NifDoc::open(b).map_err(nif)?;
    let ansi = win1252(new)
        .map_err(|_| SetError::Value("a text with Windows-1252 characters only".into()))?;
    let index = doc.string(&ansi).map_err(SetError::from)?;
    for i in (0..links.len()).filter(|&i| GO_BY_NAME.iter().any(|k| is_a(h.kind(i), k))) {
        let nodes = read(&h, b, i, usize::MAX).map_err(SetError::from)?;
        let mut places = vec![];
        uses(&nodes, "", &mut places);
        let body = doc.block(i as u32).to_vec();
        // One pass over the block, however many places there are.
        let (mut out, mut from) = (vec![], 0);
        for p in places {
            let text = schema::text(&h.strings, p.name).unwrap_or_default();
            if !old.contains(&text) {
                continue;
            }
            match p.block {
                // Its pointer says which block is meant, a name alone doesn't.
                Some(to) if usize::try_from(to).is_ok_and(chosen) => {}
                Some(_) => continue,
                None if stays.contains(&text) => {
                    return Err(NameRefused::Shared {
                        by: i as u32,
                        field: p.path,
                        name: text,
                    })
                }
                None => {}
            }
            out.extend(&body[from..p.name.at]);
            match p.name.value {
                schema::Value::Str(_) => out.extend(index.to_le_bytes()),
                _ => {
                    out.extend((ansi.len() as u32).to_le_bytes());
                    out.extend(&ansi);
                }
            }
            from = p.name.at + p.name.len;
        }
        if from > 0 {
            out.extend(&body[from..]);
            doc.set_block(i as u32, out);
        }
    }
    for (i, _) in &renamed {
        schema::set(&mut doc, *i as u32, "Name", new)?;
    }
    let bytes = doc.bytes();
    all_links(&Header::parse(&bytes).map_err(nif)?, &bytes, false)?;

    let mut notes = vec![];
    if stays.contains(new) || picked.len() > 1 {
        notes.push(NameNote::Twice(new.to_string()));
    }
    let mut bones = BTreeSet::new();
    let by_block: BTreeMap<usize, &String> = renamed.iter().map(|x| (x.0, &x.1)).collect();
    for i in (0..links.len()).filter(|&i| is_a(h.kind(i), "NiSkinInstance")) {
        let named = links[i]
            .refs
            .iter()
            .filter(|r| r.field == "Bones" || r.field == "Skeleton Root");
        for r in named {
            let hit = usize::try_from(r.to).ok().and_then(|t| by_block.get(&t));
            bones.extend(
                hit.filter(|n| !n.is_empty())
                    .map(|n| (n.to_string(), i as u32)),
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
    Ok(Renamed { bytes, notes })
}

/// A block that finds a shape or node by the name `name`, whatever its case, as a clip or a palette does, or a skin with one of `objects`.
pub(crate) fn user_of(
    h: &Header,
    b: &[u8],
    links: &[Links],
    name: &[u8],
    objects: &[usize],
) -> Option<u32> {
    // Many blocks can name one long string.
    let is = |s: &[u8]| s.eq_ignore_ascii_case(name);
    let strings: Vec<bool> = h.strings.iter().map(|s| is(s)).collect();
    let named = |v: &Node| match &v.value {
        schema::Value::Str(i) => usize::try_from(*i).is_ok_and(|i| strings.get(i) == Some(&true)),
        schema::Value::Struct(v) => {
            matches!(v.last().map(|v| &v.value), Some(schema::Value::Bytes(b)) if is(b))
        }
        _ => false,
    };
    let uses_it = |&i: &usize| {
        if is_a(h.kind(i), "NiSkinInstance") {
            let bones = links[i].refs.iter();
            let mut bones = bones.filter(|r| r.field == "Bones" || r.field == "Skeleton Root");
            return bones.any(|r| usize::try_from(r.to).is_ok_and(|t| objects.contains(&t)));
        }
        if !GO_BY_NAME.iter().any(|k| is_a(h.kind(i), k)) {
            return false;
        }
        let nodes = read(h, b, i, usize::MAX).unwrap_or_default();
        let mut places = vec![];
        uses(&nodes, "", &mut places);
        places.iter().any(|p| named(p.name))
    };
    (0..links.len()).find(uses_it).map(|i| i as u32)
}

/// A place that holds the name of a shape or node.
struct Use<'a> {
    name: &'a Node,
    path: String,
    /// The block its pointer names, where it has one.
    block: Option<i32>,
}

/// In the order of the block.
fn uses<'a>(v: &'a [Node], up: &str, out: &mut Vec<Use<'a>>) {
    let pointer = |field: &str| {
        let to = v.iter().find(|n| n.name == field).map(|n| &n.value);
        match to {
            Some(schema::Value::Ref { to, .. }) => Some(*to),
            _ => None,
        }
    };
    for (i, n) in v.iter().enumerate() {
        let path = match (n.name, up) {
            ("", _) => format!("{up}[{i}]"),
            (name, "") => name.to_string(),
            (name, up) => format!("{up}.{name}"),
        };
        let block = match n.name {
            "Node Name" | "Accum Root Name" | "Bone Name" => None,
            // Without a pointer it has the name alone.
            "Look At Name" => pointer("Look At").filter(|t| *t >= 0),
            // A palette's entry; a sequence's own name has no pointer beside it.
            "Name" if n.ty == "SizedString" => pointer("AV Object"),
            _ => {
                match &n.value {
                    schema::Value::Struct(v) => uses(v, &path, out),
                    schema::Value::Array { items, .. } => uses(items, &path, out),
                    _ => {}
                }
                continue;
            }
        };
        out.push(Use {
            name: n,
            path,
            block,
        });
    }
}
