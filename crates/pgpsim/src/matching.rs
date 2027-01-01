//! Which shapes an entry applies to: 01 §1.3 [Src 1.2.0 TP:274-311, 403-547].
use crate::text::{add_pbr, icontains, strip_pbr, tex_base, tex_base_slot};
use nif::path::TexPath;
use serde_json::{Map, Value};

/// The 9 slots as PGPatcher reads them: the NIF string ASCII-lower-cased, nothing else [NU:363-380].
/// Missing slots are empty.
pub(crate) fn pg_slots(slots: &[TexPath]) -> [String; 9] {
    std::array::from_fn(|i| {
        slots
            .get(i)
            .map(|t| t.raw.to_ascii_lowercase())
            .unwrap_or_default()
    })
}

/// The `match1`..`match8` keys, by slot. Eight, not nine: the code loops `i < 8`, so slot 8 has no key (H06: static, so
/// no key string is built per entry or per candidate).
pub(crate) const MATCH_KEYS: [&str; 8] = [
    "match1", "match2", "match3", "match4", "match5", "match6", "match7", "match8",
];

/// A `matchN` value as the slot string is compared with it: `textures\` prepended unless it starts with exactly that
/// (case-sensitive), then lower-cased [TP:204-217, 499-532]. Empty stays empty.
pub(crate) fn match_path(v: &str) -> String {
    let want = if v.is_empty() || v.starts_with("textures\\") {
        v.to_string()
    } else {
        format!("textures\\{v}")
    };
    want.to_ascii_lowercase()
}

/// A string-valued key; any other JSON type counts as absent here (`simulate` reports wrong types).
pub(crate) fn str_of<'a>(e: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    e.get(k).and_then(Value::as_str)
}

/// The first rule that hits, in PGPatcher's insert order (match_normal, match_diffuse, path_contains,
/// match1..match8; insert-first), returned as the `texName` PGPatcher hands to `insertTruePBRData`.
/// `None`: no rule hits. `nif_filter` is not checked here.
pub(crate) fn tex_name(e: &Map<String, Value>, slots: &[String; 9]) -> Option<String> {
    let pre0 = strip_pbr(tex_base(&slots[0]));
    let pre1 = strip_pbr(tex_base_slot(&slots[1], 1));
    // match_normal / match_diffuse: ends-with on the prepared value, whose leading "\" makes it whole
    // components (TP:403-466 is a reversed-key binary search with the same result).
    if str_of(e, "match_normal").is_some_and(|v| pre1.ends_with(&tex_base(v))) {
        return Some(pre1);
    }
    if str_of(e, "match_diffuse").is_some_and(|v| pre0.ends_with(&tex_base(v))) {
        return Some(pre0);
    }
    if str_of(e, "path_contains").is_some_and(|v| icontains(&pre0, v)) {
        return Some(pre0);
    }
    // matchN: the full slot path ([`match_path`]); N = 1..8 (the code loops i < 8).
    for ((i, slot), key) in slots.iter().enumerate().zip(MATCH_KEYS) {
        let Some(v) = str_of(e, key) else {
            continue;
        };
        if !slot.is_empty() && match_path(v) == *slot {
            return Some(tex_base_slot(slot, i));
        }
    }
    None
}

/// Mesh folders 2.x patches with no `nif_filter`: facegen and BodySlide ShapeData [Src 2.2.0 TP:354-358, 593-596;
/// NU:866-880].
const NO_FILTER: [&str; 2] = [
    "meshes\\actors\\character\\facegendata\\facegeom\\",
    "calientetools\\bodyslide\\shapedata\\",
];

/// Does the prepared entry (`prepare(entry, default)`) apply to this shape? `nif_path` is the mesh path
/// relative to Data (`meshes\…`, any case), used for `nif_filter` (case-insensitive substring, TP:544-547),
/// which facegen and BodySlide ShapeData meshes skip. `slots` are the shape's texture-set paths
/// (`MaterialState::slots`).
pub fn shape_matches(prepared: &Value, nif_path: &str, slots: &[TexPath]) -> bool {
    let Some(e) = prepared.as_object() else {
        return false;
    };
    let folded = nif_path.replace('/', "\\").to_ascii_lowercase();
    let filtered = !NO_FILTER.iter().any(|p| folded.starts_with(p));
    if filtered && str_of(e, "nif_filter").is_some_and(|f| !icontains(nif_path, f)) {
        return false;
    }
    tex_name(e, &pg_slots(slots)).is_some()
}

/// PGPatcher's `matchedPath` for this entry, e.g. `textures\pbr\landscape\rocks01`, lower case.
/// `None`: no rule hits. `nif_filter` is NOT checked (call `shape_matches` for that).
pub fn matched_path(prepared: &Value, slots: &[TexPath]) -> Option<String> {
    let e = prepared.as_object()?;
    let name = tex_name(e, &pg_slots(slots))?;
    Some(prefix(e, &name))
}

/// `insertTruePBRData` [Src 1.2.0 TP:549-581], 01 §1.3 pseudo-code.
fn prefix(e: &Map<String, Value>, tex_name: &str) -> String {
    let mut tex_path = add_pbr(tex_name);
    // match_normal wins even when the entry matched by diffuse; without either, the whole path is the field.
    let mut field = match str_of(e, "match_normal").or_else(|| str_of(e, "match_diffuse")) {
        Some(v) => tex_base(v),
        None => tex_path.clone(),
    };
    // Blind erase: the folders in front of the match (01 §1.3 [Inference] note on mixed keys).
    cut_tail(&mut tex_path, field.len());
    if let Some(r) = str_of(e, "rename") {
        if !r.eq_ignore_ascii_case(&field) {
            field = r.to_string();
        }
    }
    // 2.x ignores the legacy `pbr` key [Src 2.2.0 TP:623-627].
    format!("{tex_path}{field}").to_ascii_lowercase()
}

/// Drops the last `n` bytes (C++ `erase(len - n, n)`); saturates instead of throwing, and backs up to a
/// char boundary for non-ASCII paths.
fn cut_tail(s: &mut String, n: usize) {
    let mut at = s.len().saturating_sub(n);
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    s.truncate(at);
}
