//! What differs between two NIFs, by the field names scripted edits use (Note KB).
use crate::edit::assign::block_fields;
use crate::header::Header;
use crate::model::read_model;
use crate::schema::{changed, leaves, read};
use crate::text::lossy;
use crate::NifError;
use std::collections::{BTreeSet, HashMap};

/// A field with its old and new value; `None` where a file doesn't have it.
pub type FieldChange = (String, Option<String>, Option<String>);

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Added,
    Removed,
    /// Another block type has this number now.
    Kind {
        was: String,
    },
    /// The fields that differ, by the names scripted edits have for them. Others may differ too. When none of those
    /// does: by their paths in the block.
    Fields(Vec<FieldChange>),
    /// The bytes differ, and which fields do can't be said, or there are too many.
    Bytes {
        was: u32,
        now: u32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockChange {
    pub block: u32,
    /// The type in the new file, or in the old one for a removed block.
    pub kind: String,
    pub change: Change,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NifDiff {
    pub blocks: Vec<BlockChange>,
    pub strings_added: Vec<String>,
    pub strings_removed: Vec<String>,
}

/// Fields listed by path at most, and the size of a block that is looked at that way.
const MANY: usize = 32;
const WHOLE: u32 = 1 << 20;

/// Compares two whole files.
///
/// shortcut: blocks are paired by number, so one inserted in the middle shows every later block as changed; pair them
/// by content once every block type's references can be read.
pub fn diff(old: &[u8], new: &[u8]) -> Result<NifDiff, NifError> {
    let (ho, hn) = (Header::parse(old)?, Header::parse(new)?);
    ho.check_file_length(old)?;
    hn.check_file_length(new)?;
    let (mo, mn) = (read_model(old)?, read_model(new)?);
    let mut blocks = vec![];
    for i in 0..ho.sizes.len().max(hn.sizes.len()) {
        let kind = |h: &Header| lossy(h.kind(i));
        let (now, change) = match (ho.sizes.get(i), hn.sizes.get(i)) {
            (Some(_), None) => (kind(&ho), Change::Removed),
            (None, _) => (kind(&hn), Change::Added),
            _ if ho.kind(i) != hn.kind(i) => (kind(&hn), Change::Kind { was: kind(&ho) }),
            (Some(&was), Some(&size)) => {
                let body = |h: &Header, n: u32| h.offsets()[i]..h.offsets()[i] + n as usize;
                if old[body(&ho, was)] == new[body(&hn, size)] {
                    continue;
                }
                let fields = field_changes(
                    block_fields(&ho, old, &mo, i as u32),
                    block_fields(&hn, new, &mn, i as u32),
                );
                let any = || {
                    let nodes = |h: &Header, b: &[u8], n: u32| {
                        (n <= WHOLE).then(|| read(h, b, i, usize::MAX))?.ok()
                    };
                    let (vo, vn) = (nodes(&ho, old, was)?, nodes(&hn, new, size)?);
                    let (so, sn) = (&ho.strings[..], &hn.strings[..]);
                    let f = match changed((so, &vo), (sn, &vn), MANY) {
                        Some(v) => v
                            .into_iter()
                            .map(|(p, a, b)| (p, Some(a), Some(b)))
                            .collect(),
                        None => field_changes(leaves(so, &vo), leaves(sn, &vn)),
                    };
                    (1..=MANY).contains(&f.len()).then_some(f)
                };
                let named = (!fields.is_empty()).then_some(fields).or_else(any);
                let change = named.map_or(Change::Bytes { was, now: size }, Change::Fields);
                (kind(&hn), change)
            }
        };
        blocks.push(BlockChange {
            block: i as u32,
            kind: now,
            change,
        });
    }
    let set = |h: &Header| h.strings.iter().map(|s| lossy(s)).collect::<BTreeSet<_>>();
    let (so, sn) = (set(&ho), set(&hn));
    Ok(NifDiff {
        blocks,
        strings_added: sn.difference(&so).cloned().collect(),
        strings_removed: so.difference(&sn).cloned().collect(),
    })
}

/// The old block's names in order, then the ones only the new block has.
fn field_changes(old: Vec<(String, String)>, new: Vec<(String, String)>) -> Vec<FieldChange> {
    let index = |v: &[(String, String)]| -> HashMap<String, String> { v.iter().cloned().collect() };
    let (by_old, by_new) = (index(&old), index(&new));
    let changed = old.iter().filter_map(|(n, was)| {
        let now = by_new.get(n).cloned();
        (now.as_ref() != Some(was)).then(|| (n.clone(), Some(was.clone()), now))
    });
    let added = new
        .iter()
        .filter(|(n, _)| !by_old.contains_key(n))
        .map(|(n, now)| (n.clone(), None, Some(now.clone())));
    changed.chain(added).collect()
}
