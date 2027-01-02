//! File grouping, set membership and shader picks used by planning.

use super::error::EngineError;
use super::plan::{KeptInput, SkippedFile};
use super::request::BatchRequest;
use super::settings::config_err;
use crate::codes::Code;
use crate::config::*;
use crate::discover::{InputFile, InputKind};
use crate::group::{group_only_with, join_detail_n, join_skin_wet, member_split, TextureSet};
use crate::overrides::{FileScopes, GlobHits, Scope, SetOverride};
use crate::pack;
use crate::policy::*;
use crate::presets::*;
use crate::shader::{SetShader, Shader};
use crate::suggest::{is_pbr_set, SuggestContext};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// What [`group_files`] reads beside the files.
pub(crate) struct GroupInputs<'a> {
    pub(crate) req: &'a BatchRequest,
    pub(crate) target: Target,
    pub(crate) rules: Option<&'a crate::target_file::TargetRules>,
    pub(crate) registry: &'a PresetRegistry,
    pub(crate) preset_id: &'a str,
    pub(crate) user_config: Option<&'a ConfigFile>,
    pub(crate) project_config: Option<&'a ConfigFile>,
    pub(crate) scope_root: Option<&'a Path>,
    pub(crate) no_set: &'a BTreeSet<PathBuf>,
}

/// The sets of a plan's files, and what making them worked out.
#[derive(Default)]
pub(crate) struct Grouping {
    pub(crate) pre_groups: Option<std::sync::Arc<crate::shader_groups::Picks>>,
    pub(crate) file_scopes: FileScopes,
    pub(crate) hand: Vec<Option<crate::helper::HelperRole>>,
    pub(crate) typed: BTreeSet<usize>,
    pub(crate) grouped: Vec<TextureSet>,
    pub(crate) joined: Vec<TextureSet>,
    pub(crate) sets: Vec<TextureSet>,
    pub(crate) explicit: BTreeMap<String, SetShader>,
    pub(super) stale_shaders: Vec<String>,
    pub(crate) stale: Vec<crate::sets::StaleEdit>,
}

/// Steps 2 and 3 of `prepare`'s planning sequence, on files that have their `[inputs]` and canonical output names. It
/// reads no disk, so `Skeleton::regroup` asks it what other names would give.
pub(crate) fn group_files(
    inputs: &GroupInputs,
    files: &mut [InputFile],
) -> Result<Grouping, EngineError> {
    let &GroupInputs {
        req,
        rules,
        target,
        registry,
        preset_id,
        user_config,
        project_config,
        scope_root,
        ..
    } = inputs;
    let mut sets = group_only_with(files, registry.alias_table());
    let (file_overrides, mut file_allow) = match project_config {
        Some(c) => c.file_entries().map_err(config_err)?,
        None => (vec![], BTreeMap::new()),
    };
    for (k, codes) in &req.file_allow {
        file_allow
            .entry(k.clone())
            .or_default()
            .extend(codes.iter().copied());
    }
    // Note DW: the pinned files that are a set's diffuse member (no suffix, or `_d`).
    let skin_pinned = match scope_root {
        Some(root) if !req.pinned_files.is_empty() => {
            let index = crate::overrides::KeyIndex::new(root, files);
            req.pinned_files
                .iter()
                .flat_map(|k| index.hits(k).iter().copied())
                .filter(|&i| {
                    let stem = files[i].rel.file_stem().unwrap_or_default();
                    matches!(
                        crate::group::split_suffix_with(
                            &stem.to_string_lossy(),
                            registry.alias_table()
                        )
                        .suffix
                        .as_deref(),
                        None | Some("d")
                    )
                })
                .collect()
        }
        _ => BTreeSet::new(),
    };
    let mut file_scopes = FileScopes {
        root: scope_root.map(Path::to_path_buf),
        override_files: req.override_files.clone(),
        overrides: file_overrides,
        allow: file_allow,
        skin_pinned,
        globs: GlobHits::of(&req.overrides),
        ..FileScopes::default()
    };
    file_scopes.index(files);
    // Note PT: a file a glob names counts even when it gets no settings (a skipped DDS, an unread image).
    if file_scopes.globs.is_some() {
        for f in files.iter() {
            file_scopes.note_globs(f);
        }
    }
    // Fuzz-5, Fuzz-22: the skin evidence a set with a fuzz map reads (`set_is_advanced_skin`), from a ctx of its
    // own that is dropped before the sets are stored. Each image's hand-set role is read here once (it reads
    // neither field).
    let hand: Vec<Option<crate::helper::HelperRole>>;
    // Note PY7: the files whose table gives them a type that is no diffuse.
    let mut typed_other: BTreeSet<usize> = BTreeSet::new();
    {
        let ctx = base_ctx(
            req,
            (target, rules),
            registry,
            preset_id,
            user_config,
            project_config,
            &file_scopes,
        );
        hand = files.iter().map(|f| hand_role(&ctx, f)).collect();
        // shortcut: a sub-type a `[[rules]]` entry names is not seen (rules need the analysis), as in `is_typed`;
        // revisit if a rule names a skin sub-type.
        file_scopes.skin_typed = (0..files.len())
            .filter(|&i| {
                let st = crate::policy::subtype_override(&ctx, &files[i]);
                if !req.set_edits.is_empty() && st.is_some_and(|st| !st.is_diffuse()) {
                    typed_other.insert(i);
                }
                st.is_some_and(Subtype::is_skin)
            })
            .collect();
        file_scopes.hand_fuzz = (0..files.len())
            .filter(|&i| hand[i] == Some(crate::helper::HelperRole::Raw(RawMap::Fuzz)))
            .collect();
    }
    let ctx = base_ctx(
        req,
        (target, rules),
        registry,
        preset_id,
        user_config,
        project_config,
        &file_scopes,
    );
    let mut typed: BTreeSet<usize> = (0..files.len())
        .filter(|&i| is_typed(&ctx, &files[i], hand[i]))
        .collect();
    // The skeleton keeps the grouping before the joins, so a patch can rerun them (fast re-plan).
    let mut membership =
        crate::shader_groups::Membership::start(inputs, files, &mut sets, &hand, &typed);
    let grouped = sets.clone();
    drop_typed_roles(&mut sets, files, &typed);
    let explicit = pre_edit_shaders(req, &sets);
    join_members(
        &mut sets,
        files,
        registry.alias_table(),
        &ctx,
        &hand,
        &explicit,
        membership
            .as_ref()
            .map(|m| move |key: &str| m.contains(key)),
    );
    let pre_groups = membership.as_mut().map(|m| m.picks(&sets, files));
    if let Some(picks) = &pre_groups {
        picks.join_extras(&mut sets, files, registry.alias_table());
    }
    let joined = sets.clone();
    let mut changes = crate::sets::Changes::default();
    let stale = crate::sets::edit_members(
        &mut sets,
        files,
        scope_root,
        &req.output_root,
        registry.alias_table(),
        &req.set_edits,
        membership.as_ref().map(|_| &mut changes),
    );
    if let Some(m) = membership.as_mut().filter(|_| !changes.touched.is_empty()) {
        let released = m.edited(&mut sets, files, inputs, changes, &grouped, &joined);
        if !released.is_empty() {
            let (picks, _) = explicit_shaders(req, &sets);
            join_companions(
                &mut sets,
                files,
                registry.alias_table(),
                &ctx,
                &picks,
                Some(|key: &str| {
                    m.contains(key)
                        || !(released.contains(key)
                            || key
                                .strip_suffix("_detail")
                                .is_some_and(|base| released.contains(base))
                            || key
                                .strip_suffix("_wet")
                                .is_some_and(|base| released.contains(base)))
                }),
            );
        }
    }
    let (explicit, stale_shaders) = explicit_shaders(req, &sets);
    file_scopes.groups =
        membership.and_then(|m| m.finish(&mut sets, files, &explicit, &mut typed, req));
    drop_typed_roles(&mut sets, files, &typed);
    let member = |i: usize| file_scopes.extra_index(&files[i].path).is_none();
    if target == Target::Cs {
        crate::group::mark_shared_skin(&mut sets, files, registry.alias_table(), &explicit, member);
    }
    // Note PY7: before the explicit paths, which move an output and not its name.
    if !req.set_edits.is_empty() {
        file_scopes.own_diffuses =
            pack::plan::own_diffuses(&sets, &joined, files, registry.alias_table(), |i| {
                hand[i].is_some_and(|r| r != crate::helper::HelperRole::NotHelper)
                    || typed_other.contains(&i)
                    || !member(i)
            });
    }
    Ok(Grouping {
        pre_groups,
        hand,
        typed,
        grouped,
        joined,
        sets,
        explicit,
        stale_shaders,
        stale,
        file_scopes,
    })
}

/// The pass-1 `ResolveCtx` (no shader picks). `prepare` and `plan_sets` both build theirs here, so the two cannot
/// drift.
pub(super) fn base_ctx<'a>(
    req: &'a BatchRequest,
    (target, rules): (Target, Option<&'a crate::target_file::TargetRules>),
    registry: &'a PresetRegistry,
    preset_id: &'a str,
    user_config: Option<&'a ConfigFile>,
    project_config: Option<&'a ConfigFile>,
    file_scopes: &'a FileScopes,
) -> ResolveCtx<'a> {
    ResolveCtx {
        target,
        rules,
        registry,
        preset: preset_id,
        user_config,
        project_config,
        overrides: &req.overrides,
        accept: req.accept,
        allow: &req.allow,
        files: file_scopes,
        shaders: &NO_SHADERS,
        mesh_alpha: &req.mesh_alpha,
        edge_evidence: &req.edge_evidence,
        export: req.export_root.as_deref().unwrap_or(&req.output_root),
    }
}

/// The head of the BV2 writer dedupe's IN-DUPLICATE reason, which the fast re-plan skeleton reads back.
pub(crate) const BV2_REASON: &str = "two outputs map to one path ";

/// A DDS input that `ctx` re-encodes (otherwise it is IN-DDS-SKIPPED).
pub(crate) fn reencodes(ctx: &ResolveCtx, f: &InputFile) -> bool {
    f.kind == InputKind::Dds && crate::policy::reencode_requested(ctx, f)
}

/// Note HE7: the images that write nothing of their own (a raw map, a skin `_f`): pack planning
/// consumes them or reports them unused, so two of one name are not duplicates and `prepare` leaves them out of the
/// `IN-DUPLICATE` comparison. The first by path feeds the channel (M13). The fast re-plan runs this on the old and the
/// new state, so an edit that moves any file in or out is seen.
/// shortcut: a file a `[[rules]]` entry types is invisible here (rules need the analysis); the BV2 writer dedupe
/// catches two of those, so none writes twice. Revisit if a rule needs the pre-pass to see it.
/// shortcut: a fuzz map the set reads as the PBR fuzz texture (Fuzz-1a) counts here by its raw name, although it
/// writes `<base>_f.dds`; two that would both write it are left to the BV2 writer dedupe (JQ40). Revisit if the
/// pre-pass must see the reading.
pub(crate) fn waiting_images(
    ctx: &ResolveCtx,
    target: Target,
    sets: &[TextureSet],
    files: &[InputFile],
    typed: &BTreeSet<usize>,
    hand: &[Option<crate::helper::HelperRole>],
) -> BTreeSet<PathBuf> {
    let mut waits = BTreeSet::new();
    for set in sets {
        if let Some(group) = ctx.files.group(&set.key) {
            for &i in &set.members {
                let f = &files[i];
                if ctx
                    .files
                    .groups
                    .as_ref()
                    .is_some_and(|g| g.ingredients.contains_key(&i))
                    || group.maps.slot(f).is_none()
                        && f.kind.is_image()
                        && !typed.contains(&i)
                        && (matches!(hand[i], Some(crate::helper::HelperRole::Raw(_)))
                            || pack::plan::raw_role(f).is_some())
                {
                    waits.insert(f.path.clone());
                }
            }
            continue;
        }
        for &i in ctx.files.extra_members(&set.key) {
            if ctx
                .files
                .groups
                .as_ref()
                .is_some_and(|g| g.ingredients.contains_key(&i))
            {
                waits.insert(files[i].path.clone());
            }
        }
        let mut predicted = set.clone();
        let skin_fuzz = skin_fuzz(ctx, set, files);
        predict_suffixes(&mut predicted, skin_fuzz, target, false, files, typed, hand);
        for &i in set.members.iter().filter(|i| !typed.contains(i)) {
            let f = &files[i];
            let writes_nothing = match hand[i] {
                Some(r) => matches!(r, crate::helper::HelperRole::Raw(_)),
                None => {
                    pack::plan::raw_role(f).is_some() || pack::plan::is_skin_f(ctx, &predicted, f)
                }
            };
            if f.kind.is_image() && writes_nothing {
                waits.insert(f.path.clone());
            }
        }
    }
    waits
}

/// The `skin_fuzz` argument of [`predict_suffixes`]: whether `set` (not yet predicted) is Advanced skin, read from its
/// first member; false for a set with no members.
pub(crate) fn skin_fuzz(ctx: &ResolveCtx, set: &TextureSet, files: &[InputFile]) -> bool {
    set.members
        .first()
        .is_some_and(|&i| pack::plan::set_is_advanced_skin(ctx, set, &files[i]))
}

/// Note DY: an image's hand-set `helper.role`.
pub(crate) fn hand_role(ctx: &ResolveCtx, f: &InputFile) -> Option<crate::helper::HelperRole> {
    f.kind
        .is_image()
        .then(|| crate::policy::helper_requested(ctx, f).role)
        .flatten()
}

/// Fuzz-1a checks file overrides and hand roles on fuzz map images.
/// A rule's type does not vote here. The shader check uses the final job instead (Note TF2).
pub(crate) fn untyped_fuzz_map(ctx: &ResolveCtx, f: &InputFile) -> bool {
    crate::group::is_fuzz_map_image(f)
        && hand_role(ctx, f).is_none()
        && !crate::policy::subtype_requested(ctx, f)
}

/// Fuzz-1a: on cs, `set` (with no `_f` of its own) reads its fuzz map as the PBR fuzz texture by the picks in
/// `ctx.shaders` (`pack::plan::fuzz_reading`); the map is untyped and not hand-set, or typed `pbr_fuzz`. Such a set
/// writes `<base>_f.dds`, so its other members (6c) and its `set_resolved` read it with `f`.
// shortcut: only members can supply the PBR marker. A hand-written share alone warns on the
// borrowing set (TK1). Revisit when one file can have two jobs (F10).
pub(super) fn pbr_read_fuzz(ctx: &ResolveCtx, set: &TextureSet, files: &[InputFile]) -> bool {
    ctx.target == Target::Cs
        && ctx.files.group(&set.key).is_none()
        && pack::plan::pbr_f_members(ctx, set, files).next().is_none()
        && set
            .members
            .iter()
            .map(|&i| &files[i])
            .find(|f| {
                untyped_fuzz_map(ctx, f)
                    || (crate::group::is_fuzz_map_image(f)
                        && crate::policy::subtype_override(ctx, f) == Some(Subtype::PbrFuzz))
            })
            .is_some_and(|fm| {
                pack::plan::fuzz_reading(ctx, set, fm) == pack::plan::FuzzReading::Pbr
            })
}

/// Fuzz-1a: a copy of `set` whose suffixes hold the `f` its PBR-read fuzz map writes, as M7 adds a predicted `_rmaos`.
pub(super) fn with_f(set: &TextureSet) -> TextureSet {
    let mut c = set.clone();
    c.suffixes.insert("f".into());
    c
}

/// Fuzz-1a (Note JQ52): the set member `f` of `set` is typed and checked against. In a set of `f_sets` (its fuzz map
/// is read as the PBR fuzz texture, `pbr_read_fuzz`) the other members read [`with_f`]; the fuzz map itself reads the
/// real set, whose rename guard (JQ37) and `_f` arm read the set's own `f`. 6c, the fill step and the shader map check
/// (`map_members`) all ask here, so a member is typed and checked against one set. The set itself never gains `f`.
/// Note JQ53: a set of `f_sets` whose suffixes hold `f` has no `_f` of its own (`pack::plan::pbr_f_members`): its `f` is a
/// kept DDS, the fuzz map's earlier output. The fuzz map reads a copy without it, so policy's Fuzz-4 test and
/// `fuzz_f_output`'s guard see no `_f` and the map still writes `<base>_f.dds`.
pub(super) fn member_set<'a>(
    set: &'a TextureSet,
    f: &InputFile,
    f_sets: &BTreeSet<String>,
) -> std::borrow::Cow<'a, TextureSet> {
    if !f_sets.contains(&set.key) {
        std::borrow::Cow::Borrowed(set)
    } else if !crate::group::is_fuzz_map_image(f) {
        std::borrow::Cow::Owned(with_f(set))
    } else if set.suffixes.contains("f") {
        let mut c = set.clone();
        c.suffixes.remove("f");
        std::borrow::Cow::Owned(c)
    } else {
        std::borrow::Cow::Borrowed(set)
    }
}

/// Trace-debug 2026-10-16 #4: a raw map whose sub-type was requested is an ordinary file (spec §4.4), as
/// `plan_packing` treats it, so its role leaves the set's suffixes (unless another raw member has it) and Advanced
/// skin detection and the `auto` prediction follow the recipe actually built. Note DY: a hand role `none` makes a raw
/// map an ordinary file, like a requested sub-type; any other hand role wins over a requested sub-type (ruling 13).
/// shortcut: rule-named sub-types are not seen here (rules need the analysis); revisit if a rule names one.
pub(crate) fn is_typed(
    ctx: &ResolveCtx,
    f: &InputFile,
    hand: Option<crate::helper::HelperRole>,
) -> bool {
    pack::plan::raw_role(f).is_some()
        && match hand {
            Some(r) => r == crate::helper::HelperRole::NotHelper,
            None => crate::policy::subtype_requested(ctx, f),
        }
}

/// Each typed raw member's role leaves its set's suffixes unless an untyped raw member has it too. A shared file
/// counts as a member (Note HH1).
pub(crate) fn drop_typed_roles(
    sets: &mut [TextureSet],
    files: &[InputFile],
    typed: &BTreeSet<usize>,
) {
    for set in sets.iter_mut() {
        let role = |i: usize| pack::plan::raw_role(&files[i]).map(|r| r.id());
        let (typed_m, raw_m): (Vec<usize>, Vec<usize>) = set
            .members
            .iter()
            .chain(&set.shares)
            .partition(|i| typed.contains(i));
        for r in typed_m.into_iter().filter_map(role) {
            if !raw_m.iter().any(|&j| role(j) == Some(r)) {
                set.suffixes.remove(r);
            }
        }
    }
}

/// The membership joins of grouping, in `prepare`'s order.
pub(crate) fn join_members(
    sets: &mut Vec<TextureSet>,
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    ctx: &ResolveCtx,
    hand: &[Option<crate::helper::HelperRole>],
    explicit: &BTreeMap<String, SetShader>,
    hold: Option<impl Fn(&str) -> bool>,
) {
    // Note DY: a hand-set helper with no recognised suffix (`x_mask`) joins set `x` when it exists.
    crate::group::join_helpers(sets, files, aliases, |i| {
        hand[i].is_some_and(|r| r != crate::helper::HelperRole::NotHelper)
    });
    // A group can be neither the source nor the host of a built-in companion join.
    join_companions(sets, files, aliases, ctx, explicit, hold);
}

fn join_companions(
    sets: &mut Vec<TextureSet>,
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    ctx: &ResolveCtx,
    explicit: &BTreeMap<String, SetShader>,
    hold: Option<impl Fn(&str) -> bool>,
) {
    let protected = hold.map(|skip| {
        let (held, regular): (Vec<_>, Vec<_>) = sets.drain(..).partition(|s| skip(&s.key));
        *sets = regular;
        held
    });
    // Final review I3 (DECISIONS Note R): `x_wet` joins set `x` as its skin `_wet` member only on cs and only
    // when `x` is Advanced skin. Before set edits, so they see the joined set like any automatic one.
    // shortcut: a set skin only by its chosen shader (Note DV7) is not seen here, unless it is shared (Note HG2, which
    // `set_is_advanced_skin` reads); use `explicit` here too if such a project needs its `_wet` joined.
    if ctx.target == Target::Cs {
        crate::group::mark_shared_skin(sets, files, aliases, explicit, |_| true);
        let is_skin = |s: &TextureSet| {
            s.members
                .first()
                .is_some_and(|&i| pack::plan::set_is_advanced_skin(ctx, s, &files[i]))
        };
        join_skin_wet(sets, files, aliases, is_skin);
    }
    // Note GW1: `x_detail_n` joins any detail host, on every target (Landscape is on both).
    join_detail_n(sets, files, aliases, detail_host(ctx, files, explicit));
    if let Some(held) = protected {
        sets.extend(held);
        sets.sort_by(|a, b| a.key.cmp(&b.key));
    }
}

/// Note GW1: a set takes the detail names `_detail`, `_detailnorm` and `_detail_n` as one map when it is an Advanced skin
/// set (cs), or is landscape by its path (`suggest::landscape_path`) or by an explicit Landscape or PBR Landscape.
/// shortcut: a Landscape picked later (from a mesh) is not seen here, so such a set needs an explicit shader for
/// `_detail_n`; `plan_sets` repeats the IN-DUPLICATE rule after the pick.
pub(super) fn detail_host<'a>(
    ctx: &'a ResolveCtx<'a>,
    files: &'a [InputFile],
    explicit: &'a BTreeMap<String, SetShader>,
) -> impl Fn(&TextureSet) -> bool + 'a {
    move |s| {
        if ctx.files.group(&s.key).is_some() {
            return false;
        }
        let first = s.members.first().map(|&i| &files[i]);
        first.is_some_and(|f| {
            (ctx.target == Target::Cs && pack::plan::set_is_advanced_skin(ctx, s, f))
                || crate::suggest::landscape_path(&f.game_path)
        }) || matches!(
            explicit.get(&s.key).and_then(SetShader::builtin),
            Some(Shader::Landscape | Shader::PbrLandscape)
        )
    }
}

/// Spec §6.4 "Set membership", DECISIONS Note M7: a recipe's output joins its set before anything resolves.
/// Note AZ: a set explicitly given complex material predicts the complex `_m` (the auto pick comes later and needs
/// a member already typed complex_material, so it never adds a suffix of its own).
/// Fuzz-1: a fuzz map read from its name counts only when `skin_fuzz` (the set reads it as the skin mask,
/// `pack::plan::set_is_advanced_skin` on the set before prediction); a hand-set fuzz role always counts.
pub(crate) fn predict_suffixes(
    set: &mut TextureSet,
    skin_fuzz: bool,
    target: Target,
    complex: bool,
    files: &[InputFile],
    typed: &BTreeSet<usize>,
    hand: &[Option<crate::helper::HelperRole>],
) {
    // Note HH1: a shared helper's role is read as a member's.
    let roles: BTreeSet<RawMap> = set
        .members
        .iter()
        .chain(&set.shares)
        .filter(|i| !typed.contains(i))
        .filter_map(|&i| match hand[i] {
            Some(crate::helper::HelperRole::Raw(r)) => Some(r),
            Some(_) => None,
            None => pack::plan::raw_role(&files[i]).filter(|&r| skin_fuzz || r != RawMap::Fuzz),
        })
        .collect();
    for s in pack::predicted_suffixes(target, complex, &roles) {
        set.suffixes.insert(s.to_string());
    }
}

/// Whether `set` (its predicted suffixes included) is a PBR set, as its `set_resolved` reports it; `None` for a set
/// with no members.
pub(crate) fn set_is_pbr(target: Target, set: &TextureSet, files: &[InputFile]) -> Option<bool> {
    let &first = set
        .members
        .iter()
        .find(|&&i| files[i].kind.is_image())
        // Note FI2: an all-DDS set resolves too; `first` only feeds `is_pbr_set`'s game path.
        .or_else(|| set.members.first())?;
    Some(is_pbr_set(&SuggestContext {
        target,
        suffix: None,
        game_path: &files[first].game_path,
        set_suffixes: &set.suffixes,
        alpha: AlphaContent::None,
        is_float: false,
        advanced_skin: false,
        // Only `is_pbr_set` reads this context, and it never asks whether a file waits.
        may_wait: false,
    }))
}

/// The set keyed `key` in `sets`, which are sorted by key (`group_sets_with`, `apply_set_edits` and the scope filter
/// keep that order): the first of equal keys, as a scan finds it.
pub(super) fn set_by_key<'a>(sets: &'a [TextureSet], key: &str) -> Option<&'a TextureSet> {
    let at = sets.partition_point(|s| {
        visit!(SetLookup, 1);
        s.key.as_str() < key
    });
    sets.get(at).filter(|s| s.key == key)
}

/// The number of sets from which `explicit_shaders` indexes their folded ids.
const SHADER_INDEX_FROM: usize = 8;

/// Planning step 6a (DECISIONS Note S-shader-1/-2): set key → explicit shader, from `req.set_shaders` then the
/// `set:` overrides in command-line order (later wins). An id names a set by `sets::set_id`; a command-line id
/// without `/` also names every set whose key ends in `/<id>`. GUI ids are canonical and match exactly (final
/// review I2). Also returns each id that names no set, once, for one SET-EDIT-STALE each at step 6a. Computed
/// before the packing prediction (step 6), which reads it (Note AZ).
pub(crate) fn explicit_shaders(
    req: &BatchRequest,
    sets: &[TextureSet],
) -> (BTreeMap<String, SetShader>, Vec<String>) {
    match_shaders(
        &req.output_root,
        sets.iter().map(|s| &s.key),
        &req.set_shaders,
        &req.overrides,
    )
}

/// The planner and the project's JSON writers must resolve short ids and repeated picks alike.
pub fn match_shaders<'a>(
    root: &Path,
    keys: impl ExactSizeIterator<Item = &'a String> + Clone,
    saved: &BTreeMap<String, SetShader>,
    overrides: &[SetOverride],
) -> (BTreeMap<String, SetShader>, Vec<String>) {
    let gui = saved.iter().map(|(k, s)| (k, s.clone(), false));
    let cli = overrides.iter().filter_map(|o| match &o.scope {
        Scope::Set(id) => Some((id, o.value.as_str()?.parse::<SetShader>().ok()?, true)),
        _ => None,
    });
    let choices: Vec<_> = gui.chain(cli).collect();
    let mut out = BTreeMap::new();
    let mut stale = vec![];
    if choices.is_empty() {
        return (out, stale);
    }
    // Folded set id → its sets, so a choice finds its sets without testing every set. A short slice (one renamed set,
    // a fast re-plan's one set) is cheaper to test directly than to index.
    let by_id = (keys.len() >= SHADER_INDEX_FROM).then(|| {
        visit!(ShaderBuilds, 1);
        let mut by_id: HashMap<String, Vec<&String>> = HashMap::new();
        for key in keys.clone() {
            visit!(ExplicitShaders, 1);
            let id = crate::sets::fold_id(&crate::sets::set_id(root, key));
            by_id.entry(id).or_default().push(key);
        }
        by_id
    });
    for (id, shader, tail_match) in choices {
        visit!(ExplicitShaders, 1);
        let mut hit = false;
        let folded = crate::sets::fold_id(id);
        if let Some(by_id) = &by_id {
            for &key in by_id.get(&folded).into_iter().flatten() {
                out.insert(key.clone(), shader.clone());
                hit = true;
            }
        } else {
            for key in keys.clone() {
                visit!(ExplicitShaders, 1);
                let own = crate::sets::fold_id(&crate::sets::set_id(root, key));
                if own == folded {
                    out.insert(key.clone(), shader.clone());
                    hit = true;
                }
            }
        }
        if tail_match && !id.contains('/') {
            let tail = format!("/{}", crate::sets::fold_id(id));
            visit!(ExplicitShaders, keys.len());
            for key in keys.clone().filter(|k| k.ends_with(&tail)) {
                out.insert(key.clone(), shader.clone());
                hit = true;
            }
        }
        if !hit && !stale.contains(id) {
            stale.push(id.clone());
        }
    }
    (out, stale)
}

/// [`explicit_shaders`] for the sets before set edits (Note HG2): a shader stored under a Rename's new id also names
/// the set it renames, unless that id is taken, which makes the Rename stale. `prepare` and a fast re-plan's rerun of
/// the joins both ask this, so they agree.
// shortcut: a Rename's target is checked against the pre-edit sets, not the sets as the earlier edits leave them, so
// renames in an order that frees and then takes a name (`a` -> `c`, then `b` -> `a`) lend the shader to the wrong set
// and leave its `_wet` typing undecided. Only a hand-edited project reaches this; walk the edits in order if the GUI
// ever writes such a sequence.
pub(crate) fn pre_edit_shaders(
    req: &BatchRequest,
    sets: &[TextureSet],
) -> BTreeMap<String, SetShader> {
    let (mut out, _) = explicit_shaders(req, sets);
    let root = &req.output_root;
    let renames: Vec<_> = req
        .set_edits
        .iter()
        .filter_map(|edit| match edit {
            crate::sets::SetEdit::Rename { from, to } => Some((
                crate::sets::set_key(root, from),
                crate::sets::set_key(root, to),
            )),
            _ => None,
        })
        .collect();
    if renames.is_empty() {
        return out;
    }
    for s in sets {
        let mut after = &s.key;
        for (from, to) in &renames {
            if after == from && !sets.iter().any(|t| &t.key == to) {
                after = to;
            }
        }
        if after != &s.key {
            let renamed = TextureSet {
                key: after.clone(),
                members: vec![],
                suffixes: BTreeSet::new(),
                shared_skin: false,
                shares: vec![],
            };
            let (found, _) = explicit_shaders(req, std::slice::from_ref(&renamed));
            if let Some(shader) = found.get(&renamed.key) {
                out.insert(s.key.clone(), shader.clone());
            }
        }
    }
    out
}

/// The first kept-DDS record (`InDdsSkipped`) of each path of a plan, keyed by path.
pub(super) struct KeptDds<'a>(HashMap<&'a Path, &'a SkippedFile>);

impl<'a> KeptDds<'a> {
    pub(super) fn new(skipped: &'a [SkippedFile]) -> Self {
        visit!(KeptBuilds, 1);
        let mut first = HashMap::new();
        for s in skipped
            .iter()
            .filter(|s| s.code == Some(Code::InDdsSkipped))
        {
            visit!(SkippedPaths, 1);
            first.entry(s.path.as_path()).or_insert(s);
        }
        KeptDds(first)
    }

    fn get(&self, path: &Path) -> Option<&'a SkippedFile> {
        visit!(SkippedPaths, 1);
        self.0.get(path).copied()
    }
}

/// The members the shader map check sees (spec §5): each non-raw member with its ordinary job (or as a kept DDS
/// input with the sub-type its suffix suggests, not the set's own earlier output), then each packed output of the
/// set. Packing already reports unused raw maps. Exceptions are ordinary members (`helper.role = "none"`)
/// and a CS fuzz map a rule converts to `pbr_fuzz` (TF2). A member's suffix and a kept DDS's sub-type are read
/// against the set it was typed with (`member_set`, Fuzz-1a's `f` from `f_sets`).
#[allow(
    clippy::too_many_arguments,
    reason = "the shader map check's inputs for one set, each a separate borrow from the planner's locals and registry (the resolve context, the set, the f-set ids, files, job index, skipped files, alias table, kept map records); the caller reads the maps and the plan keeps the DDS classifications"
)]
pub(super) fn map_members(
    ctx: &ResolveCtx,
    set: &TextureSet,
    f_sets: &BTreeSet<String>,
    files: &[InputFile],
    jobs: &crate::shader::JobIndex,
    kept_dds: &KeptDds,
    aliases: &BTreeMap<String, String>,
    kept_paths: &mut BTreeMap<PathBuf, KeptInput>,
) -> Vec<crate::shader::MemberMap> {
    let target = ctx.target;
    let name = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let suffix = |f: &InputFile| {
        let stem = f.rel.file_stem().unwrap_or_default().to_string_lossy();
        member_split(&stem, &member_set(set, f, f_sets), aliases).suffix
    };
    let mut out = vec![];
    for &i in &set.members {
        let f = &files[i];
        let raw = pack::plan::raw_role(f).filter(|_| {
            crate::policy::helper_requested(ctx, f).role
                != Some(crate::helper::HelperRole::NotHelper)
        });
        if raw.is_some() && !(raw == Some(RawMap::Fuzz) && target == Target::Cs) {
            continue;
        }
        // A refused output can have this file as its first source, also in another set, and is not its own job.
        let own = |j: &&ResolvedJob| j.pack.is_none() && pack::plan::refused_name(j).is_none();
        if let Some(j) = jobs.by_input(&f.path).find(own) {
            if raw.is_some()
                && !(j.profile.subtype == Subtype::PbrFuzz
                    && matches!(j.status, JobStatus::Ready)
                    && matches!(j.provenance.get("subtype"), Some(Provenance::Rule(_))))
            {
                continue;
            }
            // Note DR: a skin `_f` packing input has no file-name role, so its job status leaves it out.
            if matches!(j.status, JobStatus::PackingInput { .. }) {
                continue;
            }
            out.push(crate::shader::MemberMap {
                name: name(&j.output),
                suffix: suffix(f),
                subtype: Some(j.profile.subtype),
            });
        } else if let Some(s) = kept_dds.get(&f.path) {
            // Audit 08b-2: an in-place run's own earlier output is not a member map; any other kept DDS fills the
            // slot its suffix suggests (`_n.dds` fills `_n`).
            if jobs
                .in_set(&set.key)
                .any(|j| crate::dds::same_file(&f.path, &j.output))
            {
                continue;
            }
            let sfx = suffix(f);
            let subtype = crate::suggest::suggest(&SuggestContext {
                target,
                suffix: sfx.as_deref(),
                game_path: &f.game_path,
                set_suffixes: &member_set(set, f, f_sets).suffixes,
                alpha: AlphaContent::None,
                is_float: false,
                advanced_skin: false,
                // Note GY4: a kept DDS is never planned, so it never waits; its name still fills a slot.
                may_wait: false,
            })
            .first()
            .map(|s| s.subtype);
            let map = crate::shader::MemberMap {
                name: name(&s.output),
                suffix: sfx,
                subtype,
            };
            if let Some(kept) = kept_paths.get_mut(&f.path) {
                kept.map = Some(map.clone());
            }
            out.push(map);
        }
    }
    out.extend(jobs.in_set(&set.key).filter(|j| j.pack.is_some()).map(|j| {
        crate::shader::MemberMap {
            name: name(&j.output),
            suffix: None,
            subtype: Some(j.profile.subtype),
        }
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference for `explicit_shaders`: each choice tested against each set by folded id, then by the
    /// command line's bare-name tail.
    fn scanning_explicit_shaders(
        req: &BatchRequest,
        sets: &[TextureSet],
    ) -> (BTreeMap<String, SetShader>, Vec<String>) {
        let gui = req.set_shaders.iter().map(|(k, s)| (k, s.clone(), false));
        let cli = req.overrides.iter().filter_map(|o| match &o.scope {
            Scope::Set(id) => Some((id, o.value.as_str()?.parse::<SetShader>().ok()?, true)),
            _ => None,
        });
        let mut out = BTreeMap::new();
        let mut stale = vec![];
        for (id, shader, tail_match) in gui.chain(cli) {
            let tail = format!("/{}", crate::sets::fold_id(id));
            let mut hit = false;
            for s in sets {
                if crate::sets::same_id(&crate::sets::set_id(&req.output_root, &s.key), id)
                    || (tail_match && !id.contains('/') && s.key.ends_with(&tail))
                {
                    out.insert(s.key.clone(), shader.clone());
                    hit = true;
                }
            }
            if !hit && !stale.contains(id) {
                stale.push(id.clone());
            }
        }
        (out, stale)
    }

    fn shader_req(gui: &[(&str, Shader)], cli: &[&str]) -> BatchRequest {
        let mut req = BatchRequest::new(vec![], PathBuf::from("out"), Target::Cs);
        req.set_shaders = gui
            .iter()
            .map(|(k, s)| (k.to_string(), (*s).into()))
            .collect();
        req.overrides = cli
            .iter()
            .map(|s| crate::overrides::parse_set(s).unwrap())
            .collect();
        req
    }

    /// E-H03 (Notes BF, S-shader-1/-2): GUI ids match a set's id exactly after the Unicode fold (and `\` for `/`); a
    /// command-line id without `/` also names every set whose key ends in `/<id>`; later choices win; an id naming no
    /// set is reported once.
    #[test]
    fn explicit_shaders_match_the_scan_for_gui_and_command_line_ids() {
        let probe = shader_req(&[], &[]);
        let key = |id: &str| crate::sets::set_key(&probe.output_root, id);
        // Ten sets: the index path (eight or more); `sets[..5]` takes the direct path.
        let sets: Vec<TextureSet> = [
            "moss/a",
            "rock/a",
            "rock/b",
            "ÄRMEL/x",
            "weird/aς",
            "rock/c",
            "rock/d",
            "rock/e",
            "zed/q",
            "zed/b",
        ]
        .iter()
        .map(|id| keyed_set(&key(id)))
        .collect();
        type Case<'a> = (&'a [(&'a str, Shader)], &'a [&'a str]);
        let cases: [Case; 8] = [
            (&[], &[]),
            (
                &[("rock/a", Shader::Landscape), ("rock/zz", Shader::Glow)],
                &[],
            ),
            (
                &[("ROCK\\B", Shader::Parallax), ("ärmel/X", Shader::Hair)],
                &[],
            ),
            (
                &[("rock/a", Shader::Landscape)],
                &[
                    "set:a.shader=eye",
                    "set:rock/b.shader=skin",
                    "set:nothere.shader=glow",
                    "set:nothere.shader=glow",
                ],
            ),
            // Final sigma: lower-cased as a whole string `AΣ` ends a word, so it is `ς`, not `σ`.
            (&[("Weird/AΣ", Shader::Envmap)], &[]),
            (
                &[("weird/aς", Shader::Skin), ("Weird/AΣ", Shader::Hair)],
                &[],
            ),
            // Two command-line choices for one set: the later wins, in either order.
            (&[], &["set:rock/b.shader=skin", "set:b.shader=eye"]),
            (&[], &["set:b.shader=eye", "set:rock/b.shader=skin"]),
        ];
        for (gui, cli) in cases {
            let req = shader_req(gui, cli);
            for slice in [&sets[..], &sets[..5]] {
                assert_eq!(
                    explicit_shaders(&req, slice),
                    scanning_explicit_shaders(&req, slice),
                    "{gui:?} {cli:?} over {} sets",
                    slice.len()
                );
            }
        }
        for slice in [&sets[..], &sets[..5]] {
            let one = |gui: &[(&str, Shader)], cli: &[&str]| {
                explicit_shaders(&shader_req(gui, cli), slice)
            };
            let (out, stale) = one(&[("Weird/AΣ", Shader::Envmap)], &[]);
            assert_eq!(out[&key("weird/aς")], Shader::Envmap);
            assert!(stale.is_empty());
            let (out, _) = one(&[("rock/a", Shader::Landscape)], &["set:a.shader=eye"]);
            assert_eq!(out[&key("rock/a")], Shader::Eye);
            assert_eq!(out[&key("moss/a")], Shader::Eye);
            let (out, _) = one(&[], &["set:rock/b.shader=skin", "set:b.shader=eye"]);
            assert_eq!(out[&key("rock/b")], Shader::Eye);
            let (out, _) = one(&[], &["set:b.shader=eye", "set:rock/b.shader=skin"]);
            assert_eq!(out[&key("rock/b")], Shader::Skin);
            // Stale ids: GUI ids in map order, then command-line ids in command-line order, each once.
            let (_, stale) = one(
                &[("zz/none", Shader::Glow), ("aa/none", Shader::Glow)],
                &[
                    "set:zzz.shader=glow",
                    "set:bbb.shader=glow",
                    "set:zzz.shader=eye",
                    "set:bbb.shader=eye",
                ],
            );
            assert_eq!(stale, ["aa/none", "zz/none", "zzz", "bbb"]);
        }
    }
    /// E-H03 (Note HG2): a shader stored under a Rename's new id names the set it renames. The renamed sets are asked
    /// one at a time, so no folded-id index is built for them: one index serves the whole call.
    #[test]
    fn renamed_sets_borrow_their_shader_without_an_index_each() {
        let probe = shader_req(&[], &[]);
        let key = |id: &str| crate::sets::set_key(&probe.output_root, id);
        let n = 40;
        let sets: Vec<TextureSet> = (0..n)
            .map(|i| keyed_set(&key(&format!("g/s{i:02}"))))
            .collect();
        let new_ids: Vec<String> = (0..20).map(|i| format!("g/r{i:02}")).collect();
        let gui: Vec<(&str, Shader)> = new_ids.iter().map(|k| (k.as_str(), Shader::Glow)).collect();
        let mut req = shader_req(&gui, &[]);
        req.set_edits = (0..20)
            .map(|i| crate::sets::SetEdit::Rename {
                from: format!("g/s{i:02}"),
                to: format!("g/r{i:02}"),
            })
            .collect();
        crate::visits::reset();
        let out = pre_edit_shaders(&req, &sets);
        for i in 0..20 {
            assert_eq!(out[&key(&format!("g/s{i:02}"))], Shader::Glow, "{i}");
        }
        assert!((20..n).all(|i| !out.contains_key(&key(&format!("g/s{i:02}")))));
        let builds = crate::visits::get(crate::visits::Row::ShaderBuilds);
        assert_eq!(builds, 1, "one folded-id index for {n} sets and 20 renames");
    }

    #[test]
    fn a_large_batch_resolves_gui_shader_choices_without_visiting_every_pair() {
        let n = 10_000;
        let probe = shader_req(&[], &[]);
        let sets: Vec<TextureSet> = (0..n)
            .map(|i| {
                keyed_set(&crate::sets::set_key(
                    &probe.output_root,
                    &format!("g/s{i:05}"),
                ))
            })
            .collect();
        let choices: Vec<(String, Shader)> = (0..100)
            .map(|i| (format!("g/s{:05}", i * 90), Shader::Landscape))
            .collect();
        let gui: Vec<(&str, Shader)> = choices.iter().map(|(k, s)| (k.as_str(), *s)).collect();
        let req = shader_req(&gui, &[]);
        crate::visits::reset();
        let (out, stale) = explicit_shaders(&req, &sets);
        assert_eq!((out.len(), stale.len()), (100, 0));
        let seen = crate::visits::get(crate::visits::Row::ExplicitShaders);
        assert_eq!(
            seen,
            n as u64 + 100,
            "{seen} visits for {n} sets and 100 choices"
        );
        assert_eq!(crate::visits::get(crate::visits::Row::ShaderBuilds), 1);
        assert!(
            seen <= 2 * n as u64,
            "{seen} visits for {n} sets and 100 choices"
        );
    }

    fn kept_dds_file(set: &str) -> InputFile {
        InputFile {
            path: format!("in/{set}_n.dds").into(),
            rel: format!("{set}_n.dds").into(),
            game_path: format!("textures/{set}_n.dds"),
            output: format!("out/{set}_n.dds").into(),
            kind: InputKind::Dds,
            real_rel: None,
        }
    }

    fn kept_record(f: &InputFile, output: &str) -> SkippedFile {
        SkippedFile {
            path: f.path.clone(),
            output: output.into(),
            set: None,
            code: Some(Code::InDdsSkipped),
            reason: String::new(),
        }
    }

    fn kept_dds_maps<R>(
        sets: &[TextureSet],
        files: &[InputFile],
        jobs: &[ResolvedJob],
        skipped: &[SkippedFile],
        mut check: impl FnMut(&TextureSet, Vec<crate::shader::MemberMap>) -> R,
    ) -> Vec<R> {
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
            files: &crate::overrides::NO_FILE_SCOPES,
            shaders: &NO_SHADERS,
            mesh_alpha: &NO_MESH_ALPHA,
            edge_evidence: &NO_EDGE_EVIDENCE,
            export: std::path::Path::new(""),
        };
        let index = crate::shader::JobIndex::new(jobs);
        let kept = KeptDds::new(skipped);
        sets.iter()
            .map(|s| {
                let maps = map_members(
                    &ctx,
                    s,
                    &BTreeSet::new(),
                    files,
                    &index,
                    &kept,
                    &BTreeMap::new(),
                    &mut BTreeMap::new(),
                );
                check(s, maps)
            })
            .collect()
    }

    fn dds_set(set: &str, member: usize) -> TextureSet {
        TextureSet {
            key: format!("textures/{set}"),
            members: vec![member],
            ..keyed_set("")
        }
    }

    /// E-H15: a kept DDS member fills the slot its suffix suggests, named by the first kept record of its path, unless
    /// the set's own job writes that file (an in-place run's earlier output).
    #[test]
    fn a_kept_dds_member_takes_the_first_record_and_skips_its_own_output() {
        let kept = kept_dds_file("a");
        let own = kept_dds_file("b");
        let files = vec![kept.clone(), own.clone()];
        let sets = vec![dds_set("a", 0), dds_set("b", 1)];
        let skipped = vec![
            kept_record(&kept, "out/first_n.dds"),
            kept_record(&kept, "out/second_n.dds"),
            kept_record(&own, "out/b_n.dds"),
        ];
        let registry = PresetRegistry::builtin().unwrap();
        let jobs = vec![ResolvedJob::ready_job(
            "in/b.png",
            own.path.clone(),
            "",
            "textures/b",
            registry.base_profile(Target::Cs, Subtype::Normal),
        )];
        let got = kept_dds_maps(&sets, &files, &jobs, &skipped, |s, maps| {
            let v: Vec<_> = maps
                .into_iter()
                .map(|m| (m.name, m.suffix, m.subtype))
                .collect();
            (s.key.clone(), v)
        });
        assert_eq!(
            got,
            [
                (
                    "textures/a".to_string(),
                    vec![(
                        "first_n.dds".to_string(),
                        Some("n".to_string()),
                        Some(Subtype::Normal)
                    )]
                ),
                ("textures/b".to_string(), vec![]),
            ]
        );
    }

    #[test]
    fn a_large_batch_names_kept_dds_members_without_scanning_the_records() {
        let n = 5000;
        let files: Vec<InputFile> = (0..n).map(|i| kept_dds_file(&format!("s{i:05}"))).collect();
        let sets: Vec<TextureSet> = (0..n).map(|i| dds_set(&format!("s{i:05}"), i)).collect();
        let skipped: Vec<SkippedFile> = files
            .iter()
            .map(|f| kept_record(f, "out/x_n.dds"))
            .collect();
        crate::visits::reset();
        let named = kept_dds_maps(&sets, &files, &[], &skipped, |_, maps| maps.len());
        assert!(named.iter().all(|&c| c == 1));
        // One index of the records, then one lookup per member.
        assert_eq!(crate::visits::get(crate::visits::Row::KeptBuilds), 1);
        let seen = crate::visits::get(crate::visits::Row::SkippedPaths);
        assert_eq!(seen, 2 * n as u64, "{seen} record visits for {n} members");
    }

    fn keyed_set(key: &str) -> TextureSet {
        TextureSet {
            key: key.into(),
            members: vec![],
            suffixes: BTreeSet::new(),
            shared_skin: false,
            shares: vec![],
        }
    }

    /// E-H10: a candidate's set is found by key in the key-sorted planned sets, the first of equal keys, and a missing
    /// key finds none.
    #[test]
    fn a_set_is_found_by_key_in_the_sorted_sets() {
        let sets: Vec<TextureSet> = ["a", "b", "b", "d"].map(keyed_set).into();
        let at = |key: &str| set_by_key(&sets, key).map(|s| std::ptr::from_ref(s) as usize);
        let base = sets.as_ptr() as usize;
        let size = std::mem::size_of::<TextureSet>();
        assert_eq!(at("a"), Some(base));
        assert_eq!(at("b"), Some(base + size));
        assert_eq!(at("d"), Some(base + 3 * size));
        assert_eq!([at("0"), at("c"), at("e"), at("")], [None; 4]);
        assert!(set_by_key(&[], "a").is_none());
    }

    #[test]
    fn a_large_batch_finds_each_candidates_set_without_scanning_the_sets() {
        let n = 8000;
        let sets: Vec<TextureSet> = (0..n).map(|i| keyed_set(&format!("s{i:05}"))).collect();
        crate::visits::reset();
        for i in 0..n {
            assert!(set_by_key(&sets, &format!("s{i:05}")).is_some());
        }
        let seen = crate::visits::get(crate::visits::Row::SetLookup);
        assert!(
            (n as u64..=20 * n as u64).contains(&seen),
            "{seen} key comparisons for {n} lookups"
        );
    }
}
