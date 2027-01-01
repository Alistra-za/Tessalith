//! XPMF profiles (Note GI, design X2-X9): `SKSE/Plugins/XPMF/tessalith_<set>.json`, one per set with a `[sets.xpmf]`
//! block, written after a clean export with the CS PBR export's guard. No egui types.
use super::history::{normalized_records, orphans};
use super::pbr_export::file_name_problem;
use super::rename::lower;
use super::sets::{is_pbr_landscape, views, SetView, SlotFill, SlotKind};
use super::txst_map::game_rel;
use super::AppModel;
use crate::sets_doc::{first_entries, SetEntry};
use engine::config::Target;
use engine::derive::vanilla_rel;
use engine::outcome::{FileKind, FileOutcome, FileState, Omission};
use engine::policy::ResolvedJob;
use engine::sets::{fold_id, same_id};
use engine::shader::Shader;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// The vendored schema's `$id`, written as `$schema` (XPMF ignores it; editors use it).
pub const SCHEMA_URL: &str =
    "https://raw.githubusercontent.com/hakasapl/xpmf/main/schema/profile.schema.json";

/// The profiles' folder under the export root.
pub(super) const FOLDER: &str = "SKSE/Plugins/XPMF";

/// The type of a profile key, for the card (Task 7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FieldKind {
    Bool,
    Number {
        min: f64,
        max: Option<f64>,
        exclusive_min: bool,
    },
    Text,
    /// A list of EditorID wildcard patterns.
    Patterns,
    /// A Data-relative texture path.
    Texture,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Field {
    pub key: &'static str,
    pub kind: FieldKind,
    /// The MATO preview shows it (X10); the card's other rows say "Not shown in the preview".
    pub preview: bool,
    /// What XPMF does while the key is unset, as display text (research §1); `None` where it has no default.
    pub default: Option<&'static str>,
}

const fn f(
    key: &'static str,
    kind: FieldKind,
    preview: bool,
    default: Option<&'static str>,
) -> Field {
    Field {
        key,
        kind,
        preview,
        default,
    }
}

const fn num(min: f64, max: Option<f64>) -> FieldKind {
    FieldKind::Number {
        min,
        max,
        exclusive_min: false,
    }
}

use FieldKind::{Bool, Patterns, Text, Texture};

/// Every schema key but `$schema`, in schema order. `falloffScale` and `falloffBias` have no schema bounds: `min` is
/// `-inf`. `name` and `editorIds` are required (no XPMF default; Tessalith fills the set id and the cs_mato EDIDs).
pub const FIELDS: &[Field] = &[
    f("comment", Text, false, None),
    f("name", Text, false, None),
    f("editorIds", Patterns, false, None),
    f("excludeEditorIds", Patterns, false, None),
    f("pbr", Bool, false, Some("false")),
    f("diffuseTexture", Texture, true, Some("the game's")),
    f("normalTexture", Texture, true, Some("the game's")),
    f("noiseTexture", Texture, true, Some("the game's")),
    f("detailNormalTexture", Texture, true, Some("the game's")),
    f(
        "falloffScale",
        num(f64::NEG_INFINITY, None),
        true,
        Some("the record's"),
    ),
    f(
        "falloffBias",
        num(f64::NEG_INFINITY, None),
        true,
        Some("the record's"),
    ),
    f(
        "noiseUVScale",
        FieldKind::Number {
            min: 0.0,
            max: None,
            exclusive_min: true,
        },
        true,
        Some("the record's"),
    ),
    f(
        "materialUVScale",
        FieldKind::Number {
            min: 0.0,
            max: None,
            exclusive_min: true,
        },
        true,
        Some("the game's ratio to the noise"),
    ),
    f(
        "detailUVScale",
        FieldKind::Number {
            min: 0.0,
            max: None,
            exclusive_min: true,
        },
        true,
        Some("the game's ratio to the noise"),
    ),
    f(
        "maxAngle",
        num(0.0, Some(180.0)),
        false,
        Some("each static's"),
    ),
    f("lodIdentifier", Text, false, Some("obj<name>")),
    f("lodMaterial", Text, false, None),
    f("lodMaterialHD", Text, false, Some("= lodMaterial")),
    f("neutralizeVertexColors", Bool, false, Some("true")),
    f("neutralizeVertexColorsSkip", Patterns, false, None),
    f("neutralizeVertexAlpha", Bool, false, Some("true")),
    f("neutralizeVertexAlphaSkip", Patterns, false, None),
    f("roofShelter", Bool, false, Some("true")),
    f("roofShelterSkip", Patterns, false, None),
    f("roofShelterFixVertices", Bool, false, Some("true")),
    f("shelterFade", num(0.0, Some(128.0)), false, Some("64")),
    f(
        "shelterRandomness",
        num(0.0, Some(128.0)),
        false,
        Some("32"),
    ),
    f("waterFade", Bool, false, Some("false")),
    f(
        "waterFadeRandomness",
        num(0.0, Some(64.0)),
        false,
        Some("16"),
    ),
    // Hidden while pbr is on (X9).
    f(
        "specularMult",
        num(0.0, Some(10.0)),
        false,
        Some("as the mesh has it"),
    ),
];

/// The texture keys and the slots that fill them by default (X5, X12).
const TEXTURES: [(&str, SlotKind); 4] = [
    ("diffuseTexture", SlotKind::Diffuse),
    ("normalTexture", SlotKind::Normal),
    ("noiseTexture", SlotKind::ProjectedNoise),
    ("detailNormalTexture", SlotKind::DetailNormal),
];

/// `tessalith_<fold>.json` (X2): the id's last `/` component, lower-cased, every char outside `[a-z0-9_-]` as `_`.
pub fn file_name(set_id: &str) -> Result<String, String> {
    let leaf = set_id.rsplit('/').next().unwrap_or_default().to_lowercase();
    if leaf.is_empty() {
        return Err(format!("set id {set_id:?} gives an empty file name"));
    }
    let fold: String = leaf
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '_' | '-' => c,
            _ => '_',
        })
        .collect();
    // As the brief orders: the whole name, then `file_name_problem` (its device check reads the part before the
    // first dot, so the `.json` changes nothing).
    let name = format!("tessalith_{fold}.json");
    match file_name_problem("XPMF file name", &name) {
        Some(why) => Err(why),
        None => Ok(name),
    }
}

/// The path of an output below the export root, `/`-separated: where the file is, which is its game path only when no
/// folder stands above its `textures` one (`txst_map::game_rel`).
pub(super) fn data_rel(root: &std::path::Path, output: &std::path::Path) -> Option<String> {
    Some(
        output
            .strip_prefix(root)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/"),
    )
}

/// XPMF's schema accepts both separators and optional Data, textures and .dds (TH1).
/// Only leading folders are optional. An interior textures folder belongs to the name.
pub(super) fn texture_key(path: &str, separator: char) -> String {
    let mut parts = path.split(['/', '\\']).filter(|p| !p.is_empty()).peekable();
    for prefix in ["data", "textures"] {
        parts.next_if(|p| p.eq_ignore_ascii_case(prefix));
    }
    let mut key = String::with_capacity(path.len() + "textures/.dds".len());
    for part in parts {
        if key.is_empty() {
            key.push_str("textures");
        }
        key.push(separator);
        key.push_str(part);
    }
    key.make_ascii_lowercase();
    if !key.is_empty() && !key.ends_with(".dds") {
        key.push_str(".dds");
    }
    key
}

/// The export-relative path may include a mod folder (SZ3) or have no textures folder (HQ2).
pub(super) fn output_key(rel: &str) -> String {
    texture_key(game_rel(rel), '/')
}

/// The planned-output index uses backslashes.
pub(super) fn normal_key(path: &str) -> String {
    texture_key(path, '\\')
}

/// The sets that can have a profile: Landscape and PBR Landscape, on either target.
pub fn is_landscape(v: &SetView) -> bool {
    v.shader.as_ref().is_some_and(|p| {
        matches!(
            p.shader.builtin(),
            Some(Shader::Landscape | Shader::PbrLandscape)
        )
    })
}

/// An empty value means XPMF's default (X7).
fn empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

/// Why a profile without a record to name is not written.
pub(super) const NO_EDIDS: &str = "no editorIds";

/// Of a file name, before the other sets whose profile has it.
pub(super) const CLASH: &str = "is also the file of";

/// The set's profile (X2-X9): the block's values over the defaults from the set, null and empty values dropped,
/// `specularMult` dropped while `pbr` is on. `Err` is the export note.
pub fn profile(m: &AppModel, set: &SetEntry) -> Result<Map<String, Value>, String> {
    profile_in(m, &Index::new(&views(m), &[]), set, None)
}

/// `AppModel::vanilla_places`.
type Places = HashMap<PathBuf, PathBuf>;

/// What a profile looks up by the id of a set or the name of a file.
struct Index<'a> {
    /// The sets with a file, by folded id.
    views: HashMap<String, &'a SetView>,
    /// The landscape sets with a profile by its file name, those outside the run too. Other sets write nothing, so they
    /// cannot clash (M2).
    owners: HashMap<String, Vec<&'a str>>,
}

impl<'a> Index<'a> {
    fn new(views: &'a [SetView], entries: &'a [SetEntry]) -> Self {
        let mut by_id: HashMap<String, &SetView> = HashMap::new();
        for v in views.iter().filter(|v| !v.members.is_empty()) {
            by_id.entry(fold_id(&v.id)).or_insert(v);
        }
        let mut owners: HashMap<String, Vec<&str>> = HashMap::new();
        for e in first_entries(entries).filter(|e| e.xpmf.is_some()) {
            let view = by_id.get(&fold_id(&e.id));
            let name = file_name(&e.id)
                .ok()
                .filter(|_| view.is_some_and(|v| is_landscape(v)));
            if let Some(name) = name {
                owners.entry(name).or_default().push(&e.id);
            }
        }
        Index {
            views: by_id,
            owners,
        }
    }

    fn view(&self, id: &str) -> Option<&'a SetView> {
        self.views.get(&fold_id(id)).copied()
    }

    /// The other sets whose profile is the file `name`, `e`'s.
    fn others(&self, e: &SetEntry, name: &str) -> Vec<&'a str> {
        let all = self.owners.get(name).into_iter().flatten().copied();
        all.filter(|o| !same_id(o, &e.id)).collect()
    }
}

/// `profile` with the index built once by the caller (`prepare`). `vanilla`: the copy for the Also export's
/// Vanilla folder (Note GI27): `pbr` is false whatever the block says, so `specularMult` stays, and the default
/// textures are the Vanilla folder's files.
fn profile_in(
    m: &AppModel,
    sets: &Index,
    set: &SetEntry,
    vanilla: Option<&Places>,
) -> Result<Map<String, Value>, String> {
    let mut doc = defaults_in(m, sets, set, vanilla)?;
    if let Some(b) = &set.xpmf {
        // R13: an empty `name` or `editorIds` is unset, so the default above stays. Other empty keys drop the
        // default below (`noiseTexture = ""` is the game's own).
        let unset = |k: &str, v: &Value| matches!(k, "name" | "editorIds") && empty(v);
        doc.extend(
            b.iter()
                .filter(|(k, v)| !unset(k, v))
                .map(|(k, v)| (k.clone(), v.clone())),
        );
    }
    if vanilla.is_some() {
        doc.insert("pbr".into(), json!(false));
    }
    doc.retain(|_, v| !empty(v));
    if doc.get("pbr") == Some(&json!(true)) {
        doc.remove("specularMult");
    }
    if !doc.contains_key("editorIds") {
        return Err(format!("{}: {NO_EDIDS}; XPMF profile not written", set.id));
    }
    Ok(doc)
}

/// The values Tessalith fills while the block leaves a key unset (X2-X5): `name`, `editorIds` (maybe empty), `pbr`
/// and the textures of filled slots. `profile` lays the block over these; the card shows them greyed.
fn defaults_in(
    m: &AppModel,
    sets: &Index,
    set: &SetEntry,
    vanilla: Option<&Places>,
) -> Result<Map<String, Value>, String> {
    let Some(v) = sets.view(&set.id) else {
        return Err(format!("{}: no files; XPMF profile not written", set.id));
    };
    if !is_landscape(v) {
        return Err(format!(
            "{}: not a landscape set; XPMF profile not written",
            set.id
        ));
    }
    let mut doc = Map::new();
    doc.insert("name".into(), json!(set.id));
    let edids = set
        .cs_mato
        .as_ref()
        .map(|b| b.edids.clone())
        .unwrap_or_default();
    doc.insert("editorIds".into(), json!(edids));
    doc.insert(
        "pbr".into(),
        json!(is_pbr_landscape(v) && m.target == Target::Cs),
    );
    let root = m.output_root();
    for (key, slot) in TEXTURES {
        if let Some(rel) =
            slot_job(m, v.slots.get(&slot)).and_then(|j| texture_rel(&root, j, vanilla))
        {
            doc.insert(key.into(), json!(game_rel(&rel)));
        }
    }
    Ok(doc)
}

/// What the card shows for one set: the defaults (greyed) and the profile (its `Err` is the card's amber line).
#[derive(Debug, Clone, PartialEq)]
pub struct CardValues {
    pub defaults: Result<Map<String, Value>, String>,
    pub profile: Result<Map<String, Value>, String>,
    /// M1: why a built profile would still not be written (fold clash, schema); the card's amber line after `profile`'s.
    pub refusal: Option<String>,
}

/// `CardValues` of set `set` (an id), cached with the set views (ui-rules §9.1): the card asks every frame.
pub fn card_values(m: &AppModel, set: &str) -> std::sync::Arc<CardValues> {
    super::cached(
        m,
        |c| {
            let (id, v) = c.xpmf_card.as_ref()?;
            (id == set).then(|| v.clone())
        },
        |c, v| c.xpmf_card = Some((set.to_string(), v)),
        || {
            let vs = views(m);
            let none = || Err(format!("{set}: no such set"));
            let entries = m.sets_doc.as_ref().map(|d| d.entries()).unwrap_or_default();
            let sets = Index::new(&vs, &entries);
            std::sync::Arc::new(match entries.iter().find(|e| same_id(&e.id, set)) {
                Some(e) => {
                    let profile = profile_in(m, &sets, e, None);
                    CardValues {
                        defaults: defaults_in(m, &sets, e, None),
                        refusal: profile
                            .as_ref()
                            .ok()
                            .and_then(|doc| refusal(&sets, e, doc).err()),
                        profile,
                    }
                }
                None => CardValues {
                    defaults: none(),
                    profile: none(),
                    refusal: None,
                },
            })
        },
    )
}

/// Note GI10 (X10): the profile of the set with id `set` for the MATO preview, while the set has an `[sets.xpmf]`
/// block whose profile can be built (cached with the card's values).
pub fn preview_profile(m: &AppModel, set: &str) -> Option<Map<String, Value>> {
    let has_block = m
        .sets_doc
        .as_ref()?
        .entries()
        .iter()
        .any(|e| same_id(&e.id, set) && e.xpmf.is_some());
    if !has_block {
        return None;
    }
    card_values(m, set).profile.clone().ok()
}

/// The X4 Problems row's hover.
pub const SKIP_HOVER: &str = "Only this project's cs_mato blocks are checked; PBRMaterialObjects files from other mods are not scanned.";

/// X4: per set with a block whose profile has `pbr` on, each exact EDID (no `*` or `?`) of its `editorIds` that no
/// `cs_mato` block of the project names, case-insensitively as `refusals` compares them: (set key, set id, EDID).
/// Read by `bottom::build_problems`, which is cached.
pub fn skipped_edids(m: &AppModel) -> Vec<(String, String, String)> {
    let Some(doc) = m.sets_doc.as_ref() else {
        return vec![];
    };
    let entries = doc.entries();
    if entries.iter().all(|e| e.xpmf.is_none()) {
        return vec![];
    }
    let mato: std::collections::HashSet<String> = entries
        .iter()
        .filter_map(|e| e.cs_mato.as_ref())
        .flat_map(|b| b.edids.iter().map(|x| x.to_lowercase()))
        .collect();
    let vs = views(m);
    let sets = Index::new(&vs, &entries);
    let mut out = vec![];
    for e in first_entries(&entries).filter(|e| e.xpmf.is_some()) {
        let (Ok(p), Some(v)) = (profile_in(m, &sets, e, None), sets.view(&e.id)) else {
            continue;
        };
        if p.get("pbr") != Some(&json!(true)) {
            continue;
        }
        let ids = p.get("editorIds").and_then(Value::as_array);
        for x in ids.into_iter().flatten().filter_map(Value::as_str) {
            // One case-fold rule (Unicode, as the cs_mato set above) for the match and the dedupe.
            let low = x.to_lowercase();
            let new = !out.iter().any(|(_, id, e): &(String, String, String)| {
                *id == v.id && e.to_lowercase() == low
            });
            if new && !x.contains(['*', '?']) && !mato.contains(&low) {
                out.push((v.key.clone(), v.id.clone(), x.to_string()));
            }
        }
    }
    out
}

fn slot_job<'a>(m: &'a AppModel, fill: Option<&SlotFill>) -> Option<&'a ResolvedJob> {
    m.item(fill?.item()?)?.job.as_ref()
}

/// The path below `root` of a job's output ([`data_rel`]); with `vanilla`, the file the Vanilla folder gets for it: its
/// place there, folded by TA12's `vanilla_rel` as the Also export's Vanilla phase does with its derived and kept files.
pub(super) fn texture_rel(
    root: &Path,
    job: &ResolvedJob,
    vanilla: Option<&Places>,
) -> Option<String> {
    #[cfg(feature = "test-hooks")]
    if vanilla.is_some() {
        super::hot(super::Hot::VanillaPaths);
    }
    let Some(places) = vanilla else {
        return data_rel(root, &job.output);
    };
    let place = data_rel(root, places.get(&job.output).unwrap_or(&job.output))?;
    let file = vanilla_rel(Path::new(&place), &job.game_path);
    Some(file.to_string_lossy().replace('\\', "/"))
}

/// The file's text: `$schema`, then the keys sorted (serde_json's map is sorted and `$` sorts first), 2-space pretty
/// print, a final newline (cm_json's style).
pub fn to_text(doc: &Map<String, Value>) -> String {
    let mut obj = doc.clone();
    obj.insert("$schema".into(), json!(SCHEMA_URL));
    let mut s = serde_json::to_string_pretty(&Value::Object(obj)).expect("JSON values serialise");
    s.push('\n');
    s
}

/// A recorded profile on disk.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct LeftProfile {
    /// Last successful read. None until we know whether the file names a normal (TR1).
    pub(super) stamp: Option<(u64, Option<std::time::SystemTime>)>,
    /// The recorded hash, and whether the file holds other bytes, which no export replaces unasked.
    sha: String,
    pub(super) edited: bool,
    /// Keys in the planned-output index, folded by the reader of this file.
    pub(super) normals: Vec<String>,
}

fn read_normals(doc: &Value) -> Vec<String> {
    let keys = ["normalTexture", "detailNormalTexture"];
    let named = keys.iter().filter_map(|k| doc.get(k)?.as_str());
    named.map(normal_key).collect()
}

/// What an export about to start writes once it has ended (computed when it starts, like the CS PBR files).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PendingXpmf {
    pub root: PathBuf,
    /// (path under the root, `/`-separated; text).
    pub files: Vec<(String, String)>,
    /// The set of each of `files`, by its path there.
    pub sets: BTreeMap<String, String>,
    /// The sets a refusal leaves without a file; the Vanilla folder's are in the main one's list.
    pub omissions: Vec<Omission>,
    /// (profile path, the `pbr_normal`s it reads, each with its set where that one is outside the run).
    pub lent_normals: BTreeMap<String, Vec<(String, Option<String>)>>,
    /// The sets of each file name more than one set has; the first is in the run.
    pub clashes: BTreeMap<String, Vec<String>>,
    /// Refused profiles, for the export report.
    pub notes: Vec<String>,
    /// Paths of refused files (already noted): not orphans, and their record stays.
    pub refused: Vec<String>,
    /// Controller ruling R2: file (as in `files`) → the textures, by their places below `root`, taken from this project's own outputs.
    /// `finish` writes the file only when each is on disk.
    pub own_textures: BTreeMap<String, Vec<String>>,
    /// Note GI27: with Vanilla ticked in an Also export, the `pbr = false` copies for the Vanilla folder (its `root`,
    /// the same relative paths), written, guarded and reported as the files above. `None` as `prepare` leaves it
    /// without the tick, or for an export of some sets.
    pub vanilla: Option<Box<PendingXpmf>>,
    /// Note HF9: a run that leaves sets out (a scope or an excluded group) reports no orphans.
    pub scoped: bool,
}

impl PendingXpmf {
    /// This pending set and the Vanilla folder's.
    pub fn folders(&self) -> impl Iterator<Item = &PendingXpmf> {
        std::iter::once(self).chain(self.vanilla.as_deref())
    }
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static OWNER_LISTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Tests: the lists of the sets that share a profile's file name, built on this thread so far.
#[cfg(feature = "test-hooks")]
pub fn owner_lists() -> u64 {
    OWNER_LISTS.with(std::cell::Cell::get)
}

fn owner_list() {
    #[cfg(feature = "test-hooks")]
    OWNER_LISTS.with(|n| n.set(n.get() + 1));
}

/// Whether the Also export's Vanilla phase derives this set and keeps its maps (`DeriveRequest::keeps_landscape`): a
/// PBR Landscape set with a diffuse or a normal and no DDS member (a DDS is never re-encoded, so the derive skips the
/// set, M9). Only such a set has Vanilla files for a profile copy to name.
fn vanilla_keeps(m: &AppModel, v: &SetView) -> bool {
    let filled = |k| v.slots.get(&k).is_some_and(SlotFill::is_filled);
    is_pbr_landscape(v)
        && (filled(SlotKind::Diffuse) || filled(SlotKind::Normal))
        && !v.members.iter().filter_map(|k| m.item(k)).any(|i| {
            i.input
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("dds"))
        })
}

/// What refuses a built profile `doc` of `e` (M1; `prepare` and the card both ask): a file name that folds like another
/// landscape set's, then the schema. `Ok` is the file's text.
fn refusal(sets: &Index, e: &SetEntry, doc: &Map<String, Value>) -> Result<String, String> {
    let name =
        file_name(&e.id).map_err(|why| format!("{}: XPMF profile not written: {why}", e.id))?;
    let others = sets.others(e, &name);
    if !others.is_empty() {
        return Err(format!(
            "{}: XPMF profile not written: {name} {CLASH} {}",
            e.id,
            others.join(" and ")
        ));
    }
    let text = to_text(doc);
    let parsed: Value = serde_json::from_str(&text).expect("to_text writes JSON");
    crate::pgp::validate::validate_xpmf(&parsed)
        .map(|()| text)
        .map_err(|errs| format!("{}: XPMF profile not written: {}", e.id, errs.join("; ")))
}

/// Design X2-X9: one profile per set with a block, validated against the vendored schema. `None` when no set has a
/// block and nothing is recorded; with a record and no block it is empty, so the old profiles are reported (Task 5
/// ruling). Two sets whose ids fold to one file name are both refused.
pub fn prepare(m: &AppModel) -> Option<PendingXpmf> {
    prepare_for(m, false)
}

/// `prepare` for an export (`for_export`), which gets the outcome data too (Note PX): `sets` and `omissions`. Review asks
/// each second and reads neither, so it gets none.
pub(super) fn prepare_for(m: &AppModel, for_export: bool) -> Option<PendingXpmf> {
    let doc = m.sets_doc.as_ref()?;
    let entries = doc.entries();
    // The first entry with an id decides, as in cm_json. Note HF9: only a set in the run writes its profile.
    let blocks: Vec<&SetEntry> = first_entries(&entries)
        .filter(|e| e.xpmf.is_some() && m.in_run_id(&e.id))
        .collect();
    let scoped = !m.reports_orphans();
    let mut p = PendingXpmf {
        root: m.output_root(),
        scoped,
        // Note GI27 (owner ruling): the ticked Vanilla folder of an Also export that runs (Note HF10) gets a
        // `pbr = false` copy of each PBR Landscape set's profile, guarded and recorded as the main file is.
        vanilla: (m.also_ticks().0 && m.also_runs() && m.also_root().is_some()).then(|| {
            Box::new(PendingXpmf {
                root: m.also_folders()[1].clone(),
                scoped,
                ..Default::default()
            })
        }),
        ..Default::default()
    };
    if blocks.is_empty() {
        return (!doc.xpmf_shas().is_empty()).then_some(p);
    }
    let vs = views(m);
    let sets = Index::new(&vs, &entries);
    let outputs = |vanilla: Option<&Places>| -> BTreeMap<String, String> {
        m.items
            .iter()
            .filter_map(|i| texture_rel(&p.root, i.job.as_ref()?, vanilla))
            .map(|r| (output_key(&r), r))
            .collect()
    };
    let places = match p.vanilla {
        Some(_) => m.vanilla_places(&vs),
        None => Places::new(),
    };
    let own_outputs = outputs(None);
    let vanilla_outputs = p
        .vanilla
        .as_ref()
        .map(|_| outputs(Some(&places)))
        .unwrap_or_default();
    // Note SG: every `pbr_normal`, by folded path, with its set where that one is outside the run.
    let lenders: HashMap<String, Option<String>> = (m.items.iter())
        .filter_map(|i| {
            let job = i.job.as_ref()?;
            let set = super::pbr_export::normal_set(m, job)?;
            let outside = (!m.item_in_run(i)).then_some(set);
            Some((lower(&texture_rel(&p.root, job, None)?), outside))
        })
        .collect();
    for e in &blocks {
        let refuse = |note: &str| {
            const SAID: &str = "XPMF profile not written";
            let why = note.strip_prefix(&format!("{}: ", e.id)).unwrap_or(note);
            let why = why
                .strip_prefix(&format!("{SAID}: "))
                .or_else(|| why.strip_suffix(&format!("; {SAID}")))
                .unwrap_or(why);
            Omission::failure(FileKind::Xpmf, &e.id, why)
        };
        let name = match file_name(&e.id) {
            Ok(n) => n,
            Err(why) => {
                if for_export {
                    p.omissions.push(refuse(&why));
                }
                p.notes
                    .push(format!("{}: XPMF profile not written: {why}", e.id));
                continue;
            }
        };
        let rel = format!("{FOLDER}/{name}");
        let build = |vanilla: Option<&Places>, outputs: &BTreeMap<String, String>| {
            let doc = profile_in(m, &sets, e, vanilla)?;
            let text = refusal(&sets, e, &doc)?;
            // Two mod folders can have one game path, so the set's own file of a slot goes first.
            let view = sets.view(&e.id);
            let own: Vec<String> = TEXTURES
                .iter()
                .filter_map(|(k, slot)| {
                    let t = texture_key(doc.get(*k)?.as_str()?, '/');
                    let job = view.and_then(|v| slot_job(m, v.slots.get(slot)));
                    job.and_then(|j| texture_rel(&p.root, j, vanilla))
                        .filter(|r| output_key(r) == t)
                        .or_else(|| outputs.get(&t).cloned())
                })
                .collect();
            Ok::<_, String>((text, own))
        };
        let keeps = || sets.view(&e.id).is_some_and(|v| vanilla_keeps(m, v));
        let skipped = m.also_skipped(&e.id);
        let copy = !skipped && keeps();
        let copy_skipped = for_export && skipped && p.vanilla.is_some() && keeps();
        let van = p.vanilla.as_mut().filter(|_| copy);
        match build(None, &own_outputs) {
            Ok((text, own)) => {
                let lent: Vec<(String, Option<String>)> = own
                    .iter()
                    .filter_map(|t| Some((t.clone(), lenders.get(&lower(t))?.clone())))
                    .collect();
                if !lent.is_empty() {
                    p.lent_normals.insert(rel.clone(), lent);
                }
                if !own.is_empty() {
                    p.own_textures.insert(rel.clone(), own);
                }
                if for_export {
                    p.sets.insert(rel.clone(), e.id.clone());
                }
                p.files.push((rel.clone(), text));
            }
            Err(note) => {
                if !p.refused.contains(&rel) {
                    p.refused.push(rel.clone());
                }
                // As the main file: a refused set keeps its recorded copy out of the orphans.
                if let Some(van) = van {
                    van.refused.push(rel);
                }
                if for_export {
                    p.omissions.push(refuse(&note));
                    if note.contains(CLASH) {
                        p.clashes.entry(name).or_insert_with_key(|name| {
                            owner_list();
                            let all = std::iter::once(&*e.id).chain(sets.others(e, name));
                            all.map(str::to_string).collect()
                        });
                    }
                }
                p.notes.push(note);
                continue;
            }
        }
        if copy_skipped {
            p.omissions.push(Omission {
                kind: FileKind::Xpmf,
                set: e.id.clone(),
                why: "Vanilla folder: skipped for this set".into(),
                failure: false,
            });
        }
        if let Some(van) = van {
            match build(Some(&places), &vanilla_outputs) {
                Ok((text, own)) => {
                    if !own.is_empty() {
                        van.own_textures.insert(rel.clone(), own);
                    }
                    if for_export {
                        van.sets.insert(rel.clone(), e.id.clone());
                    }
                    van.files.push((rel, text));
                }
                Err(note) => {
                    van.refused.push(rel);
                    if for_export {
                        let mut o = refuse(&note);
                        o.why.insert_str(0, "Vanilla folder: ");
                        p.omissions.push(o);
                    }
                    p.notes.push(format!("Vanilla folder: {note}"));
                }
            }
        }
    }
    Some(p)
}

/// cm_json's rule (ruling R2): a profile naming an output of this project that is not on disk is not written; the
/// first such texture of `rel`, by `on_disk`.
fn missing_texture<'a>(
    p: &'a PendingXpmf,
    rel: &str,
    on_disk: impl Fn(&Path) -> bool,
) -> Option<&'a String> {
    p.own_textures
        .get(rel)
        .into_iter()
        .flatten()
        .find(|t| !on_disk(&p.root.join(t)))
}

/// Why the profile `rel` is not written; `exists`: a file is on disk once the export has ended.
pub(super) fn not_exported(
    p: &PendingXpmf,
    rel: &str,
    exists: &dyn Fn(&Path) -> bool,
    changes: &dyn Fn(&Path) -> bool,
) -> Option<String> {
    if let Some(t) = missing_texture(p, rel, exists) {
        return Some(format!("{t} was not exported"));
    }
    let mut lent = p.lent_normals.get(rel).into_iter().flatten();
    lent.find_map(|(t, set)| {
        let set = set.as_ref()?;
        match super::pbr_export::holds_two_channels(&p.root.join(t)) {
            Ok(two) => two.then(|| format!("{t} is still BC5: export {set} too")),
            Err(why) => Some(why),
        }
    })
    .or_else(|| kept_two_channels(p, rel, changes))
}

/// The preview can read the final header only when the run leaves this normal in place.
fn kept_two_channels(
    p: &PendingXpmf,
    rel: &str,
    changes: &dyn Fn(&Path) -> bool,
) -> Option<String> {
    let mut read = p.lent_normals.get(rel).into_iter().flatten();
    read.find_map(|(t, set)| {
        if set.is_some() || changes(&p.root.join(t)) {
            return None;
        }
        match super::pbr_export::holds_two_channels(&p.root.join(t)) {
            Ok(two) => two.then(|| format!("{t} is still BC5")),
            Err(why) => Some(why),
        }
    })
}

impl PendingXpmf {
    /// The profiles that name an output of this project which isn't there and won't be, by `ready`: the set and the texture
    /// (Note PX).
    pub(super) fn unready<'a>(
        &'a self,
        ready: &'a dyn Fn(&Path) -> bool,
    ) -> impl Iterator<Item = (&'a str, PathBuf)> + 'a {
        self.folders().flat_map(move |f| {
            f.files.iter().filter_map(move |(rel, _)| {
                let texture = missing_texture(f, rel, ready)?;
                Some((f.sets.get(rel)?.as_str(), f.root.join(texture)))
            })
        })
    }
}

/// After a clean export: write each profile whose own textures are on disk, unless it was edited outside Tessalith,
/// then report the recorded profiles this run did not write (never deleted). `shas` is the record (path → hash of
/// what was last written there); returns the new record. Each file adds its outcome to `fin`, one kept its row too;
/// `approvals` are the export's (Note LY). `done` gets each file the publish step wrote or adopted (FS-C61).
pub fn finish(
    p: &PendingXpmf,
    shas: &BTreeMap<String, String>,
    approvals: &super::json_finish::Approvals,
    fin: &mut super::export::Finishing,
    done: &mut Vec<PathBuf>,
) -> BTreeMap<String, String> {
    use super::json_finish::{approved_for, guarded_write};
    fin.notes.extend(p.notes.iter().cloned());
    let mut out = normalized_records(shas);
    let mut written = 0;
    for (rel, text) in &p.files {
        let path = p.root.join(rel);
        let set = p.sets.get(rel).map(String::as_str);
        let held = not_exported(p, rel, &|t| t.is_file(), &|_| false);
        if let Some(why) = held {
            fin.notes
                .push(format!("{}: {why}; JSON not written", path.display()));
            fin.files
                .push(FileOutcome::new(FileKind::Xpmf, set, &path, FileState::Failed).because(why));
            continue;
        }
        let approved = approved_for(approvals, &path);
        let kind = super::review::JsonKind::Xpmf;
        let file = guarded_write(&path, text, kind, set, approved, &mut out, fin);
        written += usize::from(fin.add(file, done));
    }
    if written > 0 {
        fin.notes.push(format!(
            "XPMF profiles written: {written} file{} under {}",
            if written == 1 { "" } else { "s" },
            p.root.display()
        ));
    }
    let this_run = p.files.iter().map(|(r, _)| r).chain(&p.refused);
    for path in orphans(&out, &p.root, this_run)
        .into_iter()
        .filter(|_| !p.scoped)
    {
        let unread = match read_json(&path) {
            Some(_) => "",
            None => ". Tessalith can't read it. Check the file and try again.",
        };
        fin.notes.push(format!(
            "{}: no set writes this XPMF profile any more; the file was left in place{unread}",
            path.display()
        ));
    }
    // Note GI27: the Vanilla folder's copies, with the same guard and reports (their records are absolute already).
    match p.vanilla.as_deref() {
        Some(v) => finish(v, &out, approvals, fin, done),
        None => out,
    }
}

type Readers = BTreeMap<PathBuf, LeftProfile>;

pub(super) struct ProfileLook {
    rx: std::sync::mpsc::Receiver<(Readers, Readers)>,
    again: bool,
}

#[test]
fn a_disconnected_profile_worker_leaves_an_open_question_alone() {
    use super::Dialog;
    let mut m = AppModel::placeholder(Default::default());
    m.dialog = Some(Dialog::CloseUnsaved);
    let (tx, rx) = std::sync::mpsc::channel();
    drop(tx);
    m.profile_look = Some(ProfileLook { rx, again: false });
    assert!(m.profiles_landed());
    assert!(matches!(m.dialog, Some(Dialog::CloseUnsaved)));
    assert!(m
        .messages
        .entries()
        .any(|e| e.text.contains("couldn't check")));
}

impl AppModel {
    /// A locked reader may keep its last answer only within the same loaded project (TR1).
    pub(super) fn clear_profile_readers(&mut self) {
        self.profile_look = None;
        self.keep_profiles(Default::default());
    }

    pub(super) fn load_profile_readers(&mut self) {
        self.clear_profile_readers();
        self.look_at_profiles();
    }

    /// Newly written records supersede any look at the earlier records.
    pub(super) fn refresh_left_profiles(&mut self) {
        self.profile_look = None;
        self.look_at_profiles();
    }

    /// TR3: only an explicit request starts a read. Delivering a queued click must not ask again.
    pub(super) fn look_at_profiles(&mut self) {
        if let Some(pending) = &mut self.profile_look {
            pending.again = true;
            return;
        }
        let doc = self.sets_doc.as_ref();
        let records = doc.map(|d| d.xpmf_shas()).unwrap_or_default();
        let jsons = doc.map(|d| d.pgp_json_shas()).unwrap_or_default();
        if records.is_empty() && jsons.is_empty() {
            self.keep_profiles(Default::default());
            return;
        }
        let profiles = self.left_profiles.clone();
        let coats = self.left_jsons.clone();
        let read = move || {
            (
                reread(profiles, records, read_normals),
                reread(coats, jsons, super::pbr_export::read_coat_normals),
            )
        };
        // The command has no window and its final press must answer at once.
        if self.export_mode.is_some() {
            if self.keep_profiles(read()) {
                self.replan_if_unsettled();
            }
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::ProfileChecks);
        let _worker = std::thread::Builder::new()
            .name("profile look".into())
            .spawn(move || {
                let _ = tx.send(read());
            });
        self.profile_look = Some(ProfileLook { rx, again: false });
        // As for the folder look, a normal test step must not race a reply between frames.
        #[cfg(feature = "test-hooks")]
        if !self.defer_profile_answers {
            if let Ok(worker) = _worker {
                let _ = worker.join();
            }
            self.profiles_landed();
        }
    }

    fn keep_profiles(&mut self, (profiles, jsons): (Readers, Readers)) -> bool {
        if self.left_profiles == profiles && self.left_jsons == jsons {
            return false;
        }
        self.left_profiles = profiles;
        self.left_jsons = jsons;
        super::pbr_export::drop_blocks(self);
        true
    }

    pub(super) fn profiles_landed(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(pending) = &self.profile_look else {
            return false;
        };
        let again = pending.again;
        let result = pending.rx.try_recv();
        if matches!(result, Err(TryRecvError::Empty)) {
            return false;
        }
        self.profile_look = None;
        match result {
            Ok(files) => {
                let changed = self.keep_profiles(files);
                if again {
                    self.look_at_profiles();
                }
                if changed {
                    let queued = self.export.queued_readers == Some(self.generation);
                    self.replan_if_unsettled();
                    if queued {
                        self.export.queued_readers = Some(self.generation);
                    }
                }
            }
            Err(_) => {
                self.drop_waiting_export();
                self.drop_queued_overwrite(super::dropped::FAILED);
                let why = "Tessalith couldn't check the recorded profiles. Try exporting again.";
                if self.dialog.is_none() {
                    self.dialog = Some(super::Dialog::Error(why.into()));
                } else {
                    self.messages.log(super::messages::Severity::Error, why);
                }
            }
        }
        true
    }
}

fn read_json(path: &Path) -> Option<(Value, String)> {
    let bytes = std::fs::read(path).ok()?;
    Some((
        serde_json::from_slice(&bytes).ok()?,
        engine::publish::sha256_hex(&bytes),
    ))
}

/// Only a successful read replaces the last answer. A missing file drops out.
fn reread(
    mut before: Readers,
    records: BTreeMap<String, String>,
    read: fn(&Value) -> Vec<String>,
) -> Readers {
    let mut left = Readers::new();
    for (path, sha) in records {
        let path = PathBuf::from(path);
        let old = before.remove(&path).unwrap_or_default();
        let stamp = match std::fs::metadata(&path) {
            Ok(f) => (f.len(), f.modified().ok()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                left.insert(path, old);
                continue;
            }
        };
        let now = if old.stamp == Some(stamp) && old.sha == sha {
            old
        } else if let Some((doc, hash)) = read_json(&path) {
            LeftProfile {
                stamp: Some(stamp),
                edited: hash != sha,
                sha,
                normals: read(&doc),
            }
        } else {
            old
        };
        left.insert(path, now);
    }
    left
}

impl AppModel {
    /// The card's toggle (Task 7): an empty `[sets.xpmf]` block, or none. One undo step.
    pub fn set_xpmf_on(&mut self, set: &str, on: bool) {
        if !self.sets_editable() {
            return;
        }
        let label = if on {
            "Write XPMF profile"
        } else {
            "Stop writing XPMF profile"
        };
        let s = set.to_string();
        self.edit_docs(label, None, false, move |_, d| {
            d.set_xpmf(&s, on.then(Map::new))
        });
    }

    /// Set (or with `None` reset) key `key` of the set's block; nothing without a block. Drags of one key merge into
    /// one undo step.
    pub fn set_xpmf_value(&mut self, set: &str, key: &str, v: Option<Value>) {
        if !self.sets_editable() {
            return;
        }
        let Some(mut b) = self.sets_doc.as_ref().and_then(|d| {
            d.entries()
                .iter()
                .find(|e| same_id(&e.id, set))
                .and_then(|e| e.xpmf.clone())
        }) else {
            return;
        };
        let merge = super::history::merge_key(v.as_ref(), format!("{set}:xpmf:{key}"));
        match v {
            Some(v) => b.insert(key.to_string(), v),
            None => b.remove(key),
        };
        let s = set.to_string();
        self.edit_docs(&format!("Change {key}"), merge, false, move |_, d| {
            d.set_xpmf(&s, Some(b))
        });
    }

    /// The export ended. After a clean export (none cancelled or failed), write the profiles of `p` (taken from
    /// `pending_xpmf` by the caller) and record their hashes (saved, like the complex-material record). Otherwise
    /// only add a note.
    pub fn finish_xpmf(&mut self, p: Option<PendingXpmf>) {
        self.finish_guarded(p);
    }
}

impl super::json_finish::Guarded for PendingXpmf {
    const NAME: &'static str = "XPMF profiles";
    const KIND: super::review::JsonKind = super::review::JsonKind::Xpmf;
    // Note FW1: the PBR phase wrote the profiles' textures; the Vanilla copies skip a profile whose texture is missing.
    const GATE: Option<engine::also::Phase> = Some(engine::also::Phase::Pbr);
    fn targets(&self) -> Vec<(Option<String>, PathBuf)> {
        self.folders()
            .flat_map(|f| super::json_finish::with_sets(&f.root, &f.files, &f.sets))
            .collect()
    }
    fn write(
        &self,
        recorded: &BTreeMap<String, String>,
        approvals: &super::json_finish::Approvals,
        fin: &mut super::export::Finishing,
        done: &mut Vec<PathBuf>,
    ) -> BTreeMap<String, String> {
        finish(self, recorded, approvals, fin, done)
    }
    fn current(&self) -> Vec<PathBuf> {
        self.folders()
            .flat_map(|f| super::also::current_files(&f.root, &f.files))
            .collect()
    }
    const TABLE: crate::sets_doc::HashTable = crate::sets_doc::HashTable::Xpmf;
    fn planned(&self, written: &dyn Fn(&Path) -> bool) -> Vec<super::json_finish::PlannedFolder> {
        self.folders()
            .map(|f| {
                // `finish` writes a profile whose own textures are on disk after the run: decided now when each is
                // there now and none is this run's to write (ruling 3c-56), by the run when every one is there now or
                // may be written by it.
                let files = f
                    .files
                    .iter()
                    .filter_map(|(rel, text)| {
                        let path = f.root.join(rel);
                        if missing_texture(f, rel, |t| t.is_file() && !written(t)).is_none() {
                            Some((path, Some(text.clone())))
                        } else {
                            missing_texture(f, rel, |t| t.is_file() || written(t))
                                .is_none()
                                .then_some((path, None))
                        }
                    })
                    .collect();
                (f.root.clone(), files)
            })
            .collect()
    }
}
