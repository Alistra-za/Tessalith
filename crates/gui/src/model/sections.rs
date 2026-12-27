//! GUI tweaks G4/G6: delete sections, the PGPatcher entries that belong to no set (`[[pgp_sections]]` in
//! `sdc-project.toml`). A section matches shapes by texture (`match1`–`match8` exact, `path_contains`) and may be
//! narrowed to meshes (`nif_filter`). Every section is written with `delete: true`: PGPatcher deletes the trishapes
//! it matches (a vanilla glow shape, say, when the PBR base shape is emissive instead). It is written after every
//! set's entry, while it has a texture match.
use super::sets::{views, SetView};
use super::AppModel;
use crate::pgp::prefix::{
    active_matches, check_json_path, match_value, matches_paths, strip_lead, MATCH_KEYS,
};
use crate::pgp::settings::Settings;
use serde_json::{json, Value};
use std::sync::Arc;

/// The keys a section can hold, in the order the JSON writes them.
pub const SECTION_KEYS: [&str; 11] = [
    "match1",
    "match2",
    "match3",
    "match4",
    "match5",
    "match6",
    "match7",
    "match8",
    "path_contains",
    "nif_filter",
    "delete",
];

/// A texture match of a section or an entry, as it is matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TexMatch {
    /// `matchN`: the texture in slot N (1-based) is exactly this path.
    Exact(u8, String),
    /// `path_contains`: the diffuse path contains this text.
    Contains(String),
}

fn text<'a>(s: &'a Settings, key: &str) -> Option<&'a str> {
    s.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

/// Note SI3: a line for each match of section `s` that looks wrong. It is written as it stands all the same: a mesh's
/// raw slot may hold the same text.
pub fn match_warnings(s: &Settings) -> Vec<String> {
    MATCH_KEYS
        .iter()
        .filter_map(|&key| {
            // As the writer writes it.
            let path = text(s, key)?.replace('/', "\\");
            let doubled = || {
                path.contains("\\\\")
                    .then(|| format!("{key}: a doubled separator ({path:?})"))
            };
            let why = check_json_path(&path, key)
                .err()
                .map(|e| e.0)
                .or_else(doubled)?;
            Some(format!("{why}; it is written as it stands"))
        })
        .collect()
}

/// Note SI3: whether a typed match names a drive, which no mesh slot does.
pub fn names_drive(typed: &str) -> bool {
    strip_lead(typed).as_bytes().get(1) == Some(&b':')
}

/// The texture matches of section `s`.
pub fn tex_matches(s: &Settings) -> Vec<TexMatch> {
    let mut out: Vec<TexMatch> = (1..=8u8)
        .filter_map(|n| text(s, &format!("match{n}")).map(|v| TexMatch::Exact(n, v.to_string())))
        .collect();
    if let Some(p) = text(s, "path_contains") {
        out.push(TexMatch::Contains(p.to_string()));
    }
    out
}

/// Section `s` is written to the JSON: it matches a texture.
pub fn written(s: &Settings) -> bool {
    !tex_matches(s).is_empty()
}

/// Why section `s` is not written, when it is not.
pub fn not_written_reason(s: &Settings) -> Option<&'static str> {
    if tex_matches(s).is_empty() {
        Some("this section matches no texture and is not written (a mesh filter alone matches nothing)")
    } else {
        None
    }
}

/// A texture path as an exact match compares it: lower case, `\`, no leading `textures\`, no `.dds`. Any other dot
/// belongs to the name (`rock.v2`).
fn norm(p: &str) -> String {
    let p = p.trim().replace('/', "\\").to_lowercase();
    let p = p.strip_prefix("textures\\").unwrap_or(&p);
    p.strip_suffix(".dds").unwrap_or(p).to_string()
}

/// A set whose textures a delete section matches: the section (0-based), the set id and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteHit {
    pub section: usize,
    pub set_id: String,
    pub why: String,
}

/// The game paths of set `v`'s textures, by the game's slot number (1-based; the skin members have none).
fn slot_paths(m: &AppModel, v: &SetView) -> Vec<(u8, String)> {
    v.slots
        .iter()
        .filter_map(|(kind, fill)| {
            let item = match fill {
                super::sets::SlotFill::Own { item }
                | super::sets::SlotFill::Borrowed { item, .. } => item,
                super::sets::SlotFill::Empty => return None,
            };
            let j = m.item(item)?.job.as_ref()?;
            Some((kind.game_slot()?, super::sets::written_game_path(j)))
        })
        .collect()
}

/// A diffuse path as PGPatcher searches it for a `path_contains`: lower case, `\\`, no extension, and
/// `textures\\pbr\\` read as `textures\\`.
fn prepared(p: &str) -> String {
    let mut p = p.replace('/', "\\").to_lowercase();
    // As `parent_path` does, every separator in front of the file name becomes one.
    if let Some(i) = p.rfind('\\').filter(|i| *i > 0) {
        p = format!("{}{}", p[..i].trim_end_matches('\\'), &p[i..]);
    }
    let p = p.strip_suffix(".dds").unwrap_or(&p);
    p.strip_prefix("textures\\pbr\\")
        .map_or_else(|| p.to_string(), |rest| format!("textures\\{rest}"))
}

/// Note SI: the textures, by slot, of the shapes set `v` is for: what its entry matches. While the diffuse match is
/// the set's own (no typed `match1`, no `path_contains`) those shapes carry the set's other textures too. A set that
/// writes no entry has only its own.
fn hit_paths(m: &AppModel, v: &SetView) -> Vec<(u8, String)> {
    let mut own = slot_paths(m, v);
    if !v.json {
        return own;
    }
    let derived = v.derived_match.as_deref().unwrap_or("");
    let mut paths: Vec<(u8, String)> = active_matches(&v.settings, derived)
        .into_iter()
        .map(|(n, p)| (n, format!("textures\\{}", match_value(&p))))
        .collect();
    if !v.settings.contains_key("match1") && !matches_paths(&v.settings) {
        own.retain(|(n, _)| paths.iter().all(|(m, _)| m != n));
        paths.extend(own);
    }
    paths
}

/// G6: every set that a written delete section would delete shapes of: a section's exact match is one of `hit_paths`
/// in that slot, or its `path_contains` is in the diffuse one (or overlaps the entry's own `path_contains`). A
/// `nif_filter` narrows it to some meshes, which the hit says. Cached with the set views (REPORT #11).
pub fn delete_hits(m: &AppModel) -> Arc<Vec<DeleteHit>> {
    super::cached(
        m,
        |c| c.hits.clone(),
        |c, h| c.hits = Some(h),
        || Arc::new(build_hits(m)),
    )
}

fn build_hits(m: &AppModel) -> Vec<DeleteHit> {
    let sections = m.sections();
    if sections.is_empty() {
        return vec![];
    }
    let views = views(m);
    let mut out = vec![];
    for (i, s) in sections.iter().enumerate().filter(|(_, s)| written(s)) {
        let meshes = text(s, "nif_filter")
            .map(|f| format!(" on meshes whose path contains {f}"))
            .unwrap_or_default();
        for v in views.iter() {
            let paths = hit_paths(m, v);
            let entry = (v.json)
                .then(|| text(&v.settings, "path_contains"))
                .flatten()
                .map(|e| e.replace('/', "\\").to_lowercase());
            let hit = tex_matches(s).into_iter().find_map(|t| match &t {
                TexMatch::Exact(n, p) => {
                    let want = norm(p);
                    paths
                        .iter()
                        .find(|(slot, gp)| slot == n && norm(gp) == want)
                        .map(|(_, gp)| format!("match{n} is its texture {gp}"))
                        .or_else(|| {
                            let e = entry.as_ref().filter(|_| *n == 1)?;
                            prepared(&format!("textures\\{want}.dds"))
                                .contains(e.as_str())
                                .then(|| format!("match1 {want} contains its path_contains {e}"))
                        })
                }
                TexMatch::Contains(c) => {
                    let c = c.replace('/', "\\").to_lowercase();
                    paths
                        .iter()
                        .find(|(slot, gp)| *slot == 1 && prepared(gp).contains(&c))
                        .map(|(_, gp)| format!("its diffuse {gp} contains {c}"))
                        .or_else(|| {
                            let e = entry.as_ref()?;
                            (e.contains(&c) || c.contains(e.as_str()))
                                .then(|| format!("its entry's path_contains {e} overlaps {c}"))
                        })
                }
            });
            if let Some(why) = hit {
                out.push(DeleteHit {
                    section: i,
                    set_id: v.id.clone(),
                    why: format!("{why}{meshes}"),
                });
            }
        }
    }
    out
}

impl AppModel {
    /// The delete sections, in file order.
    pub fn sections(&self) -> Vec<Settings> {
        self.sets_doc
            .as_ref()
            .map(|d| d.sections())
            .unwrap_or_default()
    }

    /// Add a delete section matching `path` exactly in slot 1 (empty: a section with no match yet). One undo step.
    pub fn add_section(&mut self, path: &str) {
        if !self.sets_editable() {
            return;
        }
        let mut keys = Settings::new();
        keys.insert("delete".into(), json!(true));
        if !path.trim().is_empty() {
            keys.insert("match1".into(), json!(path.trim()));
        }
        self.edit_docs("Add delete section", None, false, |_, d| {
            d.add_section(&keys)
        });
    }

    pub fn remove_section(&mut self, i: usize) {
        if !self.sets_editable() {
            return;
        }
        self.edit_docs("Remove delete section", None, false, |_, d| {
            d.remove_section(i)
        });
    }

    /// Several keys of section `i` as one undo step (a match pill's mode switch, trace-debug #56).
    pub fn set_section_values(&mut self, i: usize, edits: Vec<(String, Option<Value>)>) {
        self.batch_edit("Change match", |m| {
            for (k, v) in edits {
                m.set_section_value(i, &k, v);
            }
        });
    }

    /// Set (or with `None` remove) key `key` of section `i`. Text edits of one key merge into one undo step.
    pub fn set_section_value(&mut self, i: usize, key: &str, v: Option<Value>) {
        if !self.sets_editable() || !SECTION_KEYS.contains(&key) {
            return;
        }
        let v = match v {
            Some(Value::String(t)) if MATCH_KEYS.contains(&key) => {
                Some(Value::from(strip_lead(&t))).filter(|t| *t != json!(""))
            }
            v => v,
        };
        let merge = super::history::merge_key(v.as_ref(), format!("section{i}:{key}"));
        let k = key.to_string();
        self.edit_docs(&format!("Change {key}"), merge, false, move |_, d| {
            d.set_section_value(i, &k, v)
        });
    }
}
