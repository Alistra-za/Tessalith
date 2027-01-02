//! The preset creator (Note AM, owner design §2). User presets live in the presets folder
//! (`AppModel::user_presets`: `%APPDATA%\sdc\presets` in the app, `None` or a temporary folder in tests). A preset is
//! edited as its own TOML table, so whatever the creator does not show (defaults, other rules, a description) is
//! kept, and it is loaded through the engine's preset loader (`PresetRegistry::add_toml` + `check_preset`, the path
//! the presets folder takes) before any file is written.
use super::fields::{
    bc3_choice, bc3_pair, effort_field, effort_id, unset_default, BC1_WEIGHTING, BC3_CHOICES,
    BC3_SEARCH, EFFORT_FIELDS,
};
use super::labels::{bc3_custom_label, effort_choice};
use crate::project::{name_list, remove_element, remove_key, set_key, ProjectDoc};
use engine::config::{
    AlphaPolicy, Category, ColorTag, Format, MipFilter, NormalBase, PresetCategory, Profile,
    Subtype, Target,
};
use engine::config_clean::{
    clean, clean_preset, clean_retired, name_lists, ChoiceId, Origin, Skipped,
};
use engine::policy::preset_filter;
use engine::presets::{
    finish_profile, leaf_paths, merge_json, PresetError, PresetFile, PresetRegistry, PresetTable,
    RefusedPreset, TablePlace,
};
use engine::publish::{
    publish, publish_new, remove_if, Claim, NewFile, NotWrittenReason, Outcome, Removed,
};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// The fill roles the creator edits (owner design §2).
pub const FILL_ROLES: [&str; 5] = ["roughness", "metallic", "ao", "specular", "height"];

/// The sources a swizzle channel can take (`channels.swizzle`).
pub const SWIZZLE_SOURCES: [char; 6] = ['r', 'g', 'b', 'a', '0', '1'];

/// The read-only ORM example (Note AL): engine behaviour, never written to a preset.
pub const ORM_EXAMPLE: &str =
    "ORM → RMAOS (built in): an _orm file gives the _rmaos R = roughness from its G, \
G = metallic from its B, B = AO from its R; specular (A) comes from a loose _specular map when the set has one (it wins over the fill), else packing.fill.specular, else 1.";

/// The row groups (AM5), each in `Subtype::ALL` order.
pub const GROUPS: [&str; 4] = ["Colour", "Normal", "Data", "Special"];

pub fn group_of(st: Subtype) -> &'static str {
    if st.is_complex_grass() || st.is_cubemap() {
        return "Special";
    }
    match st.category() {
        Category::Color => "Colour",
        Category::Normal => "Normal",
        Category::Grayscale | Category::MixedPacked => "Data",
        Category::Hdr => "Special",
    }
}

/// The top-level families (AP9, Note AZ), in order, with their hint.
pub const FAMILIES: [(&str, &str); 2] = [
    ("PBR / Community Shaders", "used under the cs target"),
    ("Vanilla", "used under every target"),
];

/// AP9: the most specific family a sub-type is available in, from `policy::availability`: cs only → PBR / CS,
/// anything vanilla also has → Vanilla (the CPM family folded into Vanilla, Note AZ). complex_grass is placed in
/// PBR / CS by hand.
pub fn family_of(st: Subtype) -> &'static str {
    use engine::policy::Availability;
    // Owner ruling (AP9): available under every target, but a Community Shaders feature in practice.
    if st.is_complex_grass() {
        return FAMILIES[0].0;
    }
    let i = usize::from(st.info().availability(Target::Vanilla) == Availability::Available);
    FAMILIES[i].0
}

type PresetGroup = (&'static str, &'static str, Vec<Subtype>);

/// The body's layout: `(family, group, sub-types)` in family order, then `GROUPS` order, then `Subtype::ALL`
/// order; empty groups left out.
pub fn layout() -> &'static [PresetGroup] {
    static BUILTINS: std::sync::LazyLock<Vec<PresetGroup>> = std::sync::LazyLock::new(|| {
        FAMILIES
            .iter()
            .flat_map(|(f, _)| GROUPS.iter().map(move |g| (*f, *g)))
            .map(|(f, g)| {
                let sts = Subtype::ALL
                    .into_iter()
                    .filter(|st| family_of(*st) == f && group_of(*st) == g)
                    .collect();
                (f, g, sts)
            })
            .filter(|(_, _, s): &PresetGroup| !s.is_empty())
            .collect()
    });
    &BUILTINS
}

/// Data sub-types get the Channel remap subheader.
pub fn is_data(st: Subtype) -> bool {
    group_of(st) == "Data"
}

/// The canonical suffixes that can name `st` under `target`: what `engine::suggest::suggest` answers for each §6.1
/// suffix over the contexts that change its answer (a PBR, `_msn` or Advanced skin set, varying alpha, a landscape
/// or interface path).
pub fn suffixes_of(st: Subtype, target: Target) -> Vec<&'static str> {
    use engine::presets::AlphaContent;
    use engine::suggest::{suggest, SuggestContext};
    let sets: [BTreeSet<String>; 3] = [
        BTreeSet::new(),
        ["rmaos".to_string()].into(),
        ["msn".to_string()].into(),
    ];
    let paths = [
        "textures/a/x.png",
        "textures/landscape/x.png",
        "textures/interface/x.png",
    ];
    engine::group::SUFFIXES
        .into_iter()
        .filter(|s| {
            sets.iter().any(|set| {
                [false, true].into_iter().any(|skin| {
                    [AlphaContent::None, AlphaContent::Varying]
                        .into_iter()
                        .any(|alpha| {
                            paths.iter().any(|path| {
                                suggest(&SuggestContext {
                                    target,
                                    suffix: Some(s),
                                    game_path: path,
                                    set_suffixes: set,
                                    alpha,
                                    is_float: false,
                                    advanced_skin: skin,
                                    may_wait: false,
                                })
                                .iter()
                                .any(|x| x.subtype == st)
                            })
                        })
                })
            })
        })
        .collect()
}

/// AM6: a preset id is lower-case letters, digits and '-', starting with a letter or digit (it names the file).
pub fn check_id(id: &str) -> Result<(), String> {
    let ok = id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && id.bytes().next().is_some_and(|b| b != b'-');
    if ok {
        Ok(())
    } else if id.is_empty() {
        Err("Give the preset a name".into())
    } else {
        Err(format!(
            "'{id}': a name is lower-case letters, digits and '-' (it becomes the file name)"
        ))
    }
}

/// The glob of an alias's branch rule (AM10, AP3): a glob without '/' matches the file name alone.
fn remap_glob(alias: &str) -> String {
    format!("*_{alias}.*")
}

/// The two encoder keys the BC1/BC3 weighting row writes over (Note NF4).
const WEIGHTING_KEYS: [&str; 2] = ["perceptual", "bc1_weights"];

fn strip_weighting(patch: &mut Value) {
    if let Some(e) = patch.get_mut("encoder").and_then(Value::as_object_mut) {
        for k in WEIGHTING_KEYS {
            e.remove(k);
        }
    }
}

fn sets_weighting(has: impl Fn(&str) -> bool) -> bool {
    WEIGHTING_KEYS.iter().any(|k| has(k))
}

/// One sub-type's row: the profile the draft resolves to and the one under it, under the draft's target.
pub struct Row {
    pub subtype: Subtype,
    pub profile: Result<Profile, String>,
    /// `profile` without the draft's own table for the type: what its fields' hints show.
    pub base: Option<Profile>,
    /// Whether the Alpha rows show (AM5): the underlying base format, not a shown BC5, has alpha.
    pub alpha: bool,
    /// Note SG: no layer chose a format, so the engine writes BC5 where `profile` holds the built-in BC7
    /// ([`bc5_by_default`]).
    pub bc5_default: bool,
    /// The fields of `base` that the draft sets itself, in a category or its `[defaults]`, with the name of that place.
    own_below: BTreeMap<String, &'static str>,
    pub(crate) own_effort: Option<OwnEffort>,
    /// The filter the jobs of `profile` use where it isn't the stored `mips.filter` (`policy::preset_filter`; Notes NC9,
    /// RC3): the preset's entry for the alpha policy, or box for one the type can't take.
    pub filter_fallback: Option<FilterFallback>,
    /// Note NF4: `profile` without the sub-type's own `encoder.perceptual` and `encoder.bc1_weights` (the draft's
    /// `[defaults]` kept), which the BC1/BC3 weighting row writes over; `None` when the sub-type sets neither, or when
    /// that profile does not resolve.
    pub weighting_inherited: Option<Profile>,
    /// Note AP: one branch per suffix that names the sub-type, built-in suffixes first, then the draft's aliases.
    pub branches: Vec<Branch>,
}

impl Row {
    /// What `field`'s hint calls the place of the value in [`Row::base`]: "base", or where the draft has it itself.
    pub fn base_name(&self, field: &str) -> &'static str {
        base_name(&self.own_below, field)
    }
}

/// [`Row::base_name`] over [`Row::own_below`]. The BC1/BC3 rows stand for two keys each.
fn base_name(own_below: &BTreeMap<String, &'static str>, field: &str) -> &'static str {
    let keys = match field {
        BC3_SEARCH => ["encoder.bc1_search", "encoder.bc45_search_radius"],
        BC1_WEIGHTING => ["encoder.perceptual", BC1_WEIGHTING],
        field => [field, field],
    };
    keys.iter()
        .find_map(|k| own_below.get(*k).copied())
        .unwrap_or("base")
}

/// A category's title, also as the place a type's hint names.
pub fn category_title(c: PresetCategory) -> &'static str {
    match c {
        PresetCategory::Color => "All colour maps",
        PresetCategory::Normal => "All normal maps",
        PresetCategory::Data => "All data maps",
    }
}

/// The filter entries of a colour category, by the alpha policy each is for.
const ALPHA_FILTERS: [(AlphaPolicy, &str); 3] = [
    (AlphaPolicy::Cutout, "mips.alpha_filter.cutout"),
    (AlphaPolicy::Blend, "mips.alpha_filter.blend"),
    (AlphaPolicy::CutoutBlend, "mips.alpha_filter.cutout_blend"),
];

/// The mipmap settings with an effect on the types of a category, with their labels. Normal and data maps take box alone.
fn category_fields(c: PresetCategory) -> &'static [(&'static str, &'static str)] {
    match c {
        PresetCategory::Color => &[
            ("mips.filter", "Mip filter"),
            ("mips.kaiser_width", "Kaiser width"),
            (ALPHA_FILTERS[0].1, "Cutout filter"),
            (ALPHA_FILTERS[1].1, "Blend filter"),
            (ALPHA_FILTERS[2].1, "Cutout + blend filter"),
            ("mips.levels", "Mip levels"),
            ("mips.edge", "Edge"),
        ],
        PresetCategory::Normal => &[
            ("mips.levels", "Mip levels"),
            ("mips.edge", "Edge"),
            ("mips.normal_base", "Normal base level"),
        ],
        PresetCategory::Data => &[("mips.levels", "Mip levels"), ("mips.edge", "Edge")],
    }
}

/// The row of a category (Note RC6).
pub struct CategoryRow {
    pub category: PresetCategory,
    /// [`category_title`], with the number of settings the draft has here.
    pub title: String,
    pub settings: Result<Vec<CategorySetting>, String>,
}

pub struct CategorySetting {
    pub field: &'static str,
    pub label: &'static str,
    /// What the draft gives the category. Null: an `mips.alpha_filter` entry that doesn't decide, so `mips.filter` does.
    pub value: Value,
    /// The same without the draft's own table of the category.
    pub base: Value,
    /// The draft's table sets it.
    pub own: bool,
    /// What the row draws, made by its first frame and then kept until the draft changes.
    pub(crate) drawn: std::sync::OnceLock<CategoryDrawn>,
}

pub(crate) struct CategoryDrawn {
    pub options: Vec<(Value, String)>,
    pub value: String,
    pub base: String,
    /// The names of the control and of its ↺.
    pub name: String,
    pub reset: String,
}

/// What `patches`, the tables that reach a category in order, give `field`. `probe` is any profile.
fn category_value(patches: &[&Value], field: &str, probe: &Profile) -> Value {
    let mut doc = Value::Object(Map::new());
    for patch in patches {
        merge_json(&mut doc, patch);
    }
    if let Some((policy, _)) = ALPHA_FILTERS.iter().find(|(_, f)| *f == field) {
        // `preset_filter` reads the policy and the entries, and those have to be the ones of `patches`.
        let mut p = probe.clone();
        p.alpha.policy = *policy;
        p.mips.alpha_filter = (doc.pointer("/mips/alpha_filter"))
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let decides = preset_filter(&p, patches.iter().copied()).key == field;
        let entry = p.mips.alpha_filter.get(*policy).filter(|_| decides);
        return serde_json::json!(entry);
    }
    doc.pointer(&format!("/{}", field.replace('.', "/")))
        .cloned()
        .unwrap_or_else(|| unset_default(field))
}

/// A suffix branch (Note AP): the sub-type's profile with the branch rule's overrides on top.
pub struct Branch {
    /// The canonical suffix or the alias, without '_'.
    pub suffix: String,
    pub alias: bool,
    pub(crate) own_effort: Option<OwnEffort>,
    /// What a file with this suffix gets (AP11): the row's document, then every rule a plan would apply to it in
    /// order (the chain's and the draft's, so a canonical suffix's branch under an alias's), this branch included.
    pub profile: Result<Profile, String>,
    /// The same without the draft's own rule for the branch, so what ↺ leaves: what its fields' hints show.
    pub inherited: Result<Profile, String>,
    /// Note NF4: `profile` with only the draft's own branch rule stripped of `encoder.perceptual` and
    /// `encoder.bc1_weights` (every other rule kept, a base's rule of the same shape included), which the BC1/BC3
    /// weighting row writes over; `None` when that rule sets neither, or when the profile does not resolve.
    pub weighting_inherited: Option<Profile>,
    /// [`Row::bc5_default`] for `profile`.
    pub bc5_default: bool,
    /// A rule on source properties may also apply and is left out of the branch profile.
    pub by_alpha: bool,
    /// The branch leaves a BC6H comparison to the individual source.
    pub compares_colour: bool,
    /// [`Row::filter_fallback`] for `profile`.
    pub filter_fallback: Option<FilterFallback>,
    /// The fields the branch sets (a format and its tag count once).
    pub overrides: usize,
    /// The last of the draft's own rules that gives the branch its DDS tag, by its place among those that can be used.
    tag_rule: Option<usize>,
    /// [`Self::tag_rule`] for the format.
    format_rule: Option<usize>,
}

/// The profile as the editor shows it: under `bc5_by_default` every row (format, tag, effort) is BC5's.
fn shown_format(mut p: Profile, bc5: bool) -> Profile {
    if bc5 {
        p.format = Format::Bc5;
        p.color.tag = ColorTag::Unorm;
    }
    p
}

/// Note SG: whether the editor shows BC5 for `p`: a `pbr_normal` under cs whose format no layer chose, so it holds the
/// built-in BC7, which the engine turns into BC5 where every reader rebuilds blue. A Keep base or an `_SRGB` tag keeps
/// BC7 everywhere.
fn bc5_by_default<E>(target: Target, st: Subtype, chosen: bool, p: Result<&Profile, E>) -> bool {
    st.is_pbr_normal()
        && target == Target::Cs
        && !chosen
        && p.is_ok_and(|p| {
            p.format == Format::Bc7
                && p.mips.normal_base != NormalBase::Keep
                && p.color.tag != ColorTag::Srgb
        })
}

/// The filter a row's or branch's jobs use in place of the stored `mips.filter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilterFallback {
    pub to: MipFilter,
    /// The key that supplied the filter: `mips.filter`, or the `mips.alpha_filter` entry of the alpha policy.
    pub key: &'static str,
    /// Why the shown profile may not use the filter under `key` (`filter::filter_allowed`); `None` when it uses it.
    pub why: Option<&'static str>,
    /// A rule the shown profile leaves out may apply to some files and set their filter, format, colour or alpha, so
    /// those files may keep the filter or use another: the fallback holds only where no such rule applies.
    pub unless_rule: bool,
}

impl FilterFallback {
    /// For the profile `p` that `patches` give, in order.
    fn of<'a>(
        p: &Profile,
        patches: impl Iterator<Item = &'a Value>,
        unless_rule: bool,
    ) -> Option<FilterFallback> {
        let f = preset_filter(p, patches);
        let to = f.fallback.map_or(f.filter, |(to, _)| to);
        (to != p.mips.filter).then_some(FilterFallback {
            to,
            key: f.key,
            why: f.fallback.map(|(_, why)| why),
            unless_rule,
        })
    }
}

/// Whether `r` may reach files of sub-type `st` (named with canonical suffix `canon`, for a branch) and set the filter
/// or a field `filter::filter_allowed` reads (format, colour, alpha), so some of them may not take the fallback (Note
/// NC9). Only the rule's sub-type lists and suffix rule it out; a condition the preview cannot judge (a path glob,
/// `set_has`, alpha or bit depth) never does, so the qualifier errs towards showing.
fn may_change_filter(r: &engine::presets::Rule, st: Subtype, canon: Option<&str>) -> bool {
    let m = &r.matcher;
    let o = &r.overrides;
    r.subtype.is_none_or(|s| s == st.text_key())
        && (m.subtypes.is_empty() || m.subtypes.contains(&st.text_key()))
        && canon.is_none_or(|c| {
            m.suffix
                .as_deref()
                .is_none_or(|s| s.eq_ignore_ascii_case(c))
        })
        && (["format", "color", "alpha"]
            .iter()
            .any(|k| o.get(k).is_some())
            || o.pointer("/mips/filter").is_some())
}

/// [`Row::own_below`] for `below`, the tables under the draft `own`'s table for `st`. Its tables are told by address: while
/// it is typed, its id can be any other preset's.
fn own_fields(
    own: &PresetFile,
    st: Subtype,
    below: &[PresetTable],
) -> BTreeMap<String, &'static str> {
    let c = PresetCategory::of(st);
    let category = own.categories.get(&c);
    let mut fields = BTreeMap::new();
    if own.defaults.is_null() && category.is_none() {
        return fields;
    }
    for t in below {
        let place = if std::ptr::eq(t.patch, &own.defaults) {
            Some("[defaults]")
        } else {
            (category.is_some_and(|own| std::ptr::eq(t.patch, own))).then(|| category_title(c))
        };
        let mut paths = vec![];
        leaf_paths(&t.settings(st), "", &mut paths);
        for path in paths {
            match place {
                Some(place) => fields.insert(path, place),
                None => fields.remove(&path),
            };
        }
    }
    fields
}

/// What is known of a file a branch addresses: its sub-type, its canonical suffix, and the alias it is named with.
struct BranchFacts<'a> {
    st: Subtype,
    canon: &'a str,
    alias: Option<&'a str>,
}

impl BranchFacts<'_> {
    /// Whether `r` applies to such a file (`policy::rule_matches` on these facts): `None` when it turns on alpha
    /// content, the source's own alpha (Note NC8) or its bit depth (Note NC9). A rule on a path (other than the alias's
    /// glob) or a set's members cannot be known and is left out.
    fn applies(&self, r: &engine::presets::Rule) -> Option<bool> {
        let m = &r.matcher;
        let known = r.subtype.is_none_or(|s| s == self.st)
            && (m.subtypes.is_empty() || m.subtypes.contains(&self.st))
            && m.suffix
                .as_deref()
                .is_none_or(|s| s.eq_ignore_ascii_case(self.canon))
            && m.glob.as_deref().is_none_or(|g| {
                self.alias
                    .is_some_and(|a| g.to_lowercase() == remap_glob(a))
            })
            && m.set_has.is_none();
        let on_source = m.alpha.is_some()
            || m.source_alpha.is_some()
            || m.min_bit_depth.is_some()
            || m.bc6h_closer.is_some();
        match (known, on_source) {
            (true, true) => None,
            (k, _) => Some(k),
        }
    }
}

/// A draft's loaded id and table: what tells one unsaved draft from another.
pub(crate) type DraftContent = (Option<String>, toml::Table);

/// The preset being shown.
pub struct Draft {
    pub table: toml::Table,
    /// What Revert goes back to: the table as it was loaded, or as a new draft began.
    saved: toml::Table,
    /// The place in `saved`, and so in `source`, of each rule of `table`; `None` for one made since. Save goes by it: two
    /// rules can read alike.
    places: Vec<Option<usize>>,
    /// The id of the loaded user preset this edits; `None` for a new preset or a duplicate.
    orig: Option<String>,
    /// A built-in, shown read-only (Duplicate makes an editable copy).
    pub read_only: bool,
    /// The text of the file a user preset was loaded from: Save edits it in place (comments and order kept).
    source: Option<String>,
    /// The stamp of that file when it was picked (audit item 4): Save refuses when it changed.
    stamp: Option<engine::policy::SourceStamp>,
    /// The hash of the bytes `source` was read from (spec C12): Save replaces the file only while it still has them.
    sha256: Option<String>,
    /// That file: Save writes it, even after a rescan no longer finds the preset there.
    file: Option<PathBuf>,
    /// Note PV: what could not be used in the text the draft began with. `table` holds it, and Save writes it back; any
    /// other fault is refused.
    opened: Vec<Skipped>,
}

pub struct PresetsModel {
    dir: Option<PathBuf>,
    registry: PresetRegistry,
    /// `(file, reason)` of the presets folder files that did not load (CFG-PRESET-SKIPPED).
    pub skipped: Vec<(String, String)>,
    /// The target used when neither the preset nor its base names one.
    pub fallback: Target,
    /// The `fallback` the rows were made with.
    rows_fallback: Target,
    pub draft: Option<Draft>,
    /// Recomputed after each change: the rows, and what loading the draft through the engine says.
    rows: Vec<Row>,
    pub(crate) hand_rule_count: usize,
    categories: Vec<CategoryRow>,
    status: Result<(), String>,
    /// The target the rows resolve under: the preset's, its base chain's, else `fallback`.
    pub target: Target,
    /// The last Save or Delete failure, until the next change.
    pub error: Option<String>,
    /// The last Save was refused because the preset file changed on disk (audit item 4): the window asks
    /// Overwrite / Reload / Cancel. Cleared by the next change.
    pub changed_on_disk: bool,
    /// Note PV: the settings of the draft that no row reads, since they can't be used.
    unusable: Vec<Skipped>,
    /// The sentence for each of them.
    unusable_text: Vec<String>,
    /// `suffixes_of` for every sub-type under `.0` (thousands of `suggest` calls, so once per target).
    suffixes: (Option<Target>, Vec<Vec<&'static str>>),
    installed: Vec<Subtype>,
    missing: Option<String>,
    mode: Option<super::ModeKey>,
    /// Note JG4: what loading the draft changed so no row keeps a format its type does not allow, until the next load.
    note: Option<String>,
}

fn json_of(v: &toml::Value) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// The table at `path`, or `None`. With `make` it is created, in the place of a value that stands there: no setting has one
/// where others have a table.
// shortcut: Note PV - what can't be used beside it in such a value, or in a table an edit empties, goes with the edit; upgrade
// to the gate of `project.rs` if a preset author loses text that way.
fn table_at<'a>(t: &'a mut toml::Table, path: &[&str], make: bool) -> Option<&'a mut toml::Table> {
    let Some((first, rest)) = path.split_first() else {
        return Some(t);
    };
    if make && !t.get(*first).is_some_and(toml::Value::is_table) {
        t.insert((*first).into(), toml::Value::Table(toml::Table::new()));
    }
    table_at(t.get_mut(*first)?.as_table_mut()?, rest, make)
}

/// Remove `path` and the tables it leaves empty.
fn remove_at(t: &mut toml::Table, path: &[&str]) {
    match path {
        [] => {}
        [k] => {
            t.remove(*k);
        }
        [k, rest @ ..] => {
            if let Some(sub) = t.get_mut(*k).and_then(toml::Value::as_table_mut) {
                remove_at(sub, rest);
                if sub.is_empty() {
                    t.remove(*k);
                }
            }
        }
    }
}

/// [`Draft::places`] of the table `t` as it is loaded or begun.
fn rule_places(t: &toml::Table) -> Vec<Option<usize>> {
    let rules = t.get("rules").and_then(toml::Value::as_array);
    (0..rules.map_or(0, Vec::len)).map(Some).collect()
}

fn get_at<'a>(t: &'a toml::Table, path: &[&str]) -> Option<&'a toml::Value> {
    let (last, parents) = path.split_last()?;
    let mut cur = t;
    for p in parents {
        cur = cur.get(*p)?.as_table()?;
    }
    cur.get(*last)
}

/// Why the file `r` isn't loaded, with the choices the refused bases below it wait for, each with its file: "unknown preset"
/// alone doesn't say what to do.
fn why_refused(registry: &PresetRegistry, r: &RefusedPreset) -> String {
    let file = r.file.display().to_string();
    let id = (r.id.as_deref()).filter(|id| {
        // Another file can declare the same id, or a loaded preset have it.
        (registry.refused_as(id)).is_some_and(|other| other.file == r.file)
    });
    let e = id.map(|id| registry.name_refused(PresetError::Unknown(id.into())));
    let Some(PresetError::NeedsChoice(asks)) = e else {
        return r.reason.clone();
    };
    let below = asks.iter().filter(|(f, _)| *f != file);
    let mut why: Vec<String> = below.map(|(f, ask)| format!("{f}{ask}")).collect();
    if why.len() < asks.len() || why.is_empty() {
        why.insert(0, r.reason.clone());
    }
    why.join("\n")
}

impl PresetsModel {
    pub fn new(dir: Option<PathBuf>, fallback: Target) -> PresetsModel {
        let mut m = PresetsModel {
            dir,
            registry: PresetRegistry::default(),
            skipped: vec![],
            fallback,
            rows_fallback: fallback,
            draft: None,
            rows: vec![],
            hand_rule_count: 0,
            categories: vec![],
            status: Ok(()),
            target: fallback,
            error: None,
            changed_on_disk: false,
            unusable: vec![],
            unusable_text: vec![],
            suffixes: (None, vec![]),
            installed: vec![],
            missing: None,
            mode: None,
            note: None,
        };
        m.rescan();
        m
    }

    /// Load the built-ins and the presets folder again, as a plan does (AM8).
    pub fn rescan(&mut self) {
        self.registry = PresetRegistry::builtin().expect("the embedded presets load");
        self.skipped = self
            .dir
            .as_deref()
            .map(|d| {
                // Without a file given by itself there is no error.
                let _ = self.registry.add_user(Some(d), &[]);
                let refused = self.registry.refused().iter();
                refused
                    .map(|r| (r.file.display().to_string(), why_refused(&self.registry, r)))
                    .collect()
            })
            .unwrap_or_default();
        self.refresh();
    }

    /// [`Self::rescan`] behind a plan.
    pub(super) fn follow_folder(&mut self) {
        self.quietly(Self::rescan);
    }

    /// Makes the rows again when `fallback` is another one than they were made with, as after a change of the Mode.
    pub(crate) fn follow_mode(&mut self) {
        if self.fallback != self.rows_fallback {
            self.quietly(Self::refresh);
        }
    }

    /// `f` with no action of the user behind it: what the creator says or asks about the draft stays.
    fn quietly(&mut self, f: fn(&mut Self)) {
        let said = (self.error.take(), self.changed_on_disk);
        f(self);
        (self.error, self.changed_on_disk) = said;
    }

    pub fn registry(&self) -> &PresetRegistry {
        &self.registry
    }

    /// Every selectable preset `(id, built-in)`, built-ins first.
    pub fn list(&self) -> Vec<(String, bool)> {
        let mut v: Vec<(String, bool)> = self
            .registry
            .selectable()
            .into_iter()
            .map(|p| (p.id.clone(), self.registry.is_builtin(&p.id)))
            .collect();
        v.sort_by_key(|(id, b)| (!b, id.clone()));
        v
    }

    pub fn select(&mut self, id: &str) {
        // The table, source and stamp must all be from now, or a save writes back a table older than the stamp.
        self.rescan();
        let Some(t) = self.registry.table(id).cloned() else {
            return;
        };
        select_hook();
        let builtin = self.registry.is_builtin(id);
        let file = (!builtin).then(|| self.registry.source(id)).flatten();
        let stamp = file.and_then(|p| engine::policy::SourceStamp::of(p.as_ref()));
        // FS-C96: one read gives the text Save edits, the table it edits and the hash its claim is bound to, so Save
        // never approves bytes newer than the table it holds. The table goes through the loader the scan used; a file
        // that no longer loads as this preset keeps the scan's table and gets no claim, so Save asks.
        let read = file.and_then(|p| std::fs::read(p).ok());
        let sha256 = read.as_deref().map(engine::publish::sha256_hex);
        let source = read.and_then(|b| String::from_utf8(b).ok());
        let loaded = source.as_deref().and_then(|text| table_of(text, id));
        let sha256 = sha256.filter(|_| loaded.is_some());
        let mut t = loaded.unwrap_or(t);
        // Note RC7: the rows and the edits go by the names. `output` leaves a list alone that no edit changed.
        name_lists(&mut t);
        self.draft = Some(Draft {
            saved: t.clone(),
            places: rule_places(&t),
            table: t,
            orig: (!builtin).then(|| id.to_string()),
            read_only: builtin,
            stamp,
            source,
            sha256,
            file: file.map(PathBuf::from),
            opened: vec![],
        });
        self.note_unusable();
        self.refresh();
        // Note JG4: a user preset never keeps a format its type does not allow; the draft is then unsaved.
        self.note = super::format_rule::fix_preset(self);
    }

    fn unique_id(&self, stem: &str) -> String {
        (1..)
            .map(|n| {
                if n == 1 {
                    format!("{stem}-copy")
                } else {
                    format!("{stem}-copy{n}")
                }
            })
            .find(|id| self.registry.get(id).is_none())
            .expect("a free id")
    }

    /// An editable copy of the shown preset under a new id, without its suffix aliases (AM7: the copy and the
    /// original could not both load with them).
    pub fn duplicate(&mut self) {
        if self.missing_type() {
            return;
        }
        let Some(d) = &self.draft else { return };
        let (mut t, opened, mut places) = (d.table.clone(), d.opened.clone(), d.places.clone());
        let id = self.unique_id(t.get("id").and_then(|v| v.as_str()).unwrap_or("preset"));
        t.insert("id".into(), id.into());
        // The aliases go, and so do their branch and remap rules (a rule for an alias the copy lacks would be an
        // orphan).
        let aliases: Vec<String> = t
            .remove("suffix_aliases")
            .and_then(|v| v.as_table().map(|a| a.keys().cloned().collect()))
            .unwrap_or_default();
        drop_rules(&mut t, &mut places, &self.alias_rules(&aliases));
        self.begin_new_draft(t, opened);
    }

    /// A new preset on the target's quality preset.
    pub fn new_preset(&mut self, target: Target) {
        let mut t = toml::Table::new();
        t.insert("schema_version".into(), 1.into());
        t.insert("id".into(), "".into());
        t.insert("version".into(), "1.0.0".into());
        t.insert(
            "base".into(),
            engine::presets::default_preset_for(target).into(),
        );
        t.insert("target".into(), json_target(target).into());
        self.begin_new_draft(t, vec![]);
    }

    /// A draft of `table` that is a preset of its own: no file, no stamp and no hash to claim.
    fn begin_new_draft(&mut self, table: toml::Table, opened: Vec<Skipped>) {
        self.draft = Some(Draft {
            saved: table.clone(),
            places: rule_places(&table),
            table,
            orig: None,
            read_only: false,
            source: None,
            stamp: None,
            sha256: None,
            file: None,
            opened,
        });
        self.refresh();
        self.note = super::format_rule::fix_preset(self);
    }

    fn str_field(&self, key: &str) -> String {
        self.draft
            .as_ref()
            .and_then(|d| d.table.get(key))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    }

    pub fn id(&self) -> String {
        self.str_field("id")
    }

    pub fn base(&self) -> String {
        self.str_field("base")
    }

    /// The preset's own `target`, if it names one.
    pub fn own_target(&self) -> Option<Target> {
        serde_json::from_value(Value::String(self.str_field("target"))).ok()
    }

    fn edit(&mut self, f: impl FnOnce(&mut toml::Table)) {
        self.edit_rules(|t, _| f(t));
    }

    /// [`Self::edit`] for an edit that adds or removes rules, which `f` does in [`Draft::places`] too.
    fn edit_rules(&mut self, f: impl FnOnce(&mut toml::Table, &mut Vec<Option<usize>>)) {
        if let Some(d) = self.draft.as_mut().filter(|d| !d.read_only) {
            f(&mut d.table, &mut d.places);
            self.refresh();
        }
    }

    pub fn set_id(&mut self, id: &str) {
        let id = id.to_string();
        self.edit(|t| {
            t.insert("id".into(), id.into());
        });
    }

    pub fn set_base(&mut self, base: &str) {
        let b = base.to_string();
        self.edit(|t| {
            t.insert("base".into(), b.into());
        });
    }

    /// `None` removes `target` (the base's then applies).
    pub fn set_target(&mut self, target: Option<Target>) {
        self.edit(|t| match target {
            Some(x) => {
                t.insert("target".into(), json_target(x).into());
            }
            None => {
                t.remove("target");
            }
        });
    }

    /// The draft's own value of `field` (a dotted profile path) for `st`, when it sets one.
    pub fn field(&self, st: Subtype, field: &str) -> Option<Value> {
        self.scoped_field(st, None, field)
    }

    /// The branch `suffix` of `st`'s own value of `field` (Note AP).
    pub fn branch_field(&self, st: Subtype, suffix: &str, field: &str) -> Option<Value> {
        self.scoped_field(st, Some(suffix), field)
    }

    /// One row for each category (Note RC6).
    pub fn categories(&self) -> &[CategoryRow] {
        &self.categories
    }

    /// The draft's own value of `field` for the category `c`, when it sets one that can be used.
    pub fn category_field(&self, c: PresetCategory, field: &str) -> Option<Value> {
        let mut at = vec!["categories", c.id()];
        at.extend(field.split('.'));
        let own = get_at(&self.draft.as_ref()?.table, &at)?;
        (!self.is_unusable(&at)).then(|| json_of(own))
    }

    pub fn set_category_field(&mut self, c: PresetCategory, field: &str, value: Value) {
        self.edit_table(["categories", c.id()], |t| put_field(t, field, &value));
    }

    /// ↺: drop the draft's own `field` for the category `c`.
    pub fn clear_category_field(&mut self, c: PresetCategory, field: &str) {
        self.edit_table(["categories", c.id()], |t| drop_field(t, field));
    }

    /// Note PV: the settings of the draft that no row reads, since they can't be used. Save keeps their text.
    pub fn left_out(&self) -> &[Skipped] {
        &self.unusable
    }

    /// The sentence for each of [`Self::left_out`].
    pub fn left_out_text(&self) -> &[String] {
        &self.unusable_text
    }

    fn scoped_field(&self, st: Subtype, branch: Option<&str>, field: &str) -> Option<Value> {
        let path: Vec<&str> = field.split('.').collect();
        let t = &self.draft.as_ref()?.table;
        let rule = match branch {
            Some(s) => Some(self.rule_of(st, s, &[field])?),
            None => None,
        };
        let scope = match rule {
            None => t.get("subtypes")?.get(st.id())?,
            Some(i) => t.get("rules")?.get(i)?.get("overrides")?,
        };
        let own = get_at(scope.as_table()?, &path)?;
        if self.unusable.is_empty() {
            return Some(json_of(own));
        }
        let rule = rule.map(|i| i.to_string());
        let mut at = match &rule {
            None => vec!["subtypes", st.id()],
            Some(i) => vec!["rules", i, "overrides"],
        };
        at.extend(path);
        (!self.is_unusable(&at)).then(|| json_of(own))
    }

    /// Note PV: whether something at, above or below `path` in the draft can't be used.
    pub(super) fn is_unusable(&self, path: &[&str]) -> bool {
        self.unusable
            .iter()
            .any(|s| s.path.iter().zip(path).all(|(a, b)| a == b))
    }

    /// Lists what can't be used in the draft just opened, when it doesn't load with it.
    fn note_unusable(&mut self) {
        let Some(d) = &self.draft else { return };
        let strict = toml::to_string(&d.table).map_err(|e| e.to_string());
        let opened = match strict.and_then(|text| self.loads(&text)) {
            Err(_) if !d.read_only => clean_preset(&mut d.table.clone(), "", |t| {
                toml::to_string(t).is_ok_and(|text| self.loads(&text).is_ok())
            }),
            _ => vec![],
        };
        if let Some(d) = &mut self.draft {
            d.opened = opened;
        }
    }

    /// Takes out of `table`, the draft's, what a plan leaves out of it. A draft that opened without its retired mipmaps
    /// alone loses nothing else (`config_clean::clean_preset`).
    fn leave_out(&self, table: &mut toml::Table) -> Vec<Skipped> {
        let mut least = table.clone();
        let retired = clean_retired(&mut least, "");
        let opened = self.draft.as_ref().map(|d| &d.opened);
        if !retired.is_empty() && opened == Some(&retired) {
            *table = least;
            return retired;
        }
        clean(table, Origin::Preset, "")
    }

    /// Set `field` for `st`. A format pick takes its tag (`value` is `[format, tag]`).
    pub fn set_field(&mut self, st: Subtype, field: &str, value: Value) {
        // Note JG2: a pair the sub-type does not allow is never written.
        if !super::format_rule::preset_write_ok(self, st, None, field, &value) {
            return;
        }
        self.edit_table(["subtypes", st.id()], |sub| put_field(sub, field, &value));
    }

    /// The rule of the draft behind the branch's rule `at` that sets its `key`, the format or the DDS tag.
    fn rule_behind(
        &self,
        st: Subtype,
        suffix: &str,
        key: &str,
        at: Option<usize>,
    ) -> Option<usize> {
        let mut branches = self.row(st)?.branches.iter();
        let b = branches.find(|b| b.suffix == suffix)?;
        let n = match key {
            "format" => b.format_rule,
            _ => b.tag_rule,
        }?;
        let i = (0..self.draft_rules().len())
            .filter(|i| !self.is_left_out(*i))
            .nth(n)?;
        (at? < i).then_some(i)
    }

    /// Set `field` in `st`'s branch `suffix`, creating its rule (Note AP). A DDS tag goes to the rule that decides it.
    pub fn set_branch_field(&mut self, st: Subtype, suffix: &str, field: &str, value: Value) {
        if !super::format_rule::preset_write_ok(self, st, Some(suffix), field, &value) {
            return;
        }
        // A format and its tag go into one entry (Note SE1): NC9 takes them for a pair only in one rule.
        let pair = (field == "format").then(|| keys_of(field));
        let writes: Vec<_> = writes_of(field, &value)
            .into_iter()
            .map(|(key, v)| {
                let keys = pair.as_deref().unwrap_or(std::slice::from_ref(&key));
                (self.rule_of(st, suffix, keys), key, v)
            })
            .collect();
        // A later rule that gives the branch another format or tag would override the one written here, so nothing is
        // written.
        let overridden = writes.iter().any(|(at, key, v)| {
            if !matches!(*key, "format" | "color.tag") {
                return false;
            }
            let Some(i) = self.rule_behind(st, suffix, key, *at) else {
                return false;
            };
            let o = self.draft_rules()[i].get("overrides");
            let path: Vec<&str> = key.split('.').collect();
            let there = o.and_then(|o| get_at(o.as_table()?, &path));
            there.and_then(toml::Value::as_str) != v.as_str()
        });
        if overridden {
            let what = if field == "format" {
                "Format"
            } else {
                "DDS tag"
            };
            self.error = Some(format!("{what} not changed: a later rule of the preset sets it for _{suffix} files. Change it there, in the preset's file."));
            return;
        }
        let at = writes.iter().map(|w| w.0).collect();
        self.edit_branch(st, suffix, at, |rule, sub| {
            for (_, key, v) in writes.iter().filter(|w| w.0 == rule) {
                put_at(sub, key, v);
            }
        });
    }
    /// ↺: drop the draft's own `field` for `st` (a format drops its tag too), so the base shows through.
    pub fn clear_field(&mut self, st: Subtype, field: &str) {
        self.edit_table(["subtypes", st.id()], |sub| drop_field(sub, field));
    }

    /// ↺ in a branch: `field` goes from every entry of the branch that holds it, so none stays in force (Note SE1); an
    /// emptied entry goes (Note AP).
    pub fn clear_branch_field(&mut self, st: Subtype, suffix: &str, field: &str) {
        let rules = self.draft_rules();
        let holds = |i: &usize| {
            let o = rules[*i].get("overrides").and_then(toml::Value::as_table);
            o.is_some_and(|o| {
                keys_of(field)
                    .iter()
                    .any(|k| get_at(o, &k.split('.').collect::<Vec<_>>()).is_some())
            })
        };
        let at = self.branch_rules(rules, st, suffix).into_iter();
        let at = at.filter(holds).map(Some).collect();
        self.edit_branch(st, suffix, at, |_, sub| drop_field(sub, field));
    }

    /// Run `f` on the draft's table at `path` (created as needed), then drop what it left empty.
    fn edit_table(&mut self, path: [&str; 2], f: impl FnOnce(&mut toml::Table)) {
        self.edit(|t| {
            if let Some(sub) = table_at(t, &path, true) {
                f(sub);
                if sub.is_empty() {
                    remove_at(t, &path);
                }
            }
        });
    }

    /// Run `f` on the entries `at` of the branch `sfx`, `None` a new one; an entry that `f` leaves empty goes. A preset's
    /// matching rules layer in file order (AP10), so a new built-in suffix branch goes after the other rules and before
    /// the alias branches, and a new alias branch goes last: it adds to its canonical suffix's branch (AP2).
    fn edit_branch(
        &mut self,
        st: Subtype,
        sfx: &str,
        mut at: Vec<Option<usize>>,
        mut f: impl FnMut(Option<usize>, &mut toml::Table),
    ) {
        // From the last, so a removal leaves the places before it.
        at.sort_unstable_by(|a, b| b.cmp(a));
        at.dedup();
        let alias = self.aliases().iter().any(|(a, _)| a == sfx);
        let rules = self.draft_rules();
        let insert = if alias {
            rules.len()
        } else {
            // After the last hand-written rule, then before the first alias branch that follows it.
            let start = rules
                .iter()
                .rposition(|r| self.branch_key(r).is_none())
                .map_or(0, |i| i + 1);
            rules[start..]
                .iter()
                .position(|r| self.branch_key(r).is_some_and(|(_, _, a)| a))
                .map_or(rules.len(), |i| start + i)
        };
        let rule = branch_rule(st.id(), sfx, alias);
        self.edit_rules(move |t, places| {
            let rules = t
                .entry("rules")
                .or_insert_with(|| toml::Value::Array(vec![]));
            if !rules.is_array() {
                *rules = toml::Value::Array(vec![]);
            }
            let a = rules.as_array_mut().expect("an array");
            for target in at {
                let i = target.unwrap_or_else(|| {
                    a.insert(insert, rule.clone());
                    places.insert(insert, None);
                    insert
                });
                if let Some(o) = a[i]
                    .get_mut("overrides")
                    .and_then(toml::Value::as_table_mut)
                {
                    f(target, o);
                }
                if a[i]
                    .get("overrides")
                    .and_then(toml::Value::as_table)
                    .is_none_or(toml::Table::is_empty)
                {
                    a.remove(i);
                    places.remove(i);
                }
            }
            if a.is_empty() {
                t.remove("rules");
            }
        });
    }

    fn draft_rules(&self) -> &[toml::Value] {
        self.draft
            .as_ref()
            .and_then(|d| d.table.get("rules"))
            .and_then(|v| v.as_array())
            .map_or(&[], Vec::as_slice)
    }

    /// The suffixes that can name `st` under the draft's target (`suffixes_of`, cached).
    pub fn suffixes(&self, st: Subtype) -> Vec<&'static str> {
        let i = st.info().builtin_index();
        i.and_then(|i| self.suffixes.1.get(i))
            .cloned()
            .unwrap_or_default()
    }

    /// `(sub-type, suffix, alias)` when `rule` is a branch the editor owns and shows (AP3): exactly `match` and
    /// `overrides`, `match` being one sub-type plus a suffix that names it or an alias glob (`*_<alias>.*`) of one of
    /// its aliases.
    fn branch_key(&self, rule: &toml::Value) -> Option<(Subtype, String, bool)> {
        let r = rule.as_table()?;
        let m = r.get("match")?.as_table()?;
        r.get("overrides")?.as_table()?;
        let sts = m.get("subtypes")?.as_array()?;
        (r.len() == 2 && m.len() == 2 && sts.len() == 1).then_some(())?;
        let st: Subtype =
            serde_json::from_value(Value::String(sts[0].as_str()?.to_string())).ok()?;
        if let Some(s) = m.get("suffix") {
            let s = s.as_str()?;
            // Without regard to case, as the engine compares it.
            let mut own = self.suffixes(st).into_iter();
            return own
                .find(|x| x.eq_ignore_ascii_case(s))
                .map(|x| (st, x.to_string(), false));
        }
        // Lower-cased as `policy::compile_glob` does; an alias is lower case.
        let g = m.get("glob")?.as_str()?.to_lowercase();
        self.aliases_for(st)
            .into_iter()
            .find(|(a, _)| remap_glob(a) == g)
            .map(|(a, _)| (st, a, true))
    }

    /// The entries of the branch `suffix` of `st` among the draft's `rules`, in file order, in which they layer (AP10).
    /// Those left out as a whole (Note PV) don't count, unless no other is there.
    fn branch_rules(&self, rules: &[toml::Value], st: Subtype, suffix: &str) -> Vec<usize> {
        let own = rules.iter().enumerate().filter(|(_, r)| {
            self.branch_key(r)
                .is_some_and(|(s, x, _)| s == st && x == suffix)
        });
        let all: Vec<usize> = own.map(|(i, _)| i).collect();
        let used: Vec<usize> = all
            .iter()
            .copied()
            .filter(|i| !self.is_left_out(*i))
            .collect();
        if used.is_empty() {
            all
        } else {
            used
        }
    }

    /// The entry that the settings `keys` of a branch live in, for a pick and a read (Note SE1): the last that holds
    /// one of them and can be used, else the first. `None` where the branch has no entry.
    fn rule_of(&self, st: Subtype, suffix: &str, keys: &[&str]) -> Option<usize> {
        let rules = self.draft_rules();
        let own = self.branch_rules(rules, st, suffix);
        let holds = |i: &&usize| {
            let o = rules[**i].get("overrides").and_then(toml::Value::as_table);
            keys.iter().any(|key| {
                let path: Vec<&str> = key.split('.').collect();
                let unusable = || {
                    let n = i.to_string();
                    let mut at = vec!["rules", n.as_str(), "overrides"];
                    at.extend(&path);
                    self.is_unusable(&at)
                };
                o.and_then(|o| get_at(o, &path)).is_some()
                    && (self.unusable.is_empty() || !unusable())
            })
        };
        own.iter().rev().find(holds).or(own.first()).copied()
    }
    /// Whether the whole rule `i` of the draft can't be used.
    fn is_left_out(&self, i: usize) -> bool {
        let i = i.to_string();
        self.unusable
            .iter()
            .any(|s| s.path.len() == 2 && s.path[0] == "rules" && s.path[1] == i)
    }

    fn other_rules(&self) -> impl Iterator<Item = &toml::Value> {
        self.draft_rules()
            .iter()
            .filter(|r| self.branch_key(r).is_none())
    }

    /// The draft's rules that are not branches, as TOML: kept as they are and shown read-only (AP4).
    pub fn hand_rules(&self) -> Vec<String> {
        self.other_rules()
            .map(|r| {
                r.as_table()
                    .and_then(|t| toml::to_string(t).ok())
                    .unwrap_or_else(|| r.to_string())
            })
            .collect()
    }

    /// Reset preset (AM9, AP5, RC6): drop `[categories]`, `[subtypes]` and every branch rule; names, aliases and
    /// other rules stay, and so does a rule that can't be used (Note PV).
    pub fn reset_all(&mut self) {
        let rules = self.draft_rules().iter().enumerate();
        let (kept, keep): (Vec<usize>, Vec<toml::Value>) = rules
            .filter(|(i, r)| self.branch_key(r).is_none() || self.is_left_out(*i))
            .map(|(i, r)| (i, r.clone()))
            .unzip();
        self.edit_rules(|t, places| {
            *places = kept.iter().map(|i| places[*i]).collect();
            t.remove("categories");
            t.remove("subtypes");
            if keep.is_empty() {
                t.remove("rules");
            } else {
                t.insert("rules".into(), toml::Value::Array(keep));
            }
        });
    }

    pub fn revert(&mut self) {
        if let Some(d) = self.draft.as_mut() {
            d.table = d.saved.clone();
            d.places = rule_places(&d.saved);
        }
        self.refresh();
        // Note JG4: the saved table may hold a format its type does not allow; it is fixed again.
        self.note = super::format_rule::fix_preset(self);
    }

    /// Note JG4: what the last load changed so no format the type does not allow is kept (Info lines), if anything.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Whether Revert has something to take back.
    pub fn edited(&self) -> bool {
        (self.draft.as_ref()).is_some_and(|d| !same_table(&d.table, &d.saved))
    }

    /// Whether leaving the draft loses something: a new preset or a duplicate is unsaved until its first Save, edited or not.
    pub fn dirty(&self) -> bool {
        let unsaved = |d: &Draft| d.orig.is_none() && !d.read_only;
        self.edited() || self.draft.as_ref().is_some_and(unsaved)
    }

    /// What a close would lose: the content of a `dirty` draft.
    pub(super) fn unsaved_content(&self) -> Option<DraftContent> {
        let d = self.draft.as_ref().filter(|_| self.dirty())?;
        Some((d.orig.clone(), d.table.clone()))
    }

    /// The draft's aliases `(alias, canonical)` whose canonical suffix can name `st`.
    pub fn aliases_for(&self, st: Subtype) -> Vec<(String, String)> {
        let own = self.suffixes(st);
        self.aliases()
            .into_iter()
            .filter(|(_, c)| own.contains(&c.as_str()))
            .collect()
    }

    /// Without those that can't be used, whose names are free.
    fn aliases(&self) -> Vec<(String, String)> {
        self.draft
            .as_ref()
            .and_then(|d| d.table.get("suffix_aliases"))
            .and_then(|v| v.as_table())
            .map(|t| {
                t.iter()
                    .filter(|(k, _)| !self.is_unusable(&["suffix_aliases", k]))
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The engine's verdict on `alias = "canonical"` beside every loaded preset (spec §3.7 `check_aliases`): a
    /// probe preset holding only the alias is loaded into a copy of the registry without the edited preset.
    pub fn check_alias(&self, alias: &str, canonical: &str) -> Result<(), String> {
        if self.aliases().iter().any(|(a, _)| a == alias) {
            return Err(format!("'{alias}' is already an alias of this preset"));
        }
        let mut r = self.registry.clone();
        if let Some(o) = self.draft.as_ref().and_then(|d| d.orig.as_deref()) {
            r.remove(o);
        }
        let mut probe = toml::Table::new();
        probe.insert("schema_version".into(), 1.into());
        probe.insert("id".into(), "this preset".into());
        probe.insert("version".into(), "1.0.0".into());
        let mut a = toml::Table::new();
        a.insert(alias.into(), canonical.into());
        probe.insert("suffix_aliases".into(), toml::Value::Table(a));
        r.add_toml(&toml::to_string(&probe).unwrap_or_default())
            .map(|_| ())
            .map_err(|e| {
                let m = e.to_string();
                m.strip_prefix("CFG-INVALID: preset 'this preset': ")
                    .unwrap_or(&m)
                    .to_string()
            })
    }

    pub fn add_alias(&mut self, alias: &str, canonical: &str) -> Result<(), String> {
        self.check_alias(alias, canonical)?;
        let (a, c) = (alias.to_string(), canonical.to_string());
        self.edit(|t| {
            if let Some(s) = table_at(t, &["suffix_aliases"], true) {
                s.insert(a, c.into());
            }
        });
        Ok(())
    }

    /// Remove an alias and its branch rules (and an AM10 remap rule).
    pub fn remove_alias(&mut self, alias: &str) {
        let gone = self.alias_rules(&[alias.to_string()]);
        self.edit_rules(|t, places| {
            remove_at(t, &["suffix_aliases", alias]);
            drop_rules(t, places, &gone);
        });
    }

    /// The rules that go with `aliases` (Note SE3): their branches, as [`Self::branch_key`] has them, and their remaps in
    /// AM10's exact shape. Any other rule is read-only, to Remove and Duplicate too.
    fn alias_rules(&self, aliases: &[String]) -> Vec<usize> {
        let goes = |r: &toml::Value, a: &String| {
            let branch = self.branch_key(r);
            branch.is_some_and(|(_, s, alias)| alias && s == *a) || is_remap(r, a)
        };
        let rules = self.draft_rules().iter().enumerate();
        let gone = rules.filter(|(_, r)| aliases.iter().any(|a| goes(r, a)));
        gone.map(|(i, _)| i).collect()
    }

    /// What Save writes, without the line end and byte order mark of the preset's file (Note SE2).
    pub fn toml_text(&self) -> String {
        self.draft
            .as_ref()
            .map(|d| output(d).unwrap_or_else(|e| e))
            .unwrap_or_default()
    }

    /// `Ok` when the draft loads through the engine; else the first problem.
    pub fn status(&self) -> &Result<(), String> {
        &self.status
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn row(&self, st: Subtype) -> Option<&Row> {
        self.rows.iter().find(|r| r.subtype == st)
    }

    /// The draft through the engine loader: its id rule (AM6), then [`Self::loads`], without what could not be used when it
    /// was opened (Note PV).
    fn validate(&self) -> Result<String, String> {
        self.require_types()?;
        let d = self.draft.as_ref().ok_or("no preset")?;
        check_id(&self.id())?;
        let text = output(d)?;
        // A built-in is already in the registry and never saved: adding it again would clash with itself (Note FB6).
        if d.read_only {
            return Ok(text);
        }
        let Err(e) = self.loads(&text) else {
            return Ok(text);
        };
        if d.opened.is_empty() {
            return Err(e);
        }
        let mut table = d.table.clone();
        let now = self.leave_out(&mut table);
        if let Some(new) = now
            .iter()
            .find(|n| !d.opened.iter().any(|o| same_fault(o, n)))
        {
            return Err(format!("{}: {}", new.written, new.reason));
        }
        self.loads(&toml::to_string(&table).map_err(|e| e.to_string())?)?;
        Ok(text)
    }

    /// Whether the preset `text` loads, by `add_toml` and `check_preset`, in a copy of the registry without the preset the
    /// draft edits.
    fn loads(&self, text: &str) -> Result<(), String> {
        let mut r = self.registry.clone();
        if let Some(o) = self.draft.as_ref().and_then(|d| d.orig.as_deref()) {
            r.remove(o);
        }
        let id = r.add_toml(text).map_err(|e| e.to_string())?;
        r.check_preset_with_types(&id, &self.installed)
            .map_err(|e| e.to_string())?;
        // #46: every other user preset must still load (one may build on this preset's old id).
        for (other, _) in r.user_presets() {
            if other != id {
                r.check_preset_with_types(other, &self.installed)
                    .map_err(|e| format!("preset '{other}' would no longer load: {e}"))?;
            }
        }
        Ok(())
    }

    pub(super) fn project_mode(&mut self, key: super::ModeKey, installed: &[Subtype]) {
        if self.mode.as_ref() == Some(&key) {
            return;
        }
        if self.installed != installed {
            self.installed.clear();
            self.installed.extend_from_slice(installed);
            self.quietly(Self::refresh);
        }
        if self.mode.as_ref().is_some_and(|old| *old != key) && self.suffixes.0.is_some() {
            self.suffixes.1 = Subtype::ALL.map(|st| suffixes_of(st, self.target)).to_vec();
        }
        self.mode = Some(key);
    }

    fn refresh(&mut self) {
        self.missing = None;
        self.rows_fallback = self.fallback;
        self.error = None;
        self.changed_on_disk = false;
        let Some(d) = &self.draft else {
            self.rows.clear();
            self.hand_rule_count = 0;
            self.categories.clear();
            self.unusable.clear();
            self.unusable_text.clear();
            self.status = Ok(());
            return;
        };
        // Note PV: the rows read the draft as a plan does; one that opened with nothing left out, as it stands.
        let mut table = d.table.clone();
        self.unusable = if d.opened.is_empty() {
            vec![]
        } else {
            self.leave_out(&mut table)
        };
        let file = self.source_file();
        let file = (file.as_deref().map(std::path::Path::new))
            .and_then(std::path::Path::file_name)
            .map_or("this preset".into(), |n| n.to_string_lossy());
        self.unusable_text = self.unusable.iter().map(|s| s.text_in(&file)).collect();
        // A built-in is shown read-only and none that can be shown has mipmaps in `[defaults]`.
        let parsed = PresetFile::from_table(table.clone(), "preset").map_err(|e| e.to_string());
        let base = self.base();
        let chain = if base.is_empty() {
            Ok(vec![])
        } else {
            self.registry.chain(&base).map_err(|e| e.to_string())
        };
        self.target = self
            .own_target()
            .or_else(|| {
                chain
                    .as_ref()
                    .ok()
                    .and_then(|c| c.iter().rev().find_map(|p| p.target))
            })
            .unwrap_or(self.fallback);
        let target = self.target;
        if self.suffixes.0 != Some(target) {
            self.suffixes = (
                Some(target),
                Subtype::ALL.map(|st| suffixes_of(st, target)).to_vec(),
            );
        }
        self.hand_rule_count = self.other_rules().count();
        // Every rule a plan sees for this preset, in order: the chain's (base first), then the draft's (AP11).
        let rules: Vec<&engine::presets::Rule> = match (&parsed, &chain) {
            (Ok(p), Ok(c)) => c.iter().flat_map(|x| &x.rules).chain(&p.rules).collect(),
            _ => vec![],
        };
        let aliases = self.aliases();
        // Where the draft's rules start in `rules`: those of `table` parse one to one into `PresetFile::rules`.
        let draft_start = match &parsed {
            Ok(p) => rules.len().saturating_sub(p.rules.len()),
            Err(_) => 0,
        };
        // The branch rules' overrides and their index in `rules`, read once (L59): `scope` would clone the rules and
        // re-key each per branch.
        let branch_overrides: Vec<(Subtype, String, usize, &toml::Table)> = table
            .get("rules")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(i, r)| {
                let (st, suffix, _) = self.branch_key(r)?;
                Some((st, suffix, draft_start + i, r.get("overrides")?.as_table()?))
            })
            .collect();
        let all: Result<(&PresetFile, Vec<&PresetFile>), String> = match (&parsed, &chain) {
            (Ok(p), Ok(c)) => Ok((p, c.iter().copied().chain([p]).collect())),
            (Err(e), _) | (_, Err(e)) => Err(e.clone()),
        };
        if let Ok((_, chain)) = &all {
            self.missing = chain.iter().find_map(|p| {
                engine::type_file::check_references(&p.subtypes, &p.rules, |st, _| {
                    if self.installed.iter().any(|s| s.id() == st.id()) {
                        Ok(())
                    } else {
                        Err(format!(
                            "Missing type {}.toml. Install or repair it to edit this preset.",
                            st.id()
                        ))
                    }
                })
                .err()
            });
        }
        let rows: Vec<Row> = Subtype::ALL
            .into_iter()
            .chain(self.installed.iter().copied())
            .map(|st| {
                let mut weighting_doc = None;
                let mut base_doc = None;
                let mut own_below = BTreeMap::new();
                // Note SG: whether a table that is no built-in's names a format, below the draft's own and in all.
                let (mut chosen_below, mut chosen) = (false, false);
                let mut tables: Vec<PresetTable> = vec![];
                let doc = match &all {
                    Ok((p, all)) => {
                        tables.extend(PresetRegistry::tables_of(all, st));
                        // The draft's own `[subtypes.<st>]` is the last table.
                        let own = tables
                            .split_last()
                            .filter(|_| p.subtypes.contains_key(&st.text_key()));
                        let below = own.map_or(&tables[..], |(_, below)| below);
                        let chooses = |t: &PresetTable| {
                            t.patch.get("format").is_some()
                                && (t.provenance().preset_id())
                                    .is_some_and(|id| !self.registry.is_builtin(id))
                        };
                        chosen_below = below.iter().any(chooses);
                        chosen = tables.iter().any(chooses);
                        let mut doc = Value::Object(Map::new());
                        for t in below {
                            merge_json(&mut doc, &t.settings(st));
                        }
                        own_below = own_fields(p, st, below);
                        base_doc = Some(doc.clone());
                        if let Some((own, _)) = own {
                            // Note NF4: layered without its two weighting keys only when it sets one.
                            let encoder = own.patch.get("encoder").and_then(Value::as_object);
                            if encoder.is_some_and(|e| sets_weighting(|k| e.contains_key(k))) {
                                let mut patch = own.patch.clone();
                                strip_weighting(&mut patch);
                                let mut without = doc.clone();
                                merge_json(&mut without, &patch);
                                weighting_doc = Some(without);
                            }
                            merge_json(&mut doc, own.patch);
                        }
                        Ok(doc)
                    }
                    Err(e) => Err(e.clone()),
                };
                let finish =
                    |doc: Value| finish_profile(doc, target, st).map_err(|e| e.to_string());
                let own_suffixes = self.suffixes(st);
                let branches = own_suffixes
                    .iter()
                    .map(|s| (s.to_string(), s.to_string(), false))
                    .chain(
                        aliases
                            .iter()
                            .filter(|(_, c)| own_suffixes.contains(&c.as_str()))
                            .map(|(a, c)| (a.clone(), c.clone(), true)),
                    )
                    .map(|(suffix, canon, alias)| {
                        // All entries of the branch, and what they give together (Note SE1).
                        let mut own_rules = vec![];
                        let mut own = toml::Table::new();
                        for (s, x, i, t) in &branch_overrides {
                            if *s == st && *x == suffix {
                                own_rules.push(*i);
                                layer(&mut own, t);
                            }
                        }
                        let facts = BranchFacts {
                            st,
                            canon: &canon,
                            alias: alias.then_some(suffix.as_str()),
                        };
                        // `without`: the rules at those indexes in `rules` don't apply; `strip`: those there apply without
                        // their two weighting keys (Note NF4).
                        let layered = |without: &[usize], strip: &[usize]| {
                            doc.clone().map(|mut d| {
                                let mut by_alpha = false;
                                let patches = rules.iter().enumerate().filter_map(|(i, r)| {
                                    use std::borrow::Cow;
                                    match facts.applies(r) {
                                        Some(true) if strip.contains(&i) => {
                                            let mut o = r.overrides.clone();
                                            strip_weighting(&mut o);
                                            Some((i, Cow::Owned(o)))
                                        }
                                        Some(true) if !without.contains(&i) => {
                                            Some((i, Cow::Borrowed(&r.overrides)))
                                        }
                                        None => {
                                            by_alpha = true;
                                            None
                                        }
                                        _ => None,
                                    }
                                });
                                let tag = engine::policy::merge_preset_rules(&mut d, patches);
                                (d, by_alpha, tag)
                            })
                        };
                        let with_own = layered(&[], &[]);
                        let by_alpha = with_own.as_ref().is_ok_and(|(_, a, _)| *a);
                        let compares_colour = by_alpha
                            && rules.iter().any(|r| {
                                r.matcher.bc6h_closer.is_some() && facts.applies(r).is_none()
                            });
                        let tag_rule = with_own
                            .as_ref()
                            .ok()
                            .and_then(|(_, _, tag)| (*tag)?.checked_sub(draft_start));
                        // Only a branch rule that sets one of the two keys needs its own profile without them.
                        let weighting_inherited = own
                            .get("encoder")
                            .and_then(toml::Value::as_table)
                            .filter(|e| sets_weighting(|k| e.contains_key(k)))
                            .and_then(|_| {
                                layered(&[], &own_rules).and_then(|(d, ..)| finish(d)).ok()
                            });
                        // A rule this profile does not already hold may change the outcome for some files.
                        let unless_rule = rules.iter().any(|r| {
                            facts.applies(r) != Some(true) && may_change_filter(r, st, Some(&canon))
                        });
                        let profile = with_own.and_then(|(d, ..)| finish(d));
                        let applied = rules.iter().filter(|r| facts.applies(r) == Some(true));
                        let patches =
                            (tables.iter().map(|t| t.patch)).chain(applied.map(|r| &r.overrides));
                        let filter_fallback = (profile.as_ref().ok())
                            .and_then(|p| FilterFallback::of(p, patches, unless_rule));
                        let inherited = layered(&own_rules, &[]).and_then(|(d, ..)| finish(d));
                        let ruled = |without: &[usize]| {
                            rules.iter().enumerate().any(|(i, r)| {
                                !without.contains(&i)
                                    && facts.applies(r) == Some(true)
                                    && r.overrides.get("format").is_some()
                            })
                        };
                        let bc5_default =
                            bc5_by_default(target, st, chosen || ruled(&[]), profile.as_ref());
                        let inherited_bc5_default = bc5_by_default(
                            target,
                            st,
                            chosen || ruled(&own_rules),
                            inherited.as_ref(),
                        );
                        let profile = profile.map(|p| shown_format(p, bc5_default));
                        let inherited = inherited.map(|p| shown_format(p, inherited_bc5_default));
                        let last = |key: &str| {
                            let at = rules.iter().rposition(|r| {
                                r.overrides.pointer(key).is_some() && facts.applies(r) == Some(true)
                            });
                            at.and_then(|i| i.checked_sub(draft_start))
                        };
                        Branch {
                            tag_rule,
                            format_rule: last("/format"),
                            overrides: count_fields(&own),
                            own_effort: OwnEffort::resolve(
                                Some(&own),
                                profile.as_ref().ok(),
                                inherited.as_ref().ok(),
                                |_| "inherits",
                            ),
                            profile,
                            inherited,
                            weighting_inherited,
                            by_alpha,
                            bc5_default,
                            compares_colour,
                            filter_fallback,
                            suffix,
                            alias,
                        }
                    })
                    .collect();
                let base = base_doc.and_then(|d| finish(d).ok());
                let profile = doc.and_then(finish);
                let weighting_inherited = weighting_doc.and_then(|d| finish(d).ok());
                // The row's profile applies no rule, so any rule that may reach this sub-type may change the outcome.
                let unless_rule = rules.iter().any(|r| may_change_filter(r, st, None));
                let patches = tables.iter().map(|t| t.patch);
                let filter_fallback = (profile.as_ref().ok())
                    .and_then(|p| FilterFallback::of(p, patches, unless_rule));
                let bc5_default = bc5_by_default(target, st, chosen, profile.as_ref());
                let base_bc5_default =
                    bc5_by_default(target, st, chosen_below, base.as_ref().ok_or(&()));
                // Before the BC5 is shown: the Alpha rows follow the format the layers give.
                let alpha =
                    (base.as_ref().or(profile.as_ref().ok())).is_some_and(|p| p.format.has_alpha());
                let profile = profile.map(|p| shown_format(p, bc5_default));
                let base = base.map(|p| shown_format(p, base_bc5_default));
                Row {
                    subtype: st,
                    alpha,
                    bc5_default,
                    own_effort: OwnEffort::resolve(
                        get_at(&table, &["subtypes", st.id()]).and_then(toml::Value::as_table),
                        profile.as_ref().ok(),
                        base.as_ref(),
                        |field| base_name(&own_below, field),
                    ),
                    profile,
                    base,
                    own_below,
                    filter_fallback,
                    weighting_inherited,
                    branches,
                }
            })
            .collect();
        let probe = rows.iter().find_map(|r| r.profile.as_ref().ok());
        let categories = PresetCategory::ALL
            .map(|c| {
                let settings = match (&all, probe) {
                    (Ok((p, all)), Some(probe)) => Ok(self.category_settings(c, p, all, probe)),
                    (Err(e), _) => Err(e.clone()),
                    (Ok(_), None) => Err("no type of this preset loads".to_string()),
                };
                let own = settings.iter().flatten().filter(|s| s.own).count();
                let title = category_title(c);
                CategoryRow {
                    category: c,
                    title: match own {
                        0 => title.to_string(),
                        n => format!("{title} (sets {n})"),
                    },
                    settings,
                }
            })
            .into();
        self.rows = rows;
        self.categories = categories;
        self.status = self.validate().map(|_| ());
    }

    /// `chain` ends in the draft `own`; `probe` is any profile.
    fn category_settings(
        &self,
        c: PresetCategory,
        own: &PresetFile,
        chain: &[&PresetFile],
        probe: &Profile,
    ) -> Vec<CategorySetting> {
        let any = Subtype::ALL
            .into_iter()
            .find(|st| PresetCategory::of(*st) == c);
        let with: Vec<&Value> = PresetRegistry::tables_of(chain, any.expect("a type of each"))
            .filter(|t| !matches!(t.place, TablePlace::Subtype(_)))
            .map(|t| t.patch)
            .collect();
        // The draft's own table is the last one.
        let below = &with[..with.len() - usize::from(own.categories.contains_key(&c))];
        category_fields(c)
            .iter()
            .map(|&(field, label)| CategorySetting {
                field,
                label,
                value: category_value(&with, field, probe),
                base: category_value(below, field, probe),
                own: self.category_field(c, field).is_some(),
                drawn: std::sync::OnceLock::new(),
            })
            .collect()
    }

    /// A user preset loaded from a file: Delete is offered.
    pub fn deletable(&self) -> bool {
        self.missing.is_none() && self.draft.as_ref().is_some_and(|d| d.orig.is_some())
    }

    /// Save (AM8): validate, write the preset's own file (a new preset: `<folder>/<id>.toml`, never over an existing
    /// file), then rescan the folder and show the saved preset.
    /// A user preset's file that changed on disk since it was picked is not written: `changed_on_disk` is set and
    /// the window asks (audit item 4).
    pub fn save(&mut self) -> Result<PathBuf, String> {
        self.save_with(false)
    }

    /// The answer Overwrite: save over a preset file that changed on disk.
    pub fn save_overwrite(&mut self) -> Result<PathBuf, String> {
        self.save_with(true)
    }

    /// The answer Reload: drop the draft and pick the preset again from its file.
    /// A file that was deleted or no longer loads keeps the draft (and the question), with a note.
    pub fn reload_from_disk(&mut self) {
        let Some(d) = &self.draft else { return };
        let (orig, file) = (d.orig.clone(), d.file.clone());
        self.rescan();
        let Some(id) = orig else { return };
        if self.registry.table(&id).is_some() {
            self.select(&id);
            return;
        }
        let name = file
            .as_deref()
            .map_or(id.clone(), |f| f.display().to_string());
        let why = if file.as_deref().is_some_and(std::path::Path::exists) {
            "no longer loads"
        } else {
            "was deleted"
        };
        self.error = Some(format!("{name} {why}: kept your edits"));
        self.changed_on_disk = true;
    }

    fn save_with(&mut self, force: bool) -> Result<PathBuf, String> {
        // Only a built-in is read-only; validate no longer refuses it, so the refusal is here (Note FB6).
        if self.draft.as_ref().is_some_and(|d| d.read_only) {
            return Err("A built-in preset is read-only: Duplicate it to save a copy".into());
        }
        let dir = self
            .dir
            .clone()
            .ok_or("No presets folder (APPDATA is not set)")?;
        let mut text = self.validate()?;
        if let Some(source) = self.draft.as_ref().and_then(|d| d.source.as_deref()) {
            text = written_like(source, &text);
        }
        let id = self.id();
        let orig = self.draft.as_ref().and_then(|d| d.orig.clone());
        let file = self.draft.as_ref().and_then(|d| d.file.clone());
        let exists = |path: &std::path::Path| {
            format!(
                "{} already exists (a preset that did not load?): choose another name",
                path.display()
            )
        };
        let existing = orig.as_ref().and(file);
        let path = match &existing {
            Some(path) => {
                let stamp = self.draft.as_ref().and_then(|d| d.stamp);
                if !force && engine::policy::SourceStamp::of(path) != stamp {
                    self.changed_on_disk = true;
                    return Err(format!(
                        "{} changed on disk since it was loaded",
                        path.display()
                    ));
                }
                path.clone()
            }
            None => {
                let p = dir.join(format!("{id}.toml"));
                if p.exists() {
                    return Err(exists(&p));
                }
                p
            }
        };
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if existing.is_some() {
            // Spec C12: bound to the bytes the preset was loaded from; Overwrite replaces whatever is there.
            let sha256 = self.draft.as_ref().and_then(|d| d.sha256.clone());
            let claim = Claim {
                approved_sha256: sha256.as_deref().filter(|_| !force),
                any: force,
                ..Claim::default()
            };
            // shortcut: FS-T1 R1 - a write to the preset after publish's re-check and before its move is replaced
            // (spec §3.7 R1); Windows has no replace-if-unchanged.
            match publish(&path, text.as_bytes(), &claim, None).map_err(|e| e.to_string())? {
                Outcome::Done { .. } => {}
                Outcome::NotWritten(nw) => {
                    // A changed file gets the Overwrite / Reload question; Overwrite would only be refused again
                    // for a link or an unreadable one.
                    self.changed_on_disk = !matches!(
                        nw.reason,
                        NotWrittenReason::Link | NotWrittenReason::Unreadable(_)
                    );
                    return Err(crate::project::refusal_text(
                        &nw,
                        "changed on disk since it was loaded",
                    ));
                }
            }
        } else {
            // Spec C12: a new preset never replaces a file that appeared at its name since the check above.
            match publish_new(&path, text.as_bytes()) {
                Ok(NewFile::Created(_)) => {}
                Ok(NewFile::Exists) => return Err(exists(&path)),
                Err(e) => return Err(named(&path, &e)),
            }
        }
        self.select(&id);
        Ok(path)
    }

    /// The file the shown user preset was loaded from (what Delete removes).
    pub fn source_file(&self) -> Option<String> {
        // Not the registry's: a rescan can find the same id in another file.
        let draft = self.draft.as_ref().filter(|d| d.orig.is_some())?;
        Some(draft.file.as_ref()?.display().to_string())
    }

    /// The presets folder, if there is one.
    pub fn dir(&self) -> Option<&std::path::Path> {
        self.dir.as_deref()
    }

    pub(crate) fn missing_type(&self) -> bool {
        self.missing.is_some()
    }

    fn require_types(&self) -> Result<(), String> {
        self.missing.clone().map_or(Ok(()), Err)
    }

    /// Bind the question to the file and hash seen on the click.
    pub fn delete_seen(&self) -> Result<(String, String), String> {
        self.require_types()?;
        let src = self
            .source_file()
            .ok_or("only a user preset can be deleted")?;
        let bytes = std::fs::read(&src).map_err(|e| format!("{src}: {e}"))?;
        Ok((src, engine::publish::sha256_hex(&bytes)))
    }

    /// Delete the file `src` while it is the shown user preset's own and still hashes to `seen_sha256`, both as when the
    /// question opened ([`Self::delete_seen`]), then rescan. Else it is kept (spec C12), and so is the draft; the error
    /// says where the file is when its name was taken meanwhile.
    pub fn delete(&mut self, src: &str, seen_sha256: &str) -> Result<(), String> {
        self.require_types()?;
        match self.source_file() {
            None => return Err("only a user preset can be deleted".into()),
            Some(shown) if shown != src => {
                return Err(format!("{src} is no longer the preset shown; not deleted"))
            }
            Some(_) => {}
        }
        let changed = format!("{src} changed on disk since you chose to delete it; not deleted");
        match remove_if(std::path::Path::new(src), seen_sha256).map_err(|e| e.to_string())? {
            Removed::Removed => {}
            Removed::Absent => return Err(format!("{src} was not found; nothing was deleted")),
            Removed::Different => return Err(changed),
            Removed::KeptAs(p) => return Err(format!("{changed}; it is now at {}", p.display())),
            Removed::Unreadable { kept_at, error } => {
                return Err(format!(
                    "{src} could not be read ({error}); kept at {}",
                    kept_at.display()
                ))
            }
        }
        self.draft = None;
        self.note = None;
        self.rescan();
        Ok(())
    }
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static SELECT_HOOK: std::cell::RefCell<Option<SelectHook>> = const { std::cell::RefCell::new(None) };
}

/// A test's stand-in for another program editing a preset file while it is being selected (FS-C96).
#[cfg(feature = "test-hooks")]
pub type SelectHook = Box<dyn FnMut()>;

/// Runs `f` on this thread in each `PresetsModel::select`, after the presets folder was scanned and before the
/// preset's file is stamped and read. None removes it.
#[cfg(feature = "test-hooks")]
pub fn set_select_hook(f: Option<SelectHook>) {
    SELECT_HOOK.with(|h| *h.borrow_mut() = f);
}

fn select_hook() {
    #[cfg(feature = "test-hooks")]
    SELECT_HOOK.with(|h| {
        if let Some(f) = h.borrow_mut().as_mut() {
            f();
        }
    });
}

/// The table of the preset file `text`, when a scan would load it as the preset `id`: as it is, or without what can't be
/// used (Note PV).
fn table_of(text: &str, id: &str) -> Option<toml::Table> {
    let loads = |text: &str| {
        let mut r = PresetRegistry::default();
        (r.add_toml(text).ok()? == id)
            .then(|| r.table(id).cloned())
            .flatten()
    };
    if let Some(t) = loads(text) {
        return Some(t);
    }
    let raw: toml::Table = toml::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).ok()?;
    let mut table = raw.clone();
    let least = |t: &toml::Table| toml::to_string(t).is_ok_and(|text| loads(&text).is_some());
    let skipped = clean_preset(&mut table, "", least);
    let asks = skipped
        .iter()
        .any(|s| s.choice.is_some_and(ChoiceId::refuses_preset));
    (!asks && loads(&toml::to_string(&table).ok()?).is_some()).then_some(raw)
}

/// Whether `now` is the fault `opened`, wherever the edits have moved its rule.
fn same_fault(opened: &Skipped, now: &Skipped) -> bool {
    let place = |s: &Skipped| {
        // Its cause, not what was left out: a rule that ↺ leaves with the fault alone goes whole.
        let mut cause = s.cause.clone();
        if let ["rules", _, ..] = cause.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            cause[1].clear();
        }
        cause
    };
    (place(opened), &opened.written, &opened.reason) == (place(now), &now.written, &now.reason)
}

/// `e` naming `path` once: `publish_new` names it only in a staging error.
fn named(path: &std::path::Path, e: &std::io::Error) -> String {
    let (p, m) = (path.display().to_string(), e.to_string());
    if m.starts_with(&p) {
        m
    } else {
        format!("{p}: {m}")
    }
}

/// `cs`, `vanilla`.
fn json_target(t: Target) -> String {
    serde_json::to_value(t)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The settings that the editor's `field` stands for: a format takes its tag along, and BC3's row is two keys.
fn keys_of(field: &str) -> Vec<&str> {
    match field {
        BC3_SEARCH => vec!["encoder.bc1_search", "encoder.bc45_search_radius"],
        "format" => vec!["format", "color.tag"],
        field => vec![field],
    }
}

/// What a pick of `value` for `field` writes. A format pick (`[format, tag]`) writes both.
fn writes_of<'a>(field: &'a str, value: &Value) -> Vec<(&'a str, Value)> {
    if field == BC3_SEARCH {
        let choice = BC3_CHOICES
            .iter()
            .find(|(id, _, _)| value.as_str() == Some(id));
        return choice.map_or_else(Vec::new, |&(_, bc1, radius)| {
            let values = [bc1.into(), radius.into()];
            keys_of(field).into_iter().zip(values).collect()
        });
    }
    match (value, field) {
        (Value::Array(pair), "format") => keys_of(field)
            .into_iter()
            .zip(pair.iter().cloned())
            .collect(),
        _ => vec![(field, value.clone())],
    }
}

/// Write the setting `path` into a scope table.
fn put_at(sub: &mut toml::Table, path: &str, v: &Value) {
    let parts: Vec<&str> = path.split('.').collect();
    let (last, parents) = parts.split_last().expect("a field path");
    if let (Some(tv), Some(parent)) = (toml::Value::try_from(v).ok(), table_at(sub, parents, true))
    {
        parent.insert((*last).into(), tv);
    }
}

/// [`writes_of`] into one scope table.
fn put_field(sub: &mut toml::Table, field: &str, value: &Value) {
    for (key, v) in writes_of(field, value) {
        put_at(sub, key, &v);
    }
}

/// Remove `field` from a scope table (a format takes its tag with it) and the tables it leaves empty.
fn drop_field(sub: &mut toml::Table, field: &str) {
    for key in keys_of(field) {
        remove_at(sub, &key.split('.').collect::<Vec<_>>());
    }
}

/// `over` on `base`, as a later rule's overrides layer on an earlier one's.
fn layer(base: &mut toml::Table, over: &toml::Table) {
    for (k, v) in over {
        match (base.get_mut(k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => layer(b, o),
            _ => {
                base.insert(k.clone(), v.clone());
            }
        }
    }
}
pub(crate) struct OwnEffort {
    pub field: &'static str,
    pub edited: bool,
    pub locked_label: Option<&'static str>,
    pub hint: String,
}

impl OwnEffort {
    fn resolve(
        layer: Option<&toml::Table>,
        profile: Option<&Profile>,
        inherited: Option<&Profile>,
        name: impl Fn(&str) -> &'static str,
    ) -> Option<Self> {
        let p = profile?;
        let authored = |f: &str| {
            let key = f.strip_prefix("encoder.")?;
            let token = get_at(layer?, &["encoder", key])?.as_str()?;
            effort_choice(f, token)
        };
        let active = effort_field(p);
        let field = active.unwrap_or_else(|| {
            EFFORT_FIELDS
                .into_iter()
                .find(|f| *f != BC3_SEARCH && authored(f).is_some())
                .unwrap_or("encoder.effort")
        });
        let (edited, overridden, locked_label) = if field == BC3_SEARCH {
            let bc1 = authored("encoder.bc1_search");
            let radius = authored("encoder.bc45_search_radius");
            (
                bc1.is_some() || radius.is_some(),
                bc3_overridden(p, bc1, radius),
                None,
            )
        } else {
            let own = authored(field);
            let overridden = own
                .filter(|(id, _)| active.is_some() && *id != effort_id(field, p))
                .map(|(_, label)| label.to_owned());
            let locked_label = if active.is_none() {
                own.map(|(_, label)| label)
            } else {
                None
            };
            (own.is_some(), overridden, locked_label)
        };
        let name = name(field);
        let mut hint = inherited.map_or_else(String::new, |base| {
            let id = effort_id(field, base);
            if let Some((_, label)) = effort_choice(field, id) {
                format!("{name}: {label}")
            } else {
                let (bc1, radius) = bc3_pair(base);
                format!("{name}: {}", bc3_custom_label(bc1, radius))
            }
        });
        if let Some(label) = overridden {
            if !hint.is_empty() {
                hint.push('\n');
            }
            hint.push_str("Set here: ");
            hint.push_str(&label);
        }
        Some(Self {
            field,
            edited,
            locked_label,
            hint,
        })
    }
}

fn bc3_overridden(
    p: &Profile,
    bc1: Option<(&str, &str)>,
    radius: Option<(&str, &str)>,
) -> Option<String> {
    let (effective_bc1, effective_radius) = bc3_pair(p);
    if bc1.is_some_and(|(id, _)| id != effective_bc1)
        || radius.is_some_and(|(id, _)| id != effective_radius)
    {
        match (bc1, radius) {
            (Some((b, b_label)), Some((r, r_label))) => Some(
                bc3_choice(b, r)
                    .and_then(|id| effort_choice(BC3_SEARCH, id))
                    .map_or_else(
                        || format!("BC1 search {b_label}, radius {r_label}"),
                        |(_, label)| label.to_owned(),
                    ),
            ),
            (Some((_, label)), None) => Some(format!("BC1 search {label}")),
            (None, Some((_, label))) => Some(format!("radius {label}")),
            (None, None) => None,
        }
    } else {
        None
    }
}

/// A new, empty branch rule (AP3): a built-in suffix matches `match.suffix`; an alias matches its glob, since
/// `match.suffix` sees the canonical suffix.
fn branch_rule(st_id: &str, suffix: &str, alias: bool) -> toml::Value {
    let mut m = toml::Table::new();
    if alias {
        m.insert("glob".into(), remap_glob(suffix).into());
    } else {
        m.insert("suffix".into(), suffix.into());
    }
    m.insert("subtypes".into(), toml::Value::Array(vec![st_id.into()]));
    let mut r = toml::Table::new();
    r.insert("match".into(), toml::Value::Table(m));
    r.insert("overrides".into(), toml::Value::Table(toml::Table::new()));
    toml::Value::Table(r)
}

/// Whether `rule` is `alias`'s remap as AM10 writes it: its glob and a swizzle, nothing else.
fn is_remap(rule: &toml::Value, alias: &str) -> bool {
    let only = |v: Option<&toml::Value>, key: &str| {
        let t = v?.as_table()?;
        (t.len() == 1).then(|| t.get(key).cloned()).flatten()
    };
    let glob = only(rule.get("match"), "glob");
    let channels = only(rule.get("overrides"), "channels");
    rule.as_table().is_some_and(|r| r.len() == 2)
        && glob.is_some_and(|g| g.as_str() == Some(remap_glob(alias).as_str()))
        && only(channels.as_ref(), "swizzle").is_some()
}

/// Drop the draft's rules at `gone`, in file order, and their places.
fn drop_rules(t: &mut toml::Table, places: &mut Vec<Option<usize>>, gone: &[usize]) {
    let Some(rules) = t.get_mut("rules").and_then(toml::Value::as_array_mut) else {
        return;
    };
    for &i in gone.iter().rev() {
        rules.remove(i);
        places.remove(i);
    }
    if rules.is_empty() {
        t.remove("rules");
    }
}

/// The fields a branch sets: its leaf values, a format's tag not counted apart.
fn count_fields(t: &toml::Table) -> usize {
    fn leaves(t: &toml::Table) -> usize {
        t.values().map(|v| v.as_table().map_or(1, leaves)).sum()
    }
    let tag_with_format = t.contains_key("format") && get_at(t, &["color", "tag"]).is_some();
    leaves(t) - usize::from(tag_with_format)
}

/// Whether `a` and `b` are written alike. `nan` is unequal to itself, and a value that seems to have changed is written anew.
fn same(a: &toml::Value, b: &toml::Value) -> bool {
    use toml::Value::{Array, Float, Table};
    match (a, b) {
        (Float(a), Float(b)) => a == b || (a.is_nan() && b.is_nan()),
        (Array(a), Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Table(a), Table(b)) => same_table(a, b),
        _ => a == b,
    }
}

pub(crate) fn same_table(a: &toml::Table, b: &toml::Table) -> bool {
    a.len() == b.len() && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| same(a, b)))
}

/// The text Save writes, with LF line ends: a user preset's own file edited in place (`toml_edit`, so its comments, key
/// order and layout stay where the values did not change), else the table serialised (AM13).
fn output(d: &Draft) -> Result<String, String> {
    let Some(src) = &d.source else {
        return toml::to_string(&d.table).map_err(|e| e.to_string());
    };
    let mut doc: toml_edit::DocumentMut = src.parse().map_err(|e| format!("{e}"))?;
    let mut old: toml::Table = toml::from_str(src).map_err(|e| e.to_string())?;
    name_lists(&mut old);
    let mut edit = Edit {
        places: &d.places,
        gone: vec![],
    };
    sync(doc.as_table_mut(), false, &old, &d.table, &[], &mut edit)?;
    let text = doc.to_string();
    if edit.gone.is_empty() {
        return Ok(text);
    }
    // The comments around a setting that goes can belong before another table, so the whole document takes it out, as
    // `sdc.toml` does.
    let mut doc = ProjectDoc::from_snapshot(&text).ok_or("the edited preset is no TOML")?;
    // Never released: nothing asks this copy whether it is saved, and each answer would write the whole text.
    doc.hold();
    for path in &edit.gone {
        doc.remove_written(path);
    }
    Ok(doc.text())
}

/// `text`, a preset file that `toml_edit` wrote with LF, as the file `source` is written (Note SE2): with the line end
/// that most of its lines have, its byte order mark, and no last line end where it has none.
pub(crate) fn written_like(source: &str, text: &str) -> String {
    const BOM: char = '\u{feff}';
    let crlf = source.matches("\r\n").count() * 2 > source.matches('\n').count();
    let mut out = text.trim_start_matches(BOM).replace("\r\n", "\n");
    if !source.ends_with('\n') {
        out.truncate(out.trim_end_matches('\n').len());
    }
    if crlf {
        out = out.replace('\n', "\r\n");
    }
    if source.starts_with(BOM) {
        out.insert(0, BOM);
    }
    out
}

struct Edit<'a> {
    /// [`Draft::places`].
    places: &'a [Option<usize>],
    /// The path of each setting that [`sync`] leaves to be taken out.
    gone: Vec<Vec<String>>,
}

/// Keep the original representation of unchanged values and of rules still in the draft.
/// Inline insertions also keep new nested groups under the right `[[rules]]` header.
/// `doc` stands at `at` in the preset.
fn sync(
    doc: &mut dyn toml_edit::TableLike,
    inline: bool,
    old: &toml::Table,
    new: &toml::Table,
    at: &[String],
    edit: &mut Edit<'_>,
) -> Result<(), String> {
    let below = |k: &str| [at, &[k.to_string()]].concat();
    for k in old.keys().filter(|k| !new.contains_key(*k)) {
        // A rule goes with the comments around it, so the last one does too.
        if k == "rules" && doc.get(k).is_some_and(toml_edit::Item::is_array_of_tables) {
            doc.remove(k);
        } else {
            edit.gone.push(below(k));
        }
    }
    for (k, v) in new {
        if old.get(k).is_some_and(|o| same(o, v)) {
            continue;
        }
        if let (Some(toml::Value::Table(o)), toml::Value::Table(n)) = (old.get(k), v) {
            name_list(doc, k);
            if let Some(t) = doc
                .get_mut(k)
                .and_then(toml_edit::Item::as_inline_table_mut)
            {
                sync_inline(t, o, n)?;
                continue;
            }
            if let Some(t) = doc.get_mut(k).and_then(toml_edit::Item::as_table_like_mut) {
                sync(t, inline, o, n, &below(k), edit)?;
                continue;
            }
        }
        if let ("rules", Some(toml::Value::Array(o)), toml::Value::Array(n), Some(rules)) =
            (k.as_str(), old.get(k), v, doc.get_mut(k))
        {
            let rules = match rules {
                toml_edit::Item::ArrayOfTables(tables) => RuleArray::Tables(tables),
                toml_edit::Item::Value(toml_edit::Value::Array(array)) => RuleArray::Inline(array),
                _ => unreachable!("the original rules array"),
            };
            sync_rules(rules, o, n, &below(k), edit)?;
            continue;
        }
        let item = item_of(k, v)?;
        if inline || doc.get(k).is_some_and(toml_edit::Item::is_value) {
            let v = item.into_value().map_err(|_| format!("{k}: not a value"))?;
            crate::project::set_value(doc, k, v);
        } else {
            doc.insert(k, item);
        }
    }
    Ok(())
}

/// [`sync`] for an inline table. The comment beside a setting stands in the text of the next one there, so those around it
/// have to be known.
fn sync_inline(
    doc: &mut toml_edit::InlineTable,
    old: &toml::Table,
    new: &toml::Table,
) -> Result<(), String> {
    for k in old.keys().filter(|k| !new.contains_key(*k)) {
        remove_key(doc, k);
    }
    for (k, v) in new {
        let was = old.get(k);
        if was.is_some_and(|o| same(o, v)) {
            continue;
        }
        if let (Some(toml::Value::Table(o)), toml::Value::Table(n)) = (was, v) {
            name_list(doc, k);
            if let Some(t) = doc
                .get_mut(k)
                .and_then(toml_edit::Value::as_inline_table_mut)
            {
                sync_inline(t, o, n)?;
                continue;
            }
        }
        let v = item_of(k, v)?.into_value();
        set_key(doc, k, v.map_err(|_| format!("{k}: not a value"))?);
    }
    Ok(())
}

enum RuleArray<'a> {
    Tables(&'a mut toml_edit::ArrayOfTables),
    Inline(&'a mut toml_edit::Array),
}

impl RuleArray<'_> {
    /// Rule `i`, unless it is no table: Tessalith keeps such a rule and uses none of it (Note PV).
    fn table(&mut self, i: usize) -> Option<&mut dyn toml_edit::TableLike> {
        match self {
            Self::Tables(tables) => tables.get_mut(i).map(|t| t as _),
            Self::Inline(array) => {
                let t = array.get_mut(i)?.as_inline_table_mut()?;
                Some(t)
            }
        }
    }

    fn remove(&mut self, i: usize) {
        match self {
            Self::Tables(tables) => {
                tables.remove(i);
            }
            Self::Inline(array) => {
                // toml_edit has the comment beside a rule in the gap after it, where it would now stand beside the rule before.
                let before = inline_rule_gap(array, i).to_owned();
                let mut after = inline_rule_gap(array, i + 1).to_owned();
                let beside = after.trim_start_matches([' ', '\t']);
                if beside.starts_with('#') && before.contains('\n') {
                    // A gap with a comment of its own stays there anyway.
                    let line = if before.contains('#') { "" } else { &before };
                    after = format!("{line}{beside}");
                    set_inline_rule_gap(array, i + 1, after.clone());
                }
                remove_element(array, i);
                // Without the line the rule stood on, which is blank now.
                let gap = inline_rule_gap(array, i);
                if let Some(kept) = gap.strip_suffix(&after).filter(|_| after.starts_with('\n')) {
                    let gap = format!("{}{after}", kept.trim_end());
                    set_inline_rule_gap(array, i, gap);
                }
            }
        }
    }

    fn insert(&mut self, i: usize, table: toml_edit::InlineTable) {
        match self {
            Self::Tables(tables) => {
                let mut table = table.into_table();
                table.set_position(tables.get(i).and_then(toml_edit::Table::position));
                tables.insert(i, table);
            }
            Self::Inline(array) => {
                let mut value = toml_edit::Value::InlineTable(table);
                if i > 0 {
                    let (comment, rest) = split_rule_comment(inline_rule_gap(array, i));
                    let sibling = array.get(i).or_else(|| array.get(i - 1));
                    let indent = sibling
                        .and_then(|s| inline_prefix(s).rsplit_once('\n'))
                        .map(|(_, indent)| indent);
                    if let Some(indent) = indent {
                        value.decor_mut().set_prefix(format!("{comment}\n{indent}"));
                    } else if !comment.is_empty() {
                        value.decor_mut().set_prefix(format!("{comment}\n"));
                    }
                    if !comment.is_empty() {
                        let gap = rest.to_owned();
                        set_inline_rule_gap(array, i, gap);
                    }
                }
                array.insert(i, value);
            }
        }
    }
}

fn inline_prefix(value: &toml_edit::Value) -> &str {
    value
        .decor()
        .prefix()
        .and_then(toml_edit::RawString::as_str)
        .unwrap_or_default()
}

// A same-line comment may annotate the preceding rule, even though toml_edit stores it after the comma.
fn split_rule_comment(gap: &str) -> (&str, &str) {
    if gap.trim_start_matches([' ', '\t']).starts_with('#') {
        gap.split_at(gap.find('\n').unwrap_or(gap.len()))
    } else {
        ("", gap)
    }
}

fn inline_rule_gap(array: &toml_edit::Array, i: usize) -> &str {
    array.get(i).map_or_else(
        || array.trailing().as_str().unwrap_or_default(),
        inline_prefix,
    )
}

fn set_inline_rule_gap(array: &mut toml_edit::Array, i: usize, gap: String) {
    if let Some(value) = array.get_mut(i) {
        value.decor_mut().set_prefix(gap);
    } else {
        array.set_trailing(gap);
    }
}

/// The rules of `new` that stood in `old` are in the same order there (`Edit::places`).
fn sync_rules(
    mut rules: RuleArray<'_>,
    old: &[toml::Value],
    new: &[toml::Value],
    at: &[String],
    edit: &mut Edit<'_>,
) -> Result<(), String> {
    let was = |i: usize| edit.places.get(i).copied().flatten();
    let places: Vec<Option<usize>> = (0..new.len()).map(was).collect();
    for i in (0..old.len()).rev() {
        if !places.contains(&Some(i)) {
            rules.remove(i);
        }
    }
    for (i, (rule, place)) in new.iter().zip(places).enumerate() {
        let Some(original) = place.and_then(|p| old.get(p)) else {
            let table = item_of("rule", rule)?.into_table();
            let table = table.map_err(|_| "a rule that is not a table".to_string())?;
            rules.insert(i, table.into_inline_table());
            continue;
        };
        if !same(original, rule) {
            let (Some(t), Some(from), Some(to)) =
                (rules.table(i), original.as_table(), rule.as_table())
            else {
                return Err("a rule that is not a table".into());
            };
            // Every later change of the list is behind this rule.
            sync(t, true, from, to, &[at, &[i.to_string()]].concat(), edit)?;
        }
    }
    Ok(())
}

/// `v` as a `toml_edit` item, laid out as `toml` writes it (a table as a `[section]`, rules as `[[rules]]`).
fn item_of(k: &str, v: &toml::Value) -> Result<toml_edit::Item, String> {
    let mut t = toml::Table::new();
    t.insert(k.to_string(), v.clone());
    let text = toml::to_string(&t).map_err(|e| e.to_string())?;
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    doc.as_table_mut()
        .remove(k)
        .ok_or_else(|| "a serialised value".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_fresh(d: &Draft) {
        assert!(same_table(&d.saved, &d.table), "Revert keeps the draft");
        assert!(!d.read_only);
        assert!(
            d.orig.is_none()
                && d.source.is_none()
                && d.stamp.is_none()
                && d.sha256.is_none()
                && d.file.is_none(),
            "a new draft owns no file"
        );
    }

    /// Note LY (G-C02): Duplicate and New start a draft that claims no file, whatever the shown draft held.
    #[test]
    fn a_duplicate_and_a_new_preset_start_without_a_file_claim() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mine.toml");
        std::fs::write(&file, "id = 'mine'\n").unwrap();
        let mut table = toml::Table::new();
        table.insert("id".into(), "mine".into());
        table.insert(
            "base".into(),
            engine::presets::default_preset_for(Target::Cs).into(),
        );
        // Each action starts from a fully claimed draft of its own, so neither can lean on what the other cleared.
        let claimed = || {
            let mut m = PresetsModel::new(None, Target::Cs);
            let stamp = engine::policy::SourceStamp::of(&file);
            assert!(stamp.is_some(), "the file's stamp exists before the action");
            m.draft = Some(Draft {
                saved: table.clone(),
                places: vec![],
                table: table.clone(),
                orig: Some("mine".into()),
                read_only: true,
                source: Some("id = 'mine'\n".into()),
                stamp,
                sha256: Some("abc".into()),
                file: Some(file.clone()),
                opened: vec![],
            });
            m
        };
        let mut m = claimed();
        m.duplicate();
        assert_fresh(m.draft.as_ref().unwrap());
        assert_eq!((m.id().as_str(), m.dirty()), ("mine-copy", true));
        let mut m = claimed();
        m.new_preset(Target::Cs);
        assert_fresh(m.draft.as_ref().unwrap());
        assert_eq!((m.id().as_str(), m.dirty()), ("", true));
    }
}
