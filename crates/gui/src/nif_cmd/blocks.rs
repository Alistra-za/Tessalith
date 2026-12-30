//! `remove` and `copy`: whole blocks out of a NIF, or from one into another (Note KC). `new`, `node` and `order`: a
//! new file, a new node, and the order of a node's children (Note KT). `move`: blocks under another node (Note QB).
use super::bones::Bones;
use super::files::{is_nif, one, Input};
use super::out::{kept, no_clash, real_output, usage, write};
use super::rows::{Done, Finding, MoveRequest, NodeRequest, Row, SetState, Usage, WriteTo};
use super::sources::Sources;
use super::{guarded, read, Lookup, Tally};
use engine::publish::path_key;
use nif::blocks::{Changed, Note, Refused};
use nif::edit::validate::validate;
use nif::header::Header;
use nif::model::read_model;
use nif::nodes::{Move, NewNode};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use vfs::archive::safe_rel;

/// `file` without `block` and what only it used. One [`Row::Blocks`].
pub fn remove(
    file: &Path,
    block: u32,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    change(&[file], Some(block), lookup, to, row, |b| {
        nif::blocks::remove(&b[0], block)
    })
}

/// `into` with `block` of `from` and all it uses, under the node `under`: its name, or `#` and its block number. The
/// new file has the name of `into`. One [`Row::Blocks`].
pub fn copy(
    from: &Path,
    block: u32,
    into: &Path,
    under: &str,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    let under = nif::text::win1252(under).or_else(usage)?;
    change(&[from, into], Some(block), lookup, to, row, |b| {
        nif::blocks::copy(&b[0], block, &b[1], &under)
    })
}

/// A file with one node and nothing else: `BSFadeNode` for buildings and clutter, `NiNode` for armour and hair. `file`
/// is its path below the output folder. One [`Row::Blocks`].
pub fn new(
    file: &Path,
    kind: &str,
    name: &str,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    one_of(kind, &["BSFadeNode", "NiNode"])?;
    let name = node_name(name)?;
    let text = file.to_string_lossy().replace('/', "\\");
    // It wants a folder; the file may be in the output folder itself.
    let below = format!("_\\{text}");
    let (folder, last) = below.rsplit_once('\\').unwrap_or_default();
    let rel = safe_rel(folder, last);
    let rel = rel.or_else(|e| usage(format!("{text}: {e}")))?;
    let rel: PathBuf = rel.components().skip(1).collect();
    if !is_nif(&rel) {
        return usage(format!("{text}: the new file's name must end in .nif"));
    }
    let out = real_output(&to.out, &[])?;
    let made = guarded(|| {
        let bytes = nif::nodes::file(kind, &name).map_err(|e| e.to_string())?;
        let dest = out.join(&rel);
        let kept = kept(&out, &dest, to.overwrite)?;
        Ok(Row::Blocks {
            path: text.clone(),
            out: to.out.join(&rel).display().to_string(),
            state: write(to, &dest, kept, &bytes, false)?,
            removed: vec![],
            added: vec![(0, kind.into())],
            notes: vec![],
            findings: vec![],
        })
    });
    let r = made.unwrap_or_else(|why| Row::Failed { path: text, why });
    let mut tally = Tally::default();
    tally.0.files = 1;
    tally.count(&r);
    row(r);
    Ok(tally.done())
}

/// `file` with a new node. One [`Row::Blocks`].
pub fn node(
    file: &Path,
    req: &NodeRequest,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    one_of(&req.kind, &["NiNode", "NiBillboardNode", "NiSwitchNode"])?;
    if !req.at.iter().all(|v| v.is_finite()) {
        return usage("the place of a node is three numbers".into());
    }
    let name = node_name(&req.name)?;
    let under = nif::text::win1252(&req.under).or_else(usage)?;
    let holds = names(&req.holds)?;
    let holds: Vec<&[u8]> = holds.iter().map(Vec::as_slice).collect();
    change(&[file], None, lookup, to, row, |b| {
        let new = NewNode {
            kind: &req.kind,
            name: &name,
            under: &under,
            at: req.at,
            holds: &holds,
        };
        nif::nodes::add_node(&b[0], &new)
    })
}

/// `file` with `children` before the other children of `node` (empty: the root), in this order. One [`Row::Blocks`].
pub fn order(
    file: &Path,
    node: &str,
    children: &[String],
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    if children.is_empty() {
        return usage("name the children that come first".into());
    }
    let node = nif::text::win1252(node).or_else(usage)?;
    let children = names(children)?;
    let children: Vec<&[u8]> = children.iter().map(Vec::as_slice).collect();
    change(&[file], None, lookup, to, row, |b| {
        nif::nodes::order(&b[0], &node, &children)
    })
}

/// `file` with blocks under another node: the ones named, or the bones as the mesh's animation skeleton has them. One
/// [`Row::Blocks`].
pub fn move_blocks(
    file: &Path,
    req: &MoveRequest,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    let chosen = !req.blocks.is_empty() || !req.under.is_empty() || req.keep_local;
    if req.as_skeleton && chosen {
        return usage("--as-skeleton says what moves and where; give nothing else".into());
    }
    if !req.as_skeleton && (req.blocks.is_empty() || req.under.is_empty()) {
        return usage("name what moves (--block) and the node it goes under (--under)".into());
    }
    let under = nif::text::win1252(&req.under).or_else(usage)?;
    let blocks = names(&req.blocks)?;
    let blocks: Vec<&[u8]> = blocks.iter().map(Vec::as_slice).collect();
    change(&[file], None, lookup, to, row, |b| {
        if !req.as_skeleton {
            let m = Move {
                blocks: &blocks,
                under: &under,
                keep_local: req.keep_local,
            };
            return nif::nodes::move_nodes(&b[0], &m);
        }
        let moves = as_skeleton(file, &b[0], lookup).map_err(Refused::Move)?;
        nif::nodes::rearrange(&b[0], &moves, false, false)
    })
}

/// Read again, only for this: `change` keeps its own.
fn as_skeleton(file: &Path, b: &[u8], lookup: &Lookup) -> Result<Vec<(u32, u32)>, String> {
    let sources = Sources::new(lookup).map_err(|e| e.text)?;
    let file = one(file, &sources).map_err(|e| e.text)?;
    let m = read_model(b).map_err(|e| e.to_string())?;
    Bones::default().moves(&file, b, &m, &sources, lookup)
}

fn one_of(kind: &str, kinds: &[&str]) -> Result<(), Usage> {
    match kinds.contains(&kind) {
        true => Ok(()),
        false => usage(format!("{kind}: the node is one of {}", kinds.join(", "))),
    }
}

fn node_name(name: &str) -> Result<Vec<u8>, Usage> {
    if name.is_empty() {
        return usage("name the new node".into());
    }
    nif::text::win1252(name).or_else(usage)
}

fn names(v: &[String]) -> Result<Vec<Vec<u8>>, Usage> {
    v.iter()
        .map(|n| nif::text::win1252(n).or_else(usage))
        .collect()
}

/// `f` on the bytes of `inputs`; the first has `block`, the last is the one that changes.
pub(super) fn change(
    inputs: &[&Path],
    block: Option<u32>,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
    f: impl FnOnce(&[Vec<u8>]) -> Result<Changed, Refused>,
) -> Result<Done, Usage> {
    change_sparing(inputs, None, block, lookup, to, row, f)
}

/// [`change`] with a file that is no mesh and must not be written over either, and the option that named it.
pub(super) fn change_sparing(
    inputs: &[&Path],
    spared: Option<(&Path, &str)>,
    block: Option<u32>,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
    f: impl FnOnce(&[Vec<u8>]) -> Result<Changed, Refused>,
) -> Result<Done, Usage> {
    let sources = Sources::new(lookup)?;
    let files = inputs.iter().map(|p| one(p, &sources));
    let files = files.collect::<Result<Vec<_>, _>>()?;
    let out = real_output(&to.out, &[])?;
    let last = files.len() - 1;
    no_clash(&to.out, &out, &files[last..], &files, &sources)?;

    let mut tally = Tally::default();
    tally.0.files = 1;
    let mut end = |r: Row| {
        tally.count(&r);
        row(r);
        Ok(std::mem::take(&mut tally).done())
    };
    let failed = |f: &Input, why: String| Row::Failed {
        path: f.path.display().to_string(),
        why,
    };
    let dest = out.join(&files[last].rel);
    if let Some((file, option)) = spared {
        let real = |p: &Path| std::fs::canonicalize(p).ok().map(|p| path_key(&p));
        if real(&dest).is_some_and(|d| Some(d) == real(file)) {
            return usage(format!(
                "{}: the output is the {option} file; choose another output folder",
                to.out.join(&files[last].rel).display()
            ));
        }
    }
    // Looked at before the files are read, so that one that appears or changes meanwhile is kept.
    let kept = kept(&out, &dest, to.overwrite);
    let mut bytes = vec![];
    for (i, f) in files.iter().enumerate() {
        let b = f.read();
        let header = b.as_ref().ok().and_then(|b| Header::parse(b).ok());
        if let (0, Some(block), Some(h)) = (i, block, header) {
            in_range(&f.path, &h, block)?;
        }
        let good = b.and_then(|b| {
            guarded(|| read_model(&b).map_err(|e| e.to_string()))?;
            Ok(b)
        });
        match good {
            Ok(b) => bytes.push(b),
            Err(why) => return end(failed(f, why)),
        }
    }
    let kept = match kept {
        Ok(k) => k,
        Err(why) => return end(failed(&files[last], why)),
    };
    let result = guarded(|| {
        let (c, refused) = match f(&bytes) {
            Ok(c) => (c, None),
            Err(e) => (Changed::default(), Some(why(&files, &e))),
        };
        let (state, findings) = match refused {
            Some(why) => (SetState::Refused(why), vec![]),
            None if c.bytes == bytes[last] => (SetState::Unchanged, vec![]),
            None => {
                let findings = more_errors(&bytes[last], &c.bytes)?;
                let state = match unreadable(&c.bytes)? {
                    Some(why) => SetState::Refused(why),
                    None => write(to, &dest, kept, &c.bytes, !findings.is_empty())?,
                };
                (state, findings)
            }
        };
        Ok(Row::Blocks {
            path: files[last].path.display().to_string(),
            out: to.out.join(&files[last].rel).display().to_string(),
            state,
            removed: c.removed,
            added: c.added,
            notes: c.notes.iter().map(note).collect(),
            findings,
        })
    });
    end(result.unwrap_or_else(|why| failed(&files[last], why)))
}

/// A block number the file doesn't have can't start a command.
pub(super) fn in_range(file: &Path, h: &Header, block: u32) -> Result<(), Usage> {
    match h.sizes.len() {
        n if (block as usize) < n => Ok(()),
        0 => usage(format!("{}: the file has no blocks", file.display())),
        n => usage(format!(
            "{}: there is no block {block}; the last one is {}",
            file.display(),
            n - 1
        )),
    }
}

fn why(inputs: &[Input], e: &Refused) -> String {
    match e {
        // `copy` reads two files.
        Refused::RawBlock { into, .. } => {
            let file = &inputs[if *into { inputs.len() - 1 } else { 0 }];
            format!("{}: {e}", file.path.display())
        }
        e => e.to_string(),
    }
}

fn note(n: &Note) -> String {
    match n {
        Note::Index3d { shape, was, now } => format!(
            "{shape}: its 3D index was {was} and is {now}; a plugin's alternate textures name a shape by it"
        ),
        Note::NameTwice(name) => twice(name),
        Note::Awaited { name, by } => format!(
            "block {by} goes by the name {name}, which the file didn't have"
        ),
        Note::Behaviour { file, child } => format!(
            "{file} may set the place of {child}, by numbers that would be wrong in the new node"
        ),
        Note::Stays { node, block } => format!(
            "the collision in block {block} stays on {node} and doesn't move with the new node; remove takes it out if it is the part's own"
        ),
        Note::Skinned(shape) => format!("{shape}: a skin places it, so the new node doesn't move it"),
        Note::Told(text) => text.clone(),
    }
}

pub(super) fn twice(name: &str) -> String {
    format!("{name}: more than one block has this name now")
}

/// The first block of a changed file that can't be read. There is none unless this code has a bug.
pub(super) fn unreadable(b: &[u8]) -> Result<Option<String>, String> {
    let h = Header::parse(b).map_err(|e| e.to_string())?;
    let bad = (0..h.sizes.len()).find_map(|i| Some((i, nif::schema::links(&h, b, i).err()?)));
    Ok(bad.map(|(i, e)| format!("block {i} of the changed file can't be read: {e}")))
}

/// The errors that occur more often than in the source. Compared by text without its numbers, because blocks have other
/// numbers now; a text that starts with a count stands for that many.
pub(super) fn more_errors(old: &[u8], new: &[u8]) -> Result<Vec<Finding>, String> {
    let errors = |b: &[u8]| {
        let m = read_model(b).map_err(|e| e.to_string())?;
        let mut f = read::findings(b, &m, &validate(&m, None));
        f.extend(read::found_rows(b, &m, nif::check::check(b)));
        f.retain(|f| f.error);
        Ok::<_, String>(f)
    };
    let tally = |v: &[Finding]| {
        let mut all: HashMap<String, u64> = HashMap::new();
        for f in v {
            let (kind, count) = nif::check::kind_and_count(&f.text);
            let at = all.entry(kind).or_default();
            *at = at.saturating_add(count.unwrap_or(1));
        }
        all
    };
    let old = tally(&errors(old)?);
    let mut new = errors(new)?;
    let now = tally(&new);
    new.retain(|f| {
        let kind = nif::check::kind_and_count(&f.text).0;
        now.get(&kind) > old.get(&kind)
    });
    Ok(new)
}
