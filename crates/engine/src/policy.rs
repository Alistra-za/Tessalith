//! Resolve (spec §5.2): merge preset, config, rules, analysis and overrides into an immutable ResolvedJob.
//!
//! Precedence (spec §8, lowest first): built-in (`sdc-base`) → preset chain → user config → project config →
//! rule matches (every matching rule of a source, in file order, field by field; sources in the same order;
//! DECISIONS AP10) → analysis facts → the project config's
//! `[files]` entries (DECISIONS N2) → `--set` (unscoped, then sub-type-scoped, then file-scoped, each in
//! command-line order).
use std::fmt::Write as _;
mod target;
use crate::target_file::TargetRules;
use std::sync::OnceLock;
pub use target::availability_with;

use crate::analyse::{Analysis, NORMAL_LEN_TOL};
use crate::codes::{Code, Severity, Warning};
use crate::config::*;
use crate::dds::{resolve_header, ResolvedHeader};
use crate::discover::InputFile;
use crate::group::{vocab_of, TextureSet, Vocab, VocabRole};
use crate::image::SourceInfo;
use crate::overrides::{to_patch, FileScopes, Scope, SetOverride};
use crate::pack::plan::set_is_advanced_skin;
pub use crate::presets::Provenance;
use crate::presets::*;
use crate::suggest::*;
use serde::Deserialize as _;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum AcceptSuggestions {
    None,
    High,
}

pub struct ResolveCtx<'a> {
    /// File limits over the base target. Built-in targets need no further checks.
    pub rules: Option<&'a TargetRules>,
    pub target: Target,
    pub registry: &'a PresetRegistry,
    /// The batch preset.
    pub preset: &'a str,
    pub user_config: Option<&'a ConfigFile>,
    pub project_config: Option<&'a ConfigFile>,
    /// `--set` overrides in command-line order.
    pub overrides: &'a [SetOverride],
    pub accept: AcceptSuggestions,
    /// Codes allowed with `--allow`.
    pub allow: &'a BTreeSet<Code>,
    /// The `[files]` layer and per-file acknowledgements (DECISIONS N2).
    pub files: &'a FileScopes,
    /// M6 (DECISIONS Note S): set key → the set's shader pick. Empty during pass 1 (`NO_SHADERS`).
    pub shaders: &'a BTreeMap<String, crate::shader::ShaderPick>,
    /// M6 Track E (DECISIONS Note U5): `shader::colour_mesh_key` → the alpha property of each scanned shape that uses
    /// the colour member (`BatchRequest::mesh_alpha`). Empty (`NO_MESH_ALPHA`) = no evidence. A key there also means a
    /// scanned mesh uses that file in slot 0 (Note GY6).
    pub mesh_alpha: &'a BTreeMap<String, Vec<crate::shader::MeshAlpha>>,
    /// Note NR9: `edge_evidence::edge_key` → the scanned meshes' clamp mode (`BatchRequest::edge_evidence`). Empty
    /// (`NO_EDGE_EVIDENCE`) = the seam ratio decides every `auto` edge.
    pub edge_evidence: &'a BTreeMap<String, crate::edge_evidence::EdgeEvidence>,
    /// The export folder (`BatchRequest::export_root`, else the output root): where `edge_key` reads an output's path
    /// from.
    pub export: &'a std::path::Path,
}

/// For `ResolveCtx` literals made before the shaders are picked (pass 1, tests, `inspect`).
pub static NO_SHADERS: BTreeMap<String, crate::shader::ShaderPick> = BTreeMap::new();

/// For `ResolveCtx` literals with no mesh evidence (tests).
pub static NO_MESH_ALPHA: BTreeMap<String, Vec<crate::shader::MeshAlpha>> = BTreeMap::new();

/// For `ResolveCtx` literals with no clamp evidence (tests, pack outputs).
pub static NO_EDGE_EVIDENCE: BTreeMap<String, crate::edge_evidence::EdgeEvidence> = BTreeMap::new();

pub struct FileFacts<'a> {
    pub input: &'a InputFile,
    /// Canonical suffix (an alias already mapped to its target, spec §3.7).
    pub suffix: Option<&'a str>,
    /// The suffix alias the file name matched (`group::split_suffix_with`), if any.
    pub alias: Option<&'a str>,
    pub set: &'a TextureSet,
    pub analysis: &'a Analysis,
    pub info: &'a SourceInfo,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubtypeDecision {
    pub subtype: Subtype,
    pub provenance: Provenance,
    /// True only for an explicit `--set`, a rule, or a high-confidence suggestion accepted with
    /// `--accept-suggestions high`.
    pub decided: bool,
    pub suggestions: Vec<Suggestion>,
    /// Note GY1: the name is an unknown suffix alone in its set and nothing decided it (`suggest::unknown_suffix`).
    pub waits: bool,
}

/// A suffix alias in use for one file (spec §3.7, DECISIONS Note G).
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct AliasUse {
    pub alias: String,
    pub canonical: String,
    pub preset: String,
}

/// `(alias, canonical, preset id)` when the file matched an alias the registry knows.
fn alias_parts<'a>(ctx: &ResolveCtx<'a>, f: &FileFacts) -> Option<(String, &'a str, &'a str)> {
    let alias = f.alias?.to_ascii_lowercase();
    let (canonical, preset) = ctx.registry.alias_for(&alias)?;
    Some((alias, canonical, preset))
}

fn alias_use(ctx: &ResolveCtx, f: &FileFacts) -> Option<AliasUse> {
    alias_parts(ctx, f).map(|(alias, c, p)| AliasUse {
        alias,
        canonical: c.to_string(),
        preset: p.to_string(),
    })
}

/// The file's preset chain, root base first: the batch preset's, or for an aliased file the alias preset's
/// (`PresetRegistry::alias_chain`: an alias preset without `base` sits on the target's quality preset).
fn preset_chain<'a>(
    ctx: &ResolveCtx<'a>,
    f: &FileFacts,
) -> Result<Vec<&'a PresetFile>, PresetError> {
    match alias_parts(ctx, f) {
        Some((_, _, p)) => ctx.registry.alias_chain(p, ctx.target),
        None => ctx.registry.chain(ctx.preset),
    }
}

/// The exporter vocabulary term the file name ends in (spec §4.4), if any. Aliases are matched first and never
/// equal a term, so an aliased file has none.
pub fn vocab_for(f: &FileFacts) -> Option<&'static Vocab> {
    if f.alias.is_some() {
        return None;
    }
    vocab_of(
        &f.input
            .rel
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy(),
    )
}

/// Sub-types that read `channels.green_convention` (spec §3.2): the tangent and dual families, not model space. A
/// dual-vector map flips Y on each normal half (Note XI11).
pub fn takes_green(st: Subtype) -> bool {
    st.info().takes_green()
}

/// Case-insensitive glob (Unicode simple lower-casing of the pattern and both paths) over the game path or the
/// input-relative path. A glob without '/' also matches the file name alone, so `file:*.png` and
/// `file:wood01.png` work in any folder.
pub(crate) fn glob_match_input(glob: &str, input: &InputFile) -> bool {
    glob_match_paths(glob, input, false)
}

/// [`glob_match_input`]; `game_path_only` matches the path in the game alone (Note SD1).
fn glob_match_paths(glob: &str, input: &InputFile, game_path_only: bool) -> bool {
    file_glob(glob, &input.rel, &input.game_path, game_path_only)
}

/// Match a --set glob on a planned texture when expanding it to [files] entries.
pub fn matches_file_glob(glob: &str, rel: &std::path::Path, game_path: &str) -> bool {
    file_glob(glob, rel, game_path, false)
}

fn file_glob(glob: &str, rel: &std::path::Path, game_path: &str, game_path_only: bool) -> bool {
    // The cache's hasher counts its hashes under test-hooks (`visits::CountingHasher`): one per map operation.
    #[cfg(feature = "test-hooks")]
    type GlobHasher = std::hash::BuildHasherDefault<crate::visits::CountingHasher>;
    #[cfg(not(feature = "test-hooks"))]
    type GlobHasher = std::collections::hash_map::RandomState;
    thread_local! {
        // shortcut: never evicted; globs come from presets, configs and --set (dozens), so bound it if they ever come
        // from data.
        static GLOBS: std::cell::RefCell<std::collections::HashMap<String, Option<globset::GlobMatcher>, GlobHasher>> =
            Default::default();
    }
    /// An input's folded paths, keyed by the `rel` and `game_path` they were folded from.
    struct Folded {
        rel_from: std::ffi::OsString,
        game_from: String,
        rel: String,
        game: String,
    }
    thread_local! {
        // shortcut: two inputs per thread (a derived job's source and the job are matched against one override in
        // turn); a third interleaved input folds again on every call. Widen if a caller ever interleaves more files.
        static FOLDED: std::cell::RefCell<([Option<Folded>; 2], usize)> = const { std::cell::RefCell::new(([None, None], 0)) };
    }
    FOLDED.with_borrow_mut(|(slots, next)| {
        let at = slots.iter().position(|s| {
            s.as_ref()
                .is_some_and(|l| l.rel_from == rel.as_os_str() && l.game_from == game_path)
        });
        let at = at.unwrap_or_else(|| {
            let i = *next;
            *next = (i + 1) % slots.len();
            slots[i] = Some(Folded {
                rel_from: rel.as_os_str().to_owned(),
                game_from: game_path.to_owned(),
                rel: rel.to_string_lossy().replace('\\', "/").to_lowercase(),
                game: game_path.to_lowercase(),
            });
            i
        });
        let Some(Folded { rel, game, .. }) = &slots[at] else {
            return false;
        };
        let name = rel.rsplit('/').next().unwrap_or_default();
        let test = |m: &Option<globset::GlobMatcher>| {
            m.as_ref().is_some_and(|m| {
                m.is_match(game)
                    || !game_path_only
                        && (m.is_match(rel) || (!glob.contains('/') && m.is_match(name)))
            })
        };
        GLOBS.with_borrow_mut(|c| {
            if let Some(m) = c.get(glob) {
                return test(m);
            }
            test(
                c.entry(glob.to_owned())
                    .or_insert_with(|| compile_glob(glob).ok()),
            )
        })
    })
}

/// The matcher [`glob_match_input`] uses for `glob`, or why it does not compile. Patterns are checked with it where
/// they enter (`parse_set`, `check_preset`, `check_up_front`; audit #7, Note BC), so a typo is an error, never a
/// glob that matches nothing.
pub(crate) fn compile_glob(glob: &str) -> Result<globset::GlobMatcher, String> {
    globset::GlobBuilder::new(&glob.to_lowercase())
        .literal_separator(true)
        .build()
        .map(|g| g.compile_matcher())
        .map_err(|e| format!("bad glob '{glob}': {e}"))
}

fn glob_match(glob: &str, f: &FileFacts) -> bool {
    glob_match_input(glob, f.input)
}

/// `st` is the sub-type being resolved, or `None` while it is being decided: a rule with `match.subtypes` then never
/// matches (DECISIONS Note T2). `alpha` is the alpha content `match.alpha` is compared with (usually
/// `f.analysis.alpha`); `None` = a rule that matches on `alpha`, `source_alpha` or `min_bit_depth` never matches (a
/// packed map's placeholder). `source_alpha` reads `f.info` and `f.analysis`, never `alpha`'s value (Note NC8);
/// `min_bit_depth` reads `f.info.bit_depth` (Note NC9).
pub fn rule_matches(
    m: &RuleMatch,
    f: &FileFacts,
    st: Option<Subtype>,
    alpha: Option<AlphaContent>,
) -> bool {
    source_matches(m, f, st, alpha)
        && m.bc6h_closer.is_none_or(|want| {
            alpha.is_some()
                && f.analysis.trial.is_some_and(|t| {
                    st.is_some_and(|s| t.applies(s))
                        && want == (t.winner != crate::closer::Winner::Bc7)
                })
        })
}

fn source_matches(
    m: &RuleMatch,
    f: &FileFacts,
    st: Option<Subtype>,
    alpha: Option<AlphaContent>,
) -> bool {
    // --ignore-suffixes supplies no physical or game path. Even a catch-all glob can't match.
    if f.input.game_path.is_empty()
        && f.input.path.as_os_str().is_empty()
        && (m.glob.is_some() || m.suffix.is_some() || m.set_has.is_some())
    {
        return false;
    }
    m.glob
        .as_deref()
        .is_none_or(|g| glob_match_paths(g, f.input, m.game_path_only))
        && m.suffix
            .as_deref()
            .is_none_or(|s| f.suffix.unwrap_or("").eq_ignore_ascii_case(s))
        && m.set_has
            .as_deref()
            .is_none_or(|s| f.set.suffixes.contains(&s.to_ascii_lowercase()))
        && m.alpha.is_none_or(|a| Some(a) == alpha)
        && m.source_alpha
            .is_none_or(|s| alpha.is_some() && s.matches(f.info, f.analysis))
        && m.min_bit_depth
            .is_none_or(|d| alpha.is_some() && f.info.bit_depth >= d)
        && (m.subtypes.is_empty() || st.is_some_and(|s| m.subtypes.contains(&s.text_key())))
}

/// Only a matching preset rule may pay for a trial. A later format chosen by hand wins either way.
pub(crate) fn requests_trial(ctx: &ResolveCtx, f: &FileFacts, job: &ResolvedJob) -> bool {
    let st = job.profile.subtype;
    if !st.is_pbr_color() && !crate::ops::encoded_colour(st)
        || (job.profile.alpha.policy == AlphaPolicy::Data
            && f.info.has_alpha
            && !SourceAlpha::Opaque.matches(f.info, f.analysis))
        || !(job.format_from_preset
            || matches!(
                job.provenance.get("format"),
                Some(Provenance::Builtin | Provenance::AnalysisFact(_))
            ))
    {
        return false;
    }
    // Match the effective alpha used by the rules (O1, HR1). source_alpha
    // always uses the original statistics, including for a manual removal.
    let alpha = if st.alpha_from_mesh()
        && f.analysis.alpha == AlphaContent::Varying
        && job.profile.alpha.policy == AlphaPolicy::Remove
        && matches!(
            job.provenance.get("alpha.policy"),
            Some(Provenance::User | Provenance::ProjectFile | Provenance::MeshAlpha)
        ) {
        AlphaContent::None
    } else {
        f.analysis.alpha
    };
    preset_chain(ctx, f).is_ok_and(|chain| {
        chain.iter().any(|p| {
            p.rules.iter().any(|r| {
                r.matcher.bc6h_closer.is_some()
                    && r.subtype.is_none_or(|s| s == st)
                    && source_matches(&r.matcher, f, Some(st), Some(alpha))
            })
        })
    })
}

/// Rule sources in precedence order: the file's preset chain (base first; `preset_chain`), user config,
/// project config.
fn rule_sources<'a>(ctx: &ResolveCtx<'a>, chain: &[&'a PresetFile]) -> Vec<(String, &'a [Rule])> {
    let mut v: Vec<(String, &'a [Rule])> = vec![];
    for p in chain {
        v.push((p.id.clone(), &p.rules));
    }
    if let Some(c) = ctx.user_config {
        v.push(("user".into(), &c.rules));
    }
    if let Some(c) = ctx.project_config {
        v.push(("project".into(), &c.rules));
    }
    v
}

/// Every rule of one source that matches, in file order: they layer field by field, so a later rule overrides only
/// the fields it sets (owner ruling, DECISIONS AP10; the one exception is an HDR format's tag, Note NC9). While layering sub-type `st`, a rule that names another sub-type
/// (`Rule::subtype`) does not match, so a `--set`/`[files]` sub-type drops it (carried fix 3, Note T10). `alpha` as
/// in [`rule_matches`]. The number is the rule's in its file ([`Rule::at`]).
fn matching<'a>(
    rules: &'a [Rule],
    f: &'a FileFacts,
    st: Option<Subtype>,
    alpha: Option<AlphaContent>,
) -> impl Iterator<Item = (usize, &'a Rule)> {
    rules
        .iter()
        .enumerate()
        .filter(move |(_, r)| {
            st.is_none_or(|s| r.subtype.is_none_or(|x| x == s.text_key()))
                && rule_matches(&r.matcher, f, st, alpha)
        })
        .map(|(i, r)| (r.at.unwrap_or(i), r))
}

/// Whether `code` is acknowledged for this file: batch-wide `--allow`, or the file's own `allow`.
pub fn allowed(ctx: &ResolveCtx, f: &FileFacts, code: Code) -> bool {
    if code == Code::FmtTargetForbids {
        return false;
    }
    if ctx.allow.contains(&code) {
        return true;
    }
    if ctx.files.allow.is_empty() {
        return false;
    }
    ctx.files
        .forms_of(f.input)
        .is_some_and(|forms| ctx.files.allows(&forms, code))
}

/// A file's `[files]` match forms, fetched at most once per pass over the overrides (DECISIONS AV3).
type LazyForms<'a> = std::cell::OnceCell<Option<std::borrow::Cow<'a, crate::overrides::KeyForms>>>;

fn path_matches<'a>(
    ctx: &ResolveCtx<'a>,
    forms: &LazyForms<'a>,
    input: &InputFile,
    key: &str,
) -> bool {
    forms
        .get_or_init(|| ctx.files.forms_of(input))
        .as_ref()
        .is_some_and(|m| m.matches(key))
}

fn override_applies<'a>(
    ctx: &ResolveCtx<'a>,
    o: &SetOverride,
    st: Option<Subtype>,
    f: &FileFacts,
    forms: &LazyForms<'a>,
) -> bool {
    match &o.scope {
        Scope::All => true,
        Scope::Subtype(s) => Some(*s) == st.map(Subtype::text_key),
        Scope::File(g) => glob_match(g, f),
        Scope::Path(k) => path_matches(ctx, forms, f.input, k),
        Scope::Set(_) => false,
    }
}

/// A `[files]` entry is `project_file`; a command-line `--set` is `user`.
fn override_provenance(o: &SetOverride) -> Provenance {
    match o.scope {
        Scope::Path(_) => Provenance::ProjectFile,
        _ => Provenance::User,
    }
}

/// Overrides, lowest precedence first: the `[files]` layer, then the command line (unscoped, sub-type, file glob,
/// path), each group in its own order (the sort is stable). DECISIONS N2: the command line always wins. Only the
/// `[files]` entries whose key names `input` are listed (the key index); `forms` caches its match forms.
fn ranked_overrides<'a>(
    ctx: &ResolveCtx<'a>,
    input: &InputFile,
    forms: &LazyForms<'a>,
) -> Vec<&'a SetOverride> {
    visit!(RankedLists, 1);
    let rank = |o: &SetOverride| match o.scope {
        Scope::All => 0,
        Scope::Subtype(_) => 1,
        Scope::File(_) => 2,
        Scope::Path(_) => 3,
        Scope::Set(_) => 4,
    };
    let mut cli: Vec<&SetOverride> = if ctx.files.accepts_overrides(input) {
        ctx.overrides.iter().collect()
    } else {
        vec![]
    };
    cli.sort_by_key(|o| rank(o));
    let mut files = forms
        .get_or_init(|| ctx.files.forms_of(input))
        .as_deref()
        .map_or_else(Vec::new, |m| ctx.files.path_overrides(m));
    files.extend(cli);
    files
}

/// DECISIONS S6: whether a DDS input is re-encoded. The highest-precedence `reencode` override that reaches the
/// file decides: `[files]`, then unscoped, file-glob and path `--set` (a sub-type scope is refused at parse time).
pub fn reencode_requested(ctx: &ResolveCtx, input: &InputFile) -> bool {
    let forms = LazyForms::new();
    ranked_overrides(ctx, input, &forms)
        .into_iter()
        .rev()
        .filter(|o| o.field == crate::overrides::REENCODE_FIELD)
        .find(|o| match &o.scope {
            Scope::All => true,
            Scope::File(g) => glob_match_input(g, input),
            Scope::Path(k) => path_matches(ctx, &forms, input, k),
            Scope::Subtype(_) | Scope::Set(_) => false,
        })
        .is_some_and(|o| o.value == Value::Bool(true))
}
/// The sub-type the highest-precedence `[files]` entry or `--set` gives this input, if any (Note FC13: the analysis
/// hints follow it).
pub fn subtype_override(ctx: &ResolveCtx, input: &InputFile) -> Option<crate::config::Subtype> {
    selector_value(ctx, input, "subtype")
        .and_then(Value::as_str)
        .and_then(|id| ctx.registry.types.resolve(id).ok())
}
/// Whether a `[files]` entry or file-scoped `--set` names this input's sub-type (any value). Trace-debug 2026-10-16
/// #4: a raw map given one is an ordinary file (spec §4.4) and names no packing role.
pub fn subtype_requested(ctx: &ResolveCtx, input: &InputFile) -> bool {
    let forms = LazyForms::new();
    ranked_overrides(ctx, input, &forms).into_iter().any(|o| {
        o.field == "subtype"
            && match &o.scope {
                Scope::All => true,
                Scope::File(g) => glob_match_input(g, input),
                Scope::Path(k) => path_matches(ctx, &forms, input, k),
                Scope::Subtype(_) | Scope::Set(_) => false,
            }
    })
}

/// The value of the per-file selector `field` from the highest-precedence override that reaches `input`
/// (`[files]`, then unscoped, file-glob and path `--set`; a sub-type scope is refused at parse time).
fn selector_value<'a>(ctx: &ResolveCtx<'a>, input: &InputFile, field: &str) -> Option<&'a Value> {
    let forms = LazyForms::new();
    let ranked = ranked_overrides(ctx, input, &forms);
    selector_in(ctx, input, &forms, &ranked, field)
}

/// [`selector_value`] over the already ranked overrides of `input`.
fn selector_in<'a>(
    ctx: &ResolveCtx<'a>,
    input: &InputFile,
    forms: &LazyForms<'a>,
    ranked: &[&'a SetOverride],
    field: &str,
) -> Option<&'a Value> {
    ranked
        .iter()
        .rev()
        .copied()
        .filter(|o| o.field == field)
        .find(|o| match &o.scope {
            Scope::All => true,
            Scope::File(g) => glob_match_input(g, input),
            Scope::Path(k) => path_matches(ctx, forms, input, k),
            Scope::Subtype(_) | Scope::Set(_) => false,
        })
        .map(|o| &o.value)
}

/// A group normal keeps the convention of the image it came from. Look at
/// the source name and its green settings only. The packed output owns the rest.
pub(crate) fn loose_green(ctx: &ResolveCtx, input: &InputFile) -> Option<GreenConvention> {
    let forms = LazyForms::new();
    let ranked = ranked_overrides(ctx, input, &forms);
    let get = |field| selector_in(ctx, input, &forms, &ranked, field);
    if let Some(flip) = get("channels.flip_green").and_then(Value::as_bool) {
        return Some(if flip {
            GreenConvention::Opengl
        } else {
            GreenConvention::Directx
        });
    }
    if let Some(v) = get("channels.green_convention") {
        return serde_json::from_value(v.clone()).ok();
    }
    let stem = input.rel.file_stem()?.to_str()?;
    match crate::group::split_vocab(stem)?.1.role {
        VocabRole::Normal(g) => g,
        _ => None,
    }
}

/// Note DY: what the `helper.*` selectors hand-set for `input`, each field as [`selector_value`] reads its key.
pub fn helper_requested(ctx: &ResolveCtx, input: &InputFile) -> crate::helper::HelperSel {
    use crate::helper::*;
    let forms = LazyForms::new();
    let ranked = ranked_overrides(ctx, input, &forms);
    let v = |field| selector_in(ctx, input, &forms, &ranked, field);
    HelperSel {
        role: v(ROLE_FIELD)
            .and_then(Value::as_str)
            .and_then(HelperRole::parse),
        fills: v(FILLS_FIELD).and_then(fills_value),
        read: v(READ_FIELD).and_then(|r| serde_json::from_value(r.clone()).ok()),
        invert: v(INVERT_FIELD).and_then(Value::as_bool).unwrap_or(false),
    }
}

pub fn decide_subtype(ctx: &ResolveCtx, f: &FileFacts) -> SubtypeDecision {
    decide_subtype_with(ctx, f, false)
}

pub(crate) fn name_suggestions(ctx: &ResolveCtx, f: &FileFacts, may_wait: bool) -> Vec<Suggestion> {
    let mut suggestions = suggest(&SuggestContext {
        target: ctx.target,
        suffix: f.suffix,
        game_path: &f.input.game_path,
        set_suffixes: &f.set.suffixes,
        alpha: f.analysis.alpha,
        is_float: f.info.is_float,
        advanced_skin: set_is_advanced_skin(ctx, f.set, f.input),
        may_wait,
    });
    if let Some((alias, canonical, preset)) = alias_parts(ctx, f) {
        for s in &mut suggestions {
            s.reason = format!(
                "suffix alias _{alias} → _{canonical} (preset {preset}); {}",
                s.reason
            );
        }
        // Spec §3.7: an alias declares the suffix; `_s` keeps its ranked readings (§4.3 item 2).
        if canonical != "s" {
            if let Some(top) = suggestions.first_mut() {
                top.confidence = Confidence::High;
            }
        }
    }
    if let Some(v) = vocab_for(f) {
        apply_vocabulary(&mut suggestions, v);
    }
    suggestions
}

/// [`decide_subtype`] for a file the plugin scanner may name as a GRAS model's diffuse (`resolve_file_with`).
fn decide_subtype_with(ctx: &ResolveCtx, f: &FileFacts, gras_diffuse: bool) -> SubtypeDecision {
    // An invalid chain is reported by `layered_profile`; here it only contributes no rules.
    let chain = preset_chain(ctx, f).unwrap_or_default();
    // Note GY6: a scanned mesh that uses the file in slot 0, or a GRAS model, says it is a diffuse, as a path does.
    let group = ctx.files.group(&f.set.key);
    let slot = ctx.files.bindings(&f.set.key).and_then(|g| g.slot(f.input));
    let mesh_diffuse = group.is_none()
        && slot.is_none()
        && (gras_diffuse
            || crate::shader::colour_mesh_key(&f.input.game_path, &f.input.output, None)
                .is_some_and(|k| ctx.mesh_alpha.contains_key(&k)));
    let may_wait = f.set.members.len() == 1 && !mesh_diffuse;
    let mut suggestions = if slot.is_some() {
        vec![]
    } else {
        name_suggestions(ctx, f, may_wait)
    };
    // Note DV: a set whose chosen shader is Advanced Skin (cs only: elsewhere the pick falls back) reads its diffuse
    // member (no suffix, or `_d`) as `skin_albedo` when plain `diffuse`, written or inferred. A written choice keeps
    // its provenance, so it stays protected from packing; other members and other written sub-types stay. Not while
    // that diffuse is pinned (Note DW1).
    let skin_set =
        matches!(f.suffix, None | Some("d")) && crate::pack::plan::chosen_skin(ctx, f.set);
    let skin = |st: Subtype, provenance: Provenance| match st {
        Subtype::Diffuse if skin_set => (Subtype::SkinAlbedo, provenance),
        _ => (st, provenance),
    };
    // --set subtype (unscoped or file-scoped): the highest-precedence one wins
    let forms = LazyForms::new();
    let set_subtype = ranked_overrides(ctx, f.input, &forms)
        .into_iter()
        .rev()
        .find(|o| o.field == "subtype" && override_applies(ctx, o, None, f, &forms));
    if let Some(o) = set_subtype {
        if let Some(st) = o
            .value
            .as_str()
            .and_then(|id| ctx.registry.types.resolve(id).ok())
        {
            let (subtype, provenance) = skin(st, override_provenance(o));
            return SubtypeDecision {
                subtype,
                provenance,
                decided: true,
                suggestions,
                waits: false,
            };
        }
    }
    // rules: highest-precedence source with a matching rule that names a sub-type. The sub-type is decided by the
    // first matching rule of a source, as before; only the field overrides layer (AP10)
    let type_chain = if slot.is_some() { &[][..] } else { &chain };
    for (src, rules) in rule_sources(ctx, type_chain).into_iter().rev() {
        if let Some((i, r)) = matching(rules, f, None, Some(f.analysis.alpha)).next() {
            if let Some(st) = r.subtype.and_then(|s| ctx.registry.types.bind(s)) {
                let (subtype, provenance) = skin(st, Provenance::Rule(format!("{src}#{i}")));
                return SubtypeDecision {
                    subtype,
                    provenance,
                    decided: true,
                    suggestions,
                    waits: false,
                };
            }
        }
    }
    // DECISIONS DS7: a cube DDS can only be a cubemap (an explicit sub-type above gets CFG-INVALID in `check_profile`).
    if let Some(slot) = slot {
        return SubtypeDecision {
            subtype: slot.st,
            provenance: Provenance::Set,
            decided: true,
            suggestions,
            waits: false,
        };
    }
    if f.analysis.dds_cube {
        return SubtypeDecision {
            subtype: Subtype::Cubemap,
            provenance: Provenance::AnalysisFact("cube-dds".into()),
            decided: true,
            suggestions,
            waits: false,
        };
    }
    // Note DV1: an inferred plain diffuse (`diffuse`, or `pbr_albedo` in a PBR set) of a chosen Advanced Skin set.
    if skin_set
        && suggestions
            .first()
            .is_some_and(|s| s.subtype.is_plain_diffuse())
    {
        return SubtypeDecision {
            subtype: Subtype::SkinAlbedo,
            provenance: Provenance::Shader(crate::shader::Shader::AdvancedSkin.id().into()),
            decided: true,
            suggestions,
            waits: false,
        };
    }
    // S-shader-4: the set's shader re-types a member (eye `_n` → msn, landscape colour → landscape_diffuse).
    if let Some(p) = ctx.shaders.get(&f.set.key) {
        let id = p.shader.id();
        // Note GI (R5): a landscape set's `_noise` is its projected noise, whatever origin the pick has. Note GW1:
        // likewise its `_detail`, `_detailnorm` and `_detail_n` are its detail normal.
        let landscape = matches!(
            p.shader.builtin(),
            Some(crate::shader::Shader::Landscape | crate::shader::Shader::PbrLandscape)
        );
        let retyped = if !landscape {
            None
        } else if suggestions
            .first()
            .is_some_and(|s| s.subtype.is_projected_noise())
        {
            Some(Subtype::ProjectedNoise)
        } else {
            f.suffix
                .is_some_and(crate::group::is_detail_suffix)
                .then_some(Subtype::DetailNormal)
        };
        if let Some(subtype) = retyped {
            return SubtypeDecision {
                subtype,
                provenance: Provenance::Shader(id.into()),
                decided: true,
                suggestions,
                waits: false,
            };
        }
        if let Some((st, why)) = suggestions
            .first()
            .and_then(|s| crate::shader::member_subtype(p.shader.builtin()?, s.subtype))
        {
            if p.provenance == crate::shader::ShaderOrigin::Set {
                return SubtypeDecision {
                    subtype: st,
                    provenance: Provenance::Shader(id.into()),
                    decided: true,
                    suggestions,
                    waits: false,
                };
            }
            suggestions.insert(
                0,
                Suggestion {
                    subtype: st,
                    confidence: Confidence::High,
                    reason: format!("{id} shader ({}): {why}", p.provenance),
                },
            );
        }
    }
    match suggestions.first() {
        Some(s) => {
            let decided = ctx.accept == AcceptSuggestions::High && s.confidence == Confidence::High;
            SubtypeDecision {
                subtype: s.subtype,
                provenance: Provenance::Suggestion,
                decided,
                suggestions,
                waits: false,
            }
        }
        None => SubtypeDecision {
            subtype: Subtype::GenericData,
            provenance: Provenance::Suggestion,
            decided: false,
            suggestions,
            waits: crate::suggest::unknown_suffix(f.suffix, &f.input.game_path, may_wait),
        },
    }
}

/// How specifically a layer patch addresses this file, for `unscoped_filter_falls_back`.
#[derive(Debug, Clone, Copy)]
struct Reach {
    /// 0 = every sub-type (a config's `[defaults]`, unscoped `--set`) or any table or rule of a preset, which is
    /// written for textures its author hasn't seen (Note RC); 1 = this sub-type, 2 = this file.
    level: u8,
}

const GENERIC: Reach = Reach { level: 0 };
const SUBTYPE_TABLE: Reach = Reach { level: 1 };
const FILE: Reach = Reach { level: 2 };

/// The last write of `mips.filter` and of each `mips.alpha_filter` entry: the number of its layer, and its reach.
#[derive(Debug, Default)]
struct FilterWrites {
    layer: u32,
    filter: Option<(u32, Reach)>,
    /// Indexed as [`ALPHA_FILTER_KEYS`].
    alpha: [Option<(u32, Reach)>; 3],
}

impl FilterWrites {
    /// The current layer sets `path`.
    fn note(&mut self, path: &str, reach: Reach) {
        let write = Some((self.layer, reach));
        if path == FILTER_KEY {
            self.filter = write;
        } else if let Some(i) = ALPHA_FILTER_KEYS.iter().position(|k| *k == path) {
            self.alpha[i] = write;
        }
    }

    /// The key that decides the filter of a texture with the finished profile `p`, and its reach (Note NQ5): the entry for
    /// its alpha policy, unless a later layer set `mips.filter` (a tie goes to the entry). An entry that `p` doesn't have
    /// was replaced since, by a value that hid it (Note PV3).
    fn winner(&self, p: &Profile) -> Option<(&'static str, Reach)> {
        let slot = match p.alpha.policy {
            AlphaPolicy::Cutout => Some(0),
            AlphaPolicy::Blend => Some(1),
            AlphaPolicy::CutoutBlend => Some(2),
            AlphaPolicy::Remove | AlphaPolicy::Data => None,
        };
        let held = p.mips.alpha_filter.get(p.alpha.policy).is_some();
        let entry =
            (slot.filter(|_| held)).and_then(|i| Some((self.alpha[i]?, ALPHA_FILTER_KEYS[i])));
        let filter = self.filter.map(|write| (write, FILTER_KEY));
        match (entry, filter) {
            (Some(((at, _), _)), Some(((later, _), _))) if later > at => filter,
            (Some(_), _) => entry,
            (None, _) => filter,
        }
        .map(|((_, reach), key)| (key, reach))
    }
}

/// Where the layers of a profile set what later steps ask about.
#[derive(Debug, Default)]
struct FormatSources {
    filter: FilterWrites,
    /// Note NC5 (P1): the layer `apply` is given is the file's preset chain (a preset's table or rule).
    preset_layer: bool,
    preset: PresetFields,
    /// While the tag is the `n/a` that a rule set together with an HDR format: the tag below it with where that came from.
    hdr_rule: Option<HdrTag<(Provenance, bool)>>,
}

/// Rule names alone can't distinguish config rules from presets named user or project.
#[derive(Debug, Default, Clone, Copy)]
struct PresetFields {
    format: bool,
    header: bool,
    tag: bool,
}

const TAG_KEY: &str = "color.tag";
const TAG_AT: &str = "/color/tag";

fn is_hdr_format(format: Option<&Value>) -> bool {
    format.is_some_and(|f| Format::deserialize(f).is_ok_and(|f| f.is_hdr()))
}

/// A rule's HDR tag falls back to both the value and the source below the pair (Note NC9).
#[derive(Debug)]
struct HdrTag<T> {
    tag: Value,
    owner: Option<T>,
}

impl<T> HdrTag<T> {
    fn note(
        below: &mut Option<Self>,
        doc: &Value,
        owner: impl FnOnce() -> Option<T>,
        patch: &Value,
        rule: bool,
    ) {
        let Some(tag) = patch.pointer(TAG_AT) else {
            return;
        };
        // Consecutive pairs share the fallback below the first.
        if rule && tag.as_str() == Some("n/a") && is_hdr_format(patch.get("format")) {
            if below.is_none() {
                *below = doc.pointer(TAG_AT).map(|tag| Self {
                    tag: tag.clone(),
                    owner: owner(),
                });
            }
        } else {
            *below = None;
        }
    }

    fn restore(below: Option<Self>, doc: &mut Value, set_owner: impl FnOnce(Option<T>)) {
        if let Some(saved) = below.filter(|_| !is_hdr_format(doc.get("format"))) {
            merge_json(doc, &to_patch(TAG_KEY, &saved.tag));
            set_owner(saved.owner);
        }
    }
}

/// Merge matching rules in order and return the index of the rule that supplies the final DDS tag, if any.
pub fn merge_preset_rules<'a>(
    doc: &mut Value,
    rules: impl Iterator<Item = (usize, std::borrow::Cow<'a, Value>)>,
) -> Option<usize> {
    let mut below = None;
    let mut owner = None;
    for (i, patch) in rules {
        HdrTag::note(&mut below, doc, || owner, &patch, true);
        if patch.pointer(TAG_AT).is_some() {
            owner = Some(i);
        }
        merge_json(doc, &patch);
    }
    HdrTag::restore(below, doc, |saved| owner = saved);
    owner
}

fn apply(
    doc: &mut Value,
    prov: &mut BTreeMap<String, Provenance>,
    sources: &mut FormatSources,
    patch: &Value,
    source: Provenance,
    reach: Reach,
) {
    let mut paths = vec![];
    leaf_paths(patch, "", &mut paths);
    HdrTag::note(
        &mut sources.hdr_rule,
        doc,
        || {
            prov.get(TAG_KEY)
                .cloned()
                .map(|from| (from, sources.preset.tag))
        },
        patch,
        matches!(source, Provenance::Rule(_)),
    );
    merge_json(doc, patch);
    sources.filter.layer += 1;
    for p in paths {
        sources.filter.note(&p, reach);
        if p == "format" {
            sources.preset.format = sources.preset_layer;
        } else if p == TAG_KEY {
            sources.preset.tag = sources.preset_layer;
        }
        prov.insert(p, source.clone());
    }
}

const FILTER_KEY: &str = "mips.filter";

/// The `mips.alpha_filter` keys: cutout, blend, cutout_blend.
const ALPHA_FILTER_KEYS: [&str; 3] = [
    "mips.alpha_filter.cutout",
    "mips.alpha_filter.blend",
    "mips.alpha_filter.cutout_blend",
];

/// Note NQ5: the `mips.alpha_filter` entry for the final alpha policy replaces `mips.filter` where it is the
/// [`FilterWrites::winner`], then the key is cleared so profile hashes stay those of a project without it (the DS4
/// pattern). Returns the key that supplied the filter and its layer's reach, by which `unscoped_filter_falls_back`
/// judges it. Runs once per resolved job.
fn alpha_filter_applies(
    p: &mut Profile,
    prov: &mut BTreeMap<String, Provenance>,
    writes: &FilterWrites,
) -> Option<(&'static str, Reach)> {
    let winner = writes.winner(p);
    if let Some((key, _)) = winner.filter(|(key, _)| *key != FILTER_KEY) {
        if let Some(f) = p.mips.alpha_filter.get(p.alpha.policy) {
            p.mips.filter = f;
        }
        if let Some(from) = prov.get(key).cloned() {
            prov.insert(FILTER_KEY.into(), from);
        }
    }
    if !p.mips.alpha_filter.is_empty() {
        p.mips.alpha_filter = AlphaFilters::default();
        prov.retain(|k, _| !k.starts_with("mips.alpha_filter."));
    }
    winner
}

/// The mip filter a preset gives, for the preset editor ([`preset_filter`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresetFilter {
    /// The key that supplied it: `mips.filter`, or the `mips.alpha_filter` entry of the alpha policy.
    pub key: &'static str,
    /// As the preset has it.
    pub filter: MipFilter,
    /// What a texture with this profile uses in its place, and why ([`unscoped_filter_fallback`]).
    pub fallback: Option<(MipFilter, &'static str)>,
}

/// The filter that a job with the profile `p` gets from `patches`, a preset's tables and rules in the order they apply,
/// where nothing above the preset sets one. `p` holds the values they give and the texture's alpha policy.
pub fn preset_filter<'a>(
    p: &Profile,
    patches: impl IntoIterator<Item = &'a Value>,
) -> PresetFilter {
    let mut writes = FilterWrites::default();
    for patch in patches {
        writes.layer += 1;
        let mut paths = vec![];
        leaf_paths(patch, "", &mut paths);
        for path in paths {
            writes.note(&path, GENERIC);
        }
    }
    let mut p = p.clone();
    let key = alpha_filter_applies(&mut p, &mut BTreeMap::new(), &writes)
        .map_or(FILTER_KEY, |(key, _)| key);
    PresetFilter {
        key,
        filter: p.mips.filter,
        fallback: unscoped_filter_fallback(&p),
    }
}

fn config_patches(c: &ConfigFile, st: Subtype) -> Vec<(Reach, &Value)> {
    let mut v = vec![(GENERIC, &c.defaults)];
    if let Some(s) = c.subtypes.get(&st.text_key()) {
        v.push((SUBTYPE_TABLE, s));
    }
    v
}

/// Whether `alpha.policy` was chosen by an explicit layer (spec §5.2): a user or project preset, a config, a
/// rule or `--set`. The hidden base and the built-in presets only carry defaults.
fn alpha_policy_explicit(ctx: &ResolveCtx, prov: &BTreeMap<String, Provenance>) -> bool {
    field_explicit(ctx, prov, "alpha.policy")
}

/// Whether `field` was chosen by an explicit layer (see [`alpha_policy_explicit`]).
pub(crate) fn field_explicit(
    ctx: &ResolveCtx,
    prov: &BTreeMap<String, Provenance>,
    field: &str,
) -> bool {
    match prov.get(field) {
        None | Some(Provenance::Builtin) => false,
        Some(from) => from
            .preset_id()
            .is_none_or(|id| !ctx.registry.is_builtin(id)),
    }
}

/// The profile for sub-type `st` with the source of every field (dotted path → provenance).
///
/// Analysis-derived `alpha.policy = remove` (no alpha, or constant 255 where alpha is optional) applies only
/// where no preset, config or rule set the policy, and regardless of `--accept-suggestions`: it is a fact about
/// the source, not a guess.
pub fn layered_profile(
    ctx: &ResolveCtx,
    f: &FileFacts,
    st: Subtype,
) -> Result<(Profile, BTreeMap<String, Provenance>), PresetError> {
    layered_profile_with(ctx, f, st, LayerMode::Profile, Inherit::Own)
        .map(|(p, prov, ..)| (p, prov))
}

/// `layered_profile` for a packed output whose image does not exist yet (DECISIONS Note M6): `f.analysis` is a
/// placeholder, so rules that match on `alpha`, `source_alpha` or `min_bit_depth` (whatever the value) are ignored. No
/// `check_profile` runs on it, so FMT-BC6H-SOURCE never judges the placeholder's facts; pass two (`finish_recipe`)
/// checks the packed image (Note NC2).
pub fn layered_profile_placeholder(
    ctx: &ResolveCtx,
    f: &FileFacts,
    st: Subtype,
) -> Result<(Profile, BTreeMap<String, Provenance>), PresetError> {
    layered_profile_with(ctx, f, st, LayerMode::Placeholder, Inherit::Own)
        .map(|(p, prov, ..)| (p, prov))
}

/// [`layered_profile_placeholder`] as it reads once no `[files]` entry says `packing.recipe`.
pub(crate) fn placeholder_without_file_recipe(
    ctx: &ResolveCtx,
    f: &FileFacts,
    st: Subtype,
) -> Result<Profile, PresetError> {
    layered_profile_with(ctx, f, st, LayerMode::Placeholder, Inherit::NoFileRecipe).map(|(p, ..)| p)
}

/// The profile, its provenance, the filter dropped by `unscoped_filter_falls_back` (with why), if any, the peak
/// for which `kaiser_range_falls_back` used tent, if it did, the fields chosen by the preset chain (Note NC5),
/// the layered BC1 alpha flag when a BC3 request was stored as BC1 (Note NH6), and the key that supplied
/// `mips.filter`: `mips.filter` or a `mips.alpha_filter.<policy>` entry (Note NQ5), and each entry this job did not take
/// from another sub-type ([`Inherit`]).
type Layered = (
    Profile,
    BTreeMap<String, Provenance>,
    Option<(MipFilter, &'static str)>,
    Option<Peak>,
    PresetFields,
    bool,
    Option<bool>,
    &'static str,
    Vec<(String, Value, Provenance)>,
    Option<(Format, Format)>,
);

/// Applies BC3 colour-only storage after format and alpha are settled. Returns the layered 1-bit-alpha flag
/// when substitution takes place so an authoring projection can recover it for direct BC1 (Note NH).
pub fn resolve_bc3_storage(profile: &mut Profile) -> Option<bool> {
    if profile.format != Format::Bc3
        || profile.alpha.policy != AlphaPolicy::Remove
        || !profile.subtype.info().can_substitute_bc1()
    {
        return None;
    }
    profile.format = Format::Bc1;
    profile.format_requested = Some(Format::Bc3);
    Some(std::mem::take(&mut profile.encoder.bc1_alpha))
}

/// False when `value` (a format id, or a `[format, tag]` pair) names a format that `allowed_encodings` lists for no
/// tag of `st`. A value that does not parse is left to the profile's own error.
fn format_is_allowed_for(target: Target, st: Subtype, value: &Value) -> bool {
    let named = value.as_array().and_then(|a| a.first()).unwrap_or(value);
    serde_json::from_value::<Format>(named.clone()).map_or(true, |f| {
        [ColorTag::Srgb, ColorTag::Unorm, ColorTag::NotApplicable]
            .into_iter()
            .any(|t| pair_allowed(st, target, f, t, false))
    })
}

/// The settings of another sub-type that reach a job, where its own type may refuse them. Each one left out is listed.
#[derive(Clone, Copy)]
enum Inherit<'a> {
    /// None: a setting the type refuses is the user's error.
    Own,
    /// A derived job's source file, of another sub-type (Note IP2): a per-file format that matched that source's own key
    /// and that this job's type forbids is not taken, nor is the tag that went with it.
    Source(&'a InputFile),
    /// Note PP: a normal re-typed because a hair flow is packed into it. Every layer above the built-in presets was
    /// written for the plain normal ([`without_refused`]), whose own job this is: it says what the source image is
    /// ([`take_source_normal`]).
    Filled(&'a ResolvedJob),
    /// The job's own type, without what [files] writes as `packing.recipe`: what is left when a pick takes it away.
    NoFileRecipe,
    LooseGreen(GreenConvention),
}

/// Note PP: `patch` without what the packed hair type `st` refuses: `channels.swizzle`, an `alpha.*` other than the type's
/// own, and a format or a tag it is never written as. Each one is added to `dropped`. So is every `header`, which
/// [`take_headers`] judges once the format is known. `own`: the type's settings in the built-in presets; `None` leaves the
/// patch as it is.
fn without_refused<'a>(
    own: Option<&Value>,
    (target, st): (Target, Subtype),
    patch: &'a Value,
    source: &Provenance,
    dropped: &mut Vec<(String, Value, Provenance)>,
) -> std::borrow::Cow<'a, Value> {
    let mut out = std::borrow::Cow::Borrowed(patch);
    let Some(own) = own else {
        return out;
    };
    let mut paths = vec![];
    leaf_paths(patch, "", &mut paths);
    for path in paths {
        let at = format!("/{}", path.replace('.', "/"));
        let Some(value) = patch.pointer(&at) else {
            continue;
        };
        let refused = match path.as_str() {
            "channels.swizzle" => true,
            "format" => !format_is_allowed_for(target, st, value),
            "color.tag" => serde_json::from_value::<ColorTag>(value.clone()).is_ok_and(|t| {
                !(Format::ALL.into_iter()).any(|f| pair_allowed(st, target, f, t, false))
            }),
            // A value that is no header form stays, for the profile's own error.
            "header" => serde_json::from_value::<HeaderForm>(value.clone()).is_ok(),
            "alpha.keep_hidden_color" => own.pointer(&at).unwrap_or(&Value::Bool(false)) != value,
            p => p.starts_with("alpha.") && own.pointer(&at) != Some(value),
        };
        if !refused {
            continue;
        }
        let (table, key) = at.rsplit_once('/').unwrap_or_default();
        if let Some(Value::Object(m)) = out.to_mut().pointer_mut(table) {
            m.remove(key);
        }
        dropped.push((path, value.clone(), source.clone()));
    }
    out
}

/// Note PP: takes back the `header` of each layer that [`without_refused`] set aside, lowest first, but a legacy one where
/// the final format has no legacy header (BC7 has none, RGBA8 has one). Those stay in `dropped`.
fn take_headers(
    profile: &mut Profile,
    prov: &mut BTreeMap<String, Provenance>,
    dropped: &mut Vec<(String, Value, Provenance)>,
) {
    let has_legacy = resolve_header(profile.format, profile.srgb_tag(), HeaderForm::Legacy)
        == ResolvedHeader::Legacy;
    dropped.retain(|(field, value, from)| {
        if field != "header" {
            return true;
        }
        match serde_json::from_value(value.clone()) {
            Ok(form) if form != HeaderForm::Legacy || has_legacy => {
                profile.header = form;
                prov.insert(field.clone(), from.clone());
                false
            }
            _ => true,
        }
    });
}

enum LayerMode {
    Placeholder,
    Profile,
    Job { read_by_non_pbr: bool },
}

fn layered_profile_with(
    ctx: &ResolveCtx,
    f: &FileFacts,
    st: Subtype,
    mode: LayerMode,
    inherit: Inherit,
) -> Result<Layered, PresetError> {
    // Note PT: every packed or derived output meets the overrides here, under its own name, before `packing.*` can
    // drop its job.
    ctx.files.note_globs(f.input);
    // The alias preset's chain for an aliased file (spec §3.7), else the batch preset's.
    let chain = preset_chain(ctx, f)?;
    let forms = LazyForms::new();
    let mut doc = Value::Object(Map::new());
    let mut prov = BTreeMap::new();
    let mut sources = FormatSources::default();
    let mut dropped_inherited = Vec::new();
    // The type's own settings are complete only with the sub-type tables, which lie above a user preset's `[defaults]`.
    let mut own = None;
    if matches!(inherit, Inherit::Filled(_)) {
        let mut builtin: Vec<_> = (chain.iter().copied())
            .filter(|p| ctx.registry.is_builtin(&p.id))
            .collect();
        let standalone = builtin.is_empty();
        if standalone {
            builtin = ctx.registry.chain(crate::presets::BASE_ID)?;
        }
        let of_type = crate::presets::chain_doc(&builtin, &[], st);
        if standalone {
            // No layer below the preset holds a value for what `without_refused` takes out of it, so the type's own go
            // there: these fields only, as the rest of such a preset is the user's.
            let below = json!({
                "alpha": of_type["alpha"],
                "color": { "tag": of_type["color"]["tag"] },
                "format": of_type["format"],
                "header": of_type["header"],
            });
            let from = Provenance::Builtin;
            apply(&mut doc, &mut prov, &mut sources, &below, from, GENERIC);
        }
        own = Some(of_type);
    }
    let own = own.as_ref();
    for table in PresetRegistry::job_tables(&chain, st) {
        let source = table.provenance();
        // Note NC5: a preset's own table, not the hidden base (`Builtin`).
        sources.preset_layer = source.preset_id().is_some();
        let foreign = own.filter(|_| {
            let id = source.preset_id();
            id.is_some_and(|id| !ctx.registry.is_builtin(id))
        });
        let settings = table.settings(st);
        let patch = without_refused(
            foreign,
            (ctx.target, st),
            &settings,
            &source,
            &mut dropped_inherited,
        );
        apply(&mut doc, &mut prov, &mut sources, &patch, source, GENERIC);
    }
    sources.preset_layer = false;
    for (cfg, source) in [
        (ctx.user_config, Provenance::UserConfig),
        (ctx.project_config, Provenance::ProjectConfig),
    ] {
        if let Some(c) = cfg {
            for (reach, patch) in config_patches(c, st) {
                let settings = if reach.level == 0 {
                    crate::presets::general_settings(st, patch)
                } else {
                    std::borrow::Cow::Borrowed(patch)
                };
                let patch = without_refused(
                    own,
                    (ctx.target, st),
                    &settings,
                    &source,
                    &mut dropped_inherited,
                );
                apply(
                    &mut doc,
                    &mut prov,
                    &mut sources,
                    &patch,
                    source.clone(),
                    reach,
                );
            }
        }
    }
    // M6 Track E (spec §4.3, DECISIONS Note U5): what the meshes that use this colour member say about its alpha.
    let mesh = (st.alpha_from_mesh() && ctx.files.shader_member(&f.set.key, &f.input.path))
        .then(|| crate::shader::colour_mesh_key(&f.input.game_path, &f.input.output, Some(st)))
        .flatten()
        .and_then(|k| ctx.mesh_alpha.get(&k))
        .and_then(|shapes| crate::shader::mesh_alpha_policy(shapes));
    // Owner O1: a varying alpha the meshes drop (and no explicit layer keeps) is opaque colour, so rules match it as
    // alpha `none` (Compact's BC1 rules). Known before the rules: the mesh layer itself is applied below. A rule that
    // sets the policy, matched on the source's real alpha, is explicit and keeps the mesh out (fix round 1).
    // Note HR1: a winning `[files]` or `--set` `remove` on such a file is opaque colour to the rules too.
    let placeholder = matches!(mode, LayerMode::Placeholder);
    let real_alpha = (!placeholder).then_some(f.analysis.alpha);
    let ranked = ranked_overrides(ctx, f.input, &forms);
    let override_remove = st.alpha_from_mesh()
        && f.analysis.alpha == AlphaContent::Varying
        && ranked
            .iter()
            .rev()
            .find(|o| o.field == "alpha.policy" && override_applies(ctx, o, Some(st), f, &forms))
            .is_some_and(|o| o.value == "remove");
    let mesh_remove = f.analysis.alpha == AlphaContent::Varying
        && matches!(mesh, Some((AlphaPolicy::Remove, _)))
        && !alpha_policy_explicit(ctx, &prov)
        && !ranked
            .iter()
            .any(|o| o.field == "alpha.policy" && override_applies(ctx, o, Some(st), f, &forms))
        && !rule_sources(ctx, &chain).into_iter().any(|(_, rules)| {
            matching(rules, f, Some(st), real_alpha)
                .any(|(_, r)| r.overrides.pointer("/alpha/policy").is_some())
        });
    let rule_alpha = real_alpha.map(|a| {
        if mesh_remove || override_remove {
            AlphaContent::None
        } else {
            a
        }
    });
    // Note NC5: `rule_sources` lists the chain's presets first, so their rules are known by position, never by the
    // source's name (a preset may be called `project` or `user`).
    let mut config_encoder_rules = Vec::new();
    for (n, (src, rules)) in rule_sources(ctx, &chain).into_iter().enumerate() {
        sources.preset_layer = n < chain.len();
        let reach = if sources.preset_layer { GENERIC } else { FILE };
        for (i, r) in matching(rules, f, Some(st), rule_alpha) {
            if ctx.rules.is_some() {
                if r.overrides.get("header").is_some() {
                    sources.preset.header = sources.preset_layer;
                }
                // All matching config rules come after all preset rules (AP10).
                if !sources.preset_layer && r.overrides.get("encoder").is_some() {
                    config_encoder_rules.push(&r.overrides);
                }
            }
            let source = Provenance::Rule(format!("{src}#{i}"));
            let patch = without_refused(
                own,
                (ctx.target, st),
                &r.overrides,
                &source,
                &mut dropped_inherited,
            );
            apply(&mut doc, &mut prov, &mut sources, &patch, source, reach);
        }
    }
    sources.preset_layer = false;
    if !st.is_custom() && !alpha_policy_explicit(ctx, &prov) {
        if let Some((policy, Confidence::High, _)) =
            suggest_alpha(st, f.analysis.alpha, near_binary(f.analysis))
        {
            let value = serde_json::to_value(policy).expect("AlphaPolicy serialises");
            apply(
                &mut doc,
                &mut prov,
                &mut sources,
                &to_patch("alpha.policy", &value),
                Provenance::Analysis,
                GENERIC,
            );
        }
    }
    // DECISIONS AH2: complex material parallax defaults on only for an alpha that really varies (a height map). Any
    // constant alpha (0, 128, 255) and Note L's near-opaque noise (classed Constant255) is off.
    if st.is_complex_material() && !field_explicit(ctx, &prov, "alpha.parallax") {
        let a = &f.analysis;
        let (on, fact) = match a.alpha {
            AlphaContent::None => (false, "no-alpha"),
            AlphaContent::Varying if a.channels[3].min < a.channels[3].max => {
                (true, "varying-alpha")
            }
            _ => (false, "constant-alpha"),
        };
        apply(
            &mut doc,
            &mut prov,
            &mut sources,
            &to_patch("alpha.parallax", &json!(on)),
            Provenance::AnalysisFact(fact.into()),
            GENERIC,
        );
    }
    if st.is_skin_detail() {
        skin_detail_form(ctx, f, &mut doc, &mut prov, &mut sources);
    }
    // M6 Track E (spec §4.3, DECISIONS Note U7): the mesh evidence, only where no explicit layer and no analysis fact
    // (a source without varying alpha) chose the policy; it is explicit itself, so the shader default below never
    // overwrites it and the alpha question is not asked.
    if let Some((policy, threshold)) = mesh.filter(|_| !alpha_policy_explicit(ctx, &prov)) {
        let value = serde_json::to_value(policy).expect("AlphaPolicy serialises");
        apply(
            &mut doc,
            &mut prov,
            &mut sources,
            &to_patch("alpha.policy", &value),
            Provenance::MeshAlpha,
            GENERIC,
        );
        if let Some(t) = threshold.filter(|_| !field_explicit(ctx, &prov, "alpha.threshold")) {
            apply(
                &mut doc,
                &mut prov,
                &mut sources,
                &to_patch("alpha.threshold", &json!(t)),
                Provenance::MeshAlpha,
                GENERIC,
            );
        }
    }
    // X12: complex grass is cutout (owner's mods: 159 of 193 loose grass diffuses); the bottom half stays data
    // (grass::half_profile). Mesh evidence and any explicit layer above already chose the policy.
    if st.is_complex_grass()
        && f.analysis.alpha == AlphaContent::Varying
        && !alpha_policy_explicit(ctx, &prov)
    {
        apply(
            &mut doc,
            &mut prov,
            &mut sources,
            &to_patch("alpha.policy", &json!(AlphaPolicy::Cutout)),
            Provenance::Builtin,
            GENERIC,
        );
    }
    if let Some(p) = ctx.shaders.get(&f.set.key) {
        if let Some(shader) = p.shader.builtin() {
            shader_layer(ctx, shader, st, &mut doc, &mut prov, &mut sources);
        }
    }
    if let Inherit::LooseGreen(g) = inherit {
        apply(
            &mut doc,
            &mut prov,
            &mut sources,
            &to_patch("channels.green_convention", &json!(g)),
            Provenance::Source("normal image".into()),
            GENERIC,
        );
    }
    // Spec §4.4: `_normalgl`/`_normaldx` state the green convention, a fact at the analysis position (--set wins).
    if let Some(Vocab {
        term,
        role: VocabRole::Normal(Some(g)),
    }) = vocab_for(f).filter(|_| ctx.files.group(&f.set.key).is_none())
    {
        if takes_green(st) {
            let value = serde_json::to_value(g).expect("GreenConvention serialises");
            apply(
                &mut doc,
                &mut prov,
                &mut sources,
                &to_patch("channels.green_convention", &value),
                Provenance::Suffix(term.to_string()),
                GENERIC,
            );
        }
    }
    let own_scope = |o: &SetOverride| matches!(o.scope, Scope::File(_) | Scope::Path(_));
    let overrides: Vec<&SetOverride> = ranked
        .into_iter()
        .filter(|o| o.field != "subtype" && !crate::overrides::is_selector(&o.field))
        .filter(|o| {
            !(matches!(inherit, Inherit::NoFileRecipe)
                && matches!(o.scope, Scope::Path(_))
                && o.field == crate::overrides::RECIPE_FIELD)
        })
        .collect();
    // Note IP2: a derived job reads its source's per-file entries, whose format is the source type's (a BC5
    // `pbr_normal`'s), so one this job's own type forbids is not inherited, and neither is a tag the preset's format
    // cannot take (BC6H's `n/a`).
    let source_forms = LazyForms::new();
    let source_facts = match inherit {
        Inherit::Source(input) => Some(FileFacts {
            input,
            suffix: f.suffix,
            alias: f.alias,
            set: f.set,
            analysis: f.analysis,
            info: f.info,
        }),
        Inherit::Own | Inherit::Filled(_) | Inherit::NoFileRecipe | Inherit::LooseGreen(_) => None,
    };
    let from_source = |o: &SetOverride| {
        own_scope(o)
            && source_facts
                .as_ref()
                .is_some_and(|s| override_applies(ctx, o, Some(st), s, &source_forms))
    };
    let drops_format = overrides.iter().any(|o| {
        o.field == "format"
            && from_source(o)
            && override_applies(ctx, o, Some(st), f, &forms)
            && !format_is_allowed_for(ctx.target, st, &o.value)
    });
    for o in overrides {
        if override_applies(ctx, o, Some(st), f, &forms) {
            let reach = match o.scope {
                Scope::All => GENERIC,
                Scope::Subtype(_) => SUBTYPE_TABLE,
                Scope::File(_) | Scope::Path(_) => FILE,
                Scope::Set(_) => unreachable!("set scopes never apply to a file"),
            };
            if from_source(o) {
                let drop = match o.field.as_str() {
                    "format" => !format_is_allowed_for(ctx.target, st, &o.value),
                    "color.tag" => {
                        let kept = doc.get("format").cloned().unwrap_or_default();
                        drops_format
                            && serde_json::from_value::<(Format, ColorTag)>(json!([kept, o.value]))
                                .is_ok_and(|(f, t)| !pair_allowed(st, ctx.target, f, t, false))
                    }
                    _ => false,
                };
                if drop {
                    dropped_inherited.push((
                        o.field.clone(),
                        o.value.clone(),
                        override_provenance(o),
                    ));
                    continue;
                }
            }
            let (patch, source) = (to_patch(&o.field, &o.value), override_provenance(o));
            let patch = without_refused(
                own,
                (ctx.target, st),
                &patch,
                &source,
                &mut dropped_inherited,
            );
            apply(&mut doc, &mut prov, &mut sources, &patch, source, reach);
        }
    }
    if st.is_cubemap() {
        cube_style_layer(ctx, &mut doc, &mut prov, &mut sources);
    }
    HdrTag::restore(sources.hdr_rule.take(), &mut doc, |owner| {
        match owner {
            Some((from, preset)) => {
                sources.preset.tag = preset;
                prov.insert(TAG_KEY.into(), from)
            }
            None => prov.remove(TAG_KEY),
        };
    });
    let mut profile = finish_profile(doc, ctx.target, st)?;
    profile.category = st.category();
    // A manual HDR format still needs the paired tag of the eligible preset
    // rule even though the explicit pick skips the comparison (NC9, XJ2).
    if profile.format.is_hdr()
        && !sources.preset.format
        && (sources.preset.tag || !field_explicit(ctx, &prov, TAG_KEY))
        && !placeholder
    {
        for preset in &chain {
            for (i, rule) in preset.rules.iter().enumerate() {
                if rule.matcher.bc6h_closer == Some(true)
                    && rule.subtype.is_none_or(|s| s == st)
                    && rule.overrides.pointer(TAG_AT).and_then(Value::as_str) == Some("n/a")
                    && is_hdr_format(rule.overrides.get("format"))
                    && source_matches(&rule.matcher, f, Some(st), rule_alpha)
                {
                    profile.color.tag = ColorTag::NotApplicable;
                    sources.preset.tag = true;
                    prov.insert(
                        TAG_KEY.into(),
                        Provenance::Rule(format!("{}#{}", preset.id, rule.at.unwrap_or(i))),
                    );
                }
            }
        }
    }
    // Note PP: alpha is flow Y, so un-premultiplying an EXR would divide both vectors by it. `sdc-base` sets the field, so
    // only a layer above it can have cleared it. First, because the checks below read how the source loads.
    if st.info().requires_straight_exr() && !profile.alpha.exr_straight {
        const FIELD: &str = "alpha.exr_straight";
        profile.alpha.exr_straight = true;
        if let Some(from) = prov.insert(FIELD.into(), Provenance::Builtin) {
            dropped_inherited.push((FIELD.into(), json!(false), from));
        }
    }
    // S6 also covers a self-bake, which the mip builder reads directly from the profile.
    if st.is_custom() && f.input.kind == crate::discover::InputKind::Dds && profile.bakes_variance()
    {
        profile.mips.variance_bake = Some(false);
    }
    if st.info().normal_ag() && profile.alpha.exact_opaque {
        profile.alpha.exact_opaque = false;
        let field = "alpha.exact_opaque";
        if let Some(from) = prov.insert(field.into(), Provenance::Builtin) {
            dropped_inherited.push((field.into(), json!(true), from));
        }
    }
    if own.is_some() {
        take_headers(&mut profile, &mut prov, &mut dropped_inherited);
    }
    emissive_hdr_choice(ctx, &mut profile, &mut prov, f);
    // Note NC5: the one later writer of `format` outside `apply`: an analysis fact is no preset's choice.
    if matches!(prov.get("format"), Some(Provenance::AnalysisFact(_))) {
        sources.preset.format = false;
    }
    // Give the shader its BC5 default before a target can replace the preset's BC7.
    if matches!(
        mode,
        LayerMode::Job {
            read_by_non_pbr: false
        }
    ) && default_bc5_normal(ctx, f, &mut profile, &mut prov)
    {
        sources.preset.format = false;
    }
    let replacement = ctx
        .rules
        .and_then(|rules| target::apply_rules(rules, &mut profile, &prov, sources.preset));
    let bc1_alpha_before_storage = resolve_bc3_storage(&mut profile);
    if replacement.is_some() {
        target::reset_unused_encoder_fields(&mut profile, &prov, &config_encoder_rules);
    }
    // Note FM43: a built-in preset's `perceptual` default (vanilla diffuse) yields to data alpha, which would refuse it
    // (FMT-PERCEPTUAL-DATA); an explicit `perceptual = true` is kept and reported.
    if profile.encoder.perceptual
        && profile.alpha.policy == AlphaPolicy::Data
        && (!field_explicit(ctx, &prov, "encoder.perceptual")
            // Backlog T9: a built-in preset's own rule (`vanilla-compact#0`) is a default too.
            || matches!(prov.get("encoder.perceptual"),
                Some(Provenance::Rule(src)) if ctx.registry.is_builtin(src.split_once('#').map_or(src.as_str(), |(id, _)| id))))
    {
        profile.encoder.perceptual = false;
    }
    float_source_is_linear(ctx, &mut profile, &mut prov, f);
    if let Some(t) = f.analysis.trial.filter(|t| t.applies(st)) {
        let winner = if t.winner == crate::closer::Winner::Bc7 {
            Format::Bc7
        } else {
            Format::Bc6hUf16
        };
        if profile.format == winner
            && chain.iter().any(|p| {
                p.rules.iter().any(|r| {
                    r.matcher.bc6h_closer.is_some()
                        && r.overrides.get("format").is_some()
                        && r.subtype.is_none_or(|s| s == st)
                        && source_matches(&r.matcher, f, Some(st), rule_alpha)
                })
            })
            && (sources.preset.format
                || matches!(
                    prov.get("format"),
                    Some(Provenance::Builtin | Provenance::AnalysisFact(_))
                ))
        {
            prov.insert(
                "format.choice".into(),
                Provenance::AnalysisFact(t.winner.reason().into()),
            );
        }
    }
    // Spec §3.2, §5.4: a stated OpenGL convention is flipped to DirectX in Preprocess (Task 28 reads flip_green). An
    // explicit `flip_green` wins; `resolve_decided` reports a contradiction as CFG-GREEN-CONFLICT (carried fix 4).
    let flip_green_forced = field_explicit(ctx, &prov, "channels.flip_green");
    if takes_green(st)
        && profile.channels.green_convention == Some(GreenConvention::Opengl)
        && !flip_green_forced
    {
        profile.channels.flip_green = true;
        if let Some(src) = prov.get("channels.green_convention").cloned() {
            prov.insert("channels.flip_green".into(), src);
        }
    }
    // Trace-debug 2026-10-16 #5: a BC5 or RG8 source decodes with B = 0 (Z = -1), which the clamp in Preprocess would
    // turn into a sideways vector. Rebuild Z from X and Y, as for any two-channel normal, unless the user set it.
    let two_channel = f
        .analysis
        .dds_dxgi
        .and_then(crate::dds::from_dxgi)
        .is_some_and(|d| {
            matches!(
                d,
                crate::dds::DdsPixelFormat::Bc5 | crate::dds::DdsPixelFormat::Rg8
            )
        });
    if takes_green(st) && two_channel && !field_explicit(ctx, &prov, "channels.reconstruct_z") {
        profile.channels.reconstruct_z = true;
        prov.insert(
            "channels.reconstruct_z".into(),
            Provenance::AnalysisFact("two-channel-dds".into()),
        );
    }
    // DECISIONS DS4: only a cubemap reads `cubemap`, so another sub-type keeps the default (and its hash).
    if !st.is_cubemap() && !profile.cubemap.is_default() {
        profile.cubemap = CubemapSpec::default();
        prov.retain(|k, _| !k.starts_with("cubemap."));
    }
    let filter_from = alpha_filter_applies(&mut profile, &mut prov, &sources.filter);
    // Note NQ9: read from older projects and ignored; the provenance stays so the plan can name where it was set.
    if prov.contains_key("mips.anti_ringing") {
        profile.mips.anti_ringing = false;
    }
    // Note PU: retired the same way; every layer chain sets it.
    profile.mips.normal = NormalMips::Renormalize;
    // Last: `filter_allowed` reads the final format, content, category and alpha policy.
    let dropped = unscoped_filter_falls_back(&mut profile, &mut prov, filter_from);
    // Note LZ2: then the image, so an unscoped Kaiser the profile may use is judged too. A packed output's placeholder
    // facts are no image yet; its job is judged on the assembled image when `resolve_decided` runs again.
    let range = if placeholder {
        None
    } else {
        kaiser_range_falls_back(&mut profile, &mut prov, f.analysis)
    };
    Ok((
        profile,
        prov,
        dropped,
        range,
        sources.preset,
        flip_green_forced,
        bc1_alpha_before_storage,
        filter_from.map_or(FILTER_KEY, |(key, _)| key),
        dropped_inherited,
        replacement,
    ))
}

/// DECISIONS DS4: a cubemap's `cubemap.style` fills `face_size`, `format`, `blur` (and `saturation`) where no
/// explicit layer set them, and the tag is UNORM unless set explicitly (an explicit sRGB is refused by
/// `encoding_warnings`).
fn cube_style_layer(
    ctx: &ResolveCtx,
    doc: &mut Value,
    prov: &mut BTreeMap<String, Provenance>,
    sources: &mut FormatSources,
) {
    let style = doc
        .pointer("/cubemap/style")
        .and_then(|v| serde_json::from_value::<CubeStyle>(v.clone()).ok());
    let mut fill = |field: &str, value: Value| {
        if !field_explicit(ctx, prov, field) {
            let patch = to_patch(field, &value);
            apply(
                doc,
                prov,
                sources,
                &patch,
                Provenance::Builtin,
                SUBTYPE_TABLE,
            );
        }
    };
    if let Some(style) = style {
        let (size, format, blur, saturation) = match style {
            CubeStyle::VanillaMetal => (32, Format::Bc1, 0.6, Some(0.8)),
            CubeStyle::Room => (128, Format::Bc1, 0.35, None),
            CubeStyle::Eye => (256, Format::Bc7, 0.35, None),
            CubeStyle::Hd => (512, Format::Bc7, 0.1, None),
        };
        fill("cubemap.face_size", json!(size));
        fill("format", json!(format));
        fill("cubemap.blur", json!(blur));
        if let Some(s) = saturation {
            fill("cubemap.saturation", json!(s));
        }
    }
    fill("color.tag", json!(ColorTag::Unorm));
}

/// DECISIONS S-mips-13 (owner, 2026-10-11): a non-box `mips.filter` this profile may not use
/// ([`crate::filter::filter_allowed`]) becomes box when the layer that supplied it (`from`) was unscoped (an unscoped
/// `--set`, a config's `[defaults]`) or a preset's, whatever table or rule (Note RC); `resolve_decided` reports it as
/// CFG-FILTER-IGNORED (Info). Set by the user at sub-type or file scope (a config's `[subtypes.<st>]`, a sub-type- or
/// file-scoped `--set`, a config's rule, `[files]`) it is kept and `check_profile` reports CFG-INVALID. Returns the
/// dropped filter and why.
fn unscoped_filter_falls_back(
    p: &mut Profile,
    prov: &mut BTreeMap<String, Provenance>,
    from: Option<(&'static str, Reach)>,
) -> Option<(MipFilter, &'static str)> {
    let (to, why) = unscoped_filter_fallback(p)?;
    if from?.1.level != GENERIC.level {
        return None;
    }
    let dropped = p.mips.filter;
    p.mips.filter = to;
    prov.insert("mips.filter".into(), Provenance::Fallback);
    Some((dropped, why))
}

/// The filter a profile uses in place of its `mips.filter` when an unscoped layer or a preset set it and the profile
/// may not use it (S-mips-13, Note RC), with why: box when [`crate::filter::filter_allowed`] refuses it, else `None`.
/// It reads the profile alone (format, content, category, alpha policy), so the preset editor shows it without a file
/// (Note NC9).
pub fn unscoped_filter_fallback(p: &Profile) -> Option<(MipFilter, &'static str)> {
    let why = crate::filter::filter_allowed(p).err()?;
    Some((MipFilter::Box, why))
}

/// The provenance key beside `mips.filter` that holds where a Kaiser came from when the range rule replaced it with
/// tent ([`kaiser_range_falls_back`]); absent otherwise. `mips.filter` itself then reads `Fallback`.
pub const FILTER_REPLACED: &str = "mips.filter.replaced";

/// The largest RGB value a job would filter (Note LZ2): a finite value, or a non-finite sample in a channel it reads.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Peak {
    Value(f32),
    NonFinite,
}

/// Note LZ2 (owner, 2026-11-28): Kaiser on an HDR format (BC6H, RGBA16F) needs every RGB value it filters within
/// [0, 1]; for an image above 1, or with a non-finite sample, the profile uses tent (`Provenance::Fallback`) and
/// `resolve_decided` reports the peak as CFG-FILTER-RANGE. Acts only on a Kaiser that `filter_allowed` lets the
/// profile use. The peak is Analyse's, from its one pass over the image as the conversion loads it ([`rgb_peak`]),
/// taken before any resize, which picks its filter from this same profile. Runs once per resolved job and reads no
/// pixel.
fn kaiser_range_falls_back(
    p: &mut Profile,
    prov: &mut BTreeMap<String, Provenance>,
    a: &Analysis,
) -> Option<Peak> {
    if p.mips.filter != MipFilter::Kaiser
        || !crate::ops::domain_for(p).is_hdr()
        || crate::filter::filter_allowed(p).is_err()
    {
        return None;
    }
    let peak = rgb_peak(p, a);
    if matches!(peak, Peak::Value(v) if v <= 1.0) {
        return None;
    }
    // The Kaiser stays authored where it was set: a file's own entry keeps its reset (Note LZ2).
    if let Some(was) = prov.get("mips.filter").cloned() {
        prov.insert(FILTER_REPLACED.into(), was);
    }
    p.mips.filter = MipFilter::Tent;
    prov.insert("mips.filter".into(), Provenance::Fallback);
    Some(peak)
}

/// The peak of the three RGB output lanes. A channel's maximum is `Analysis::channels`, or for an EXR read straight
/// (`alpha.exr_straight`) the stored maxima `Analysis::exr_stored`; a channel with a non-finite sample is
/// [`Peak::NonFinite`]. Without `channels.swizzle` the lanes read R, G and B. With one, each of its first three
/// characters: `r`, `g`, `b` that channel; `a` the alpha maximum when alpha is kept, else 1 (Preprocess sets a removed
/// alpha to 1 before it swizzles); `1` gives 1 and `0` (or no character) 0.
fn rgb_peak(p: &Profile, a: &Analysis) -> Peak {
    let (max, nonfinite) = match a.exr_stored {
        Some(s) if p.alpha.exr_straight => (s.max, s.nonfinite),
        _ => (
            [a.channels[0].max, a.channels[1].max, a.channels[2].max],
            [a.nonfinite[0], a.nonfinite[1], a.nonfinite[2]],
        ),
    };
    let channel = |c: usize| {
        if nonfinite[c] > 0 {
            Peak::NonFinite
        } else {
            Peak::Value(max[c])
        }
    };
    let lane = |l: char| match l {
        'r' => channel(0),
        'g' => channel(1),
        'b' => channel(2),
        'a' if p.alpha.policy == AlphaPolicy::Remove => Peak::Value(1.0),
        'a' if a.nonfinite[3] > 0 => Peak::NonFinite,
        'a' => Peak::Value(a.channels[3].max),
        '0' => Peak::Value(0.0),
        _ => Peak::Value(1.0),
    };
    let lanes = match &p.channels.swizzle {
        Some(s) => {
            let mut chars = s.chars();
            [(); 3].map(|_| chars.next().unwrap_or('0'))
        }
        None => ['r', 'g', 'b'],
    };
    lanes
        .into_iter()
        .map(lane)
        .fold(Peak::Value(f32::NEG_INFINITY), |acc, l| match (acc, l) {
            (Peak::Value(x), Peak::Value(y)) => Peak::Value(x.max(y)),
            _ => Peak::NonFinite,
        })
}

/// `v` (above 1) to 3 significant digits with trailing zeros dropped (1.5, 4, 65500). A value that would round to 1
/// keeps its shortest exact form, so the note never says the image peaks at 1.
fn three_digits(v: f32) -> String {
    let x = f64::from(v);
    let digits = x.abs().log10().floor() as i32;
    let decimals = (2 - digits).max(0) as usize;
    let scale = 10f64.powi(digits - 2);
    let mut s = format!("{:.decimals$}", (x / scale).round() * scale);
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if s.parse::<f64>().is_ok_and(|r| r <= 1.0) {
        return v.to_string();
    }
    s
}

/// The CFG-FILTER-RANGE notice (Note LZ2): the peak as the message gives it, also in `data.peak` (a number, or
/// "non-finite").
fn filter_range_notice(peak: Peak) -> Warning {
    let (x, value) = match peak {
        Peak::Value(v) => {
            let s = three_digits(v);
            let n = s.parse::<f64>().map_or(Value::Null, |n| json!(n));
            (s, n)
        }
        Peak::NonFinite => ("a non-finite value".to_string(), json!("non-finite")),
    };
    Warning::new(
        Code::CfgFilterRange,
        format!("Kaiser needs values within 0-1; this image peaks at {x}; used tent"),
    )
    .with_data(json!({ "filter": MipFilter::Kaiser, "used": MipFilter::Tent, "peak": value }))
}

/// Carried fix 4 (DECISIONS Note T10): an explicit `channels.flip_green` that contradicts the resolved
/// `green_convention` (OpenGL needs the flip, DirectX does not). The explicit field is kept.
fn green_conflict(
    ctx: &ResolveCtx,
    p: &Profile,
    prov: &BTreeMap<String, Provenance>,
) -> Option<Warning> {
    let convention = p.channels.green_convention?;
    if !takes_green(p.subtype) || !field_explicit(ctx, prov, "channels.flip_green") {
        return None;
    }
    let wants = convention == GreenConvention::Opengl;
    (p.channels.flip_green != wants).then(|| {
        let id = serde_json::to_value(convention).unwrap_or_default();
        Warning::new(
            Code::CfgGreenConflict,
            format!(
                "channels.flip_green = {} contradicts green_convention = {} (from {}); flip_green is kept",
                p.channels.flip_green,
                id.as_str().unwrap_or("?"),
                prov.get("channels.green_convention")
                    .map_or("builtin".to_string(), ToString::to_string)
            ),
        )
        .with_data(json!({ "flip_green": p.channels.flip_green, "convention": convention }))
    })
}

/// The CFG-FILTER-IGNORED notice (S-mips-13): the owner's line, plus the reason when the texture is a colour map.
fn filter_ignored_notice(
    p: &Profile,
    f: &FileFacts,
    (dropped, why): (MipFilter, &str),
    key: &str,
) -> Warning {
    let id = serde_json::to_value(dropped).unwrap_or_default();
    let id = id.as_str().unwrap_or("?");
    let file = if f.input.game_path.is_empty() && f.input.path.as_os_str().is_empty() {
        "this texture".into()
    } else {
        f.input
            .rel
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    };
    let mut msg = format!("{key} = {id} only affects colour maps; {file} uses box");
    // A cutout, linear or HDR colour map is a colour map: say what bars the filter there.
    if matches!(p.category, Category::Color | Category::Hdr) {
        msg = format!("{msg}: {why}");
    }
    Warning::new(Code::CfgFilterIgnored, msg)
        .with_data(json!({ "filter": dropped, "used": MipFilter::Box, "reason": why }))
}

/// A provenance id as the layer a user knows it by (CFG-KEY-IGNORED, CFG-INHERIT-DROPPED).
pub(crate) fn layer_label(id: &str) -> String {
    match id {
        "project_config" => "sdc.toml".to_string(),
        "project_file" => "the texture's own [files] entry".to_string(),
        "user_config" => "your config.toml".to_string(),
        "user" => "the command line".to_string(),
        other => {
            let category = other.strip_prefix("category:");
            match category.and_then(|named| named.split_once(':')) {
                Some((c, preset)) => format!("preset {preset} [categories.{c}]"),
                None => other.replace(':', " "),
            }
        }
    }
}

/// The CFG-INHERIT-DROPPED notice (Note NR8): a job left out a setting made for another sub-type ([`Inherit`]).
fn inherit_dropped_notice((field, value, from): (String, Value, Provenance)) -> Warning {
    let shown = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_string);
    Warning::new(
        Code::CfgInheritDropped,
        format!(
            "`{field} = {shown}` from {} is not carried to this output",
            layer_label(&from.to_string())
        ),
    )
    .with_data(json!({ "field": field, "value": value, "from": from.to_string() }))
}

/// M6 spec §5: the shader's member defaults, written only where the field still holds a built-in value.
fn shader_layer(
    ctx: &ResolveCtx,
    shader: crate::shader::Shader,
    st: Subtype,
    doc: &mut Value,
    prov: &mut BTreeMap<String, Provenance>,
    sources: &mut FormatSources,
) {
    for (field, value) in crate::shader::member_defaults(shader, st) {
        if field == "format"
            && ctx.rules.is_some()
            && !ctx.allows_format(Format::deserialize(&value).expect("shader format"))
        {
            continue;
        }
        if !field_explicit(ctx, prov, field) {
            apply(
                doc,
                prov,
                sources,
                &to_patch(field, &value),
                Provenance::Shader(shader.id().into()),
                GENERIC,
            );
        }
    }
}

/// Every target that offers skin detail supports BC5 for an opaque map.
fn skin_detail_form(
    ctx: &ResolveCtx,
    f: &FileFacts,
    doc: &mut Value,
    prov: &mut BTreeMap<String, Provenance>,
    sources: &mut FormatSources,
) {
    let opaque = !f.info.has_alpha
        || f.analysis.alpha_hist.eq255
            == u64::from(f.analysis.width) * u64::from(f.analysis.height);
    if opaque && !field_explicit(ctx, prov, "format") {
        apply(
            doc,
            prov,
            sources,
            &to_patch("format", &json!("bc5")),
            Provenance::AnalysisFact("skin-detail-opaque".into()),
            GENERIC,
        );
    }
}

/// DECISIONS O2/S3: a float source with a finite R, G or B above 1.0.
pub fn is_hdr_source(f: &FileFacts) -> bool {
    f.info.is_float && f.analysis.channels[..3].iter().any(|c| c.max > 1.0)
}

/// Notes NC11, NC16: [`is_hdr_source`] on the values `p`'s conversion reads. An EXR read straight
/// (`alpha.exr_straight`) is judged by its stored maxima `Analysis::exr_stored`, the maxima [`rgb_peak`] reads for
/// Kaiser, not the un-premultiplied ones. The preview's real-HDR fact (`ResolvedJob::hdr_source`) and the emissive
/// format choice ([`emissive_hdr_choice`]) read it; FMT-HDR-SOURCE reads the same maxima ([`converted_rgb_range`]).
fn converts_above_one(p: &Profile, f: &FileFacts) -> bool {
    match f.analysis.exr_stored {
        Some(s) if p.alpha.exr_straight => f.info.is_float && s.max.iter().any(|&m| m > 1.0),
        _ => is_hdr_source(f),
    }
}

/// Note NC16: the finite R, G and B minima and maxima `p`'s conversion reads: for an EXR read straight
/// (`alpha.exr_straight`) its stored ones, `Analysis::exr_stored`, else the channel statistics. A channel with no
/// finite value reads 0. A fixed-size read of the cached statistics: no pixel, no allocation.
fn converted_rgb_range(p: &Profile, a: &Analysis) -> ([f32; 3], [f32; 3]) {
    match a.exr_stored {
        Some(s) if p.alpha.exr_straight => (s.min, s.max),
        _ => {
            let c = &a.channels;
            (
                [c[0].min, c[1].min, c[2].min],
                [c[0].max, c[1].max, c[2].max],
            )
        }
    }
}

/// The name messages use for an HDR format: "BC6H" (not the id `bc6h_uf16`) or "RGBA16F".
fn hdr_name(f: Format) -> String {
    if f == Format::Bc6hUf16 {
        "BC6H".into()
    } else {
        f.id().to_uppercase()
    }
}

/// DECISIONS O2/S3, the fact `analysis:hdr-source`: a `pbr_emissive` whose BC6H format no layer chose explicitly
/// takes BC7 when allowed and the values its conversion reads stay at or below 1 ([`converts_above_one`],
/// using stored values for a straight-alpha EXR, Note NC16). On every `pbr_emissive`, `color.tag` follows the final format
/// (`n/a` for BC6H, else `srgb`) unless a layer set it. Runs after every layer, so an explicit `format` or tag from
/// a user/project preset, config, rule, `[files]` or `--set` is kept.
fn emissive_hdr_choice(
    ctx: &ResolveCtx,
    p: &mut Profile,
    prov: &mut BTreeMap<String, Provenance>,
    f: &FileFacts,
) {
    if !p.subtype.is_pbr_emissive() {
        return;
    }
    let fact = || Provenance::AnalysisFact("hdr-source".into());
    if p.format == Format::Bc6hUf16
        && ctx.allows_format(Format::Bc7)
        && !field_explicit(ctx, prov, "format")
        && !converts_above_one(p, f)
    {
        p.format = Format::Bc7;
        prov.insert("format".into(), fact());
    }
    if !field_explicit(ctx, prov, "color.tag") {
        let tag = if p.format.is_hdr() {
            ColorTag::NotApplicable
        } else {
            ColorTag::Srgb
        };
        if p.color.tag != tag {
            p.color.tag = tag;
            prov.insert("color.tag".into(), fact());
        }
    }
}

/// The `FMT-HDR-SOURCE` notice: why a `pbr_emissive` is or is not BC6H (DECISIONS S3). Its verdict and peak read one
/// set of maxima, the ones the conversion reads ([`converted_rgb_range`], Note NC16).
fn hdr_source_notice(
    ctx: &ResolveCtx,
    p: &Profile,
    f: &FileFacts,
    prov: &BTreeMap<String, Provenance>,
) -> Warning {
    let (_, max) = converted_rgb_range(p, f.analysis);
    let hdr = f.info.is_float && max.iter().any(|&m| m > 1.0);
    // A straight EXR's peak is its largest stored maximum, below 0 too; the channel statistics keep their floor at 0.
    let floor = match f.analysis.exr_stored {
        Some(_) if p.alpha.exr_straight => f32::NEG_INFINITY,
        _ => 0.0,
    };
    let peak = f
        .info
        .is_float
        .then(|| max.iter().copied().fold(floor, f32::max));
    let source = match peak {
        Some(v) if hdr => format!("float source, peak {v:.2} > 1.0: HDR"),
        Some(v) => format!("float source, peak {v:.2} ≤ 1.0: no HDR"),
        None => format!("{}-bit source, no HDR", f.info.bit_depth),
    };
    let by_fact =
        matches!(prov.get("format"), Some(Provenance::AnalysisFact(x)) if x == "hdr-source");
    let explicit = !by_fact && field_explicit(ctx, prov, "format");
    let chosen = match (p.format, p.color.tag) {
        (f, _) if f.is_hdr() => hdr_name(f),
        (fmt, ColorTag::Srgb) => format!("{} sRGB", fmt.id().to_uppercase()),
        (fmt, _) => format!("{} UNORM", fmt.id().to_uppercase()),
    };
    let requested = p.stores_bc3_colour_as_bc1().then_some(Format::Bc3);
    let message = if explicit {
        let src = prov
            .get("format")
            .map_or("builtin".into(), |s| s.to_string());
        let format = requested.unwrap_or(p.format).id();
        let mut message =
            format!("{source}; format {format} from {src} (the HDR check is skipped)");
        if requested.is_some() {
            use std::fmt::Write as _;
            let _ = write!(message, "; stored as {chosen}");
        }
        message
    } else {
        format!("{source} → {chosen}")
    };
    let mut data = json!({
        "hdr": hdr, "float": f.info.is_float, "peak": peak, "format": p.format, "explicit": explicit
    });
    if let Some(requested) = requested {
        data["format_requested"] = json!(requested);
    }
    Warning::new(Code::FmtHdrSource, message).with_data(data)
}

/// Spec §4.1 (`pbr_emissive`, `hdr_sky`): a float source that goes to BC6H is linear radiance, so
/// `color.content` resolves `linear` as an analysis fact (`analysis:float-source`): above presets, config
/// and rules, below suffix facts and `--set`. It reads the resolved format, so it runs after the layers.
/// A float source written to an LDR format keeps the sub-type's content, which then names only the output encoding:
/// the source is linear light either way (DECISIONS S1). So does non-PBR colour in BC6H or RGBA16F (Note NC3): its
/// `srgb` names the encoded storage, so a float source stays linear in and is encoded once on the way out.
/// Linear content a layer above the hidden base already chose keeps that layer's provenance (Note NC6), so the preview
/// knows the content is explicit.
fn float_source_is_linear(
    ctx: &ResolveCtx,
    p: &mut Profile,
    prov: &mut BTreeMap<String, Provenance>,
    f: &FileFacts,
) {
    let overruled = prov
        .get(CONTENT)
        .is_some_and(|s| *s >= Provenance::Suffix(String::new()));
    let chosen = p.color.content == ColorContent::Linear && field_explicit(ctx, prov, CONTENT);
    if f.info.is_float
        && p.format.is_hdr()
        && !crate::ops::encoded_colour(p.subtype)
        && !overruled
        && !chosen
    {
        p.color.content = ColorContent::Linear;
        prov.insert(
            CONTENT.into(),
            Provenance::AnalysisFact(FLOAT_SOURCE.into()),
        );
    }
}

const CONTENT: &str = "color.content";
const FLOAT_SOURCE: &str = "float-source";

/// Note NC6: `color.content` came from a layer (a preset, a config, a rule, `[files]` or `--set`), not from
/// [`float_source_is_linear`]'s analysis fact.
pub fn content_from_layer(prov: &BTreeMap<String, Provenance>) -> bool {
    match prov.get(CONTENT) {
        None | Some(Provenance::Builtin) => false,
        Some(Provenance::AnalysisFact(f)) => f != FLOAT_SOURCE,
        Some(_) => true,
    }
}

/// Share of pixels whose alpha is ≤ 5 or ≥ 250.
pub fn near_binary(a: &Analysis) -> f64 {
    let n = (a.width as f64 * a.height as f64).max(1.0);
    (a.alpha_hist.le5 + a.alpha_hist.ge250) as f64 / n
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Available,
    Unavailable { fallback: Option<Subtype> },
}

/// The "—" cells of spec §4.2, with the fallback offered to the user.
pub fn availability(t: Target, s: Subtype) -> Availability {
    s.info().availability(t)
}

impl TypeInfo {
    pub fn availability(self, t: Target) -> Availability {
        use Subtype::*;
        let un = |f: Option<Subtype>| Availability::Unavailable { fallback: f };
        match (t, self.subtype) {
            (_, Custom(c)) if c.definition().is_none() => un(None),
            (Target::Cs, _) => Availability::Available,
            (_, PbrAlbedo) => un(Some(Diffuse)),
            (_, PbrEmissive) => un(Some(Glow)),
            (_, PbrNormal) => un(Some(Normal)),
            (_, PbrSubsurface | PbrFuzz | CoatNormal | Rmaos | SkinRfaos | Flow | HdrSky) => {
                un(None)
            }
            // Note PP: no fallback; an ordinary normal would read the flow in blue as Z.
            (_, HairNormalFlow) => un(None),
            (_, SkinAlbedo | SkinSk | SkinWet | SkinDetail) => un(None),
            _ => Availability::Available,
        }
    }
}

/// Whether the sub-type pickers offer `s` under `t`: available, and never `complex_grass`, which the set shader or the
/// GRAS auto-detect chooses (DECISIONS X3). A file tagged `complex_grass` still encodes (`availability` is unchanged).
pub fn offered(t: Target, s: Subtype) -> bool {
    offered_for(t, s, false)
}

/// `offered`, with `complex_grass` offered too where `grass` holds ([`grass_context`]; Note FC10, supersedes X3's
/// hidden picker).
pub fn offered_for(t: Target, s: Subtype, grass: bool) -> bool {
    availability(t, s) == Availability::Available && (!s.is_complex_grass() || grass)
}

/// Where a picker offers `complex_grass` for `job` (Note FC10): its set's shader is a grass shader, or no `textures`
/// folder is above the file, so the GRAS auto-detect (which reads the game path, X10) can never tag it.
pub fn grass_context(job: &ResolvedJob) -> bool {
    use crate::shader::Shader;
    if job
        .shader
        .as_ref()
        .is_some_and(|p| p.shader.builtin().is_none())
    {
        return false;
    }
    job.shader.as_ref().is_some_and(|p| {
        matches!(
            p.shader.builtin(),
            Some(Shader::ComplexGrass | Shader::PbrGrass)
        )
    }) || !job.game_path.starts_with("textures/")
}

/// What an unresolved job is waiting for (DECISIONS N9), so a GUI can offer the right control.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// The sub-type is a suggestion nobody confirmed.
    Subtype,
    /// The alpha meaning (policy) depends on the mesh and nobody chose it.
    AlphaMeaning,
    /// A single-image cube has no clear layout and nobody chose one (cubemap GUI, DECISIONS DT1).
    CubeLayout,
}

/// What happens to a file (spec §5.2, §10). Serialises as `{"state": "ready"}`,
/// `{"state": "blocked", "codes": [...]}` and so on.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum JobStatus {
    Ready,
    /// A sub-type or alpha meaning still needs a decision (rule, flag or accepted high-confidence suggestion).
    Unresolved {
        reasons: Vec<String>,
        /// What each reason is waiting for, so a GUI can offer the right control.
        #[serde(default)]
        needs: Vec<Need>,
    },
    /// A raw single-channel map (spec §4.4): a channel-packing input (§6.4), not converted on its own and not an
    /// error; a raw map waiting for `pack::plan::plan_packing`, which consumes it into a recipe or re-tags it
    /// `PACK-UNUSED-INPUT`.
    PackingInput {
        role: RawMap,
    },
    /// Blocking codes not acknowledged with `--allow`.
    Blocked {
        codes: Vec<Code>,
    },
    Error {
        codes: Vec<Code>,
    },
}

/// Note PY7: what a packed output is called where its set's diffuse names it: `<base>_<suffix>` with the first source's
/// extension. No such file need exist.
#[derive(Debug, Clone, PartialEq)]
pub struct PackedName {
    /// In the diffuse's real folder: what the `[files]` key is made of (F3b).
    pub key: PathBuf,
    /// Below the output root, in the folder the diffuse is read in: the default output but for its extension. An explicit
    /// path or an output name moves neither.
    pub rel: PathBuf,
    /// A refused slot still shows its lane sources in the window. It has no executable pack.
    pub refused: Option<Box<crate::pack::PackJob>>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ResolvedJob {
    pub input: PathBuf,
    pub output: PathBuf,
    pub game_path: String,
    pub set_key: String,
    pub profile: Profile,
    /// Dotted field path → where its value came from; includes `subtype`, `category` and `target`, and `mips.filter.replaced` (where a Kaiser came from when the range rule replaced it with tent).
    pub provenance: BTreeMap<String, Provenance>,
    pub suggestions: Vec<Suggestion>,
    pub warnings: Vec<Warning>,
    pub status: JobStatus,
    /// The suffix alias this file matched (spec §3.7); its preset chain resolved the profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suffix_alias: Option<AliasUse>,
    /// The source's size and modification time when `Engine::plan` read it (final review I7). `run` converts the
    /// file only while they still match; `None` (a job not made by `plan`) is not checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceStamp>,
    /// How a packed output is built from its raw sources (spec §6.4); `None` for an ordinary file. For a packed
    /// job `input` is `pack.sources[0].path` (DECISIONS Note M8).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pack: Option<crate::pack::PackJob>,
    /// A roughness member's normal-variance bake (spec §6.2, DECISIONS R4): the `_n` it reads and how. `None` for
    /// every other job and for a member that does not bake.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bake: Option<crate::bake::BakeJob>,
    /// M6 (DECISIONS Note S): the shader picked for this job's set; `None` for a job not made by `plan`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<crate::shader::ShaderPick>,
    /// Track A (DECISIONS Note CN11): how a derived output is built from a PBR set's inputs; `None` for every other
    /// job. For a derived job `input` is `derive.sources[0].path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derive: Option<crate::derive::DeriveJob>,
    /// Cubemap v1 (DECISIONS DS8): how a cube is built from its source file or six face files
    /// (`cube::plan::plan_cubes`); `None` for every other job. For a cube job `input` is `cube.sources[0].path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cube: Option<crate::cube::CubeJob>,
    /// Helper textures (DECISIONS Note DY): the helper whose channel this plain file job's alpha is filled from,
    /// before analysis and again at load (`helper::apply_fill`); `None` for every other job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<crate::helper::FillJob>,
    /// Note PY7: the names of a packed output that is not named after its first source (`pack::plan::placed`). Not
    /// serialised: the JSON stays as it was.
    #[serde(skip)]
    pub named: Option<PackedName>,
    /// Note PY7: the keys, lower-cased, of the `[files]` entries this packed output's settings and recipe were read from.
    /// Not serialised: only the check for two outputs that read one entry (`pack::plan::key_clashes`) needs them.
    #[serde(skip)]
    pub entries: Vec<String>,
    /// Note GY1: `SubtypeDecision::waits` as `resolve_decided` saw it. Not serialised: the JSON stays as it was.
    #[serde(skip)]
    pub unknown_suffix: bool,
    /// Note NC5 (P1): the winning `format` layer was the file's preset chain, its tables or one of its rules (not a
    /// config, `[files]`, `--set` or an analysis fact). Recorded while layering, never read from a provenance string
    /// (a preset may be named `project` or `user`). Not serialised: the JSON stays as it was.
    #[serde(skip)]
    pub format_from_preset: bool,
    /// Preset format and replacement before storage. Only for the run's notices (Note XE).
    #[serde(skip)]
    pub target_replacement: Option<(Format, Format)>,
    /// Note RJ18: an explicit layer set `channels.flip_green`, so it decides the green direction whatever
    /// `green_convention` says. Recorded before a stated OpenGL sets the flip itself. Not serialised: the JSON stays as it
    /// was.
    #[serde(skip)]
    pub flip_green_forced: bool,
    /// The destination's layered 1-bit-alpha flag before BC3 storage forced it off (Note NH6).
    #[serde(skip)]
    pub bc1_alpha_before_storage: Option<bool>,
    /// Notes IP2, NP3, IR: a set whose shader does not rebuild a two-channel normal's Z
    /// (`Shader::rebuilds_bc5_normal_z`) reads this file through a shared Normal slot.
    #[serde(skip)]
    pub read_by_non_pbr: bool,
    /// Note SG: a reader may take this file's blue as stored, so the default stays BC7. Unlike `read_by_non_pbr` it
    /// refuses no chosen format.
    #[serde(skip)]
    pub keeps_blue: bool,
    /// Note NC6: the source planning read is a float above 1 as the conversion reads it (Note NC11: an EXR read
    /// straight by its stored values), so the preview needs no cache to tell real HDR. Not serialised: the JSON stays
    /// as it was.
    #[serde(skip)]
    pub hdr_source: bool,
    /// Note PC4: [`alpha_surely_opaque`] of the profile and the analysis the job was planned on, which the BC7 route
    /// reads. False on a job that did not come from planning, which keeps the stock route. Not serialised: the JSON
    /// stays as it was.
    #[serde(skip)]
    pub opaque_alpha: bool,
    /// Note PC6: [`alpha_is_data`] of the profile and the analysis the job was planned on, which the BC7 route
    /// will read. False on a job that did not come from planning. Not serialised: the JSON stays as it was.
    #[serde(skip)]
    pub data_alpha: bool,
    /// Planner facts for the GUI and CLI choices. Not serialised: the JSON stays as it was.
    #[serde(skip)]
    pub offer: OfferFacts,
}

/// What a choice not made yet would give, for a picker to show without rebuilding the plan. It changes no output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OfferFacts {
    /// Optional slot beside the built-in shader, never a shader input.
    pub extra: Option<usize>,
    /// The proposal shown with an unresolved alpha meaning (Note TY4).
    pub alpha: Option<AlphaPolicy>,
    /// Note NZ1: this plain `normal` would not keep its base level as a `pbr_normal` (`judge_retype`). False where the
    /// planner did not judge it, so an unjudged job is never offered the retype.
    pub unit_as_pbr_normal: bool,
    /// The common size the sources of a packed, derived or filled job are brought to (Note FM30). `None` for a job with
    /// one source, and where a source's size is unknown or the sizes do not fit each other.
    pub canvas: Option<(u32, u32)>,
}

/// Note GY1: the reason of a file that waits for a type (`suggest::unknown_suffix`).
pub const UNKNOWN_SUFFIX: &str =
    "unknown suffix: assign a type with --set file:<path>.subtype=<type> or a [files] entry";

impl ResolvedJob {
    /// A job with every optional part empty and every flag false, for the construction paths to build on with
    /// `..ResolvedJob::from_input(..)`. A path that omits a field of its own inherits the empty value here, so a field
    /// added later needs each path checked.
    pub(crate) fn from_input(
        vin: &InputFile,
        set_key: &str,
        profile: Profile,
        status: JobStatus,
    ) -> ResolvedJob {
        Self::from_parts(
            vin.path.clone(),
            vin.output.clone(),
            vin.game_path.clone(),
            set_key,
            profile,
            status,
        )
    }

    /// A `Ready` job over these paths, for unit tests whose fixtures set only the fields they read.
    #[cfg(test)]
    pub(crate) fn ready_job(
        input: impl Into<PathBuf>,
        output: impl Into<PathBuf>,
        game_path: &str,
        set_key: &str,
        profile: Profile,
    ) -> ResolvedJob {
        Self::from_parts(
            input.into(),
            output.into(),
            game_path.to_string(),
            set_key,
            profile,
            JobStatus::Ready,
        )
    }

    fn from_parts(
        input: PathBuf,
        output: PathBuf,
        game_path: String,
        set_key: &str,
        profile: Profile,
        status: JobStatus,
    ) -> ResolvedJob {
        assert!(
            !profile.subtype.is_custom() || profile.subtype.definition().is_some(),
            "unresolved map type in job"
        );
        ResolvedJob {
            input,
            output,
            game_path,
            set_key: set_key.to_string(),
            profile,
            provenance: BTreeMap::new(),
            suggestions: vec![],
            warnings: vec![],
            status,
            suffix_alias: None,
            source: None,
            pack: None,
            bake: None,
            shader: None,
            derive: None,
            cube: None,
            fill: None,
            named: None,
            entries: vec![],
            unknown_suffix: false,
            format_from_preset: false,
            target_replacement: None,
            flip_green_forced: false,
            bc1_alpha_before_storage: None,
            read_by_non_pbr: false,
            keeps_blue: false,
            hdr_source: false,
            opaque_alpha: false,
            data_alpha: false,
            offer: Default::default(),
        }
    }

    /// Lane sources to show even when the recipe failed before assembly.
    pub fn displayed_pack(&self) -> Option<&crate::pack::PackJob> {
        self.pack
            .as_ref()
            .or_else(|| self.named.as_ref()?.refused.as_deref())
    }

    /// Whether the encoder input is built from more than `input`, so its size is `OfferFacts::canvas`.
    pub fn assembled(&self) -> bool {
        self.pack.is_some() || self.derive.is_some() || self.fill.is_some()
    }

    /// Note GY1: an unknown suffix, alone in its set, with no type assigned: unresolved, no suggestion, no set card.
    pub fn waits_for_type(&self) -> bool {
        self.unknown_suffix
            && self.suggestions.is_empty()
            && matches!(self.status, JobStatus::Unresolved { .. })
    }
}

/// A source file's size and modification time, to tell whether it changed between planning and conversion.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct SourceStamp {
    pub size: u64,
    /// Nanoseconds since the Unix epoch.
    pub mtime_ns: u64,
}

impl SourceStamp {
    /// The stamp of `path` now; `None` when it cannot be read (the file is gone or has no usable timestamp).
    pub fn of(path: &std::path::Path) -> Option<SourceStamp> {
        Self::of_metadata(&std::fs::metadata(path).ok()?)
    }

    /// The stamp in metadata already read; `None` without a usable timestamp.
    pub fn of_metadata(m: &std::fs::Metadata) -> Option<SourceStamp> {
        let since = m
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        Some(SourceStamp {
            size: m.len(),
            mtime_ns: u64::try_from(since.as_nanos()).unwrap_or(u64::MAX),
        })
    }
}

/// Whether the output stores alpha: BC3, BC7, RGBA8 and RGBA16F always; BC1 only as 1-bit alpha, with
/// `encoder.bc1_alpha` and an alpha-tested or blended policy (Note FM).
pub(crate) fn stores_alpha(p: &Profile) -> bool {
    matches!(
        p.format,
        Format::Bc3 | Format::Bc7 | Format::Rgba8 | Format::Rgba16f
    ) || (p.bc1_one_bit_alpha() && p.alpha_tested())
}

/// Spec §4.3 rule 5: content that contradicts the decided sub-type. Reported, never blocking.
fn contradictions(p: &Profile, f: &FileFacts) -> Vec<String> {
    let a = f.analysis;
    let st = p.subtype;
    let mut v = vec![];
    // Not-unit normals are CHAN-NORMAL-LENGTH's alone (Note DP4). A dual-vector normal's blue is its second vector, so
    // a flat normal with a +Y flow reads grey (Note PQ3).
    if p.category == Category::Normal && !st.info().packed_vectors() && a.grayscale {
        v.push(format!("{} source is grayscale (R = G = B)", st.id()));
    }
    // DECISIONS AH1/AH2: only a written solid 255 reads as a plain envmask; a 0 fill keeps complex material on.
    if st.is_complex_material()
        && a.alpha == AlphaContent::Constant255
        && !crate::ops::complex_alpha_zero(p, f.info.has_alpha)
    {
        v.push(
            "complex_material with parallax on and solid 255 alpha: this reads as a plain envmask"
                .into(),
        );
    }
    if p.category == Category::Color && a.looks_like_tangent_normal() {
        v.push(format!(
            "{} source looks like a tangent-space normal map (unit length, blue mostly high)",
            st.id()
        ));
    }
    v
}

/// BC6H and RGBA16F are written only under cs [D#3], DECISIONS S4. An error `--allow` cannot pass.
fn hdr_outside_cs(f: Format, t: Target) -> bool {
    f.is_hdr() && t != Target::Cs
}

/// Complex grass is BC7 UNORM (design §3.5, owner 2026-10-13: "BC7 linear only").
fn grass_encoding_bad(f: Format, tag: ColorTag) -> bool {
    f != Format::Bc7 || tag == ColorTag::Srgb
}

/// Whether `st` may take the HDR format `format` (owner, 2026-10-13): never a normal or a data map (linear UNORM
/// only). PBR colour takes BC6H (Note NC2; the source rule is `bc6h_source_fault`), and of the PBR colour maps only
/// the emissive takes RGBA16F.
fn takes_hdr(st: Subtype, format: Format) -> bool {
    match st.category() {
        Category::Normal | Category::Grayscale | Category::MixedPacked => false,
        Category::Color => !st.is_pbr_color() || st.is_pbr_emissive() || format == Format::Bc6hUf16,
        Category::Hdr => true,
    }
}

/// Why a source cannot take BC6H on a colour map (Note NC2): its bit depth when below 16, and whether it has
/// varying alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bc6hSourceFault {
    pub depth: Option<u8>,
    pub alpha: bool,
}

impl Bc6hSourceFault {
    /// The FMT-BC6H-SOURCE message.
    pub fn reason(&self) -> String {
        let detail = match (self.depth, self.alpha) {
            (Some(d), true) => format!("{d}-bit, with alpha"),
            (Some(d), false) => format!("{d}-bit"),
            (None, _) => "has alpha".to_string(),
        };
        format!("BC6H needs a 16-bit or deeper source without alpha (this source: {detail})")
    }
}

/// Note NC2: BC6H on a `Category::Color` sub-type under cs needs a 16-bit or deeper source without varying alpha.
/// One rule for validation and every GUI picker or write guard; a float source, a cubemap (CFG-INVALID refuses its
/// BC6H) and every other format or target are outside it.
pub fn bc6h_source_fault(
    st: Subtype,
    target: Target,
    format: Format,
    info: &SourceInfo,
    alpha: AlphaContent,
) -> Option<Bc6hSourceFault> {
    if format != Format::Bc6hUf16
        || st.category() != Category::Color
        || st.is_cubemap()
        || target != Target::Cs
        || info.is_float
    {
        return None;
    }
    // Constant255 (alpha at or near 255 everywhere) is no alpha.
    let fault = Bc6hSourceFault {
        depth: (info.bit_depth < 16).then_some(info.bit_depth),
        alpha: info.has_alpha && alpha == AlphaContent::Varying,
    };
    (fault.depth.is_some() || fault.alpha).then_some(fault)
}

/// Note FM39: whether `a`'s alpha is gone before `p`'s encode, so a format without alpha loses nothing: policy
/// `remove`, or a `data` alpha that is written as 255 everywhere ([`written_alpha`]; such a format decodes alpha as
/// 255). A complex material is excluded: its empty alpha is written as 0 (`ops::complex_alpha_zero`). So is a packed
/// hair normal: its alpha is flow Y, written at unit length (Note PP).
pub fn alpha_gone(p: &Profile, a: &Analysis) -> bool {
    written_alpha_gone(p, &written_alpha(p, a))
}

/// [`alpha_gone`] for a [`written_alpha`] already judged.
fn written_alpha_gone(p: &Profile, written: &WrittenAlpha) -> bool {
    p.alpha.policy == AlphaPolicy::Remove
        || (p.alpha.policy == AlphaPolicy::Data
            && p.subtype.info().can_drop_white_alpha()
            && written.empty)
}

/// The alpha `p`'s conversion writes, as [`written_alpha`] judges it.
struct WrittenAlpha {
    varying: bool,
    /// 255 everywhere, or no alpha at all.
    empty: bool,
    /// The lane is the source's own alpha, so the alpha histogram describes it.
    source: bool,
}

/// Note PB1: the alpha lane after `channels.swizzle` (`ops::swizzle`: a missing letter is 0). Under `remove` it is the
/// source's: LOSS-ALPHA-DATA then asks about the alpha the policy drops. Runs once per file on every plan, so it reads
/// stored statistics only.
fn written_alpha(p: &Profile, a: &Analysis) -> WrittenAlpha {
    use crate::config::CubeLayout;
    // shortcut: the statistics of a cross-layout cube cover its unused cells, which are never written, so its swizzled
    // alpha is not judged: only the source's alpha is, and a swizzled one can be lost without a word. Keep statistics of
    // the faces alone when a user meets it. (A cross imports only at a cross's own aspect ratio, `cube::layout::cells`.)
    let cross = p.subtype.is_cubemap()
        && matches!(
            crate::cube::layout::detect(a.width, a.height),
            Some(CubeLayout::Hcross | CubeLayout::Vcross)
        );
    let letter = if p.alpha.policy == AlphaPolicy::Remove || cross {
        'a'
    } else {
        alpha_letter(p)
    };
    let made = |varying, empty| WrittenAlpha {
        varying,
        empty,
        source: false,
    };
    let c = match letter {
        'a' => {
            return WrittenAlpha {
                varying: a.alpha == AlphaContent::Varying,
                empty: alpha_empty(a),
                source: true,
            }
        }
        'r' => 0,
        'g' => 1,
        'b' => 2,
        // A format without alpha decodes 255, so a 0 everywhere is lost as a varying alpha is.
        '0' => return made(true, false),
        _ => return made(false, true),
    };
    let (min, _, nonfinite) = colour_lane(p, a, c);
    // The minimum leaves NaN and -inf out, and Preprocess writes them as 0.
    // shortcut: +inf is written as opaque, but the counts do not tell it from NaN, so it blocks too. Count it apart when
    // a user meets it.
    if nonfinite > 0 {
        return made(true, false);
    }
    made(
        crate::analyse::is_low_alpha(min),
        crate::analyse::code8(min) == 255,
    )
}

/// Note SD4: `channels.swizzle` makes an alpha that is not all white and `remove` drops it. Stored statistics only.
fn drops_swizzled_alpha(p: &Profile, a: &Analysis) -> bool {
    let lane = match alpha_letter(p) {
        'r' => 0,
        'g' => 1,
        'b' => 2,
        letter => return p.alpha.policy == AlphaPolicy::Remove && letter == '0',
    };
    // A cross's unused cells are never written.
    let (min, nonfinite) = match a.cross_min {
        Some(min) if p.subtype.is_cubemap() => (min[lane], 0),
        _ => {
            let (min, _, nonfinite) = colour_lane(p, a, lane);
            (min, nonfinite)
        }
    };
    p.alpha.policy == AlphaPolicy::Remove && (nonfinite > 0 || crate::analyse::code8(min) != 255)
}

/// The letter `channels.swizzle` writes to alpha (`ops::swizzle`: a missing one is 0); `a` without a swizzle.
fn alpha_letter(p: &Profile) -> char {
    match &p.channels.swizzle {
        Some(s) => s.chars().nth(3).unwrap_or('0'),
        None => 'a',
    }
}

/// The smallest and largest finite value and the non-finite count of colour lane `c` (0 to 2) as `p`'s conversion reads
/// it: an EXR read straight by its stored values.
fn colour_lane(p: &Profile, a: &Analysis, c: usize) -> (f32, f32, u64) {
    match a.exr_stored {
        Some(s) if p.alpha.exr_straight => (s.min[c], s.max[c], s.nonfinite[c]),
        _ => (a.channels[c].min, a.channels[c].max, a.nonfinite[c]),
    }
}

/// Note PC4: whether every texel of every mip `p`'s conversion encodes has alpha 255 for certain: policy `remove`, or a
/// lane written to alpha that is exactly 1.0 everywhere and no coverage step, the one step that moves a 1.0. An alpha
/// that only rounds to 255 (a 16-bit 65534) is answered no: a mip of it can fall below. So is a complex material whose
/// alpha is written as 0 whatever its source holds (`ops::complex_alpha_zero`). Runs once per
/// file on every plan, so it reads stored statistics only.
pub fn alpha_surely_opaque(p: &Profile, a: &Analysis) -> bool {
    if p.alpha.policy == AlphaPolicy::Remove {
        return true;
    }
    // Note PP: mip 0 writes the flow at unit length, which moves an alpha of 1.0.
    if crate::ops::complex_alpha_zero(p, a.alpha != AlphaContent::None)
        || p.subtype.info().packed_vectors()
    {
        return false;
    }
    let (min, max, nonfinite) = match alpha_letter(p) {
        '1' => (1.0, 1.0, 0),
        'r' => colour_lane(p, a, 0),
        'g' => colour_lane(p, a, 1),
        'b' => colour_lane(p, a, 2),
        'a' => (a.channels[3].min, a.channels[3].max, a.nonfinite[3]),
        _ => return false,
    };
    !p.coverage_enabled() && nonfinite == 0 && min == 1.0 && max == 1.0
}

/// Note PC6: whether the alpha a job writes can hold data: policy `data`, not a complex material's alpha 0
/// (`ops::complex_alpha_zero`) and not a lane written as the letter `0`, the two constant-0 alphas the planner knows
/// of. Any other alpha counts, a constant one too. Runs once per file on every plan, so it reads stored statistics only.
pub fn alpha_is_data(p: &Profile, a: &Analysis) -> bool {
    p.alpha.policy == AlphaPolicy::Data
        && !crate::ops::complex_alpha_zero(p, a.alpha != AlphaContent::None)
        && alpha_letter(p) != '0'
}

fn alpha_empty(a: &Analysis) -> bool {
    a.alpha == AlphaContent::None || a.alpha_hist.eq255 == u64::from(a.width) * u64::from(a.height)
}

/// The checks of `check_profile` that read only the sub-type, its category, the target, the format and the tag: the
/// one source of [`allowed_encodings`], so a format picker and validation never disagree. `alpha_removed`: the alpha
/// is gone before the encode (policy `remove`, or a `data` alpha that is empty).
fn encoding_warnings(
    st: Subtype,
    category: Category,
    target: Target,
    format: Format,
    tag: ColorTag,
    alpha_removed: bool,
) -> Vec<Warning> {
    use Code::*;
    let mut w = vec![];
    let mut add = |c: Code, m: String| w.push(Warning::new(c, m));
    if st.is_custom() {
        if !st.info().encoding_pairs(target).contains(&(format, tag)) {
            add(CfgInvalid, format!("{} cannot hold every declared lane of {} as linear data. Choose a compatible UNORM format.",format.id(),st.id()));
        }
        return w;
    }
    // An HDR format (BC6H, RGBA16F) has no _SRGB or UNORM form, and every other format needs one (spec §3.2, §4.2).
    let hdr = format.is_hdr();
    if hdr != (tag == ColorTag::NotApplicable) {
        let fmt = format.id().to_uppercase();
        let msg = if hdr {
            format!(
                "{} has no _SRGB or UNORM form; set color.tag=n/a",
                hdr_name(format)
            )
        } else if st.is_pbr_color() && target == Target::Cs {
            format!(
                "color.tag n/a is only for BC6H or RGBA16F on {}: set color.tag=srgb for a non-BC6H _g ({fmt})",
                st.id()
            )
        } else {
            format!(
                "color.tag n/a is only for BC6H or RGBA16F: set color.tag=unorm for a non-BC6H {} ({fmt})",
                st.id()
            )
        };
        add(CfgInvalid, msg);
    }
    // BC4, BC5, R8 and RG8 have no _SRGB DXGI format: the file would be written UNORM (owner, 2026-10-13, for BC4/BC5).
    // Note FM38: The legacy RGB8 and L16 headers cannot carry the tag either.
    if matches!(
        format,
        Format::Bc4 | Format::Bc5 | Format::Rgb8 | Format::R8 | Format::L16 | Format::Rg8
    ) && tag == ColorTag::Srgb
    {
        add(
            CfgInvalid,
            format!(
                "{} has no _SRGB form; set color.tag=unorm",
                format.id().to_uppercase()
            ),
        );
    }
    // Owner, 2026-10-11: a packed map and an HDR format are mutually exclusive (packed channels are 8-bit data,
    // often with alpha). Owner, 2026-10-13: so are a normal and a grayscale map; RGBA16F and non-emissive PBR colour
    // are too (Note NC2). A dual-vector normal is packed the same way (Note PQ3).
    if hdr && (category == Category::MixedPacked || st.dual_vector().is_some()) {
        add(
            CfgInvalid,
            format!(
                "{} is a packed map; {} cannot store it, use bc7",
                st.id(),
                hdr_name(format)
            ),
        );
    } else if hdr && !takes_hdr(st, format) && target == Target::Cs {
        // Outside cs the HDR error at the end of `check_profile` is the one root cause.
        let why = if st.is_pbr_color() {
            // Only RGBA16F reaches here: every PBR colour map takes BC6H.
            "of the PBR colour maps only the emissive takes it"
        } else {
            "a normal or data map is linear UNORM"
        };
        add(
            CfgInvalid,
            format!(
                "{} is not for {}: {why}; choose another format",
                hdr_name(format),
                st.id()
            ),
        );
    }
    let srgb = tag == ColorTag::Srgb;
    if srgb && target != Target::Cs {
        add(
            TagSrgbVanilla,
            "_SRGB is not usable under vanilla shaders".into(),
        );
    } else if srgb && !st.is_pbr_color() {
        add(
            TagSrgbNonpbr,
            "_SRGB on a non-PBR type renders darker".into(),
        );
    }
    // Blocking since the owner's 2026-10-13 ruling: PBR colour is sRGB only.
    if tag == ColorTag::Unorm && st.is_pbr_color() && !hdr && target == Target::Cs {
        add(
            TagUnormPbr,
            "UNORM on PBR colour looks washed out with linear lighting off".into(),
        );
    }
    // CS rebuilds Z from a BC5 detail map (loader contract), so `skin_detail` is exempt. Note IP: CS PR 3385 also
    // rebuilds a TruePBR normal's Z when the sampled blue is 0, so a `pbr_normal` may be BC5 or RG8 (Note NZ1). It does
    // not cover coat, projected-material or model-space normals; `resolve_decided_inheriting` keeps the pair blocked
    // where the set's shader does not rebuild Z (`Shader::rebuilds_bc5_normal_z`, Note IR).
    // A dual-vector normal stores no Z; its own CFG-INVALID refuses these formats (Note PQ3).
    let rebuilt = st.is_pbr_normal() && stores_two_channels(format) && target == Target::Cs;
    if category == Category::Normal
        && st.dual_vector().is_none()
        && !st.is_skin_detail()
        && !stores_xyz(format)
        && !rebuilt
    {
        let formats = if format == Format::L16 {
            "L16"
        } else {
            "BC4/BC5/R8/RG8"
        };
        add(
            FmtBc5Normal,
            format!(
                "{formats} on a normal: Skyrim reads Z directly, so Z decodes -1 and alpha is lost"
            ),
        );
    }
    if st.is_landscape_diffuse() && format == Format::Bc1 && !alpha_removed {
        add(
            FmtLandscapeBc1,
            "BC1 destroys the landscape snow mask / height alpha; set alpha.policy = remove to drop it".into(),
        );
    }
    if st.is_complex_grass() && grass_encoding_bad(format, tag) {
        add(
            CfgInvalid,
            "complex_grass is written as BC7 UNORM at its own size (resize would have to run on each half)"
                .into(),
        );
    }
    if !cs_skin_loader_ok(st, format) {
        // Only the formats Tessalith writes that CS reads (not BGRA8 or BC2).
        let reads = if st.is_skin_detail() {
            "BC1, BC3, BC5, BC7 or RGBA8"
        } else {
            "BC1, BC3, BC7 or RGBA8"
        };
        add(
            FmtCsSkinLoader,
            format!(
                "CS's texture loader reads {} only as {reads}; {} loads as nothing",
                st.id(),
                format.id().to_uppercase()
            ),
        );
    }
    // Note FM37: a Gray map is one channel, so only the one-channel formats fit.
    if st.channel_of(ChannelKind::Gray).is_some()
        && !matches!(format, Format::Bc4 | Format::R8 | Format::L16)
    {
        add(CfgInvalid, "gray is written as BC4, R8 or L16".into());
    }
    // Note PP: four channels of vector data.
    if st.info().dual_vector().is_some()
        && !(matches!(format, Format::Bc7 | Format::Rgba8) && tag == ColorTag::Unorm)
    {
        add(
            CfgInvalid,
            "hair_normal_flow is written as BC7 or RGBA8".into(),
        );
    }
    if st.is_cubemap()
        && !(matches!(
            format,
            Format::Bc1 | Format::Bc3 | Format::Bc7 | Format::Rgba8 | Format::Rgb8
        ) && tag == ColorTag::Unorm)
    {
        add(
            CfgInvalid,
            "cubemaps are written as BC1, BC3, BC7, RGBA8 or RGB8, UNORM".into(),
        );
    }
    w
}

/// How a cubemap source is laid out: `cubemap.layout`, else six face files for a face-tagged name, else a cube DDS
/// (a 6:1 strip), else the aspect ratio; `None` when nothing says (DECISIONS DS7).
fn cube_layout(p: &Profile, f: &FileFacts, group: bool) -> Option<crate::config::CubeLayout> {
    let a = f.analysis;
    cube_layout_of(
        p,
        (!group).then_some(&f.input.path),
        a.dds_cube,
        (a.width, a.height),
    )
}

/// `cube_layout` from the loaded size and the cube-DDS flag; `cube::plan::plan_cubes` reads the same order.
pub(crate) fn cube_layout_of(
    p: &Profile,
    path: Option<&std::path::Path>,
    dds_cube: bool,
    (w, h): (u32, u32),
) -> Option<crate::config::CubeLayout> {
    use crate::config::CubeLayout;
    let stem = path.and_then(|p| p.file_stem()).and_then(|s| s.to_str());
    // A cube DDS has loaded as its six faces side by side, whatever its name or `cubemap.layout` say.
    dds_cube
        .then_some(CubeLayout::Hstrip)
        .or(p.cubemap.layout)
        .or_else(|| {
            stem.and_then(crate::cube::plan::face_tag)
                .map(|_| CubeLayout::Faces)
        })
        .or_else(|| crate::cube::layout::detect(w, h))
}

/// A cubemap's mips and `cubemap.*` ranges (DECISIONS DS4).
fn cube_checks(p: &Profile, add: &mut impl FnMut(Code, String)) {
    if matches!(
        p.mips.levels,
        MipLevels::Keyword(MipKeyword::None) | MipLevels::Count(0..=1)
    ) {
        add(
            Code::CubeNoMips,
            "a cubemap without mips sparkles on curved surfaces, and CS reads its last mip as the average colour"
                .into(),
        );
    }
    let c = &p.cubemap;
    let mut bad = |what: String| add(Code::CfgInvalid, what);
    if let Some(n) = c
        .face_size
        .filter(|n| !(n.is_power_of_two() && (4..=4096).contains(n)))
    {
        bad(format!(
            "cubemap.face_size {n} is not a power of two in 4..=4096"
        ));
    }
    if let Some(r) = c
        .face_rotate
        .iter()
        .find(|r| ![0, 90, 180, 270].contains(*r))
    {
        bad(format!("cubemap.face_rotate {r} is not 0, 90, 180 or 270"));
    }
    let ranges = [
        ("yaw", Some(c.yaw), -360.0..=360.0),
        ("blur", c.blur, 0.0..=1.0),
        ("exposure", Some(c.exposure), -10.0..=10.0),
        ("brightness", Some(c.brightness), -1.0..=1.0),
        ("contrast", Some(c.contrast), -1.0..=1.0),
        ("midtones", Some(c.midtones), 0.1..=10.0),
        ("saturation", Some(c.saturation), 0.0..=2.0),
        ("highlight_clamp", c.highlight_clamp, 1.0..=f64::MAX),
    ];
    for (key, v, range) in ranges {
        if let Some(v) = v.filter(|v| !range.contains(v)) {
            bad(format!("cubemap.{key} {v} outside {range:?}"));
        }
    }
}

/// `CHAN-NOT-GRAY`'s text for a grayscale map (Note FM36), or `None` when its pick fits the source. It judges and names the
/// channels that `channels.swizzle` leaves, which the pick reads. R and luma assume R = G = B. A G, B or A pick is never
/// the default, so it is the user's: it is named only when that channel is flat (an A pick on a source with no alpha
/// channel reads 255). When the picked R, G, B or A is flat and another channel varies, the first varying one in R, G, B, A
/// order is suggested.
fn gray_pick_problem(p: &Profile, a: &Analysis, has_alpha: bool) -> Option<String> {
    let pick = p.channels.grayscale_source;
    let has_alpha = has_alpha && crate::ops::reads_source_alpha(p);
    let swizzle = p.channels.swizzle.as_deref().unwrap_or("rgba");
    let letter = |c: usize| swizzle.chars().nth(c);
    // An alpha that isn't read is 1, and a missing letter 0 (`ops::swizzle`).
    let range = |c: usize| match letter(c) {
        Some('a') if has_alpha => (a.channels[3].min, a.channels[3].max),
        Some('1' | 'a') => (1.0, 1.0),
        Some(l) => "rgb".find(l).map_or((0.0, 0.0), |from| {
            let (min, max, _) = colour_lane(p, a, from);
            (min, max)
        }),
        None => (0.0, 0.0),
    };
    let flat = |c: usize| crate::analyse::is_flat(range(c).0, range(c).1);
    let one = letter(0) == letter(1) && letter(1) == letter(2);
    let source = |i| letter(i).and_then(|c| if has_alpha { "rgba" } else { "rgb" }.find(c));
    let gray = if one {
        !flat(0)
            || (a.gray_channels([0, 1, 2], p.alpha.exr_straight)
                && matches!(letter(0), Some('r' | 'g' | 'b')))
    } else if let [Some(r), Some(g), Some(b)] = [0, 1, 2].map(source) {
        a.gray_channels([r, g, b], p.alpha.exr_straight)
    } else {
        // A literal or synthesised channel has no pair statistics (FM36).
        let lanes = [0, 1, 2].map(range);
        let min = lanes.iter().fold(f32::MAX, |min, lane| min.min(lane.0));
        let max = lanes.iter().fold(f32::MIN, |max, lane| max.max(lane.1));
        crate::analyse::is_flat(min, max)
    };
    let picked = match pick {
        GraySource::R => Some(0),
        GraySource::G => Some(1),
        GraySource::B => Some(2),
        GraySource::A => Some(3),
        GraySource::Luma => None,
    };
    let mut why = match pick {
        GraySource::A if !has_alpha && letter(3) == Some('a') => {
            return Some("no alpha channel; keeping A, which reads as 255".into())
        }
        GraySource::R | GraySource::Luma if one && !gray => {
            format!("{} is flat; keeping it", pick.label())
        }
        GraySource::R | GraySource::Luma if !gray => {
            format!("R/G/B differ by more than 4/255; keeping {}", pick.label())
        }
        GraySource::G | GraySource::B | GraySource::A if picked.is_some_and(flat) => {
            format!("{} is flat; keeping it", pick.label())
        }
        _ => return None,
    };
    if let Some(p) = picked.filter(|&p| flat(p)) {
        let by_channel = [GraySource::R, GraySource::G, GraySource::B, GraySource::A];
        if let Some(s) = (0..4).find(|&c| c != p && !flat(c)).map(|c| by_channel[c]) {
            // The R form already says R/G/B differ; the others already say the pick is flat.
            let lead = if pick == GraySource::R && !one {
                format!("; R is flat and {} varies", s.label())
            } else {
                format!("; {} varies", s.label())
            };
            let _ = write!(
                why,
                "{lead} (channels.grayscale_source = \"{}\")",
                s.label().to_lowercase()
            );
        }
    }
    Some(why)
}

/// Whether CS's texture loader reads a `st` map written as `f`: it accepts RGBA8, BGRA8, BC1, BC2, BC3 and BC7 (and
/// BC5 UNORM for a detail map), so a skin map in any other format loads as nothing. True for every other sub-type.
pub fn cs_skin_loader_ok(st: Subtype, f: Format) -> bool {
    match st {
        Subtype::SkinRfaos | Subtype::SkinWet => {
            matches!(f, Format::Bc1 | Format::Bc3 | Format::Bc7 | Format::Rgba8)
        }
        Subtype::SkinDetail => {
            matches!(
                f,
                Format::Bc1 | Format::Bc3 | Format::Bc5 | Format::Bc7 | Format::Rgba8
            )
        }
        _ => true,
    }
}

/// Every (format, tag) pair a format picker may offer for `st` under `target` (owner, 2026-10-13): the pairs
/// `check_profile` raises nothing blocking or worse for from the format and tag alone. Empty for a sub-type
/// unavailable under `target` (CFG-UNAVAILABLE: nothing is written).
pub fn allowed_encodings(st: Subtype, target: Target) -> Vec<(Format, ColorTag)> {
    st.info().encoding_pairs(target).to_vec()
}

impl TypeInfo {
    pub fn encoding_pairs(self, target: Target) -> &'static [(Format, ColorTag)] {
        let st = self.subtype;
        if availability(target, st) != Availability::Available {
            return &[];
        }
        // Pickers ask per texture and per option, and a list depends on (type, target) alone: a rule that reads anything
        // else ends this table.
        type List = OnceLock<Vec<(Format, ColorTag)>>;
        static LISTS: [[List; Subtype::ALL.len()]; 2] =
            [const { [const { OnceLock::new() }; Subtype::ALL.len()] }; 2];
        let of_target = match target {
            Target::Cs => &LISTS[0],
            Target::Vanilla => &LISTS[1],
        };
        let Some(i) = self.builtin_index() else {
            return st.definition().map_or(&[], |d| &d.encodings);
        };
        of_target[i]
            .get_or_init(|| {
                let tags = [ColorTag::Srgb, ColorTag::Unorm, ColorTag::NotApplicable];
                Format::ALL
                    .into_iter()
                    .flat_map(|f| tags.map(|t| (f, t)))
                    .filter(|&(f, t)| pair_allowed(st, target, f, t, true))
                    .collect()
            })
            .as_slice()
    }
}

/// Whether `allowed_encodings` lists `(f, t)` for an available `st`. `alpha_removed` is whether the texture's alpha is
/// gone by the time it is encoded (Note NR5): the picker's list assumes it, IP2's inheritance test cannot.
fn pair_allowed(st: Subtype, target: Target, f: Format, t: ColorTag, alpha_removed: bool) -> bool {
    if st.is_custom() {
        return st.info().encoding_pairs(target).contains(&(f, t));
    }
    availability(target, st) == Availability::Available
        && !hdr_outside_cs(f, target)
        && encoding_warnings(st, st.category(), target, f, t, alpha_removed)
            .iter()
            .all(|w| w.severity < Severity::Blocking)
}

/// The §10 checks that Resolve can make from the profile, the file's path and its analysis.
///
/// A sub-type unavailable under the target (spec §3.1, §4.2) reports CFG-UNAVAILABLE only: that profile is never
/// written, so its format, tag, alpha and dimension checks would be a cascade of the one root cause.
pub fn check_profile(p: &Profile, f: &FileFacts, alpha_explicit: bool) -> Vec<Warning> {
    check_profile_with(
        p,
        f,
        alpha_explicit,
        "mips.filter",
        availability(p.target, p.subtype),
        None,
        false,
    )
}

/// [`check_profile`], naming `filter_key` where it blames the filter (Note NQ5).
fn check_profile_with(
    p: &Profile,
    f: &FileFacts,
    alpha_explicit: bool,
    filter_key: &str,
    available: Availability,
    rules: Option<&TargetRules>,
    group: bool,
) -> Vec<Warning> {
    use Code::*;
    let a = f.analysis;
    let st = p.subtype;
    if let Availability::Unavailable { fallback } = available {
        let fix = match fallback {
            Some(fb) => format!(
                "accept the fallback {} with --allow CFG-UNAVAILABLE",
                fb.id()
            ),
            None => "no fallback; change the type or the target".to_string(),
        };
        return vec![Warning::new(
            CfgUnavailable,
            match rules {
                Some(r) => format!("{} is unavailable under {}. {fix}", st.id(), r.name),
                None => format!("{} is unavailable under {:?}; {fix}", st.id(), p.target),
            },
        )];
    }
    let mut w = vec![];
    let mut add = |c: Code, m: String| w.push(Warning::new(c, m));
    // An HDR format (BC6H, RGBA16F) outside cs cannot be acknowledged: an error, added after the other checks.
    let hdr_outside_cs = hdr_outside_cs(p.format, p.target);
    // Note NC2: BC6H on a colour map from an 8-bit source or one with alpha; None outside cs (`hdr_outside_cs`).
    let bc6h_fault = bc6h_source_fault(st, p.target, p.format, f.info, a.alpha);
    if p.mips.normal_base == NormalBase::Keep && st.needs_unit_base(p.format) {
        add(
            CfgInvalid,
            format!("{} cannot keep normal length in {}. Choose XYZ storage or set mips.normal_base=renormalize.", st.id(), p.format.id()),
        );
    }
    if a.dds_cube && !st.is_cubemap() {
        add(
            CfgInvalid,
            "a cube DDS can only be re-encoded as a cubemap".into(),
        );
    }
    if a.dds_cube
        && st.is_cubemap()
        && p.cubemap
            .layout
            .is_some_and(|l| l != crate::config::CubeLayout::Hstrip)
    {
        add(
            CfgInvalid,
            "a cube DDS loads as its six faces; remove cubemap.layout for this file".into(),
        );
    }
    if !ALPHA_THRESHOLD.contains(&p.alpha.threshold) {
        add(
            CfgInvalid,
            format!(
                "alpha.threshold {} outside {ALPHA_THRESHOLD:?}",
                p.alpha.threshold
            ),
        );
    }
    // M2.5 (spec §6.4): the neutral roughness (0..=1) of the sub-types whose recipe reads it: `_rmaos`/`_rfaos` and
    // complex `_m`. The check also fires for a pre-packed file of that sub-type, which never reads the value; that is
    // harmless (the value is a profile-wide setting, so a bad one is worth flagging wherever it shows up).
    if st.info().uses_roughness_default() && !(0.0..=1.0).contains(&p.packing.roughness_default) {
        add(
            CfgInvalid,
            format!(
                "packing.roughness_default {} outside 0..=1",
                p.packing.roughness_default
            ),
        );
    }
    // Spec §6.2 clamp t (DECISIONS Note E, R2): read where a bake can write (Note PS4).
    if st.receives_variance()
        && (p.mips.bake_clamp.is_nan() || p.mips.bake_clamp <= 0.0 || p.mips.bake_clamp > 1.0)
    {
        add(
            CfgInvalid,
            format!("mips.bake_clamp {} outside (0, 1]", p.mips.bake_clamp),
        );
    }
    // Note FM29: the size `resize` never halves below; 0 has no meaning of its own, and above the input limit it can
    // never be reached.
    if !(1..=16384).contains(&p.resize_floor) {
        add(
            CfgInvalid,
            format!("resize_floor {} outside 1..=16384", p.resize_floor),
        );
    }
    // Note LX8: the Kaiser half-width is a key of its own, checked whatever the filter, like `resize_floor`.
    if !(3..=8).contains(&p.mips.kaiser_width) {
        add(
            CfgInvalid,
            format!("mips.kaiser_width {} outside 3..=8", p.mips.kaiser_width),
        );
    }
    // Only `auto` may fall back to DX10 when the format or tag has no legacy form.
    if p.header == HeaderForm::Legacy
        && resolve_header(p.format, p.srgb_tag(), HeaderForm::Legacy) != ResolvedHeader::Legacy
    {
        let what = if p.srgb_tag() { "_SRGB " } else { "" };
        add(
            CfgInvalid,
            format!(
                "no legacy FourCC for {what}{:?}; use dx10 (header=dx10 or auto)",
                p.format
            ),
        );
    }
    if let Some(s) = &p.channels.swizzle {
        if s.len() != 4 || !s.chars().all(|c| "rgba01".contains(c)) {
            add(
                CfgInvalid,
                format!("channels.swizzle '{s}' must be 4 of r,g,b,a,0,1"),
            );
        }
    }
    if let Some(def) = st.definition() {
        if p.alpha.policy != AlphaPolicy::Data
            || p.color.content != ColorContent::Linear
            || p.encoder.perceptual
        {
            add(
                CfgInvalid,
                format!(
                    "{} needs linear data, alpha.policy = data and encoder.perceptual = false.",
                    def.id
                ),
            );
        }
        if def.channels.contains(&None) {
            let mut message = String::new();
            for (i, name) in ["R", "G", "B", "A"].into_iter().enumerate() {
                if def.channels[i].is_some() {
                    continue;
                }
                let (lo, hi) = if i == 3 {
                    (a.channels[i].min, a.channels[i].max)
                } else {
                    let (lo, hi, _) = colour_lane(p, a, i);
                    (lo, hi)
                };
                let fill: u8 = if i == 3 { 255 } else { 0 };
                if lo != hi || lo != f32::from(fill) / 255. {
                    use std::fmt::Write;
                    if message.is_empty() {
                        message.push_str("Fill undeclared lanes:");
                    }
                    let _ = write!(message, " {name}={fill}");
                    if lo != hi {
                        message.push_str(" (replaces varying data)");
                    }
                }
            }
            if !message.is_empty() {
                add(CfgKeyIgnored, message);
            }
        }
        if p.encoder.bc7_weights.is_none()
            && def.weights.is_some()
            && matches!(p.format, Format::Bc1 | Format::Bc3)
        {
            add(
                EncWeightsIgnored,
                format!(
                    "{} cannot use the four BC7 weights of {}.",
                    p.format.id(),
                    def.id
                ),
            );
        }
    }
    if !st.is_custom() && st.info().requires_data_alpha() {
        if p.channels.swizzle.is_some() {
            add(
                CfgInvalid,
                "hair_normal_flow takes no channels.swizzle: each channel is one part of the normal or the flow".into(),
            );
        }
        if p.alpha.policy != AlphaPolicy::Data {
            add(
                CfgInvalid,
                "hair_normal_flow needs alpha.policy = data: its alpha is the flow's Y".into(),
            );
        }
        // The loader counts a legacy A8L8 DDS as four channels; its unknown DXGI format (0) tells it from RGBA.
        let missing = match (f.info.channels, f.info.has_alpha) {
            (0 | 1, _) => Some("green, blue or alpha"),
            (2, false) => Some("blue or alpha"),
            (2, true) => Some("green or blue"),
            (3, _) => Some("alpha"),
            _ if a.dds_dxgi == Some(0) => Some("green or blue"),
            _ => None,
        };
        if let Some(missing) = missing {
            add(
                CfgInvalid,
                format!("hair_normal_flow needs an image with the normal in red and green and the flow in blue and alpha; this one has no {missing}"),
            );
        }
    }
    let hdr = p.format.is_hdr();
    // Note FM39: the profile stays `data`; only the refusal is skipped, and the encode ignores the alpha as `remove` does.
    let written = written_alpha(p, a);
    let alpha_gone = if st.is_custom() {
        !st.info().requires_data_alpha()
    } else {
        written_alpha_gone(p, &written)
    };
    // Note NR5: a landscape diffuse's alpha is its snow mask, so BC1 needs it gone (or none to begin with).
    let encoding = encoding_warnings(st, p.category, p.target, p.format, p.color.tag, alpha_gone);
    w.extend(encoding);
    let mut add = |c: Code, m: String| w.push(Warning::new(c, m));
    if st == Subtype::SkinWet && a.grayscale {
        add(
            SkinWetGrey,
            "CS Advanced Skin no longer reads grey wet maps; supply a tangent normal with the wet mask in alpha"
                .into(),
        );
    }
    if let Err(why) = crate::filter::filter_allowed(p) {
        let id = serde_json::to_value(p.mips.filter).unwrap_or_default();
        add(
            CfgInvalid,
            format!("{filter_key} = {}: {why}", id.as_str().unwrap_or("?")),
        );
    }
    let srgb = p.srgb_tag();
    if srgb && f.input.game_path.split('/').any(|c| c == "lod") {
        add(TagSrgbLod, "LOD shaders reject _SRGB".into());
    }
    if (p.color.content == ColorContent::Linear && srgb)
        || (p.category == Category::Color
            && p.color.content == ColorContent::Linear
            && !f.info.is_float)
    {
        add(
            TagContentMismatch,
            "colour content and DDS tag disagree".into(),
        );
    }
    // DECISIONS R10: roughness is linear data. sRGB content would decode it before the mips and the variance bake.
    if st.packs_roughness() && p.color.content == ColorContent::Srgb {
        add(
            TagContentMismatch,
            "roughness member with sRGB content: roughness is linear data, so it is not variance-baked".into(),
        );
    }
    // Note FM: BC1 stores alpha only as 1-bit alpha, which `encoder.bc1_alpha` turns on; `data` alpha never fits,
    // except an empty one (FM39).
    if p.format == Format::Bc1 && !alpha_gone {
        if !stores_alpha(p) {
            let fix = if p.alpha.policy == AlphaPolicy::Data {
                "choose BC7/BC3 or remove the alpha"
            } else {
                "set encoder.bc1_alpha for 1-bit alpha, choose BC7/BC3, or remove the alpha"
            };
            let msg = if st.is_complex_material()
                && p.alpha.policy == AlphaPolicy::Data
                && alpha_empty(a)
            {
                "BC1 cannot keep a complex material's alpha 0; an opaque `_m` is read as an env mask. Use BC7/BC3, or the envmask type."
                    .to_string()
            } else {
                format!(
                    "BC1 keeps no alpha.policy {:?} alpha; {fix}",
                    p.alpha.policy
                )
            };
            add(FmtBc1Alpha, msg);
        } else if written.source && written.varying {
            // shortcut: the soft share of an alpha read from a colour channel is not judged: those channels have no
            // histogram. Add one when a user meets it.
            let n = (u64::from(a.width) * u64::from(a.height)).max(1);
            let soft = n.saturating_sub(a.alpha_hist.eq0 + a.alpha_hist.eq255);
            if soft as f64 / n as f64 > BC1_SOFT_ALPHA_SHARE {
                add(
                    AlphaBc1OneBit,
                    format!(
                        "{:.1}% of texels have alpha between 1 and 254; BC1 1-bit alpha cuts them at {}",
                        soft as f64 * 100.0 / n as f64,
                        crate::encode::alpha_cut(&p.alpha)
                    ),
                );
            }
        }
    }
    // Note FM38: rgb8 stores no alpha at all, so any policy but `remove` is a loss the user must choose (an empty `data`
    // alpha is not one, Note FM39).
    if p.format == Format::Rgb8 && !alpha_gone {
        let id = serde_json::to_value(p.alpha.policy).unwrap_or_default();
        add(
            FmtRgb8Alpha,
            format!(
                "RGB8 stores no alpha, but alpha.policy is {}; choose a format with alpha or set alpha.policy to remove",
                id.as_str().unwrap_or("?")
            ),
        );
    }
    if p.format.legacy_only() && p.header == HeaderForm::Dx10 {
        add(
            CfgInvalid,
            format!("no DX10 form for {:?}; use header=legacy or auto", p.format),
        );
    }
    if p.encoder.perceptual
        && !(p.category == Category::Color && p.alpha.policy != AlphaPolicy::Data)
    {
        add(
            FmtPerceptualData,
            "perceptual BC1/BC3/BC7 is allowed only for colour without data alpha".into(),
        );
    }
    // DECISIONS Note CP: the weights reach bc7e only, and only without perceptual (bc7e's own weights win there).
    // `perceptual` itself also reaches BC1 and BC3 colour (rgbcx Rec.709 weights, FM42); other formats ignore it.
    // `linear` is the plain encode everywhere, so it is never "ignored".
    if let Some(w) = p.encoder.bc7_weights.filter(|w| *w != Bc7Weights::Linear) {
        let why = if p.format != Format::Bc7 {
            Some("the format is not BC7")
        } else if p.encoder.perceptual {
            Some("encoder.perceptual is on, and bc7e then uses its own weights")
        } else {
            None
        };
        if let Some(why) = why {
            let w = serde_json::to_value(w).unwrap_or_default();
            add(
                EncWeightsIgnored,
                format!("encoder.bc7_weights = {w} has no effect: {why}"),
            );
        }
    }
    // Notes NF2, NF5, NR4: `Profile::bc1_channel_applies` is the rule; `p` is the resolved profile, so a preset's
    // perceptual counts. The first reason is named. `bc1_alpha` is a reason on BC1 only (BC3 ignores it). `linear` is
    // the plain encode, so it is never "ignored".
    if p.encoder.bc1_weights == Some(Bc1Weights::Channel) {
        let why = if !p.bc1_channel_subtype() {
            Some("the texture is not a packed map of three or more channels")
        } else if !matches!(p.format, Format::Bc1 | Format::Bc3) {
            Some("the format is not BC1 or BC3")
        } else if p.format == Format::Bc1 && p.encoder.bc1_alpha {
            Some("encoder.bc1_alpha is on")
        } else if p.encoder.perceptual {
            Some("encoder.perceptual is on")
        } else {
            None
        };
        if let Some(why) = why {
            add(
                EncBc1WeightsIgnored,
                format!("`encoder.bc1_weights = channel` has no effect: {why}"),
            );
        }
    }
    // Owner 2026-10-11 (DECISIONS P25): an alpha the user explicitly removed is their decision, not a loss; a
    // PBR normal's alpha is vanilla specular that PBR does not use, so dropping it is silent. Any other
    // discarded varying alpha (an inferred remove, or a format that cannot store it) still blocks.
    let explicit_remove = alpha_explicit && p.alpha.policy == AlphaPolicy::Remove;
    // A grayscale map that picks A (`channels.grayscale_source = "a"`) packs the alpha as its data (Note FM36).
    let alpha_is_data =
        p.category == Category::Grayscale && p.channels.grayscale_source == GraySource::A;
    // Note NC2 (P6): FMT-BC6H-SOURCE names a source alpha too, so one cause raises one code; it does not speak for an
    // alpha a swizzle makes (Note PB1).
    if written.varying
        && !st.is_custom()
        && !explicit_remove
        && !alpha_is_data
        && !bc6h_fault.as_ref().is_some_and(|f| f.alpha)
        && (p.alpha.policy == AlphaPolicy::Remove || !stores_alpha(p))
    {
        // A PBR normal's vanilla specular alpha is dropped silently (no code), except an explicit `data` that BC5
        // or RG8 cannot keep (Notes IP4, NZ1); anything else blocks.
        let lost_data = stores_two_channels(p.format) && p.alpha.policy == AlphaPolicy::Data;
        if !st.is_pbr_normal() || lost_data {
            add(
                LossAlphaData,
                "alpha that is not fully opaque would be discarded".into(),
            );
        }
    }
    // Note SD4: `written` above reads the source's alpha under `remove`, so the one a swizzle makes is asked about here.
    if !explicit_remove && !alpha_is_data && !st.is_pbr_normal() && drops_swizzled_alpha(p, a) {
        add(
            LossAlphaSwizzle,
            "the alpha made by channels.swizzle is not written (alpha is removed)".into(),
        );
    }
    // S1, XE18: report the source range before Preprocess or Quantise clips it.
    // Values outside that range are lost: a warning, never a block.
    if st.is_cubemap() {
        // A cube's own check (DECISIONS DS7): `cubemap.highlight_clamp` is the way to keep or tame highlights.
        if f.info.is_float && a.peak_luminance > 1.0 && p.cubemap.highlight_clamp.is_none() {
            add(
                LossClampHdr,
                "highlights above 1.0 will clip: set cubemap.highlight_clamp (for example 4)"
                    .into(),
            );
        }
    } else if f.info.is_float && !hdr {
        // Note NC16: RGB as the conversion reads it (a straight-alpha EXR's stored values); alpha is the same either way,
        // and counts only when Preprocess reads it (Note NC17: an alpha `remove` drops unread is never clamped).
        let (rgb_lo, rgb_hi) = converted_rgb_range(p, a);
        let alpha =
            (f.info.has_alpha && crate::ops::reads_source_alpha(p)).then_some(&a.channels[3]);
        let lo = rgb_lo
            .into_iter()
            .chain(alpha.map(|c| c.min))
            .fold(f32::MAX, f32::min);
        let hi = rgb_hi
            .into_iter()
            .chain(alpha.map(|c| c.max))
            .fold(f32::MIN, f32::max);
        if lo < 0.0 || hi > 1.0 {
            add(
                LossClampHdr,
                format!("float values range {lo} to {hi}: values outside [0, 1] are clamped"),
            );
        }
    }
    if p.category == Category::Grayscale {
        if let Some(why) = gray_pick_problem(p, a, f.info.has_alpha) {
            add(ChanNotGray, why);
        }
    }
    // A dual-vector normal's blue is its second vector, and both vectors are renormalised at export, the reason
    // `reconstruct_z` skips it too (Note PQ3).
    if p.category == Category::Normal
        && !st.info().packed_vectors()
        && st.normal_family() != Some(NormalFamily::ModelSpace)
        && a.normal_len_err > NORMAL_LEN_TOL
        && !p.channels.reconstruct_z
    {
        add(
            ChanNormalLength,
            format!(
                "mean |length-1| = {:.3}; is this a normal map, or does it need Z rebuilt?",
                a.normal_len_err
            ),
        );
    }
    if st.is_m_map()
        && p.format == Format::Bc7
        && !p.alpha.exact_opaque
        // An alpha-0 complex `_m` (DECISIONS AH1/AH2) has no opaque block to round to 254.
        && !crate::ops::complex_alpha_zero(p, f.info.has_alpha)
    {
        // BC7 only: its alpha endpoints are quantised, so opaque alpha can decode as 254, and a flat 0 or 255 off,
        // unless the channel guard's A (`alpha.exact_opaque`, Note LR) is on. BC3's alpha block stores 255 exactly, so
        // it carries no such risk. Not conditional on the alpha policy: `remove` drops the source alpha, but BC7 still
        // encodes an alpha channel (DECISIONS Notes A and D, spec §5.8).
        add(
            AlphaExactOffM,
            "channel guard A is off on an _m written as BC7; alpha 0 and 255 may not stay exact for PGPatcher/ENB"
                .into(),
        );
    }
    if st.is_complex_material()
        && p.alpha.parallax == Some(true)
        && p.alpha.policy != AlphaPolicy::Remove
        && !f.info.has_alpha
    {
        add(
            AlphaParallaxNoAlpha,
            "parallax is on but the source has no alpha channel: alpha 0 is written (complex material on, \
             parallax off)"
                .into(),
        );
    }
    // S-mips-7: the DIM checks read the size Preprocess writes. DIM-RESIZED is pushed after the last `add` (ruling F3).
    let (ow, oh) = crate::resize::target_dims((a.width, a.height), p);
    let mut resized = resized_warning((a.width, a.height), (ow, oh), p);
    // A cube's source size is not its face size: its checks read the face (DECISIONS DS7). With no layout the
    // planner marks the file unclear, so no DIM-* here. Only a `mips.levels = "none"` texture keeps an odd size.
    if !st.is_cubemap() && !(ow.is_power_of_two() && oh.is_power_of_two()) {
        add(DimNpot, format!("{ow}x{oh} is not a power of two"));
    }
    if !st.is_cubemap() && ow.min(oh) < 4 {
        add(DimSmall, "base dimension below 4 px".into());
    }
    if st.is_cubemap() {
        resized = None;
        if let Some(layout) = cube_layout(p, f, group) {
            use crate::cube::layout::{face_size, source_cell};
            let src = (a.width, a.height);
            let cell = source_cell(layout, src);
            let shown = face_size(p, layout, src);
            if shown != cell {
                resized = Some(
                    Warning::new(DimResized, format!("face {cell} → {shown}"))
                        .with_data(json!({ "from": [cell, cell], "to": [shown, shown] })),
                );
            }
            if shown < 4 {
                add(DimSmall, format!("cube face {shown} px is below 4"));
                // DS20: `allow` cannot acknowledge this one, so no tiny picture cube is written.
                add(
                    CfgInvalid,
                    format!(
                        "cube face {shown} px is below 4; only `sdc cubemap-marker` writes a 1x1 cube"
                    ),
                );
            }
        }
        cube_checks(p, &mut add);
    }
    if st.is_hair_flow() && ow.min(oh) <= 32 {
        add(
            DimFlowSmall,
            "CS ignores _flow maps of 32 px or less".into(),
        );
    }
    // Complex grass (design §3.5, §3.7, §4; rulings R1, R4, R7, R9).
    if st.is_complex_grass() {
        // The format and tag half is `encoding_warnings`'s; one CFG-INVALID either way.
        if !grass_encoding_bad(p.format, p.color.tag) {
            if let Some(why) = resize_refusal(p, (a.width, a.height), p.resize) {
                add(CfgInvalid, why.into());
            }
        }
        match &a.grass {
            Some(g) if a.is_pot => {
                if g.top_opaque {
                    add(
                        GrassTopOpaque,
                        "top half (diffuse) alpha is fully opaque: the grass has no transparency"
                            .into(),
                    );
                }
                if g.bottom_unit_share < crate::grass::GRASS_UNIT_SHARE {
                    add(
                        GrassNormals,
                        format!(
                            "{:.1}% of bottom-half texels are unit-length normals (|L-1| < 0.1); 99% expected",
                            g.bottom_unit_share * 100.0
                        ),
                    );
                }
                if g.corner_err >= crate::grass::CS_GRASS_THRESHOLD {
                    add(
                        GrassDetectSource,
                        format!(
                            "source bottom-left texel has |L-1| = {:.3} >= 0.03: Community Shaders would not detect \
                             it as complex grass; mip 0 is renormalised, so the written file passes unless \
                             mips.normal_base = keep",
                            g.corner_err
                        ),
                    );
                }
            }
            _ => add(
                GrassShape,
                format!(
                    "{}x{}: complex_grass needs a power-of-two width and height = 2 x width",
                    a.width, a.height
                ),
            ),
        }
    }
    // DECISIONS S6: a re-encoded block-compressed DDS keeps its compression error and gains a second one [SC §7].
    if let Some(src) = a
        .dds_dxgi
        .and_then(crate::dds::from_dxgi)
        .filter(|f| f.block_bytes().is_some())
    {
        let name = match src.as_format() {
            Some((fmt, srgb)) => format!(
                "{}{}",
                fmt.id().to_uppercase(),
                if srgb { "_SRGB" } else { "" }
            ),
            None => format!("{src:?}"),
        };
        add(
            LossReencode,
            format!("compressed DDS ({name}) re-encoded: its compression error is kept and a new one is added; convert the source image if you have it"),
        );
    }
    for c in contradictions(p, f) {
        add(SugContradiction, c);
    }
    refresh_coverage_notice(&mut w, (a.width, a.height), (ow, oh), p);
    w.extend(resized);
    // DECISIONS S9: the count Preprocess will replace: R, G, B always, A only when the alpha is kept. RGB as the
    // conversion reads it (Note NC17): a straight-alpha EXR's stored counts, as `rgb_peak` reads them.
    let kept_alpha = p.alpha.policy != AlphaPolicy::Remove;
    let rgb_nonfinite = match a.exr_stored {
        Some(s) if p.alpha.exr_straight => s.nonfinite,
        _ => [a.nonfinite[0], a.nonfinite[1], a.nonfinite[2]],
    };
    let samples: u64 =
        rgb_nonfinite.iter().sum::<u64>() + if kept_alpha { a.nonfinite[3] } else { 0 };
    if samples > 0 {
        w.push(
            Warning::new(
                InNonfinite,
                format!("{samples} NaN or infinite source samples are replaced before processing"),
            )
            .with_data(json!({ "samples": samples })),
        );
    }
    if let Some(fault) = bc6h_fault {
        w.push(Warning::new(FmtBc6hSource, fault.reason()));
    }
    if hdr_outside_cs {
        // Not a "—" cell with a fallback to accept: `--allow CFG-UNAVAILABLE` must not let it through [D#3].
        w.push(Warning {
            severity: Severity::Error,
            ..Warning::new(
                CfgUnavailable,
                if p.format == Format::Bc6hUf16 {
                    "BC6H is usable only under Community Shaders; choose another format"
                } else {
                    "RGBA16F is usable only under Community Shaders; choose another format"
                },
            )
        });
    }
    w
}

/// A slot reference can turn a one-level resize into a copy, or vice versa.
pub(crate) fn refresh_coverage_notice(
    warnings: &mut Vec<Warning>,
    from: (u32, u32),
    to: (u32, u32),
    p: &Profile,
) {
    if p.mips.coverage_target != CoverageTarget::Sampled {
        return;
    }
    const MESSAGE: &str =
        "mips.coverage_target has no effect because no level is fitted for alpha coverage";
    warnings.retain(|w| w.code != Code::CfgKeyIgnored || w.message != MESSAGE);
    if !p.coverage_enabled()
        || p.subtype.is_cubemap()
        || (from == to && crate::mips::level_count(to.0, to.1, &p.mips.levels) == 1)
    {
        warnings.push(Warning::new(Code::CfgKeyIgnored, MESSAGE));
    }
}

/// DIM-RESIZED when a `from` source is written at `to` (Note FM29): the message names both sizes, and `resize` when it
/// took part.
pub(crate) fn resized_warning(from: (u32, u32), to: (u32, u32), p: &Profile) -> Option<Warning> {
    (to != from).then(|| {
        let mode = match p.resize {
            ResizeMode::None => String::new(),
            m => format!(
                " (resize = {})",
                serde_json::to_value(m)
                    .unwrap_or_default()
                    .as_str()
                    .unwrap_or("?")
            ),
        };
        Warning::new(
            Code::DimResized,
            format!("{}x{} → {}x{}{mode}", from.0, from.1, to.0, to.1),
        )
        .with_data(json!({ "from": [from.0, from.1], "to": [to.0, to.1] }))
    })
}

/// Whether `--allow` can lift the blocking `code` of `job`: CFG-UNAVAILABLE only where the type has a fallback to accept,
/// FMT-CS-SKIN-LOADER and FMT-TARGET-FORBIDS never (the reader cannot use that output).
pub fn allow_lifts(job: &ResolvedJob, code: Code) -> bool {
    match code {
        Code::FmtCsSkinLoader | Code::FmtTargetForbids => false,
        Code::CfgUnavailable => matches!(
            availability(job.profile.target, job.profile.subtype),
            Availability::Unavailable { fallback: Some(_) }
        ),
        _ => true,
    }
}

/// Codes of `warnings` at severity `sev` (SUG-LOW-CONFIDENCE excluded), in first-seen order without repeats.
fn codes_at(warnings: &[Warning], sev: Severity) -> Vec<Code> {
    let mut v: Vec<Code> = vec![];
    for w in warnings
        .iter()
        .filter(|w| w.severity == sev && w.code != Code::SugLowConfidence)
    {
        if !v.contains(&w.code) {
            v.push(w.code);
        }
    }
    v
}

/// Spec §4.4: the job of a raw packing input. Nothing is written; the profile is the built-in `generic_data`
/// placeholder and is never used. It is a raw map waiting for `pack::plan::plan_packing`, which consumes it into a
/// recipe or re-tags it `PACK-UNUSED-INPUT`. `hand`: the role was set by `helper.role` (Note DY), which a sub-type
/// does not undo.
fn packing_input_job(
    ctx: &ResolveCtx,
    f: &FileFacts,
    term: &str,
    role: RawMap,
    hand: bool,
) -> ResolvedJob {
    let profile = ctx.placeholder(Subtype::GenericData);
    let msg = if hand {
        format!(
            "helper.role = \"{}\": a channel-packing input, not converted on its own; set helper.role = \"none\" to convert it alone",
            role.id()
        )
    } else {
        format!(
            "_{term} is a raw {} map: a channel-packing input, not converted on its own; set a type for it to convert it alone",
            role.id()
        )
    };
    ResolvedJob {
        warnings: vec![Warning::new(Code::InPackingInput, msg)
            .with_data(json!({ "role": role, "term": term }))],
        ..ResolvedJob::from_input(
            f.input,
            &f.set.key,
            profile,
            JobStatus::PackingInput { role },
        )
    }
}

/// Resolve one file: sub-type decision, layered profile, §10 checks and status (spec §5.2).
pub fn resolve_file(ctx: &ResolveCtx, f: &FileFacts) -> ResolvedJob {
    resolve_file_with(ctx, f, false)
}

/// [`resolve_file`] for a file the plugin scanner names as the diffuse of a GRAS model (`gras_diffuse`, complex grass
/// design §5, ruling R11): when nothing explicit chose its sub-type and its analysis passes the detection tests, its
/// top suggestion becomes a high-confidence `complex_grass`, on either target (Note AZ reverses ruling R1).
pub fn resolve_file_with(ctx: &ResolveCtx, f: &FileFacts, gras_diffuse: bool) -> ResolvedJob {
    resolve_file_read_by(ctx, f, gras_diffuse, false)
}

/// [`resolve_file_with`] for a file that, where `read_by_non_pbr`, a borrowing set whose shader does not rebuild Z also
/// reads: the resolve must know before it picks a default format (Note SG).
pub(crate) fn resolve_file_read_by(
    ctx: &ResolveCtx,
    f: &FileFacts,
    gras_diffuse: bool,
    read_by_non_pbr: bool,
) -> ResolvedJob {
    let group = ctx.files.group(&f.set.key);
    let gras_diffuse = gras_diffuse && ctx.files.shader_member(&f.set.key, &f.input.path);
    let mut d = decide_subtype_with(ctx, f, gras_diffuse);
    // Note DY (rulings 12, 13): a hand-set helper role on an image wins over its name and a requested sub-type;
    // `none` makes it an ordinary file.
    let role = f
        .input
        .kind
        .is_image()
        .then(|| helper_requested(ctx, f.input).role)
        .flatten();
    match role {
        Some(crate::helper::HelperRole::Raw(r)) => {
            return packing_input_job(ctx, f, r.id(), r, true)
        }
        Some(crate::helper::HelperRole::NotHelper) => {
            if gras_diffuse {
                suggest_grass(ctx, f, &mut d);
            }
            let mut job = resolve_unhinted(ctx, f, d, Inherit::Own, read_by_non_pbr);
            attach_edge_evidence(ctx, &mut job);
            return job;
        }
        None => {}
    }
    // Spec §4.4: a raw map is a packing input unless a rule or --set names its sub-type.
    if let Some(group) = group {
        if group.maps.slot(f.input).is_none()
            && !matches!(
                d.provenance,
                Provenance::User | Provenance::Rule(_) | Provenance::ProjectFile
            )
        {
            if let Some(raw) = crate::pack::plan::raw_role(f.input) {
                return packing_input_job(ctx, f, raw.id(), raw, false);
            }
        }
        return resolve_unhinted(ctx, f, d, Inherit::Own, false);
    }
    if let Some(Vocab {
        term,
        role: VocabRole::PackingInput(role),
    }) = vocab_for(f)
    {
        if !matches!(
            d.provenance,
            Provenance::User | Provenance::Rule(_) | Provenance::ProjectFile
        ) {
            // Fuzz-1, Fuzz-18: a fuzz map the set does not read as the skin mask is the PBR fuzz texture, decided by
            // the set (provenance `set`, never a suggestion, so nothing records it). `fuzz_f_output` names it below.
            let pbr = *role == RawMap::Fuzz
                && crate::pack::plan::fuzz_reading(ctx, f.set, f.input)
                    == crate::pack::plan::FuzzReading::Pbr;
            // Fuzz-4: a PBR set's own `_f` wins; the fuzz map stays a waiting input that `plan_packing` lists unused.
            // `set.suffixes` holds `f` here only from the set's own `_f` member (an image or a kept DDS): `api/grouping.rs`
            // resolves a fuzz-stem member against the real set, never against the clone that gains `f`, and the real
            // set never gains it (only `set_resolved` reads a copy with it). A kept DDS at the fuzz map's own
            // `<base>_f.dds` is no `_f` of the set (`group::is_fuzz_own_f`, Note JQ53): `api::member_set` hands the
            // fuzz map a copy without that `f`. Packing names the member from its resolved subtype (F15).
            if !pbr || f.set.suffixes.contains("f") {
                return packing_input_job(ctx, f, term, *role, false);
            }
            let mut suggestions = vec![Suggestion {
                subtype: Subtype::PbrFuzz,
                confidence: Confidence::High,
                reason: crate::suggest::FUZZ_PBR_REASON.into(),
            }];
            suggestions.append(&mut d.suggestions);
            d = SubtypeDecision {
                subtype: Subtype::PbrFuzz,
                provenance: Provenance::Set,
                decided: true,
                suggestions,
                waits: false,
            };
        }
    }
    // Note DR: in a set that is Advanced skin by other evidence, `_f` is the fuzz mask (a metal-like grey map), a
    // packing input of the `_rfaos` G; it never makes the set skin itself (`_f` is no `RawMap::INPUTS` member).
    if !matches!(
        d.provenance,
        Provenance::User | Provenance::Rule(_) | Provenance::ProjectFile
    ) && crate::pack::plan::skin_f_candidate(ctx, f.set, f.input)
    {
        return packing_input_job(ctx, f, "f", RawMap::Fuzz, false);
    }
    if gras_diffuse {
        suggest_grass(ctx, f, &mut d);
    }
    let mut job = resolve_unhinted(ctx, f, d, Inherit::Own, read_by_non_pbr);
    if let Some(out) = fuzz_f_output(ctx, f, &job) {
        job.output = out;
    }
    attach_edge_evidence(ctx, &mut job);
    job
}

/// Fuzz-10: a `_fuzz`/`_sheen` map resolved as `pbr_fuzz` on cs is the PBR fuzz texture, written `<base>_f.dds`. Not
/// when its output is an explicit path (not the Discover default `<stem>.dds`), nor beside an `_f` member: there the
/// fuzz map keeps its own name, so the two never clash. A kept DDS at the `<base>_f.dds` path is the map's own earlier
/// output, not an `_f` member (Note JQ53, see the Fuzz-4 test). A hand role never gets here (`resolve_file_with`).
fn fuzz_f_output(ctx: &ResolveCtx, f: &FileFacts, job: &ResolvedJob) -> Option<PathBuf> {
    let stem = f.input.rel.file_stem()?.to_string_lossy();
    let default = f
        .input
        .output
        .file_name()
        .is_some_and(|n| n.to_string_lossy() == format!("{stem}.dds"));
    // Its vocabulary role is the fuzz map test (`group::is_fuzz_stem`); `group::fuzz_f_path` names the output.
    let (_, term) = crate::group::split_vocab(&stem)?;
    if ctx.target != Target::Cs
        || f.alias.is_some()
        || term.role != crate::group::VocabRole::PackingInput(RawMap::Fuzz)
        || job.profile.subtype != Subtype::PbrFuzz
        || !default
        || f.set.suffixes.contains("f")
    {
        return None;
    }
    crate::group::fuzz_f_path(f.input)
}

/// Design §5: the auto-tag, only over a suggestion (a `--set`, rule, `[files]` entry or set shader has decided already).
fn suggest_grass(ctx: &ResolveCtx, f: &FileFacts, d: &mut SubtypeDecision) {
    if ctx
        .shaders
        .get(&f.set.key)
        .is_some_and(|p| p.provenance == crate::shader::ShaderOrigin::Set)
        || !matches!(d.provenance, Provenance::Suggestion)
        || !crate::grass::looks_like_grass(f.analysis)
    {
        return;
    }
    d.suggestions.insert(
        0,
        Suggestion {
            subtype: Subtype::ComplexGrass,
            confidence: Confidence::High,
            reason: "diffuse of a GRAS model; 1:2; bottom-left texel passes CS's 0.03 test; >= 99% unit normals in the bottom half"
                .into(),
        },
    );
    d.subtype = Subtype::ComplexGrass;
    d.decided = ctx.accept == AcceptSuggestions::High;
}

/// Resolve a file whose sub-type is decided, by `decide_subtype` or by a packing recipe (spec §6.4): layered
/// profile, §10 checks and status.
pub fn resolve_decided(ctx: &ResolveCtx, f: &FileFacts, d: SubtypeDecision) -> ResolvedJob {
    resolve_decided_inheriting(ctx, f, d, None)
}

pub(crate) fn resolve_pack(
    ctx: &ResolveCtx,
    f: &FileFacts,
    d: SubtypeDecision,
    green: Option<GreenConvention>,
) -> ResolvedJob {
    if let Some(g) = green {
        resolve_unhinted(ctx, f, d, Inherit::LooseGreen(g), false)
    } else {
        resolve_decided(ctx, f, d)
    }
}

/// [`resolve_file_with`] for a target whose filled image `f` describes, filled by a helper of `role`. A hair flow makes it
/// `hair_normal_flow` (Note PP), decided by the set, with the suggestions its name gives a plain normal. `unfilled` is the
/// target's job without the helper.
pub(crate) fn resolve_filled(
    ctx: &ResolveCtx,
    f: &FileFacts,
    gras_diffuse: bool,
    role: RawMap,
    unfilled: &ResolvedJob,
) -> ResolvedJob {
    if role != RawMap::HairFlow {
        let keeps_blue = unfilled.read_by_non_pbr || unfilled.keeps_blue;
        return resolve_file_read_by(ctx, f, gras_diffuse, keeps_blue);
    }
    let d = SubtypeDecision {
        subtype: Subtype::HairNormalFlow,
        provenance: Provenance::Set,
        decided: true,
        waits: false,
        ..decide_subtype_with(ctx, f, gras_diffuse)
    };
    let mut job = resolve_unhinted(
        ctx,
        f,
        d,
        Inherit::Filled(unfilled),
        unfilled.read_by_non_pbr,
    );
    attach_edge_evidence(ctx, &mut job);
    job
}

/// Note PP: the settings that say how the source normal's green and blue are read are the plain normal's, wherever it got
/// them (`[subtypes.normal]` and the two-channel default included).
fn take_source_normal(
    p: &mut Profile,
    prov: &mut BTreeMap<String, Provenance>,
    normal: &ResolvedJob,
) {
    let from = &normal.profile.channels;
    p.channels.green_convention = from.green_convention;
    p.channels.flip_green = from.flip_green;
    p.channels.reconstruct_z = from.reconstruct_z;
    for key in [
        "channels.green_convention",
        "channels.flip_green",
        "channels.reconstruct_z",
    ] {
        match normal.provenance.get(key) {
            Some(source) => prov.insert(key.into(), source.clone()),
            None => prov.remove(key),
        };
    }
}

/// Note PP: what a plain normal's job says about its source image, which the packed image no longer shows.
/// IN-NONFINITE is counted by the packing (`helper::apply_fill`), and the green notices are judged again on the settings of
/// [`take_source_normal`].
fn of_source_normal(w: &Warning) -> bool {
    matches!(w.code, Code::ChanNormalLength | Code::SugContradiction)
}

/// [`resolve_decided`] for a derived job (Note IP2). `inherited` is its source file when that has another sub-type, so
/// the per-file format and tag that matched the source are the source's own and a forbidden one is dropped.
pub fn resolve_decided_inheriting(
    ctx: &ResolveCtx,
    f: &FileFacts,
    d: SubtypeDecision,
    inherited: Option<&InputFile>,
) -> ResolvedJob {
    let inherit = inherited.map_or(Inherit::Own, Inherit::Source);
    let mut job = resolve_unhinted(ctx, f, d, inherit, false);
    attach_edge_evidence(ctx, &mut job);
    job
}

/// Note NR9: the scanned meshes' clamp mode for an `auto` output, keyed by its final output path, so it runs once,
/// after anything that renames the output (Fuzz-10's `_f`). The last word on the profile, so the hash,
/// `resolve_edges` and the plan-time fill all read it.
fn attach_edge_evidence(ctx: &ResolveCtx, job: &mut ResolvedJob) {
    if !ctx.edge_evidence.is_empty()
        && !job.profile.subtype.is_custom()
        && ctx.files.shader_member(&job.set_key, &job.input)
        && crate::edge_evidence::qualifies(job)
    {
        job.profile.edge_evidence = crate::edge_evidence::edge_key(job, ctx.export)
            .and_then(|k| ctx.edge_evidence.get(&k))
            .copied();
    }
}

/// Whether `output` lies under `textures\pbr\`, by its last `textures` folder, folded.
fn under_textures_pbr(output: &std::path::Path) -> bool {
    output.file_name().is_some_and(|n| {
        crate::discover::game_path(output, std::path::Path::new(n)).starts_with("textures/pbr/")
    })
}

/// Note SG: a `pbr_normal` whose format nobody chose is BC5 under cs (Community Shaders 2.1.0 rebuilds its blue) in an
/// Advanced Skin set, and in a PBR-family set whose output lies under `textures\pbr\` (an ordinary mesh may read a file
/// elsewhere). Never where BC5 would lose something or stop an export that BC7 lets run: a known reader takes blue as
/// stored (the caller's to say), the base keeps the stored length, a kept alpha (any policy but `remove`) varies, or the
/// tag has no BC5 form. True when it set the format.
fn default_bc5_normal(
    ctx: &ResolveCtx,
    f: &FileFacts,
    p: &mut Profile,
    prov: &mut BTreeMap<String, Provenance>,
) -> bool {
    if !p.subtype.is_pbr_normal()
        || p.target != Target::Cs
        || p.format != Format::Bc7
        || field_explicit(ctx, prov, "format")
        || p.mips.normal_base == NormalBase::Keep
        || (p.alpha.policy != AlphaPolicy::Remove && written_alpha(p, f.analysis).varying)
        || !pair_allowed(p.subtype, p.target, Format::Bc5, p.color.tag, false)
    {
        return false;
    }
    let Some(pick) = ctx.shaders.get(&f.set.key).filter(|s| {
        s.shader == crate::shader::Shader::AdvancedSkin
            || s.shader.is_pbr_family() && under_textures_pbr(&f.input.output)
    }) else {
        return false;
    };
    p.format = Format::Bc5;
    prov.insert("format".into(), Provenance::Shader(pick.shader.id().into()));
    true
}

/// [`resolve_decided_inheriting`] before the clamp evidence is attached.
fn resolve_unhinted(
    ctx: &ResolveCtx,
    f: &FileFacts,
    mut d: SubtypeDecision,
    inherit: Inherit,
    read_by_non_pbr: bool,
) -> ResolvedJob {
    if d.subtype.is_custom() {
        d.suggestions.clear();
    }
    let suffix_alias = alias_use(ctx, f);
    let mut reasons = vec![];
    let mut needs = vec![];
    let mut offer = OfferFacts::default();
    // Note GY1: `--allow SUG-LOW-CONFIDENCE` accepts a suggestion; with none there is nothing to accept.
    let no_pick = !d.decided && d.suggestions.is_empty();
    // A suggestion added after `decide_subtype` (the grass auto-tag) settles a waiting file.
    let unknown_suffix = no_pick && d.waits;
    if !d.decided {
        if no_pick || !allowed(ctx, f, Code::SugLowConfidence) {
            needs.push(Need::Subtype);
        }
        reasons.push(match d.suggestions.first() {
            Some(s) if s.confidence == Confidence::High => format!(
                "type '{}' is only suggested ({}). Accept it with --accept-suggestions high",
                s.subtype.id(),
                s.reason
            ),
            Some(s) => format!(
                "type '{}' is a {:?}-confidence suggestion ({})",
                s.subtype.id(),
                s.confidence,
                s.reason
            ),
            None if unknown_suffix => UNKNOWN_SUFFIX.into(),
            None => "no type could be suggested; set one".into(),
        });
    }
    // Spec §4.2: an unavailable sub-type with a fallback is resolved as the fallback when the user accepts it
    // with `--allow CFG-UNAVAILABLE`; one without a fallback stays blocked.
    let mut subtype = d.subtype;
    let mut subtype_prov = d.provenance.clone();
    let mut fallback_note = None;
    if allowed(ctx, f, Code::CfgUnavailable) {
        if let Availability::Unavailable { fallback: Some(fb) } =
            availability_with(ctx.target, subtype, ctx.rules)
        {
            let msg = format!(
                "{} is unavailable under {:?}; resolved as its fallback {} (--allow CFG-UNAVAILABLE)",
                subtype.id(),
                ctx.target,
                fb.id()
            );
            fallback_note = Some(Warning {
                severity: Severity::Warning,
                ..Warning::new(Code::CfgUnavailable, msg)
                    .with_data(json!({ "from": subtype, "to": fb }))
            });
            subtype = fb;
            subtype_prov = Provenance::Fallback;
        }
    }
    let (
        mut profile,
        mut provenance,
        dropped_filter,
        range_peak,
        preset_fields,
        mut flip_green_forced,
        bc1_alpha_before_storage,
        filter_key,
        dropped_inherited,
        target_replacement,
    ) = match layered_profile_with(ctx, f, subtype, LayerMode::Job { read_by_non_pbr }, inherit) {
        Ok(v) => v,
        Err(e) => {
            // Engine::plan (Task 37) validates presets, configs and rules up front, so this path is rare. The
            // placeholder profile comes from `sdc-base`, which user presets cannot replace.
            let fallback = ctx.placeholder(subtype);
            return ResolvedJob {
                suggestions: d.suggestions,
                warnings: vec![Warning::new(Code::CfgInvalid, e.to_string())],
                suffix_alias,
                unknown_suffix,
                hdr_source: is_hdr_source(f),
                ..ResolvedJob::from_input(
                    f.input,
                    &f.set.key,
                    fallback,
                    JobStatus::Error {
                        codes: vec![Code::CfgInvalid],
                    },
                )
            };
        }
    };
    if let Inherit::Filled(normal) = inherit {
        take_source_normal(&mut profile, &mut provenance, normal);
        flip_green_forced = normal.flip_green_forced;
    }
    // The category follows the sub-type.
    provenance.insert("subtype".into(), subtype_prov.clone());
    provenance.insert("category".into(), subtype_prov);
    if let Some(message) = crate::type_file::export_error(subtype) {
        return ResolvedJob {
            provenance,
            target_replacement,
            format_from_preset: preset_fields.format,
            warnings: vec![Warning::new(Code::CfgUnavailable, message)],
            data_alpha: true,
            ..ResolvedJob::from_input(
                f.input,
                &f.set.key,
                profile,
                JobStatus::Blocked {
                    codes: vec![Code::CfgUnavailable],
                },
            )
        };
    }
    // An unavailable sub-type is blocked by CFG-UNAVAILABLE alone (`check_profile`); the alpha meaning and green
    // convention of a profile that is never written are not asked for.
    let type_availability = availability_with(profile.target, profile.subtype, ctx.rules);
    let available = type_availability == Availability::Available;
    // Spec §3.3/§5.2: a mesh-dependent alpha meaning is unconfirmed unless an explicit layer (a user or project
    // preset, a config, a rule or --set) chose the policy; built-in defaults do not count.
    if available
        && profile.subtype.alpha_from_mesh()
        && !profile.subtype.is_complex_grass()
        && f.analysis.alpha == AlphaContent::Varying
        && !alpha_policy_explicit(ctx, &provenance)
    {
        // Note FM35: a mesh that uses the texture has already decided (above), so this is the no-mesh case: a short
        // reason with the proposed type, never "the mesh decides".
        let hint = suggest_alpha(profile.subtype, f.analysis.alpha, near_binary(f.analysis)).map(
            |(p, _, why)| {
                offer.alpha = Some(p);
                format!("proposed {p:?}: {why}")
            },
        );
        if !allowed(ctx, f, Code::SugLowConfidence) {
            needs.push(Need::AlphaMeaning);
        }
        reasons.push(format!(
            "alpha meaning is unconfirmed ({})",
            hint.unwrap_or_default()
        ));
    }
    // DECISIONS Note AW: a plain `_normal`/`_nrm` with no stated green convention is assumed DirectX (no flip). The
    // profile keeps `green_convention` unset, so output bytes and recorded settings are unchanged; only this Info
    // warning says an assumption was made.
    let mut green_note = None;
    if let Some(Vocab {
        term,
        role: VocabRole::Normal(None),
    }) = vocab_for(f).filter(|_| ctx.files.group(&f.set.key).is_none())
    {
        if available
            && takes_green(profile.subtype)
            && profile.channels.green_convention.is_none()
            && !profile.channels.flip_green
        {
            green_note = Some(format!(
                "green convention of _{term} is unstated; assumed DirectX (set channels.green_convention=opengl if this is an OpenGL map)"
            ));
        }
    }
    let mut warnings: Vec<Warning> = fallback_note.into_iter().collect();
    if subtype.is_custom()
        && profile.encoder.rdo != RdoLevel::Off
        && field_explicit(ctx, &provenance, "encoder.rdo")
    {
        warnings.push(Warning::new(
            Code::RdoNoLevel,
            format!(
                "{} has no RDO level. encoder.rdo has no effect.",
                subtype.id()
            ),
        ));
    }
    warnings.extend(dropped_filter.map(|d| filter_ignored_notice(&profile, f, d, filter_key)));
    warnings.extend(dropped_inherited.into_iter().map(inherit_dropped_notice));
    if profile.stores_bc3_colour_as_bc1() {
        warnings.push(Warning::new(
            Code::FmtBc3AsBc1,
            "BC3 with alpha removed is stored as BC1. The colour blocks take half the space.",
        ));
    }
    warnings.extend(range_peak.map(filter_range_notice));
    warnings.extend(check_profile_with(
        &profile,
        f,
        // Analysis's own `remove` is a fact about the source, not a choice of the user's (Note SD4).
        alpha_policy_explicit(ctx, &provenance)
            && provenance.get("alpha.policy") != Some(&Provenance::Analysis),
        filter_key,
        type_availability,
        ctx.rules,
        !ctx.files.shader_member(&f.set.key, &f.input.path),
    ));
    if let Some(rules) = ctx.rules.filter(|_| available) {
        target::judge(
            rules,
            ctx,
            &profile,
            &provenance,
            preset_fields,
            &mut warnings,
        );
    }
    if let Inherit::Filled(normal) = inherit {
        let source = normal.warnings.iter().filter(|w| of_source_normal(w));
        warnings.extend(source.cloned());
    }
    // Notes IP1, IR: CS rebuilds a two-channel normal's Z only under a shader for which `rebuilds_bc5_normal_z` holds,
    // so a `pbr_normal` of any other pick keeps the block. No pick is no evidence: the type's own rule holds.
    if profile.subtype.is_pbr_normal()
        && stores_two_channels(profile.format)
        && profile.target == Target::Cs
        && ctx
            .shaders
            .get(&f.set.key)
            .is_some_and(|p| !p.shader.rebuilds_bc5_normal_z())
    {
        warnings.push(Warning::new(
            Code::FmtBc5Normal,
            format!(
                "{} on a pbr_normal is read only by a shader that rebuilds Z, and the set's shader does not: Skyrim reads Z directly, so Z decodes -1 and alpha is lost",
                profile.format.id().to_uppercase()
            ),
        ));
    }
    warnings.extend(green_conflict(ctx, &profile, &provenance));
    if available && profile.subtype.is_pbr_emissive() {
        warnings.push(hdr_source_notice(ctx, &profile, f, &provenance));
    }
    if !reasons.is_empty() {
        warnings.push(
            Warning::new(Code::SugLowConfidence, reasons.join("; "))
                .with_data(json!({ "suggestions": d.suggestions })),
        );
    }
    if let Some(r) = green_note {
        warnings.push(Warning::new(Code::InGreenUnstated, r));
    }
    // `--allow` turns a blocking code into a warning, except where `allow_lifts` refuses it (CFG-UNAVAILABLE is
    // acknowledged by accepting a fallback, above). Warnings that `check_profile` raised to error stay errors.
    for w in &mut warnings {
        if w.severity == Severity::Blocking
            && !matches!(
                w.code,
                Code::CfgUnavailable | Code::FmtCsSkinLoader | Code::FmtTargetForbids
            )
            && allowed(ctx, f, w.code)
        {
            w.severity = Severity::Warning;
        }
    }
    let errors = codes_at(&warnings, Severity::Error);
    let blocking = codes_at(&warnings, Severity::Blocking);
    // Precedence: errors, then unresolved (the user must decide first; e.g. an unconfirmed diffuse alpha also
    // triggers LOSS-ALPHA-DATA against the default `remove`), then blocking codes.
    let status = if !errors.is_empty() {
        JobStatus::Error { codes: errors }
    } else if !reasons.is_empty() && (no_pick || !allowed(ctx, f, Code::SugLowConfidence)) {
        JobStatus::Unresolved { reasons, needs }
    } else if !blocking.is_empty() {
        JobStatus::Blocked { codes: blocking }
    } else {
        JobStatus::Ready
    };
    profile.source_reread = f.info.reread;
    let hdr_source = converts_above_one(&profile, f);
    let opaque_alpha = alpha_surely_opaque(&profile, f.analysis);
    let data_alpha = alpha_is_data(&profile, f.analysis);
    ResolvedJob {
        provenance,
        suggestions: d.suggestions,
        warnings,
        suffix_alias,
        unknown_suffix,
        format_from_preset: preset_fields.format,
        target_replacement: available.then_some(target_replacement).flatten(),
        flip_green_forced,
        bc1_alpha_before_storage,
        hdr_source,
        opaque_alpha,
        data_alpha,
        offer,
        ..ResolvedJob::from_input(f.input, &f.set.key, profile, status)
    }
}

/// Notes IP2, IR: a file that a set whose shader does not rebuild Z also reads through a shared Normal slot gets
/// `read_by_non_pbr`, in any format. A BC5 or RG8 `pbr_normal` among them raises `FMT-BC5-NORMAL`, as one whose own set's
/// shader does not rebuild Z does, in every status but a packing input's. The job was resolved under its own set's
/// pick, so the borrower changes nothing else; the acknowledgement and a Ready or Blocked status are settled again
/// here.
pub fn block_bc5_read_beyond_owner(ctx: &ResolveCtx, f: &FileFacts, job: &mut ResolvedJob) {
    // Before the guards: the pickers hide BC5 and RG8 on a BC7 lender too (`hides_format`).
    job.read_by_non_pbr = true;
    block_two_channel(
        ctx,
        f,
        job,
        "a set whose shader does not shares this normal",
    );
}

/// Note SG: the same block for a `pbr_normal` that an XPMF profile or a coat slot reads with its stored blue. The
/// pickers stay open: only a chosen BC5 or RG8 gets here, the default is BC7 for such a reader. `reader` says which
/// file it is where nothing but a file on disk reads the normal.
pub fn block_bc5_read_as_stored(
    ctx: &ResolveCtx,
    f: &FileFacts,
    reader: Option<&str>,
    job: &mut ResolvedJob,
) {
    let reader =
        reader.unwrap_or("an XPMF profile or a coat slot reads this normal as it is stored");
    block_two_channel(ctx, f, job, reader);
}

fn block_two_channel(ctx: &ResolveCtx, f: &FileFacts, job: &mut ResolvedJob, reader: &str) {
    let p = &job.profile;
    if !p.subtype.is_pbr_normal()
        || !stores_two_channels(p.format)
        || p.target != Target::Cs
        || job.warnings.iter().any(|w| w.code == Code::FmtBc5Normal)
        || matches!(job.status, JobStatus::PackingInput { .. })
    {
        return;
    }
    let mut w = Warning::new(
        Code::FmtBc5Normal,
        format!(
            "{} on a pbr_normal is read only by a shader that rebuilds Z, and {reader}: Skyrim reads Z directly, so Z decodes -1 and alpha is lost",
            p.format.id().to_uppercase()
        ),
    );
    if allowed(ctx, f, Code::FmtBc5Normal) {
        w.severity = Severity::Warning;
    }
    job.warnings.push(w);
    // Error and Unresolved outrank a blocking code (`resolve_decided`'s precedence), so they keep their status.
    if !matches!(job.status, JobStatus::Ready | JobStatus::Blocked { .. }) {
        return;
    }
    let blocking = codes_at(&job.warnings, Severity::Blocking);
    job.status = if blocking.is_empty() {
        JobStatus::Ready
    } else {
        JobStatus::Blocked { codes: blocking }
    };
}

/// Note NZ1: `OfferFacts::unit_as_pbr_normal` of a cs plain `normal` in a set whose picked shader rebuilds Z; any other
/// job is left alone. `ctx` holds the final picks. The base is the one every layer gives a `pbr_normal` at this path,
/// since a format pick that retypes the file writes no base of its own.
pub fn judge_retype(ctx: &ResolveCtx, f: &FileFacts, job: &mut ResolvedJob) {
    if !may_retype(ctx, job) {
        return;
    }
    job.offer.unit_as_pbr_normal =
        layered_profile_with(ctx, f, Subtype::PbrNormal, LayerMode::Profile, Inherit::Own)
            .is_ok_and(|l| l.0.mips.normal_base != NormalBase::Keep);
}

/// Why `resize = mode` is CFG-INVALID on a `src`-sized source under `p`, or `None`: complex grass is never shrunk.
pub fn resize_refusal(
    p: &Profile,
    src: (u32, u32),
    mode: crate::config::ResizeMode,
) -> Option<&'static str> {
    (p.subtype.is_complex_grass()
        && crate::resize::shrink(src, mode, p.resize_floor) != src)
        .then_some("complex_grass is written as BC7 UNORM at its own size (resize would have to run on each half)")
}

/// Whether `judge_retype` judges `job`, for a caller that builds the facts only then.
pub fn may_retype(ctx: &ResolveCtx, job: &ResolvedJob) -> bool {
    job.profile.subtype == Subtype::Normal
        && ctx.target == Target::Cs
        && ctx
            .shaders
            .get(&job.set_key)
            .is_some_and(|p| p.shader.rebuilds_bc5_normal_z())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pickers' lists, in order (`format_rule::pair_for` takes a format's first pair). Twice: the second sweep
    /// reads the stored lists.
    #[test]
    fn allowed_encodings_lists_the_allowed_pairs_in_order() {
        let tags = [ColorTag::Srgb, ColorTag::Unorm, ColorTag::NotApplicable];
        for _ in 0..2 {
            for target in [Target::Cs, Target::Vanilla] {
                for st in Subtype::ALL {
                    let mut want = vec![];
                    for f in Format::ALL {
                        for t in tags {
                            if pair_allowed(st, target, f, t, true) {
                                want.push((f, t));
                            }
                        }
                    }
                    assert_eq!(allowed_encodings(st, target), want, "{st:?} {target:?}");
                }
            }
        }
    }

    /// Pin of existing behaviour: `stores_alpha` for BC1 is 1-bit alpha under `cutout`, `blend` or `cutout_blend`
    /// (Note FM), whatever way it is spelt, over every policy x `bc1_alpha` x format.
    #[test]
    fn stores_alpha_over_the_whole_policy_flag_format_product() {
        let registry = PresetRegistry::builtin().unwrap();
        let mut p = registry.base_profile(Target::Cs, Subtype::Diffuse);
        for policy in [
            AlphaPolicy::Cutout,
            AlphaPolicy::CutoutBlend,
            AlphaPolicy::Blend,
            AlphaPolicy::Data,
            AlphaPolicy::Remove,
        ] {
            for bc1_alpha in [false, true] {
                for format in [Format::Bc1, Format::Bc3, Format::Bc5, Format::Rgba8] {
                    p.alpha.policy = policy;
                    p.encoder.bc1_alpha = bc1_alpha;
                    p.format = format;
                    let want = matches!(format, Format::Bc3 | Format::Rgba8)
                        || (format == Format::Bc1
                            && bc1_alpha
                            && matches!(
                                policy,
                                AlphaPolicy::Cutout | AlphaPolicy::Blend | AlphaPolicy::CutoutBlend
                            ));
                    assert_eq!(stores_alpha(&p), want, "{policy:?} {bc1_alpha} {format:?}");
                }
            }
        }
    }

    /// Note PC6: `alpha_is_data` is the policy and the two constant-0 alphas the planner knows of, nothing about the
    /// texels. Catches a policy other than `data` taken, a swizzle `0` or a parallax-off complex material let in, a
    /// source alpha read where none was stored, and a constant or non-finite alpha left out.
    #[test]
    fn data_alpha_is_the_data_policy_less_the_two_constant_zero_alphas() {
        use crate::analyse::analyse;
        use crate::image::{Rgba32F, SourceInfo};
        let registry = PresetRegistry::builtin().unwrap();
        let answer = |subtype, alpha: [f32; 2], has_alpha: bool, change: &dyn Fn(&mut Profile)| {
            let (v, w) = ([0.5, 0.5, 0.5, alpha[0]], [0.5, 0.5, 0.5, alpha[1]]);
            let px = vec![v, w, w, w];
            let info = SourceInfo {
                bit_depth: 32,
                is_float: true,
                channels: if has_alpha { 4 } else { 3 },
                has_alpha,
                stored_half: false,
                reread: false,
            };
            let a = analyse(
                &Rgba32F {
                    width: 2,
                    height: 2,
                    px,
                },
                &info,
            );
            let mut p = registry.base_profile(Target::Cs, subtype);
            p.alpha.policy = AlphaPolicy::Data;
            change(&mut p);
            alpha_is_data(&p, &a)
        };
        let generic = |alpha: f32, change: &dyn Fn(&mut Profile)| {
            answer(Subtype::GenericData, [alpha, 0.25], true, change)
        };
        assert!(generic(1.0, &|_| {}), "varying alpha, no swizzle");
        for policy in [
            AlphaPolicy::Remove,
            AlphaPolicy::Cutout,
            AlphaPolicy::Blend,
            AlphaPolicy::CutoutBlend,
        ] {
            assert!(!generic(1.0, &|p| p.alpha.policy = policy), "{policy:?}");
        }
        for (swizzle, want) in [
            ("rgb", false),
            ("rgb0", false),
            ("rgbr", true),
            ("rgbg", true),
            ("rgbb", true),
            ("rgba", true),
            ("rgb1", true),
        ] {
            let got = generic(0.5, &|p| p.channels.swizzle = Some(swizzle.into()));
            assert_eq!(got, want, "{swizzle}");
        }
        let complex = |has_alpha, parallax| {
            answer(Subtype::ComplexMaterial, [0.5, 0.25], has_alpha, &|p| {
                p.alpha.parallax = parallax
            })
        };
        assert!(!complex(true, Some(false)), "parallax off");
        assert!(!complex(false, Some(true)), "no source alpha");
        assert!(
            complex(true, Some(true)),
            "parallax on, with a source alpha"
        );
        for v in [0.5, 1.0] {
            let constant = answer(Subtype::GenericData, [v, v], true, &|_| {});
            assert!(constant, "a constant alpha of {v} is data by the rule");
        }
        assert!(
            generic(f32::NAN, &|_| {}),
            "one non-finite texel is not a constant 0"
        );
    }

    /// Note PC4: each lane `channels.swizzle` can write to alpha, judged by its exact values, and by the stored ones for
    /// an EXR read straight. Catches another lane read, only one end of the range read, and 255 taken as a code.
    #[test]
    fn opacity_is_read_from_the_lane_written_to_alpha() {
        use crate::analyse::{analyse, ExrStoredStats};
        use crate::image::{Rgba32F, SourceInfo};
        let registry = PresetRegistry::builtin().unwrap();
        let base = registry.base_profile(Target::Cs, Subtype::GenericData);
        let answer = |px: [[f32; 4]; 2], change: &dyn Fn(&mut Profile, &mut Analysis)| {
            let px = [px[0], px[1], px[1], px[1]].to_vec();
            let (width, height) = (2, 2);
            let info = SourceInfo {
                bit_depth: 32,
                is_float: true,
                channels: 4,
                has_alpha: true,
                stored_half: false,
                reread: false,
            };
            let mut a = analyse(&Rgba32F { width, height, px }, &info);
            let mut p = base.clone();
            p.alpha.policy = AlphaPolicy::Data;
            change(&mut p, &mut a);
            alpha_surely_opaque(&p, &a)
        };
        let swizzle = |s: &'static str| {
            move |p: &mut Profile, _: &mut Analysis| p.channels.swizzle = Some(s.into())
        };
        for (c, letter) in ["rgbr", "rgbg", "rgbb", "rgba"].into_iter().enumerate() {
            let lane = |v: f32| {
                let mut px = [[0.5; 4]; 2];
                px[0][c] = v;
                px[1][c] = 1.0;
                px
            };
            assert!(answer(lane(1.0), &swizzle(letter)), "{letter}");
            for v in [65534.0 / 65535.0, 1.5, 0.0, f32::INFINITY, f32::NAN] {
                assert!(!answer(lane(v), &swizzle(letter)), "{letter} with {v}");
            }
        }
        let half = [[0.5; 4]; 2];
        assert!(answer(half, &swizzle("rgb1")));
        assert!(!answer([[1.0; 4]; 2], &swizzle("rgb0")));
        assert!(!answer([[1.0; 4]; 2], &swizzle("rgb")));
        assert!(answer([[1.0; 4]; 2], &|_, _| {}), "no swizzle");
        assert!(!answer(half, &|_, _| {}), "no swizzle");
        assert!(answer(half, &|p, _| p.alpha.policy = AlphaPolicy::Remove));
        let cutout = |coverage| {
            answer([[1.0; 4]; 2], &move |p, _| {
                p.alpha.policy = AlphaPolicy::Cutout;
                p.mips.coverage = coverage;
            })
        };
        assert!(!cutout(CoverageMode::Auto), "the coverage step moves it");
        assert!(cutout(CoverageMode::Off));
        let stored = |straight| {
            answer(half, &move |p, a| {
                p.channels.swizzle = Some("rgbr".into());
                p.alpha.exr_straight = straight;
                a.exr_stored = Some(ExrStoredStats {
                    differing_pairs: 0,
                    min: [1.0; 3],
                    max: [1.0; 3],
                    nonfinite: [0; 3],
                });
            })
        };
        assert!(stored(true), "an EXR read straight");
        assert!(!stored(false));
    }

    /// Note SG: the BC5 default needs a shader pick; pass 1 has none. `textures\pbr` is the last `textures` folder of
    /// the output path, wherever that lies.
    #[test]
    fn the_bc5_default_needs_a_pick_and_reads_the_output_path() {
        let under = |p: &str| under_textures_pbr(std::path::Path::new(p));
        assert!(under("out/textures/PBR/a_n.dds"));
        assert!(under("x/textures/pbr/out/armor/a_n.dds"));
        assert!(!under("out/pbr/a_n.dds"));
        assert!(!under("textures/pbr/out/textures/armor/a_n.dds"));

        let registry = PresetRegistry::builtin().unwrap();
        let allow = BTreeSet::new();
        let typed = [crate::overrides::parse_set("file:**/a_n.png.subtype=pbr_normal").unwrap()];
        let ctx = ResolveCtx {
            rules: None,
            target: Target::Cs,
            registry: &registry,
            preset: "cs-quality",
            user_config: None,
            project_config: None,
            overrides: &typed,
            accept: AcceptSuggestions::High,
            allow: &allow,
            files: &crate::overrides::NO_FILE_SCOPES,
            shaders: &NO_SHADERS,
            mesh_alpha: &NO_MESH_ALPHA,
            edge_evidence: &NO_EDGE_EVIDENCE,
            export: std::path::Path::new(""),
        };
        let input = InputFile {
            path: "src/textures/pbr/a_n.png".into(),
            rel: "textures/pbr/a_n.png".into(),
            game_path: "textures/pbr/a_n.png".into(),
            output: "out/textures/pbr/a_n.dds".into(),
            kind: crate::discover::InputKind::Image,
            real_rel: None,
        };
        let set = TextureSet {
            key: "k".into(),
            members: vec![0],
            suffixes: BTreeSet::new(),
            shared_skin: false,
            shares: vec![],
        };
        let info = SourceInfo {
            bit_depth: 8,
            channels: 3,
            has_alpha: false,
            is_float: false,
            stored_half: false,
            reread: false,
        };
        let a = crate::analyse::analyse(&crate::image::Rgba32F::new(4, 4, [0.5; 4]), &info);
        let facts = FileFacts {
            input: &input,
            suffix: Some("n"),
            alias: None,
            set: &set,
            analysis: &a,
            info: &info,
        };
        let j = resolve_file(&ctx, &facts);
        assert_eq!(j.profile.subtype, Subtype::PbrNormal);
        assert_eq!(j.profile.format, Format::Bc7);
    }

    /// Pin: every construction path starts from `ResolvedJob::from_input`, so each leaves the same fields neutral,
    /// including the CFG-INVALID fallback of `resolve_unhinted` (reached here with a registry that has no base).
    #[test]
    fn resolved_job_neutral_fields_on_every_construction_path() {
        use crate::overrides::NO_FILE_SCOPES;

        fn neutral(j: &ResolvedJob, input: &InputFile) {
            assert_eq!(j.input, input.path);
            assert_eq!(j.output, input.output);
            assert_eq!(j.game_path, input.game_path);
            assert!(j.suffix_alias.is_none() && j.source.is_none() && j.pack.is_none());
            assert!(j.bake.is_none() && j.shader.is_none() && j.derive.is_none());
            assert!(j.cube.is_none() && j.fill.is_none());
            assert!(j.bc1_alpha_before_storage.is_none());
            assert!(!j.unknown_suffix && !j.read_by_non_pbr && !j.hdr_source && !j.opaque_alpha);
            assert!(!j.flip_green_forced);
        }

        let registry = PresetRegistry::builtin().unwrap();
        let allow = BTreeSet::new();
        let ctx = ResolveCtx {
            rules: None,
            target: Target::Cs,
            registry: &registry,
            preset: "cs-quality",
            user_config: None,
            project_config: None,
            overrides: &[],
            accept: AcceptSuggestions::High,
            allow: &allow,
            files: &NO_FILE_SCOPES,
            shaders: &NO_SHADERS,
            mesh_alpha: &NO_MESH_ALPHA,
            edge_evidence: &NO_EDGE_EVIDENCE,
            export: std::path::Path::new(""),
        };
        let input = InputFile {
            path: "src/rock_n.png".into(),
            rel: "rock_n.png".into(),
            game_path: "textures/a/rock_n.png".into(),
            output: "out/rock_n.dds".into(),
            kind: crate::discover::InputKind::Image,
            real_rel: None,
        };
        let set = TextureSet {
            key: "k".into(),
            members: vec![0],
            suffixes: BTreeSet::new(),
            shared_skin: false,
            shares: vec![],
        };
        let info = SourceInfo {
            bit_depth: 8,
            channels: 4,
            has_alpha: true,
            is_float: false,
            stored_half: false,
            reread: false,
        };
        let a = crate::analyse::analyse(&crate::image::Rgba32F::new(4, 4, [0.5; 4]), &info);
        let facts = FileFacts {
            input: &input,
            suffix: Some("n"),
            alias: None,
            set: &set,
            analysis: &a,
            info: &info,
        };

        let j = packing_input_job(&ctx, &facts, "r", RawMap::Roughness, false);
        neutral(&j, &input);
        assert_eq!(j.set_key, "k");
        assert!(j.provenance.is_empty() && j.suggestions.is_empty());
        assert_eq!(
            j.status,
            JobStatus::PackingInput {
                role: RawMap::Roughness
            }
        );
        assert_eq!(j.warnings[0].code, Code::InPackingInput);

        assert!(!j.format_from_preset);

        let j = resolve_file(&ctx, &facts);
        neutral(&j, &input);
        assert_eq!(j.set_key, "k");
        assert_eq!(j.status, JobStatus::Ready);
        assert_eq!(j.provenance.get("category"), Some(&Provenance::Suggestion));
        assert!(!j.format_from_preset);

        // A preset that names the format: the flag follows it through the constructor's override.
        let mut with_format = PresetRegistry::builtin().unwrap();
        with_format
            .add_toml("schema_version = 1\nid = \"fmtp\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[subtypes.normal]\nformat = \"bc7\"\n")
            .unwrap();
        let j = resolve_file(
            &ResolveCtx {
                registry: &with_format,
                preset: "fmtp",
                ..ctx
            },
            &facts,
        );
        assert!(j.format_from_preset);

        // A registry with no base profile cannot layer one: the CFG-INVALID fallback, from the same constructor.
        let empty = PresetRegistry::default();
        let bad = ResolveCtx {
            registry: &empty,
            ..ctx
        };
        let j = resolve_file(&bad, &facts);
        neutral(&j, &input);
        assert_eq!(j.set_key, "k");
        assert!(!j.format_from_preset && j.provenance.is_empty());
        assert_eq!(
            j.status,
            JobStatus::Error {
                codes: vec![Code::CfgInvalid]
            }
        );
        assert_eq!(j.warnings[0].code, Code::CfgInvalid);

        let w = Warning::new(Code::CfgInvalid, "x");
        let j =
            crate::pack::plan::recipe_error_job(&ctx, &input, "ks", Subtype::Diffuse, "rmaos", w);
        neutral(&j, &input);
        assert!(!j.format_from_preset);
        assert_eq!(j.set_key, "ks");
        assert_eq!(
            j.status,
            JobStatus::Error {
                codes: vec![Code::CfgInvalid]
            }
        );
        assert_eq!(j.warnings[0].code, Code::CfgInvalid);
        assert!(j.suggestions.is_empty());
        assert_eq!(
            j.provenance.keys().map(String::as_str).collect::<Vec<_>>(),
            ["category", "subtype"]
        );
    }

    /// CFG-FILTER-RANGE's peak to 3 significant digits (hand values), never written as 1 for a value above 1: the
    /// checker of the plan's run root reads the number back and requires it above 1. Catches a plain `{:.2}` (4.00,
    /// 65504.00), a rounding that carries 9.996 to "10.0", and 1.0004 written "1".
    #[test]
    fn three_digits_rounds_and_never_says_1() {
        for (v, want) in [
            (1.5f32, "1.5"),
            (4.0, "4"),
            (1.2345, "1.23"),
            (12.345, "12.3"),
            (9.996, "10"),
            (65504.0, "65500"),
            (1.0004, "1.0004"),
        ] {
            assert_eq!(three_digits(v), want, "{v}");
        }
    }

    /// Note PR3: pin of the per-sub-type answers the normal families replaced, as literal sets over every sub-type.
    /// Catches a family read that widens a list kept as an explicit exception (detail, coat or wet joining
    /// `needs_unit_base`, detail or wet joining `keeps_normal_lengths`), msn joining the green or length rules, or hair
    /// joining the grayscale contradiction, FMT-BC5-NORMAL, low-detail or the RDO normal class.
    #[test]
    fn normal_rules_keep_their_sub_type_memberships() {
        use crate::config::{MipKeyword, MipLevels, NormalBase, ResizeMode};
        use Subtype::*;
        let registry = PresetRegistry::builtin().unwrap();
        let input = InputFile {
            path: "src/rock_n.png".into(),
            rel: "rock_n.png".into(),
            game_path: "textures/a/rock_n.png".into(),
            output: "out/rock_n.dds".into(),
            kind: crate::discover::InputKind::Image,
            real_rel: None,
        };
        let set = TextureSet {
            key: "k".into(),
            members: vec![0],
            suffixes: BTreeSet::new(),
            shared_skin: false,
            shares: vec![],
        };
        let info = SourceInfo {
            bit_depth: 8,
            channels: 4,
            has_alpha: true,
            is_float: false,
            stored_half: false,
            reread: false,
        };
        // Opaque mid-grey: grayscale, and a zero vector, so its length error is 1.
        let a = crate::analyse::analyse(
            &crate::image::Rgba32F::new(4, 4, [0.5, 0.5, 0.5, 1.0]),
            &info,
        );
        let facts = FileFacts {
            input: &input,
            suffix: None,
            alias: None,
            set: &set,
            analysis: &a,
            info: &info,
        };
        let base = |st: Subtype| {
            let mut p = registry.base_profile(Target::Cs, st);
            p.format = Format::Bc7;
            p
        };
        let codes = |p: &Profile| -> Vec<Code> {
            check_profile(p, &facts, false)
                .iter()
                .map(|w| w.code)
                .collect()
        };
        let non_xyz = [
            Format::Bc4,
            Format::Bc5,
            Format::R8,
            Format::L16,
            Format::Rg8,
        ];
        let in_set = |s: &[Subtype], st: Subtype| s.contains(&st);
        let trio = [Normal, LandscapeNormal, PbrNormal];
        let tangent = [
            Normal,
            LandscapeNormal,
            PbrNormal,
            CoatNormal,
            SkinWet,
            SkinDetail,
            DetailNormal,
        ];
        let single = [tangent.as_slice(), &[Msn]].concat();
        let mut rows = 0;
        for st in Subtype::ALL {
            for f in Format::ALL {
                assert_eq!(
                    st.needs_unit_base(f),
                    in_set(&trio, st) && non_xyz.contains(&f),
                    "needs_unit_base {st:?} {f:?}"
                );
                assert_eq!(
                    st.always_unit_base(f),
                    st == SkinDetail || (in_set(&tangent, st) && non_xyz.contains(&f)),
                    "always_unit_base {st:?} {f:?}"
                );
            }
            let mut p = base(st);
            p.mips.normal_base = NormalBase::Keep;
            let domain = crate::ops::domain_for(&p);
            assert_eq!(
                crate::mips::keeps_normal_lengths(&p, st, domain, 5),
                in_set(&[Normal, LandscapeNormal, PbrNormal, CoatNormal], st),
                "keeps_normal_lengths {st:?}"
            );
            p.format = Format::Bc5;
            assert!(!crate::mips::keeps_normal_lengths(&p, st, domain, 5));
            assert_eq!(
                takes_green(st),
                st.category() == Category::Normal && st != Msn,
                "takes_green {st:?}"
            );
            // The base profiles' colour content (sdc-base.toml) on BC7, so never HDR.
            let srgb = [
                Diffuse,
                LandscapeDiffuse,
                PbrAlbedo,
                PbrEmissive,
                Glow,
                PbrSubsurface,
                PbrFuzz,
                SubsurfaceTint,
                BacklightTint,
                UiSky,
                SkinAlbedo,
                Cubemap,
            ];
            let want_domain = match st {
                Msn => crate::ops::Domain::Msn,
                HairNormalFlow => crate::ops::Domain::DualVector(crate::config::HAIR_DUAL_VECTOR),
                _ if in_set(&tangent, st) => crate::ops::Domain::Normal,
                Flow => crate::ops::Domain::SignedRg,
                _ if in_set(&srgb, st) => crate::ops::Domain::LinearLight,
                _ => crate::ops::Domain::Stored,
            };
            assert_eq!(domain, want_domain, "domain_for {st:?}");
            let mut p = base(st);
            p.resize = ResizeMode::None;
            p.mips.levels = MipLevels::Keyword(MipKeyword::Full);
            assert_eq!(
                crate::checks::low_detail_profile_eligible(&p),
                (st.category() == Category::Color && st != Cubemap) || in_set(&single, st),
                "low_detail_profile_eligible {st:?}"
            );
            p.encoder.perceptual = false;
            p.encoder.bc7_weights = None;
            let class = crate::rdo::class(&p);
            if st.category() == Category::Normal {
                assert_eq!(
                    class,
                    in_set(&single, st).then_some(crate::rdo::RdoClass::Bc7Normal),
                    "rdo::class {st:?}"
                );
            } else {
                assert_ne!(class, Some(crate::rdo::RdoClass::Bc7Normal), "{st:?}");
            }

            let c = codes(&base(st));
            assert_eq!(
                c.contains(&Code::ChanNormalLength),
                in_set(&tangent, st),
                "CHAN-NORMAL-LENGTH {st:?} {c:?}"
            );
            let grey = contradictions(&base(st), &facts)
                .iter()
                .any(|m| m.contains("source is grayscale"));
            assert_eq!(grey, in_set(&single, st), "grayscale contradiction {st:?}");
            for (f, exempt) in [
                (Format::Bc5, &[SkinDetail, PbrNormal][..]),
                (Format::Bc4, &[SkinDetail][..]),
            ] {
                let mut p = base(st);
                p.format = f;
                let c = codes(&p);
                assert_eq!(
                    c.contains(&Code::FmtBc5Normal),
                    in_set(&single, st) && !exempt.contains(&st),
                    "FMT-BC5-NORMAL {st:?} {f:?} {c:?}"
                );
            }
            rows += 1;
        }
        assert_eq!(rows, 35);
        // The check keys on the profile's category: a hand-built Normal-category profile with a non-normal sub-type
        // still gets it, as before the families.
        let mut p = base(Diffuse);
        p.category = Category::Normal;
        assert!(codes(&p).contains(&Code::ChanNormalLength), "{p:?}");
    }

    /// Note PR4: the four roughness memberships stay separate literal sets over every sub-type. Catches one
    /// "has a Roughness kind" predicate (coat joining the constant-255 removal or R10, complex leaving the default
    /// range check or joining the clamp check) and a packed-roughness predicate that drops `skin_rfaos`.
    #[test]
    fn roughness_rules_keep_their_sub_type_memberships() {
        use Subtype::*;
        let registry = PresetRegistry::builtin().unwrap();
        let input = InputFile {
            path: "src/rock.png".into(),
            rel: "rock.png".into(),
            game_path: "textures/a/rock.png".into(),
            output: "out/rock.dds".into(),
            kind: crate::discover::InputKind::Image,
            real_rel: None,
        };
        let set = TextureSet {
            key: "k".into(),
            members: vec![0],
            suffixes: BTreeSet::new(),
            shared_skin: false,
            shares: vec![],
        };
        let info = SourceInfo {
            bit_depth: 8,
            channels: 4,
            has_alpha: true,
            is_float: false,
            stored_half: false,
            reread: false,
        };
        let a = crate::analyse::analyse(
            &crate::image::Rgba32F::new(4, 4, [0.2, 0.5, 0.8, 1.0]),
            &info,
        );
        let facts = FileFacts {
            input: &input,
            suffix: None,
            alias: None,
            set: &set,
            analysis: &a,
            info: &info,
        };
        let says = |p: &Profile, code: Code, text: &str| {
            check_profile(p, &facts, false)
                .iter()
                .any(|w| w.code == code && w.message.contains(text))
        };
        let mut cutout = registry.base_profile(Target::Cs, Diffuse);
        cutout.alpha.policy = AlphaPolicy::Cutout;
        cutout.mips.coverage_target = CoverageTarget::Sampled;
        assert!(!says(&cutout, Code::CfgKeyIgnored, "mips.coverage_target"));
        cutout.mips.coverage = CoverageMode::Off;
        assert!(says(&cutout, Code::CfgKeyIgnored, "mips.coverage_target"));
        let packed = [Rmaos, SkinRfaos];
        for st in Subtype::ALL {
            let removes = matches!(
                crate::suggest::suggest_alpha(st, crate::presets::AlphaContent::Constant255, 0.0),
                Some((AlphaPolicy::Remove, ..))
            );
            assert_eq!(
                removes,
                matches!(
                    st,
                    Diffuse | PbrAlbedo | UiSky | SkinAlbedo | ComplexGrass | Rmaos | SkinRfaos
                ),
                "constant-255 alpha {st:?}"
            );
            let base = registry.base_profile(Target::Cs, st);
            let mut p = base.clone();
            p.packing.roughness_default = 1.5;
            assert_eq!(
                says(&p, Code::CfgInvalid, "packing.roughness_default"),
                matches!(st, Rmaos | SkinRfaos | ComplexMaterial),
                "roughness_default {st:?}"
            );
            for clamp in [0.0, 1.5, f64::NAN] {
                let mut p = base.clone();
                p.mips.bake_clamp = clamp;
                assert_eq!(
                    says(&p, Code::CfgInvalid, "mips.bake_clamp"),
                    matches!(st, Rmaos | SkinRfaos | CoatNormal | ComplexMaterial),
                    "bake_clamp {clamp} {st:?}"
                );
            }
            let mut p = base.clone();
            p.color.content = ColorContent::Srgb;
            assert_eq!(
                says(
                    &p,
                    Code::TagContentMismatch,
                    "roughness member with sRGB content"
                ),
                packed.contains(&st),
                "R10 {st:?}"
            );
        }
    }
}
