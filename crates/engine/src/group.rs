//! Texture-set grouping (spec §6.1): inputs sharing an output directory and a base name.
use crate::config::{GreenConvention, RawMap};
use crate::discover::{InputFile, InputKind};
use std::collections::{BTreeMap, BTreeSet};

/// Spec §6.1 suffix list, longest first so `_msn` wins over `_n` and `_envmask` over `_m`. `_i` (multilayer inner layer) added in M6 (DECISIONS Note S-shader-6). `_wet` is not on it:
/// it is a suffix only in a cs Advanced skin set ([`join_skin_wet`], final review I3). `_noise` (projected noise,
/// Note GI) joins a set like any other suffix.
pub const SUFFIXES: [&str; 21] = [
    "envmask", "rmaos", "rfaos", "noise", "flow", "msn", "cnr", "crn", "em", "bl", "sk", "n", "p",
    "m", "g", "s", "f", "b", "d", "e", "i",
];

/// The marker of a file Tessalith generated (v2 Generate from normal map, DECISIONS Note CO).
pub const GENERATED: &str = "generated";
/// The role tails that may carry the marker: the §6.1 suffix `p` and the vocabulary terms `height`, `ao` and
/// `curves` (Note CO, preflight P10). Only names Tessalith writes carry it.
pub const GENERATED_ROLES: &[&str] = &["p", "height", "ao", "curves"];

/// `stem` without a trailing `_generated` (ASCII case-insensitive) and whether it had one, only when the
/// remainder ends in `_<role>` for a role in [`GENERATED_ROLES`] and is longer than that tail. Otherwise
/// `(stem, false)`, so `rock_generated` and `rock_n_generated` stay whole.
pub fn split_generated(stem: &str) -> (&str, bool) {
    let rest = stem
        .len()
        .checked_sub(GENERATED.len() + 1)
        .filter(|&i| {
            stem.as_bytes()[i] == b'_'
                && stem.as_bytes()[i + 1..].eq_ignore_ascii_case(GENERATED.as_bytes())
        })
        // The tail is ASCII, so the cut falls on a char boundary even in non-ASCII stems.
        .map(|i| &stem[..i]);
    match rest.and_then(|r| r.rsplit_once('_').map(|(b, role)| (r, b, role))) {
        Some((rest, base, role))
            if !base.is_empty() && GENERATED_ROLES.iter().any(|g| role.eq_ignore_ascii_case(g)) =>
        {
            (rest, true)
        }
        _ => (stem, false),
    }
}

/// Whether `stem` names a generated member (`rock_p_generated`): [`split_generated`] strips a marker.
pub fn is_generated(stem: &str) -> bool {
    split_generated(stem).1
}

/// Splits one recognised suffix off a stem (case-insensitive). The suffix is returned lower-case;
/// a stem that is only a suffix (`_n`) is left whole. A generated member splits as its role
/// (`rock_p_generated` → `rock`, `p`).
pub fn split_suffix(stem: &str) -> (String, Option<String>) {
    let stem = split_generated(stem).0;
    for s in SUFFIXES {
        if let Some(base) = cut_tail(stem, s) {
            return (base.to_string(), Some(s.to_string()));
        }
    }
    (stem.to_string(), None)
}

/// `stem` without a trailing `_<term>` (ASCII `term`, compared case-insensitively), or `None` when `stem` does not
/// end so or nothing would be left before the `_` (a stem that is only `_n` stays whole). Compares bytes, so it
/// allocates nothing.
pub(crate) fn cut_tail<'a>(stem: &'a str, term: &str) -> Option<&'a str> {
    let (s, t) = (stem.as_bytes(), term.as_bytes());
    let cut = s.len().checked_sub(t.len() + 1)?;
    // The byte at `cut` is `_`, which is ASCII and so never inside a multi-byte char: the slice is on a boundary.
    // That holds only because `.then(|| ..)` evaluates the slice after the `_` check; `then_some` would slice
    // eagerly and could panic when `cut` lands inside a char.
    (cut > 0 && s[cut] == b'_' && s[cut + 1..].eq_ignore_ascii_case(t)).then(|| &stem[..cut])
}

/// A source stem without its exporter or Skyrim suffix (`rock01_roughness` → `rock01`, `rock01_n` → `rock01`): the
/// base the set rule names a set and its packed output after. Always a prefix of `stem`.
/// shortcut: only the built-in §6.1 suffixes and the §4.4 vocabulary are cut, not preset aliases (the GUI calls this
/// without a registry); pass the alias table when a recipe can take an aliased pre-packed source.
pub fn base_of(stem: &str) -> String {
    split_vocab(stem).map_or_else(|| split_suffix(stem).0, |(b, _)| b)
}
/// What an exporter suffix stands for (spec §4.4, DECISIONS Note H).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VocabRole {
    /// The colour member (no suffix): written `<base>.dds`, high confidence for the colour role.
    Colour,
    /// `_n`; `Some` when the term states the green convention (`_normalgl`, `_normaldx`).
    Normal(Option<GreenConvention>),
    /// `_g` (`glow` or `pbr_emissive`).
    Emissive,
    /// A raw single-channel map for channel packing (spec §6.4); never written on its own.
    PackingInput(RawMap),
    /// `_coat`: the PBR coat colour, the `_s` member (`pbr_subsurface`; DECISIONS Note S-shader-9).
    CoatColour,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vocab {
    /// Lower-case, without the leading '_'.
    pub term: &'static str,
    pub role: VocabRole,
}

impl Vocab {
    /// The canonical suffix the file counts as after Discover: none for colour, `n`, `g`, or the packing role id.
    pub fn canonical(&self) -> Option<String> {
        match self.role {
            VocabRole::Colour => None,
            VocabRole::Normal(_) => Some("n".into()),
            VocabRole::Emissive => Some("g".into()),
            VocabRole::CoatColour => Some("s".into()),
            VocabRole::PackingInput(r) => Some(r.id().to_owned()),
        }
    }
}

const fn term(term: &'static str, role: VocabRole) -> Vocab {
    Vocab { term, role }
}

/// Spec §4.4 exporter vocabulary, longest term first so `_base_color` wins over `_color`. None of these is a
/// §6.1 suffix, and none ends in `_<§6.1 suffix>`, so a stem has at most one reading.
/// `_norm` is an alias of `_n`.
pub static VOCABULARY: [Vocab; 37] = {
    use GreenConvention::*;
    use RawMap::*;
    use VocabRole::*;
    [
        term("ambientocclusion", PackingInput(Ao)),
        term("displacement", PackingInput(Height)),
        term("base_color", Colour),
        term("glossiness", PackingInput(Glossiness)),
        term("roughness", PackingInput(Roughness)),
        term("metalness", PackingInput(Metallic)),
        term("basecolor", Colour),
        term("occlusion", PackingInput(Ao)),
        term("curvature", PackingInput(Curves)),
        term("normalgl", Normal(Some(Opengl))),
        term("normaldx", Normal(Some(Directx))),
        term("colormap", Colour),
        term("metallic", PackingInput(Metallic)),
        term("specular", PackingInput(Specular)),
        term("emissive", Emissive),
        term("emission", Emissive),
        term("diffuse", Colour),
        term("opacity", PackingInput(Opacity)),
        term("albedo", Colour),
        term("normal", Normal(None)),
        term("height", PackingInput(Height)),
        term("curves", PackingInput(Curves)),
        term("cavity", PackingInput(Cavity)),
        term("color", Colour),
        term("rough", PackingInput(Roughness)),
        term("metal", PackingInput(Metallic)),
        term("gloss", PackingInput(Glossiness)),
        term("sheen", PackingInput(Fuzz)),
        term("spec", PackingInput(Specular)),
        term("disp", PackingInput(Height)),
        term("fuzz", PackingInput(Fuzz)),
        term("norm", Normal(None)),
        term("coat", CoatColour),
        term("nrm", Normal(None)),
        term("orm", PackingInput(Orm)),
        term("col", Colour),
        term("ao", PackingInput(Ao)),
    ]
};

/// The vocabulary term a stem ends in (case-insensitive) and the base before it. A stem that is only a term
/// (`_normal`) is left alone, as with §6.1 suffixes.
pub fn split_vocab(stem: &str) -> Option<(String, &'static Vocab)> {
    // Note CO: the generated marker comes off first.
    let stem = split_generated(stem).0;
    VOCABULARY
        .iter()
        .find_map(|v| cut_tail(stem, v.term).map(|base| (base.to_string(), v)))
}

/// The vocabulary entry a stem ends in, if any (`split_vocab` without the base).
pub fn vocab_of(stem: &str) -> Option<&'static Vocab> {
    split_vocab(stem).map(|(_, v)| v)
}

/// Whether `stem` is a fuzz map: it ends in `_fuzz` or `_sheen` (role `PackingInput(Fuzz)`), case-insensitive.
pub fn is_fuzz_stem(stem: &str) -> bool {
    vocab_of(stem).is_some_and(|v| v.role == VocabRole::PackingInput(RawMap::Fuzz))
}

/// Whether `f` is a fuzz map image (`is_fuzz_stem`), the file the fuzz reading decides. A kept DDS of that name is not
/// one: it is never planned.
pub fn is_fuzz_map_image(f: &InputFile) -> bool {
    f.kind == InputKind::Image
        && is_fuzz_stem(&f.rel.file_stem().unwrap_or_default().to_string_lossy())
}

/// Fuzz-1a: the `<base>_f.dds` beside its Discover output that a PBR-read fuzz map `m` writes (`policy`'s
/// `fuzz_f_output` renames to it); `None` when `m` is no fuzz map image.
pub fn fuzz_f_path(m: &InputFile) -> Option<std::path::PathBuf> {
    if !is_fuzz_map_image(m) {
        return None;
    }
    let (base, _) = split_vocab(&m.rel.file_stem()?.to_string_lossy())?;
    Some(m.output.with_file_name(format!("{base}_f.dds")))
}

/// Note JQ53 (final review A I3): `f` is a kept DDS at the path a fuzz map of `set` really writes, so it is that map's
/// earlier output (a project exported into its source folder), not the set's `_f`. That path is the map's own output
/// when it is not the Discover default `<stem>.dds` (an `output_paths` name, which `policy`'s `fuzz_f_output` keeps),
/// else its `<base>_f.dds`. Path only, as CO102 (`generated_losers`) tells a generated output from a rival. The run's
/// existing-output check then guards the file: one with no manifest record is never replaced unless the run overwrites.
pub fn is_fuzz_own_f(set: &TextureSet, files: &[InputFile], f: &InputFile) -> bool {
    let written = |m: &InputFile| {
        let stem = m.rel.file_stem()?.to_string_lossy();
        let named = m
            .output
            .file_name()
            .is_some_and(|n| n.to_string_lossy() != format!("{stem}.dds"));
        if named && is_fuzz_map_image(m) {
            Some(m.output.clone())
        } else {
            fuzz_f_path(m)
        }
    };
    f.kind == InputKind::Dds
        && set
            .members
            .iter()
            .any(|&i| written(&files[i]).is_some_and(|p| crate::dds::same_file(&f.path, &p)))
}

/// Whether `term` (lower-case, no '_') is a vocabulary term; preset aliases may not be one (spec §3.7).
pub fn is_vocabulary(term: &str) -> bool {
    VOCABULARY.iter().any(|v| v.term == term)
}

/// Result of `split_suffix_with`: `suffix` is canonical (an alias's target), `alias` the alias matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuffixSplit {
    pub base: String,
    pub suffix: Option<String>,
    pub alias: Option<String>,
}

/// `split_suffix` with preset suffix aliases (spec §3.7, DECISIONS Note G). The stem segment after the
/// last '_' is looked up (lower-case) in `aliases` (alias → canonical) before the vocabulary (§4.4) and
/// the §6.1 list. Aliases contain no '_' and are never a §6.1 suffix or a vocabulary term, so a match is
/// exact and unambiguous. A vocabulary term splits to its canonical suffix (`Vocab::canonical`).
pub fn split_suffix_with(stem: &str, aliases: &BTreeMap<String, String>) -> SuffixSplit {
    // DECISIONS DS8: a cube face of an `_e` map (`chrome_e_posx`) is a member of set `chrome` with suffix `e`.
    if let Some((rest, _)) = crate::cube::plan::face_tag(stem) {
        if rest.len() > 2 && rest.to_ascii_lowercase().ends_with("_e") {
            return split_suffix_with(rest, aliases);
        }
    }
    if let Some((base, tail)) = stem.rsplit_once('_') {
        let tail = tail.to_ascii_lowercase();
        if let Some(canonical) = aliases.get(&tail).filter(|_| !base.is_empty()) {
            return SuffixSplit {
                base: base.to_string(),
                suffix: Some(canonical.clone()),
                alias: Some(tail),
            };
        }
    }
    // Spec §4.4: exporter vocabulary after aliases, before the §6.1 list.
    if let Some((base, v)) = split_vocab(stem) {
        return SuffixSplit {
            base,
            suffix: v.canonical(),
            alias: None,
        };
    }
    let (base, suffix) = split_suffix(stem);
    SuffixSplit {
        base,
        suffix,
        alias: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureSet {
    /// Lower-case output directory + '/' + lower-case base name.
    pub key: String,
    /// Indices into the `files` slice given to `group_sets`.
    pub members: Vec<usize>,
    /// Recognised suffixes present in the set (lower-case; the colour member has none).
    pub suffixes: BTreeSet<String>,
    /// Note HG: maps other skin sets use; no colour member. Set by `mark_shared_skin`.
    pub shared_skin: bool,
    /// Note HH1: other sets' files this set reads as its own helpers (`SetEdit::Share`); they stay members of their
    /// own set. Never a member of this one.
    pub shares: Vec<usize>,
}

/// A path compared case-insensitively: '/'-separated and lower-cased, without the empty and `.` parts that an export folder
/// typed as `out/.` has.
pub(crate) fn fold(p: &std::path::Path) -> String {
    let text = |p: &std::path::Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
    let own = text(p);
    // A share's or a Unix path starts with separators that count.
    let inner = own.trim_start_matches('/');
    if inner.contains("//") || inner.contains("/./") || inner.ends_with("/.") {
        return text(&p.components().collect::<std::path::PathBuf>());
    }
    own
}

/// Groups inputs into texture sets and reports duplicate groups: two or more inputs that map
/// to one output path, compared case-insensitively. DDS inputs take no part: they are skipped, not written.
pub fn group_sets(files: &[InputFile]) -> (Vec<TextureSet>, Vec<Vec<usize>>) {
    group_sets_with(files, &BTreeMap::new())
}

/// `group_sets` with suffix aliases: an aliased member joins its set under the canonical suffix.
/// Call `discover::canonicalise_outputs` first so alias/canonical collisions are duplicate groups.
pub fn group_sets_with(
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
) -> (Vec<TextureSet>, Vec<Vec<usize>>) {
    (group_only_with(files, aliases), duplicate_outputs(files))
}

/// `group_sets_with`'s sets alone, for a caller that checks duplicate outputs later on its own final paths.
pub(crate) fn group_only_with(
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
) -> Vec<TextureSet> {
    let mut sets: BTreeMap<String, TextureSet> = BTreeMap::new();
    // (file, its own set key, the key of the set it would join, split) for each `x_detail` / `x_detailnorm`.
    let mut details: Vec<(usize, String, String, DetailSplit)> = vec![];
    for (i, f) in files.iter().enumerate() {
        let stem = f
            .rel
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let SuffixSplit { base, suffix, .. } = split_suffix_with(&stem, aliases);
        let dir = f.output.parent().map(fold).unwrap_or_default();
        // As `sets::set_key`: the path of a drive or a share ends in a separator.
        let dir = dir.trim_end_matches('/');
        let key = format!("{dir}/{}", base.to_lowercase());
        if suffix.is_none() {
            if let Some(d) = split_detail(&stem) {
                details.push((
                    i,
                    key.clone(),
                    format!("{dir}/{}", d.base.to_lowercase()),
                    d,
                ));
            }
        }
        let set = sets.entry(key.clone()).or_insert_with(|| TextureSet {
            key,
            members: vec![],
            suffixes: BTreeSet::new(),
            shared_skin: false,
            shares: vec![],
        });
        set.members.push(i);
        if let Some(s) = suffix {
            set.suffixes.insert(s);
        }
    }
    // Note GW1: `x_detail` and `x_detailnorm` are members of set `x` when it exists or the path is landscape.
    for (i, from, to, d) in details {
        if !sets.contains_key(&to) && !crate::suggest::landscape_path(&files[i].game_path) {
            continue;
        }
        if let Some(s) = sets.get_mut(&from) {
            s.members.retain(|&m| m != i);
            if s.members.is_empty() {
                sets.remove(&from);
            }
        }
        let set = sets.entry(to.clone()).or_insert_with(|| TextureSet {
            key: to,
            members: vec![],
            suffixes: BTreeSet::new(),
            shared_skin: false,
            shares: vec![],
        });
        set.members.push(i);
        set.members.sort_unstable();
        set.suffixes.insert(d.spelling.to_string());
    }
    sets.into_values().collect()
}

/// Note GW1: the two spellings of the detail map that are no §6.1 suffix (`_detail_n` is [`SKIN_DETAIL`]).
pub const DETAIL_SPELLINGS: [&str; 2] = ["detail", "detailnorm"];

/// `x_detail` or `x_detailnorm` split into its base and its spelling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailSplit {
    pub base: String,
    pub spelling: &'static str,
}

/// `x_detail` / `x_detailnorm` (ASCII case-insensitive) -> base `x` and the spelling; `None` for any other stem.
pub fn split_detail(stem: &str) -> Option<DetailSplit> {
    DETAIL_SPELLINGS.iter().find_map(|&spelling| {
        tail_split(stem, spelling).map(|s| DetailSplit {
            base: s.base,
            spelling,
        })
    })
}

/// Whether `suffix` names a detail map in a set: `detail`, `detailnorm` or `detail_n`.
pub fn is_detail_suffix(suffix: &str) -> bool {
    suffix == SKIN_DETAIL || DETAIL_SPELLINGS.contains(&suffix)
}

/// The skin `_wet` suffix (DECISIONS Note R-skin-1). Not a §6.1 suffix: see [`join_skin_wet`].
pub const SKIN_WET: &str = "wet";

/// The skin `_detail_n` member (Advanced skin detail normal). Its tail `_detail` + the §6.1 suffix `n` makes it a
/// normal of set `x_detail` until [`join_detail_n`] moves it into set `x`.
pub const SKIN_DETAIL: &str = "detail_n";

/// The last segment of a set key (its lower-case base name).
fn key_base(key: &str) -> &str {
    key.rsplit_once('/').map_or(key, |(_, b)| b)
}

/// The skin `_wet` member split of `stem` when it belongs to the set `set_key` as one (it was moved there by
/// [`join_skin_wet`]): `x_wet` in set `x`. `None` for every other file.
fn wet_split(stem: &str, set_key: &str) -> Option<SuffixSplit> {
    // Audit 08e-10: Unicode folding, as set keys are built (Note BF).
    wet_tail_split(stem).filter(|s| s.base.to_lowercase() == key_base(set_key).to_lowercase())
}

/// `x_<suffix>` -> base `x`, that suffix, whatever set it is in. `suffix` is ASCII lower-case.
fn tail_split(stem: &str, suffix: &str) -> Option<SuffixSplit> {
    let tail = format!("_{suffix}");
    let lower = stem.to_ascii_lowercase();
    lower.strip_suffix(&tail).filter(|b| !b.is_empty())?;
    Some(SuffixSplit {
        // The tail is ASCII, so the cut falls on a char boundary.
        base: stem[..stem.len() - tail.len()].to_string(),
        suffix: Some(suffix.to_string()),
        alias: None,
    })
}

/// `x_wet` -> base `x`, suffix `wet`, whatever set it is in.
fn wet_tail_split(stem: &str) -> Option<SuffixSplit> {
    tail_split(stem, SKIN_WET)
}

/// `x_detail_n` -> base `x`, suffix `detail_n`, whatever set it is in.
fn detail_tail_split(stem: &str) -> Option<SuffixSplit> {
    tail_split(stem, SKIN_DETAIL)
}

/// [`split_suffix_with`] for a member of `set`: as `split_suffix_with`, except that the skin `_wet` member of a set
/// [`join_skin_wet`] joined it to (`x_wet` in set `x`, which then lists the suffix `wet`) splits to its base and
/// the suffix `wet`, and likewise `x_detail_n` (suffix `detail_n`, [`join_detail_n`]).
pub fn member_split(
    stem: &str,
    set: &TextureSet,
    aliases: &BTreeMap<String, String>,
) -> SuffixSplit {
    // The key is not checked: a Rename (`x` -> `x2`) keeps the joined `x_wet` (trace-debug 2026-10-16 #3).
    // shortcut: any other suffix-less `*_wet` moved into a set that lists `wet` also reads as its wet map (and any
    // `*_detail_n` in a set that lists `detail_n` as its detail normal); track
    // joined members by index if that ever matters.
    let s = split_suffix_with(stem, aliases);
    if s.suffix.is_none() && set.suffixes.contains(SKIN_WET) {
        if let Some(w) = wet_tail_split(stem) {
            return w;
        }
    }
    if s.suffix.as_deref() == Some("n") && set.suffixes.contains(SKIN_DETAIL) {
        if let Some(d) = detail_tail_split(stem) {
            return d;
        }
    }
    // Note GW1: likewise `x_detail` / `x_detailnorm` in a set that lists the spelling.
    if s.suffix.is_none() {
        if let Some(d) = split_detail(stem).filter(|d| set.suffixes.contains(d.spelling)) {
            return SuffixSplit {
                base: d.base,
                suffix: Some(d.spelling.to_string()),
                alias: None,
            };
        }
    }
    s
}

/// Whether `sets` are sorted by key, as `group_sets_with` and `apply_set_edits` return them; checked once per join,
/// so a caller that passes them in another order still gets the scan.
fn keys_sorted(sets: &[TextureSet]) -> bool {
    visit!(SortChecks, 1);
    sets.windows(2).all(|w| w[0].key <= w[1].key)
}

/// The position of the first set keyed `key`; `sorted` is [`keys_sorted`] of `sets`.
fn position_of(sets: &[TextureSet], key: &str, sorted: bool) -> Option<usize> {
    if !sorted {
        return sets.iter().position(|t| {
            visit!(JoinKeys, 1);
            t.key == key
        });
    }
    let at = sets.partition_point(|t| {
        visit!(JoinKeys, 1);
        t.key.as_str() < key
    });
    (sets.get(at)?.key == key).then_some(at)
}

/// Note DY: a file with a hand-set helper role (`is_helper`) whose name has no recognised suffix (`x_mask`) joins the
/// set of its stem without the last `_segment` (`x`) when that set exists in its folder; otherwise it stays alone.
/// A set left empty is removed.
pub fn join_helpers(
    sets: &mut Vec<TextureSet>,
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    is_helper: impl Fn(usize) -> bool,
) {
    let sorted = keys_sorted(sets);
    let mut moves: Vec<(usize, usize, usize)> = vec![];
    for (from, s) in sets.iter().enumerate() {
        for &i in &s.members {
            let stem = files[i]
                .rel
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            if !is_helper(i) || split_suffix_with(&stem, aliases).suffix.is_some() {
                continue;
            }
            // The file's own stem, not the key's base: the set can be the shorter name already (`rock_01` holding
            // `rock_01_detail`, Note GW1). Lower-cased whole, as the keys are.
            let Some((dir, _)) = s.key.rsplit_once('/') else {
                continue;
            };
            let lower = stem.to_lowercase();
            let Some((short, _)) = lower.rsplit_once('_').filter(|(b, _)| !b.is_empty()) else {
                continue;
            };
            let to_key = format!("{dir}/{short}");
            if let Some(to) = position_of(sets, &to_key, sorted).filter(|&to| to != from) {
                moves.push((from, to, i));
            }
        }
    }
    for (from, to, i) in moves {
        sets[from].members.retain(|&m| m != i);
        sets[to].members.push(i);
        // Members stay in file order, as `group_sets_with` makes them.
        sets[to].members.sort_unstable();
    }
    sets.retain(|s| !s.members.is_empty());
}

/// Final review I3 (DECISIONS Note R): `_wet` splits off as a suffix only on cs and only when the base is an
/// Advanced skin set. Grouping cannot see the target or the recipe, so `group_sets_with` keeps `x_wet` as its own
/// base (as before `_wet` existed) and this pass, run by the caller on cs before set edits, moves the colour member
/// `x_wet` of set `x_wet` into set `x` when `is_skin(x)`. Members with a suffix of their own (`x_wet_n`) stay. A set
/// left empty is removed.
pub fn join_skin_wet(
    sets: &mut Vec<TextureSet>,
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    is_skin: impl Fn(&TextureSet) -> bool,
) {
    let tail = format!("_{SKIN_WET}");
    let sorted = keys_sorted(sets);
    let mut moves: Vec<(usize, usize, Vec<usize>)> = vec![];
    for (from, s) in sets.iter().enumerate() {
        let Some(base_key) = s.key.strip_suffix(&tail) else {
            continue;
        };
        let Some(to) = position_of(sets, base_key, sorted) else {
            continue;
        };
        let wet: Vec<usize> = s
            .members
            .iter()
            .copied()
            .filter(|&i| {
                let stem = files[i]
                    .rel
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                split_suffix_with(&stem, aliases).suffix.is_none()
                    && wet_split(&stem, base_key).is_some()
            })
            .collect();
        if !wet.is_empty() && is_skin(&sets[to]) {
            moves.push((from, to, wet));
        }
    }
    for (from, to, wet) in moves {
        sets[from].members.retain(|i| !wet.contains(i));
        sets[to].members.extend(wet);
        sets[to].members.sort_unstable();
        sets[to].suffixes.insert(SKIN_WET.to_string());
    }
    sets.retain(|s| !s.members.is_empty());
}

/// `_detail_n` joins a detail host (an Advanced skin, Landscape or PBR Landscape set; Note GW1) as its detail normal,
/// on the same terms as [`join_skin_wet`]: the `n` member `x_detail_n` of set `x_detail` moves into set `x` when
/// `is_host(x)`. Other members of `x_detail` stay; a set left empty is removed. `_detail` and `_detailnorm` need no
/// host: [`group_sets_with`] joins them.
pub fn join_detail_n(
    sets: &mut Vec<TextureSet>,
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    is_host: impl Fn(&TextureSet) -> bool,
) {
    let is_n = |i: usize| {
        let stem = files[i]
            .rel
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        split_suffix_with(&stem, aliases).suffix.as_deref() == Some("n")
    };
    let sorted = keys_sorted(sets);
    let mut moves: Vec<(usize, usize, Vec<usize>)> = vec![];
    for (from, s) in sets.iter().enumerate() {
        let Some(base_key) = s.key.strip_suffix("_detail") else {
            continue;
        };
        let Some(to) = position_of(sets, base_key, sorted) else {
            continue;
        };
        let moved: Vec<usize> = s
            .members
            .iter()
            .copied()
            .filter(|&i| {
                let stem = files[i]
                    .rel
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                is_n(i)
                    && detail_tail_split(&stem)
                        .is_some_and(|d| d.base.to_lowercase() == key_base(base_key).to_lowercase())
            })
            .collect();
        if !moved.is_empty() && is_host(&sets[to]) {
            moves.push((from, to, moved));
        }
    }
    for (from, to, moved) in moves {
        sets[from].members.retain(|i| !moved.contains(i));
        sets[to].members.extend(moved);
        sets[to].members.sort_unstable();
        sets[to].suffixes.insert(SKIN_DETAIL.to_string());
        // The source set keeps `n` only while one of its members still has it.
        if !sets[from].members.iter().any(|&i| is_n(i)) {
            sets[from].suffixes.remove("n");
        }
    }
    sets.retain(|s| !s.members.is_empty());
}

fn stem_of(f: &InputFile) -> String {
    f.rel
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Note HG2: the shared member rule, by member names only (never a set key or a plan's slots). `Some(tails)` when
/// every member is `_n`, `_sk`, `_wet` or `_detail_n` and at least one is `_n` or `_sk`; `tails` are the `wet` and
/// `detail_n` suffixes the set must list so those members type as their maps. A `*_wet` or `*_detail_n` whose whole
/// stem is another member's base is that base's colour map, and a `*_detail_n` whose base (`x_detail`) is another
/// member's base is that base's normal, so neither counts as a tail.
pub fn shared_member_tails<S: AsRef<str>>(
    stems: &[S],
    aliases: &BTreeMap<String, String>,
) -> Option<BTreeSet<&'static str>> {
    let splits: Vec<SuffixSplit> = stems
        .iter()
        .map(|s| split_suffix_with(s.as_ref(), aliases))
        .collect();
    let mut tails = BTreeSet::new();
    let mut maps = false;
    for (i, (stem, s)) in stems.iter().map(AsRef::as_ref).zip(&splits).enumerate() {
        // Unicode folding, as set keys are built (Note BF).
        let base_of_another = |text: &str| {
            let text = text.to_lowercase();
            splits
                .iter()
                .enumerate()
                .any(|(j, o)| j != i && o.base.to_lowercase() == text)
        };
        match s.suffix.as_deref() {
            None if wet_tail_split(stem).is_some() && !base_of_another(stem) => {
                tails.insert(SKIN_WET);
            }
            Some("n")
                if detail_tail_split(stem).is_some()
                    && !base_of_another(stem)
                    && !base_of_another(&s.base) =>
            {
                tails.insert(SKIN_DETAIL);
            }
            Some("n" | "sk") => maps = true,
            _ => return None,
        }
    }
    maps.then_some(tails)
}

/// Note HG2: a set the user explicitly made Advanced skin (`explicit`, by set key) that passes
/// [`shared_member_tails`] has no colour member of its own: it is shared, and other skin sets use its maps. Run on cs
/// before the `_wet` and `_detail_n` joins, which see the flag, and again after set edits on the edited sets, which
/// decides it. A shared set lists its tails, so those members type as their maps.
pub fn mark_shared_skin(
    sets: &mut [TextureSet],
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    explicit: &BTreeMap<String, crate::shader::Shader>,
) {
    for s in sets.iter_mut() {
        s.shared_skin = false;
        if explicit.get(&s.key) != Some(&crate::shader::Shader::AdvancedSkin)
            || s.members.is_empty()
        {
            continue;
        }
        let stems: Vec<String> = s.members.iter().map(|&i| stem_of(&files[i])).collect();
        let by_name = shared_member_tails(&stems, aliases);
        // A host a hand move emptied keeps the `_wet` and `_detail_n` it joined, which the set lists.
        let joined_only = stems.iter().all(|stem| {
            matches!(
                member_split(stem, s, aliases).suffix.as_deref(),
                Some(SKIN_WET | SKIN_DETAIL)
            )
        });
        s.shared_skin = by_name.is_some() || joined_only;
        if let Some(tails) = by_name {
            s.suffixes.extend(tails.into_iter().map(String::from));
        }
    }
}

/// Note GW1: two detail maps (`detail`, `detailnorm`, `detail_n`) in one detail host are one IN-DUPLICATE group, since
/// they write different files for the one slot. The set's detail members, in file order, among the inputs `include`
/// accepts (the filter `duplicate_outputs_with` gets).
pub fn duplicate_details(
    sets: &[TextureSet],
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    is_host: impl Fn(&TextureSet) -> bool,
    include: impl Fn(&InputFile) -> bool,
) -> Vec<Vec<usize>> {
    sets.iter()
        .filter(|s| is_host(s))
        .map(|s| {
            s.members
                .iter()
                .copied()
                .filter(|&i| include(&files[i]))
                .filter(|&i| {
                    member_split(&stem_of(&files[i]), s, aliases)
                        .suffix
                        .as_deref()
                        .is_some_and(is_detail_suffix)
                })
                .collect::<Vec<_>>()
        })
        .filter(|v| v.len() > 1)
        .collect()
}

#[cfg(feature = "test-hooks")]
static DUPLICATE_OUTPUT_PASSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Test hook (`test-hooks` feature only): how many times `duplicate_outputs_with` has run in this process.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn duplicate_output_passes() -> u64 {
    DUPLICATE_OUTPUT_PASSES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Groups of two or more inputs that map to one output path, compared case-insensitively, among the inputs
/// `include` accepts. A DDS takes part only when it is re-encoded (DECISIONS S6).
pub fn duplicate_outputs_with(
    files: &[InputFile],
    include: impl Fn(&InputFile) -> bool,
) -> Vec<Vec<usize>> {
    #[cfg(feature = "test-hooks")]
    DUPLICATE_OUTPUT_PASSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut outs: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, f) in files.iter().enumerate() {
        if include(f) {
            outs.entry(fold(&f.output)).or_default().push(i);
        }
    }
    outs.into_values().filter(|v| v.len() > 1).collect()
}

/// `duplicate_outputs_with` over every image input (DDS inputs are skipped, not written).
pub fn duplicate_outputs(files: &[InputFile]) -> Vec<Vec<usize>> {
    duplicate_outputs_with(files, |f| f.kind != InputKind::Dds)
}

/// Whether a real member `real_stem` of kind `real_kind` replaces the generated member `generated_stem` of the same
/// set (Note CO, the M9 fold). Slot files (`_p`, `_m`, `_rmaos`, `_rfaos`) count as an image or a DDS; raw maps only
/// as an image, as `pack::plan::raw_role` reads them. A raw height is no rival of a generated `_p` on `vanilla`,
/// where nothing is built from it. An `_rmaos`/`_rfaos` image is no rival of a generated `_ao` on `cs`: pack planning
/// decides on its B (Note CO103). A generated stem is never a rival. Callers pass `real_stem` canonical
/// (`<base>_<suffix>` after `split_suffix_with` with the preset aliases), as [`generated_losers`] does: an aliased
/// stem passed raw is not recognised.
pub fn real_rival(
    generated_stem: &str,
    real_stem: &str,
    real_kind: InputKind,
    target: crate::config::Target,
) -> bool {
    let (rest, generated) = split_generated(generated_stem);
    if !generated || is_generated(real_stem) {
        return false;
    }
    let role = rest
        .rsplit_once('_')
        .map_or("", |(_, r)| r)
        .to_ascii_lowercase();
    let real = split_suffix_with(real_stem, &BTreeMap::new()).suffix;
    let image = real_kind == InputKind::Image;
    match (role.as_str(), real.as_deref()) {
        ("p", Some("p")) | ("height", Some("p" | "m")) => true,
        // Note CO103: on cs, pack planning reads a pre-packed image's B by content instead.
        ("ao", Some("rmaos" | "rfaos")) => !image || target != crate::config::Target::Cs,
        ("p", Some("height")) => image && target == crate::config::Target::Cs,
        ("height", Some("height")) | ("ao", Some("ao" | "orm")) | ("curves", Some("curves")) => {
            image
        }
        _ => false,
    }
}

/// (generated member, its first real rival) pairs within each set, by [`real_rival`]. A DDS that is an earlier export
/// in place of the generated member's own output or of a packed output it feeds (`rock_p`, `rock_m`, `rock_rmaos`
/// next to its output, or the set's packed output where `packed` (the explicit `output_paths`, by set key and suffix)
/// moved it; `dds::same_file`) is not a rival (Note CO8, CO10, CO102). `diffuses` are the ones packed outputs are named
/// after where the generated member is from another folder (Note PY7).
pub fn generated_losers(
    sets: &[TextureSet],
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    target: crate::config::Target,
    packed: &BTreeMap<(String, String), std::path::PathBuf>,
    diffuses: &BTreeMap<String, InputFile>,
) -> Vec<(usize, usize)> {
    let stem = |i: usize| {
        files[i]
            .rel
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
    };
    // Canonical stems, so an aliased real map counts under its canonical suffix.
    let canonical = |i: usize| {
        let s = split_suffix_with(&stem(i), aliases);
        s.suffix
            .map_or(stem(i).into_owned(), |x| format!("{}_{x}", s.base))
    };
    let mut out = vec![];
    for set in sets {
        for &g in set.members.iter().filter(|&&g| is_generated(&stem(g))) {
            let rival = set.members.iter().copied().find(|&r| {
                r != g
                    && !is_generated(&stem(r))
                    && real_rival(&stem(g), &canonical(r), files[r].kind, target)
                    && !(files[r].kind == InputKind::Dds
                        && (crate::dds::same_file(
                            &files[r].path,
                            &files[g]
                                .output
                                .with_file_name(files[r].path.file_name().unwrap_or_default()),
                        ) || diffuses.get(&set.key).is_some_and(|d| {
                            let own = files[r].path.file_name().unwrap_or_default();
                            crate::dds::same_file(&files[r].path, &d.output.with_file_name(own))
                        }) || packed
                            .iter()
                            .filter(|((set_key, _), _)| *set_key == set.key)
                            .any(|(_, out)| crate::dds::same_file(&files[r].path, out))))
            });
            out.extend(rival.map(|r| (g, r)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// The `format!` version `split_suffix` had before `cut_tail`.
    fn old_split_suffix(stem: &str) -> (String, Option<String>) {
        let stem = super::split_generated(stem).0;
        let lower = stem.to_ascii_lowercase();
        for s in super::SUFFIXES {
            let tail = format!("_{s}");
            if lower.ends_with(&tail) && lower.len() > tail.len() {
                // The tail is ASCII, so the cut falls on a char boundary even in non-ASCII stems.
                return (
                    stem[..stem.len() - tail.len()].to_string(),
                    Some(s.to_string()),
                );
            }
        }
        (stem.to_string(), None)
    }

    /// The `format!` version `split_vocab` had before `cut_tail`.
    fn old_split_vocab(stem: &str) -> Option<(String, &'static super::Vocab)> {
        // Note CO: the generated marker comes off first.
        let stem = super::split_generated(stem).0;
        let lower = stem.to_ascii_lowercase();
        super::VOCABULARY.iter().find_map(|v| {
            let tail = format!("_{}", v.term);
            // The tail is ASCII, so the cut falls on a char boundary even in non-ASCII stems.
            (lower.ends_with(&tail) && lower.len() > tail.len())
                .then(|| (stem[..stem.len() - tail.len()].to_string(), v))
        })
    }

    /// Pins the behaviour `cut_tail` keeps: the new splits equal the old `format!` ones on every stem built from
    /// each term (passes on the old code too).
    #[test]
    fn cut_tail_matches_the_old_string_splits() {
        let terms: Vec<&str> = super::SUFFIXES
            .iter()
            .copied()
            .chain(super::VOCABULARY.iter().map(|v| v.term))
            .collect();
        let mut stems: Vec<String> = Vec::new();
        for t in terms {
            // One character shorter than `_term`.
            let short = format!("_{}", &t[..t.len() - 1]);
            stems.extend([
                t.to_string(),
                format!("_{t}"),
                format!("x_{t}"),
                format!("rock_{}", t.to_ascii_uppercase()),
                format!("rock{t}"),
                format!("möbel_{t}"),
                format!("石_{t}"),
                format!("rock_{t}_generated"),
                short,
            ]);
        }
        assert!(stems.len() > 500, "{} stems", stems.len());
        for stem in &stems {
            assert_eq!(
                super::split_suffix(stem),
                old_split_suffix(stem),
                "suffix {stem}"
            );
            let (new, old) = (super::split_vocab(stem), old_split_vocab(stem));
            assert_eq!(
                new.as_ref().map(|(b, _)| b),
                old.as_ref().map(|(b, _)| b),
                "vocab base {stem}"
            );
            assert_eq!(
                new.map(|(_, v)| v as *const super::Vocab),
                old.map(|(_, v)| v as *const super::Vocab),
                "vocab entry {stem}"
            );
        }
    }

    #[test]
    fn cut_tail_cuts_only_after_an_underscore_with_something_before_it() {
        for (stem, term, want) in [
            ("rock_n", "n", Some("rock")),
            ("rock_N", "n", Some("rock")),
            ("_n", "n", None),
            ("n", "n", None),
            ("rockn", "n", None),
            ("möbel_n", "n", Some("möbel")),
            // `cut` lands inside a multi-byte char (the byte before the term is its tail, not `_`).
            ("石n", "n", None),
            ("a石n", "n", None),
            ("ön", "n", None),
        ] {
            assert_eq!(super::cut_tail(stem, term), want, "{stem} {term}");
        }
    }

    /// Audit 08e-10: set keys fold Unicode (Note BF), so the skin `_wet` join must too.
    #[test]
    fn wet_split_folds_like_set_keys() {
        assert!(super::wet_split("Ärmel_wet", "textures/a/ärmel").is_some());
        assert!(super::wet_split("Ärmel_wet", "textures/a/other").is_none());
    }

    /// The set-base rule shared by the packer and the GUI: a vocabulary term, a §6.1 suffix, neither.
    #[test]
    fn base_of_rule() {
        for (stem, base) in [
            ("rock01_roughness", "rock01"),
            ("rock01_n", "rock01"),
            ("rock01_rmaos", "rock01"),
            ("rock01", "rock01"),
            ("", ""),
            ("Rock01_Roughness", "Rock01"),
            ("Rock01_N", "Rock01"),
            ("_n", "_n"),
        ] {
            assert_eq!(super::base_of(stem), base, "{stem}");
        }
    }
}
