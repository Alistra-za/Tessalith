//! Which textures a prepared entry names, by the rules of `matching` and `slots`, without a shape.
use crate::matching::{str_of, MATCH_KEYS};
use crate::slots::SLOT_KEYS;
use crate::text::tex_base;
use serde_json::Value;

/// One texture, or a part of its path, that an entry names. All lower case with `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named {
    /// `match_diffuse` / `texture` (slot 0) and `match_normal` (slot 1): a match key, the end of the path without its
    /// extension. PGPatcher compares it with the slot's path after it drops the extension, reads `textures/pbr/` as
    /// `textures/`, and on slot 1 drops `_msn`/`_n`.
    Stem { slot: u32, stem: String },
    /// `path_contains`: a part of that same form of the slot 0 path.
    Fragment(String),
    /// `match1`..`match8`: the whole path in that slot (0-based).
    Match { slot: u32, path: String },
    /// `slot1`..`slot8`: the whole path the patch puts in that slot (0-based).
    Put { slot: u32, path: String },
}

/// The names in `prepared` (`prepare(entry, default)`). An empty value or one of another JSON type names nothing.
/// `nif_filter` narrows the meshes, not the textures.
pub fn named_textures(prepared: &Value) -> Vec<Named> {
    let Some(e) = prepared.as_object() else {
        return vec![];
    };
    let text = |k: &str| str_of(e, k).filter(|v| !v.trim_matches(['\\', '/']).is_empty());
    let slashes = |v: &str| v.replace('\\', "/").to_ascii_lowercase();
    let whole = |v: &str| {
        let v = slashes(v);
        match v.starts_with("textures/") {
            true => v,
            false => format!("textures/{v}"),
        }
    };
    let mut out = vec![];
    for (slot, key) in [(0, "match_diffuse"), (1, "match_normal")] {
        if let Some(v) = text(key) {
            let stem = slashes(&tex_base(v)).trim_start_matches('/').to_string();
            out.push(Named::Stem { slot, stem });
        }
    }
    if let Some(v) = text("path_contains") {
        out.push(Named::Fragment(slashes(v)));
    }
    for (slot, key) in (0..).zip(MATCH_KEYS) {
        if let Some(v) = text(key) {
            out.push(Named::Match {
                slot,
                path: whole(v),
            });
        }
    }
    for (slot, key) in (0..).zip(SLOT_KEYS) {
        if let Some(v) = text(key) {
            out.push(Named::Put {
                slot,
                path: whole(v),
            });
        }
    }
    out
}
