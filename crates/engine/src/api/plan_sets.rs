//! Per-set planning from loading and analysis through resolved jobs.

use super::budget::{
    admit_all, admit_round, budget_limit, canvas, estimated_bytes, grown_bytes, input_dims,
    profile_first_source, thread_pool, Admitted, Budget,
};
use super::error::{panic_message, CancelToken, EngineError};
use super::grouping::{
    base_ctx, map_members, member_set, pbr_read_fuzz, predict_suffixes, reencodes, set_by_key,
    set_is_pbr, skin_fuzz, with_f, KeptDds, BV2_REASON,
};
use super::plan::{FailedFile, KeptInput, KeptTwins, Plan, SkippedFile};
#[cfg(feature = "test-hooks")]
use super::planning::{cancel_on_load_for_test, panic_while_planning_for_test, KEY_PATH_FORMS};
use super::planning::{load_code, refuse_sources, unmatched_key, PlanFailure};
use super::prepare::Prepared;
use super::settings::Engine;
use crate::analyse::analyse_with;
use crate::codes::{Code, Warning};
use crate::config::*;
use crate::discover::{InputFile, InputKind};
use crate::events::{EventKind, Reporter, Stage};
use crate::group::{member_split, SuffixSplit, TextureSet};
use crate::image::{Rgba32F, SourceInfo};
use crate::load::{load_image_meta, LoadError};
use crate::manifest::{output_key, planned_record, slash, Manifest};
use crate::overrides::{project_rel, KeyForms, Scope};
use crate::pack;
use crate::policy::*;
use crate::presets::*;
use crate::profile::{self, Stage as Timing};
use crate::session::{fill_cache_key, pack_cache_key, AnalysisCache, PackEntry};
use crate::shader::{Shader, ShaderPick};
use crate::sources::Sources;
use crate::suggest::SuggestContext;
use crate::unmade::{FailedRecipe, CANCELLED};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

// A second read must still belong to the analysis and cache key from the first.
fn check_reload(path: &Path, stamp: Option<SourceStamp>) -> Result<(), PlanFailure> {
    if stamp.is_some() && SourceStamp::of(path) != stamp {
        return Err(PlanFailure::Load(LoadError::Decode {
            path: path.to_owned(),
            msg: "source changed since planning; re-run".into(),
        }));
    }
    Ok(())
}

impl Engine {
    /// The per-set half of [`Engine::plan_cached`] on `p`: Load, Analyse and Resolve, shaders, packing, fills,
    /// derive, bakes and the plan's events, the keys of the sets whose `set_resolved` says `pbr` (the skeleton's
    /// `pbr_sets`), and the keys of the sets read with `f` from a PBR-read fuzz map (Fuzz-1a; its `f_sets`).
    /// `Some(scope)` (set keys, closed under [`crate::skeleton::Skeleton::scope`]) plans only those sets
    /// and skips the batch-wide steps: the SET-EDIT-STALE shader warnings, CFG-FILE-UNMATCHED, the BV2 writer dedupe
    /// and the progress counters (the request is the skeleton's). Its skipped entries are the scope files' only.
    pub(crate) fn plan_sets(
        &self,
        p: &Prepared,
        scope: Option<&BTreeSet<String>>,
        rep: &Reporter,
        cancel: &CancelToken,
        cache: &AnalysisCache,
    ) -> Result<(Plan, BTreeSet<String>, BTreeSet<String>), EngineError> {
        let req = &p.req;
        #[cfg(feature = "test-hooks")]
        if let Some(observer) = cache.plan_requests.get() {
            let _ = observer.send(req.clone());
        }
        let registry = &p.registry;
        let (target, target_src, preset_id) = (p.target, &p.target_src, &p.preset_id);
        let (files, file_scopes) = (&p.files, &p.file_scopes);
        let (hand, typed, dup_idx) = (&p.hand, &p.typed, &p.dup_idx);
        // Mutated below (predicted suffixes, replaced generated members); the prepared sets stay as built.
        let mut sets: Vec<TextureSet> = p
            .sets
            .iter()
            .filter(|s| scope.is_none_or(|sc| sc.contains(&s.key)))
            .cloned()
            .collect();
        let key = |out: &Path| output_key(&req.output_root, out);
        let ctx = base_ctx(
            req,
            (target, p.rules.as_deref()),
            registry,
            preset_id,
            p.user_config.as_deref(),
            p.project_config.as_ref(),
            file_scopes,
        );

        // The set card and writer own all members. Shader decisions and
        // built-in recipes see only the same inputs as without the extras.
        let has_extras = file_scopes
            .groups
            .as_ref()
            .is_some_and(|g| !g.extra_paths.is_empty());
        if has_extras {
            for s in &mut sets {
                let extra = file_scopes.extra_members(&s.key);
                if !extra.is_empty() {
                    s.members
                        .retain(|&i| file_scopes.extra_index(&files[i].path).is_none());
                }
                s.shares
                    .retain(|&i| file_scopes.extra_index(&files[i].path).is_none());
            }
        }
        let explicit = &p.explicit;
        for set in &mut sets {
            if file_scopes.group(&set.key).is_some() {
                continue;
            }
            let complex = explicit
                .get(&set.key)
                .is_some_and(|s| *s == Shader::ComplexMaterial);
            let skin_fuzz = skin_fuzz(&ctx, set, files);
            predict_suffixes(set, skin_fuzz, target, complex, files, typed, hand);
        }
        debug_assert!(
            sets.windows(2).all(|w| w[0].key <= w[1].key),
            "the planned sets are sorted by key (`set_by_key` searches them)"
        );
        let set_of: BTreeMap<usize, &str> = sets
            .iter()
            .flat_map(|s| {
                s.members
                    .iter()
                    .chain(file_scopes.extra_members(&s.key))
                    .map(|&i| (i, s.key.as_str()))
            })
            .collect();
        let in_scope =
            |set: Option<&String>| scope.is_none_or(|sc| set.is_some_and(|k| sc.contains(k)));
        let mut skipped: Vec<SkippedFile> = dup_idx
            .iter()
            .filter(|&i| scope.is_none() || set_of.contains_key(i))
            .map(|&i| SkippedFile {
                path: files[i].path.clone(),
                output: files[i].output.clone(),
                set: set_of.get(&i).map(|k| k.to_string()),
                code: Some(if p.plain_winners.contains_key(&i) {
                    Code::DerivePathConflict
                } else {
                    Code::InDuplicate
                }),
                reason: match p.plain_winners.get(&i) {
                    Some(&winner) => format!(
                        "{} is reserved for {}",
                        slash(&files[i].output),
                        slash(&files[winner].path)
                    ),
                    None => "two inputs map to one output; exclude one".into(),
                },
            })
            .collect();
        skipped.extend(
            p.gen_replaced
                .iter()
                .filter(|s| in_scope(s.set.as_ref()))
                .cloned(),
        );
        let mut kept_paths = BTreeMap::new();
        let mut self_overwrite: Vec<FailedFile> = vec![];
        let mut work: Vec<(&TextureSet, &InputFile)> = vec![];
        // Shared by pass 1, the 6c re-resolve and the skip below (which reads only the suffix).
        let split_for = |(set, f): (&TextureSet, &InputFile)| -> SuffixSplit {
            if let Some(mode) = req.manual {
                return super::manual::split(mode, f, registry);
            }
            visit!(MemberSplits, 1);
            let stem = f
                .rel
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if let Some(group) = file_scopes.bindings(&set.key) {
                if let Some(slot) = group.slot(f) {
                    return SuffixSplit {
                        base: stem[..stem.len() - slot.suffix.len()].to_owned(),
                        suffix: slot.suffix.strip_prefix('_').map(str::to_ascii_lowercase),
                        alias: None,
                    };
                }
            }
            member_split(&stem, set, registry.alias_table())
        };
        // Note NS19: each skipped `.dds` the planner would type into slot 1, by set key, for `plan_references`.
        let mut kept_colour: Vec<(String, PathBuf)> = vec![];
        // In a manual plan no sets exist. Only the worker queue and FileFacts need an index and context.
        let manual = req.manual.map(|_| super::manual::inputs(files.len()));
        for set in sets.iter().chain(&manual) {
            for &i in set
                .members
                .iter()
                .chain(file_scopes.extra_members(&set.key))
            {
                if dup_idx.contains(&i) {
                    continue;
                }
                if let Some(source) = file_scopes
                    .groups
                    .as_ref()
                    .and_then(|g| g.ingredients.get(&i))
                {
                    if matches!(source, crate::shader_groups::Ingredient::Unused) {
                        skipped.push(SkippedFile {
                            path: files[i].path.clone(),
                            output: files[i].output.clone(),
                            set: Some(set.key.clone()),
                            code: Some(Code::PackConflict),
                            reason: "The slot already has a ready-made map.".into(),
                        });
                    }
                    continue;
                }
                if files[i].kind == InputKind::Dds {
                    if !reencodes(&ctx, &files[i]) {
                        // The classification a planned file gets (a kept DDS never waits, Note GY4).
                        let slot1 = if req.manual.is_some()
                            || file_scopes.extra_index(&files[i].path).is_some()
                        {
                            None
                        } else {
                            crate::policy::subtype_override(&ctx, &files[i])
                                .or_else(|| {
                                    file_scopes
                                        .bindings(&set.key)?
                                        .slot(&files[i])
                                        .map(|s| s.st)
                                })
                                .or_else(|| {
                                    crate::suggest::suggest(&SuggestContext {
                                        target,
                                        suffix: split_for((set, &files[i])).suffix.as_deref(),
                                        game_path: &files[i].game_path,
                                        set_suffixes: &set.suffixes,
                                        alpha: AlphaContent::None,
                                        is_float: false,
                                        advanced_skin: false,
                                        may_wait: false,
                                    })
                                    .first()
                                    .map(|s| s.subtype)
                                })
                                .and_then(|st| st.txst_slot())
                        };
                        if slot1 == Some(1) {
                            kept_colour.push((set.key.clone(), files[i].path.clone()));
                        }
                        kept_paths.insert(
                            files[i].path.clone(),
                            KeptInput {
                                game_path: files[i].game_path.clone(),
                                map: None,
                            },
                        );
                        skipped.push(SkippedFile {
                            path: files[i].path.clone(),
                            output: files[i].output.clone(),
                            set: req.manual.is_none().then(|| set.key.clone()),
                            code: Some(Code::InDdsSkipped),
                            reason: "DDS inputs are not re-encoded by default".into(),
                        });
                        continue;
                    }
                    // DECISIONS S6: never write over the source DDS (output root == input folder).
                    if crate::dds::same_file(&files[i].path, &files[i].output) {
                        self_overwrite.push(FailedFile {
                            path: files[i].path.clone(),
                            output: files[i].output.clone(),
                            stage: Stage::Load,
                            error: "re-encoding would overwrite the source DDS: choose another output folder".into(),
                            set: None,
                        });
                        continue;
                    }
                }
                work.push((set, &files[i]));
            }
        }

        // Load and Analyse in parallel under the same memory admission as `run` (spec §5.9, Codex-B I1): the calling
        // thread admits each file's estimated bytes before spawning it, and the bytes are released as soon as its
        // analysis is done (or it unwinds). Only the `Analysis` is kept.
        let gras = &req.gras_diffuses;
        let hints_of = |ctx: &ResolveCtx, set: &TextureSet, f: &InputFile, split: &SuffixSplit| {
            match crate::policy::subtype_override(ctx, f)
                .or_else(|| Some(file_scopes.bindings(&set.key)?.slot(f)?.st))
            {
                Some(st) => crate::checks::hints_for_subtype(st, cache.checks),
                None => crate::checks::hints_for(split.suffix.as_deref(), cache.checks),
            }
        };
        let batch_trial = ctx.registry.chain(ctx.preset).is_ok_and(|chain| {
            chain
                .iter()
                .any(|p| p.rules.iter().any(|r| r.matcher.bc6h_closer.is_some()))
        });
        // Resolve once without a verdict. Only that profile knows the storage,
        // alpha policy and manual overrides at this point in planning (XJ).
        let resolve_colour = |ctx: &ResolveCtx,
                              (set, f, split): (&TextureSet, &InputFile, &SuffixSplit),
                              a: &mut crate::analyse::Analysis,
                              info: &SourceInfo,
                              resolve: &dyn Fn(&FileFacts) -> ResolvedJob,
                              pixels: &mut Option<Rgba32F>,
                              load: &mut dyn FnMut(bool) -> Result<Rgba32F, PlanFailure>|
         -> Result<ResolvedJob, PlanFailure> {
            use crate::closer::{Trial, Winner};
            let previous = a.trial.take();
            let facts = FileFacts {
                input: f,
                suffix: split.suffix.as_deref(),
                alias: split.alias.as_deref(),
                set,
                analysis: a,
                info,
            };
            let job = resolve(&facts);
            if info.bit_depth < 16
                || (!batch_trial && split.alias.is_none())
                || !requests_trial(ctx, &facts, &job)
            {
                if previous.is_some() {
                    a.other_trial = previous;
                }
                return Ok(job);
            }
            let mut trial = Trial::request(&job, info);
            if let Some(hit) = trial
                .cached(previous)
                .or_else(|| trial.cached(a.other_trial))
            {
                trial = hit;
            } else if job.hdr_source {
                trial.winner = Winner::AboveOne;
            } else {
                let straight = job.profile.alpha.exr_straight;
                if straight && a.exr_stored.is_some() {
                    // The analysis read divided RGB by A. Multiplication cannot recover overflow.
                    drop(pixels.take());
                }
                if pixels.is_none() {
                    #[cfg(feature = "test-hooks")]
                    if let Some(before) = cache.before_colour_reload.get() {
                        before();
                    }
                    *pixels = Some(load(straight)?);
                }
                let img = pixels.as_ref().unwrap();
                let _span = profile::span(Timing::PlanAnalyse);
                // Analysis maxima ignore infinities. The half encoder writes +inf as 65504.
                if (a.nonfinite[..3].iter().any(|&n| n != 0)
                    || a.exr_stored.is_some_and(|s| s.nonfinite != [0; 3]))
                    && img.px.iter().any(|px| px[..3].contains(&f32::INFINITY))
                {
                    trial.winner = Winner::AboveOne;
                } else {
                    #[cfg(feature = "test-hooks")]
                    cache.colour_trials.fetch_add(1, Ordering::Relaxed);
                    trial = trial.measure(
                        img,
                        ctx.registry.base_profile(Target::Cs, job.profile.subtype),
                    );
                }
            }
            if previous.is_some_and(|p| p != trial) {
                a.other_trial = previous;
            }
            a.trial = Some(trial);
            Ok(resolve(&FileFacts {
                input: f,
                suffix: split.suffix.as_deref(),
                alias: split.alias.as_deref(),
                set,
                analysis: a,
                info,
            }))
        };
        let reload = |path: &Path, stamp, straight| {
            cache.count_loads(1);
            let (img, _) = crate::load::load_image_as(path, straight).map_err(PlanFailure::Load)?;
            check_reload(path, stamp)?;
            Ok(img)
        };
        let resolve_one = |&(set, f): &(&TextureSet, &InputFile),
                           mut admitted: Admitted<'_>,
                           stage: &Cell<Stage>,
                           source: Option<SourceStamp>,
                           hints: crate::analyse::AnalyseHints,
                           hit: Option<(crate::analyse::Analysis, SourceInfo)>,
                           split: SuffixSplit|
         -> Result<
            (ResolvedJob, crate::analyse::Analysis, SourceInfo),
            PlanFailure,
        > {
            let _input = req.profile.as_ref().map(|r| r.enter_input(&f.path));
            let _span = profile::span(Timing::PlanFile);
            let enter = |st: Stage| {
                stage.set(st);
                #[cfg(feature = "test-hooks")]
                panic_while_planning_for_test(&f.path, st);
            };
            enter(Stage::Load);
            // `source`, `hints`, `hit` and `split` come from the spawner: one stat, one hint lookup, one cache read
            // and one name split per file. A spawner miss reads the cache again (memory, then disk): another worker
            // or session may have stored this file while it waited for admission, and the bytes admitted for it are
            // then released without a load.
            let load = || -> Result<_, LoadError> {
                enter(Stage::Load);
                // shortcut: a type that a rule gives is not known yet, so the statistics and thumbnail of its
                // packed EXR (`hair_normal_flow`, Note PP) come from the un-premultiplied read; the export
                // reads it as stored. Load it again under other hints if such rules turn up.
                let (img, info, meta) = {
                    let _span = profile::span(Timing::PlanLoad);
                    // Only an EXR is divided by its alpha, and only a DDS has more to say than its pixels.
                    if hints.exr_straight && f.kind != InputKind::Dds {
                        let (img, info) = crate::load::load_image_as(&f.path, true)?;
                        (img, info, Default::default())
                    } else {
                        load_image_meta(&f.path)?
                    }
                };
                cache.count_loads(1);
                Ok((img, info, meta))
            };
            let mut pixels = None;
            let (mut a, info) =
                match hit.or_else(|| source.and_then(|s| cache.file(&f.path, s, hints))) {
                    Some(hit) => hit,
                    None => {
                        let (img, info, meta) = load().map_err(PlanFailure::Load)?;
                        enter(Stage::Analyse);
                        let _span = profile::span(Timing::PlanAnalyse);
                        let mut a = analyse_with(&img, &info, hints);
                        a.dds_dxgi = meta.dds_dxgi;
                        a.dds_cube = meta.dds_cube;
                        a.exr_stored = meta.exr_stored.map(Into::into);
                        pixels = Some(img);
                        (a, info)
                    }
                };
            let dims = (a.width, a.height);
            let mut thumb = pixels.as_ref().and_then(|img| cache.make_thumb(img, &info));
            let mut job = resolve_colour(
                &ctx,
                (set, f, &split),
                &mut a,
                &info,
                &|facts| {
                    enter(Stage::Resolve);
                    let _span = profile::span(Timing::PlanResolve);
                    if let Some(mode) = req.manual {
                        super::manual::resolve(mode, &ctx, facts)
                    } else {
                        let gras_diffuse =
                            gras.contains(&crate::shader::gras_key(&f.game_path, &f.output));
                        resolve_file_with(&ctx, facts, gras_diffuse)
                    }
                },
                &mut pixels,
                &mut |straight| {
                    admitted.reserve(|| super::budget::bytes_at(&f.path, dims))?;
                    enter(Stage::Load);
                    if thumb.is_none() {
                        thumb = cache.thumbnail_of(&f.path);
                    }
                    let img = reload(&f.path, source, straight)?;
                    enter(Stage::Analyse);
                    Ok(img)
                },
            )?;
            if let Some(s) = source.filter(|_| pixels.is_some()) {
                cache.put_file(&f.path, s, hints, a.clone(), info, thumb);
            }
            drop(pixels);
            drop(admitted);
            job.provenance.insert("target".into(), target_src.clone());
            job.source = source;
            Ok((job, a, info))
        };
        // A partial plans on the skeleton's request, whose counters are the last full plan's.
        let progress = req.plan_progress.as_ref().filter(|_| scope.is_none());
        let run_one = |item: &(&TextureSet, &InputFile),
                       admitted: Admitted<'_>,
                       source,
                       hints,
                       hit,
                       split| {
            let stage = Cell::new(Stage::Load);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                resolve_one(item, admitted, &stage, source, hints, hit, split)
            }))
            .unwrap_or_else(|panic| {
                Err(PlanFailure::Panic(
                    stage.get(),
                    format!("internal error: {}", panic_message(&*panic)),
                ))
            });
            if let Some(p) = progress {
                if !matches!(result, Err(PlanFailure::Deferred(_))) {
                    p.done.fetch_add(1, Ordering::Relaxed);
                }
            }
            result
        };
        let pool = thread_pool(req.jobs)?;
        let budget = Budget::new(budget_limit(req), pool.current_num_threads());
        // One slot per work item, so results keep the input order. A slot left empty is a file that was cancelled
        // before its Load started.
        let mut slots: Vec<_> = work.iter().map(|_| None).collect();
        if let Some(p) = progress {
            p.total.store(work.len(), Ordering::Relaxed);
        }
        let join = profile::span(Timing::ScopeJoin);
        pool.in_place_scope(|scope| {
            let _span = profile::span(Timing::Dispatch);
            for (item, slot) in work.iter().zip(&mut slots) {
                #[cfg(feature = "test-hooks")]
                cancel_on_load_for_test(&item.1.path, cancel);
                if cancel.is_cancelled() {
                    continue;
                }
                // Cached analysis costs zero until a verdict actually needs pixels.
                let path = &item.1.path;
                let split = split_for(*item);
                let hints = hints_of(&ctx, item.0, item.1, &split);
                // Taken before the read, so a change made while it is loaded is seen as a change too.
                let source = SourceStamp::of(path);
                let hit = source.and_then(|s| cache.file(path, s, hints));
                let est = if hit.is_some() {
                    None
                } else {
                    let _span = profile::span(Timing::PlanAdmitEstimate);
                    // shortcut: a header that cannot be read yet (a file still being written) reserves 0 bytes, and the
                    // worker then decodes the finished file under that reservation. Upgrade if a plan is run over
                    // folders another program is writing into.
                    Some(estimated_bytes(path))
                };
                let admitted = {
                    let _span = profile::span(Timing::PlanAdmitWait);
                    budget.admit(est)
                };
                #[cfg(feature = "test-hooks")]
                crate::worker_boundary::run(cache, path, source, hints, cancel);
                let run_one = &run_one;
                scope.spawn(move |_| {
                    if !cancel.is_cancelled() {
                        *slot = Some(run_one(item, admitted, source, hints, hit, split));
                    }
                });
            }
        });
        drop(join);
        admit_round(
            &pool,
            &budget,
            cancel,
            &work,
            &mut slots,
            None,
            |item, admitted| {
                let split = split_for(*item);
                let hints = hints_of(&ctx, item.0, item.1, &split);
                let source = SourceStamp::of(&item.1.path);
                run_one(item, admitted, source, hints, None, split)
            },
        );
        #[cfg(feature = "test-hooks")]
        crate::worker_boundary::record_budget(*super::error::lock(&budget.used));

        // Pass-1 jobs, with the work index, analysis and source info each one needs to be re-resolved (6c).
        let mut extra_jobs = vec![];
        let mut pass1_jobs: Vec<ResolvedJob> = vec![];
        let mut pass1 = vec![];
        // Note PX53. A plan that is only looked at asks the disk nothing for it.
        let dds = files.iter().filter(|f| f.kind == InputKind::Dds);
        let dds = dds.filter(|_| !req.plan_only);
        let mut sources = Sources::new(dds.map(|f| (f.path.as_path(), reencodes(&ctx, f))));
        sources.manual = req.manual.is_some();
        let mut failed = vec![];
        failed.extend(self_overwrite);
        let mut cancelled = vec![];
        let mut cancelled_to = vec![];
        for (wi, (item, slot)) in work.iter().zip(slots).enumerate() {
            let Some(r) = slot else {
                cancelled.push(item.1.path.clone());
                continue;
            };
            let path = item.1.path.clone();
            let output = item.1.output.clone();
            match r {
                Ok((mut job, a, info)) => {
                    if let Some(n) = file_scopes.extra_index(&path) {
                        job.offer.extra = Some(n);
                        if job.profile.subtype.is_cubemap() {
                            let layout = crate::policy::cube_layout_of(
                                &job.profile,
                                None,
                                a.dds_cube,
                                (a.width, a.height),
                            );
                            crate::cube::plan::plan_single(&mut job, layout, a.width, a.height);
                        }
                        extra_jobs.push(job);
                        continue;
                    }
                    pass1_jobs.push(job);
                    pass1.push((wi, a, info));
                }
                Err(PlanFailure::Load(e)) => {
                    rep.emit_job(
                        Some(&key(&output)),
                        None,
                        Some(&path),
                        EventKind::Warning(Warning::new(load_code(&e), e.to_string())),
                    );
                    failed.push(FailedFile {
                        path,
                        output,
                        stage: Stage::Load,
                        error: e.to_string(),
                        set: None,
                    });
                }
                Err(PlanFailure::Panic(stage, error)) => failed.push(FailedFile {
                    path,
                    output,
                    stage,
                    error,
                    set: None,
                }),
                Err(PlanFailure::Pack(_) | PlanFailure::Deferred(_)) => {
                    unreachable!("admitted pass 1 never assembles or defers")
                }
            }
        }
        if req.manual.is_some() {
            let mut plan = Plan::of_jobs(
                req.clone(),
                PresetRegistry::clone(registry),
                preset_id.clone(),
                target,
                pass1_jobs,
            );
            plan.rules.clone_from(&p.rules);
            plan.skipped = skipped;
            plan.kept_dds = kept_paths;
            plan.failed = failed;
            plan.cancelled = cancelled;
            plan.sources = Arc::new(sources);
            plan.peak_admitted_bytes = budget.peak.load(Ordering::Relaxed);
            let scopes = crate::overrides::FileScopes {
                globs: crate::overrides::GlobHits::of(&req.overrides),
                ..crate::overrides::FileScopes::NONE
            };
            // Use the real inputs, including skipped DDS files, never a neutral name from resolution.
            if scopes.globs.is_some() && !cancel.is_cancelled() {
                for f in files.iter() {
                    scopes.note_globs(f);
                }
                plan.notices = scopes.glob_warnings();
            }
            if !p.outputs.is_empty() {
                plan.notices
                    .extend(crate::discover::skipped_sources(p, &mut vec![], cancel));
            }
            super::manual::finish(&mut plan, rep);
            if p.rules.is_some() {
                replacement_notices(plan.jobs.iter(), rep);
            }
            return Ok((plan, BTreeSet::new(), BTreeSet::new()));
        }
        // 6a. Explicit shader choices: the GUI map, then `--set set:<id>.shader` (the command line wins).
        for id in p.stale_shaders.iter().filter(|_| scope.is_none()) {
            rep.emit(
                None,
                None,
                EventKind::Warning(
                    Warning::new(
                        Code::SetEditStale,
                        format!("shader choice skipped: no set '{id}'"),
                    )
                    .with_data(serde_json::json!({ "set": id })),
                ),
            );
        }
        // 6b. One pick per set, from the pass-1 sub-types; later resolves see it through `ctx.shaders`.
        let index = crate::shader::JobIndex::new(&pass1_jobs);
        let txst: BTreeSet<String> = req
            .cs_txst_sets
            .iter()
            .map(|t| crate::sets::fold_id(t))
            .collect();
        let mut picks: BTreeMap<String, ShaderPick> = sets
            .iter()
            .map(|s| {
                if let Some(g) = file_scopes.group(&s.key) {
                    return (s.key.clone(), g.pick.clone());
                }
                let pick = crate::shader::pick_for_set(
                    &ctx,
                    s,
                    files,
                    &index,
                    explicit.get(&s.key).and_then(|s| s.builtin()),
                    &req.mesh_shaders,
                    &req.gras_all_diffuses,
                    &p.own_names,
                    txst.contains(&crate::sets::fold_id(&crate::sets::set_id(
                        &req.output_root,
                        &s.key,
                    ))),
                );
                (s.key.clone(), pick)
            })
            .collect();
        // Note GI27: a set whose `_noise` or `_detail` the Vanilla derive keeps is typed as its PBR phase typed it,
        // so the 6c pass below re-types them (a detail map into a detail normal, a medium `_noise`).
        let kept_maps: BTreeSet<&Path> = (req.derive.iter())
            .flat_map(|d| d.sets.iter().filter(|s| d.keeps_landscape(s)))
            .flat_map(|s| s.kept_maps.iter().map(PathBuf::as_path))
            .collect();
        for s in &sets {
            if file_scopes.group(&s.key).is_none()
                && s.members
                    .iter()
                    .any(|&i| kept_maps.contains(files[i].path.as_path()))
            {
                picks.insert(
                    s.key.clone(),
                    ShaderPick {
                        shader: crate::shader::Shader::PbrLandscape.into(),
                        provenance: crate::shader::ShaderOrigin::Derived,
                        wanted: None,
                    },
                );
            }
        }
        // The pass-1 context (no picks) is kept, so the derive step can rebuild it after adding its picks.
        let base_ctx = ctx;
        let ctx = ResolveCtx {
            shaders: &picks,
            ..base_ctx
        };
        // Note GW1: a Landscape picked now (from a mesh) makes its set a detail host too, so two detail maps in it
        // are IN-DUPLICATE like any other host's. `prepare` could not see the pick; its groups are not repeated. A file
        // that failed or was cancelled in pass 1 has its end already.
        let ended: BTreeSet<&Path> = (failed.iter().map(|f| f.path.as_path()))
            .chain(cancelled.iter().map(PathBuf::as_path))
            .collect();
        let late_details = crate::group::duplicate_details(
            &sets,
            files,
            registry.alias_table(),
            |s| {
                picks.get(&s.key).is_some_and(|p| {
                    matches!(
                        p.shader.builtin(),
                        Some(Shader::Landscape | Shader::PbrLandscape)
                    )
                })
            },
            |f| f.kind != InputKind::Dds || reencodes(&ctx, f),
        );
        let late: Vec<usize> = (late_details.iter().flatten().copied())
            .filter(|&i| !dup_idx.contains(&i) && !ended.contains(files[i].path.as_path()))
            .collect();
        let lost_details = (p.details.iter().chain(&late_details))
            .filter(|_| req.keep_lost)
            .map(|maps| maps.iter().map(|&i| files[i].path.clone()).collect())
            .collect();
        skipped.extend(late.iter().map(|&i| SkippedFile {
            path: files[i].path.clone(),
            output: files[i].output.clone(),
            set: set_of.get(&i).map(|k| k.to_string()),
            code: Some(Code::InDuplicate),
            reason: "two inputs map to one output; exclude one".into(),
        }));
        let late_paths: BTreeSet<&Path> = late.iter().map(|&i| files[i].path.as_path()).collect();
        // Note CO103: images whose B is empty, for a generated AO beside a pre-packed `_rmaos` (pack planning).
        let flat_b: BTreeSet<PathBuf> = pass1
            .iter()
            .filter(|(_, a, _)| !pack::b_has_content(&a.channels[2]))
            .map(|(wi, _, _)| work[*wi].1.path.clone())
            .collect();
        // Read by `plan_cubes` (DECISIONS DS8): each input's loaded size and cube-DDS flag.
        let cube_facts: crate::cube::plan::InputFacts = pass1
            .iter()
            .map(|(wi, a, _)| (work[*wi].1.path.clone(), (a.width, a.height, a.dds_cube)))
            .collect();
        // Read by `plan_fills` (Note DY, Ruling 6): each input's alpha verdict on the original source, and its size.
        let alpha_facts: BTreeMap<PathBuf, crate::helper::plan::AlphaFacts> = pass1
            .iter()
            .map(|(wi, a, _)| {
                let empty = matches!(a.alpha, AlphaContent::None | AlphaContent::Constant255)
                    || a.channels[3].min == a.channels[3].max;
                let facts = crate::helper::plan::AlphaFacts {
                    empty,
                    size: (a.width, a.height),
                };
                (work[*wi].1.path.clone(), facts)
            })
            .collect();
        // Note HC1: images whose alpha is flat, for a specular beside a pre-packed `_rmaos` (pack planning).
        let flat_a: BTreeSet<PathBuf> = alpha_facts
            .iter()
            .filter(|(_, f)| f.empty)
            .map(|(p, _)| p.clone())
            .collect();
        // The load fact a filled target's re-analysis cannot see (it loads pixels only): the DDS format.
        let load_meta: BTreeMap<PathBuf, Option<u32>> = pass1
            .iter()
            .map(|(wi, a, _)| (work[*wi].1.path.clone(), a.dds_dxgi))
            .collect();
        // Fuzz-1a: a set that reads its fuzz map as the PBR fuzz texture writes an `_f`, so its other members are
        // resolved below (and in the fill step, and checked in `map_members`) against a copy whose suffixes hold `f`
        // (`member_set`); `set_resolved` reads a copy with `f`, so it says `pbr`. The set itself never gains it.
        let f_sets: BTreeSet<String> = sets
            .iter()
            .filter(|s| pbr_read_fuzz(&ctx, s, files))
            .map(|s| s.key.clone())
            .collect();
        // 6c. Re-resolve the members of a set whose shader changes member defaults, of a chosen-skin set (DV1) and of a
        // set read with `f` (Fuzz-1a), and every cs fuzz map (its reading follows the pick).
        // Notes IP2, NP3, IR: a borrower reads the lender's finished `_n` under its own shader. A borrower whose
        // shader does not rebuild Z reads its lent file, or, when the request names none, any member of its lender
        // set; the lender itself resolves under its own pick.
        let mut lent_inputs: BTreeSet<&Path> = BTreeSet::new();
        let mut lent_sets: BTreeSet<String> = BTreeSet::new();
        // Note SG: a borrower with no pick turns the default back to BC7 and blocks nothing.
        let mut unpicked_inputs: BTreeSet<&Path> = BTreeSet::new();
        let mut unpicked_sets: BTreeSet<String> = BTreeSet::new();
        for (b, o) in &req.borrowed_normal {
            let pick = picks.get(&crate::sets::set_key(&req.output_root, b));
            if pick
                .is_some_and(|p| p.shader.builtin().is_none() || p.shader.rebuilds_bc5_normal_z())
            {
                continue;
            }
            let (inputs, owners) = match pick {
                Some(_) => (&mut lent_inputs, &mut lent_sets),
                None => (&mut unpicked_inputs, &mut unpicked_sets),
            };
            match req.borrowed_normal_input.get(b) {
                Some(input) => {
                    inputs.insert(input.as_path());
                }
                None => {
                    owners.insert(crate::sets::set_key(&req.output_root, o));
                }
            }
        }
        let mut jobs = vec![];
        for (mut old, (wi, mut a, info)) in pass1_jobs.into_iter().zip(pass1) {
            // PBR grass design §4.4: the albedo's corner texel against CS's grass shadow-pass detector, judged on the
            // job's final sub-type (a re-resolve can turn a GRAS complex_grass guess into an albedo).
            let corner = a.corner_err;
            let grass_note = |j: &ResolvedJob| {
                picks.get(&j.set_key).and_then(|p| {
                    crate::shader::pbr_grass_albedo_note(p, j.profile.subtype, corner)
                })
            };
            let (set, f) = work[wi];
            if late_paths.contains(f.path.as_path()) {
                continue;
            }
            if let Some(group) = file_scopes.group(&set.key) {
                // The cube planner needs the pick before the final pass attaches it to every job.
                if old.profile.subtype.is_cubemap() {
                    old.shader = Some(group.pick.clone());
                }
                jobs.push(old);
                continue;
            }
            // Built on first use, as the next two: only some shaders ask, and this runs for every file.
            let own_split = std::cell::LazyCell::new(|| split_for((set, f)));
            // An explicit set shader also re-resolves a GRAS diffuse: it suppresses the auto-detect (`suggest_grass`).
            let is_gras = || gras.contains(&crate::shader::gras_key(&f.game_path, &f.output));
            // Notes GI (R5), GW1, NR3a: a PBR Landscape detail map, `_noise` or `_n` is typed again. It keys on the top
            // suggestion because `resolve_file_with` does.
            let landscape_retype = || {
                (own_split.suffix.as_deref()).is_some_and(crate::group::is_detail_suffix)
                    || old.suggestions.first().is_some_and(|s| {
                        let landscape = crate::shader::Shader::PbrLandscape;
                        s.subtype.is_projected_noise()
                            || crate::shader::member_subtype(landscape, s.subtype).is_some()
                    })
            };
            // Fuzz-2, Fuzz-3: a fuzz map is read again with the pick (`fuzz_reading`). A typed or hand-set one needs no
            // test of its own here: `resolve_file_with` asks `fuzz_reading` for neither.
            let fuzz_map = ctx.target == Target::Cs && crate::group::is_fuzz_map_image(f);
            // Fuzz-1a: the other members of a set read with `f` are resolved against the copy.
            let read = member_set(set, f, &f_sets);
            let with_f = matches!(read, std::borrow::Cow::Owned(_));
            // Notes IP1, IP2, IR, NZ, SG: pass 1 had no pick, and a `pbr_normal`'s format depends on who reads it: BC5 is
            // the default where the set's shader rebuilds Z, and a chosen BC5 or RG8 blocks where it does not. A borrower
            // that does not keeps the default BC7 and only adds the block (`block_bc5_read_beyond_owner`).
            let read_elsewhere =
                lent_sets.contains(&old.set_key) || lent_inputs.contains(old.input.as_path());
            let left = req.blue_read_normals.get(&old.input);
            let blue_read = left.is_some();
            let read_as_stored = read_elsewhere
                || blue_read
                || unpicked_sets.contains(&old.set_key)
                || unpicked_inputs.contains(old.input.as_path());
            let bc5_depends_on_picks = old.profile.subtype.is_pbr_normal()
                && picks.get(&old.set_key).is_some_and(|p| {
                    let rebuilds = p.shader.rebuilds_bc5_normal_z();
                    if stores_two_channels(old.profile.format) {
                        !rebuilds
                    } else {
                        rebuilds
                            && !read_as_stored
                            // Pass one may already have replaced the preset's BC7.
                            && (old.profile.format == Format::Bc7
                                || ctx.rules.is_some_and(|r| !r.allows(Format::Bc7)))
                            && old.profile.mips.normal_base != crate::config::NormalBase::Keep
                            && !crate::policy::field_explicit(&ctx, &old.provenance, "format")
                    }
                });
            // Note DV1: a chosen Advanced Skin makes the set skin (`chosen_recipe`), so its members are typed again
            // (not while its diffuse is pinned, Note DW1).
            if !picks.get(&old.set_key).is_some_and(|p| {
                p.shader.has_member_defaults()
                    || (p.provenance == crate::shader::ShaderOrigin::Set && is_gras())
                    || (p.shader == crate::shader::Shader::PbrLandscape && landscape_retype())
            }) && !pack::plan::chosen_skin(&ctx, set)
                && !fuzz_map
                && !with_f
                && !bc5_depends_on_picks
            {
                if read_elsewhere || blue_read || crate::policy::may_retype(&ctx, &old) {
                    let facts = FileFacts {
                        input: f,
                        suffix: own_split.suffix.as_deref(),
                        alias: own_split.alias.as_deref(),
                        set,
                        analysis: &a,
                        info: &info,
                    };
                    if read_elsewhere {
                        crate::policy::block_bc5_read_beyond_owner(&ctx, &facts, &mut old);
                    } else if blue_read {
                        let reader = left.and_then(Option::as_deref);
                        crate::policy::block_bc5_read_as_stored(&ctx, &facts, reader, &mut old);
                    }
                    crate::policy::judge_retype(&ctx, &facts, &mut old);
                }
                old.keeps_blue = read_as_stored;
                old.warnings.extend(grass_note(&old));
                jobs.push(old);
                continue;
            }
            if cancel.is_cancelled() {
                cancelled.push(old.input);
                continue;
            }
            let set: &TextureSet = &read;
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // The set's suffixes decide some splits, and the copy has one more.
                let split_with_f = with_f.then(|| split_for((set, f)));
                let split = split_with_f.as_ref().unwrap_or_else(|| &*own_split);
                let mut pixels = None;
                let mut admitted = None;
                let dims = (a.width, a.height);
                let mut job = resolve_colour(
                    &ctx,
                    (set, f, split),
                    &mut a,
                    &info,
                    &|facts| {
                        crate::policy::resolve_file_read_by(
                            &ctx,
                            facts,
                            gras.contains(&crate::shader::gras_key(&f.game_path, &f.output)),
                            read_as_stored,
                        )
                    },
                    &mut pixels,
                    &mut |straight| {
                        let n = super::budget::bytes_at(&f.path, dims);
                        admitted = Some(budget.admit(Some(n)));
                        reload(&f.path, old.source, straight)
                    },
                )?;
                if let Some(stamp) = old.source.filter(|_| pixels.is_some()) {
                    let hints = hints_of(&base_ctx, work[wi].0, f, &own_split);
                    cache.put_file(
                        &f.path,
                        stamp,
                        hints,
                        a.clone(),
                        info,
                        cache.thumbnail_of(&f.path),
                    );
                }
                drop(pixels);
                drop(admitted);
                let facts = FileFacts {
                    input: f,
                    suffix: split.suffix.as_deref(),
                    alias: split.alias.as_deref(),
                    set,
                    analysis: &a,
                    info: &info,
                };
                job.keeps_blue = read_as_stored;
                if read_elsewhere {
                    crate::policy::block_bc5_read_beyond_owner(&ctx, &facts, &mut job);
                } else if blue_read {
                    let reader = left.and_then(Option::as_deref);
                    crate::policy::block_bc5_read_as_stored(&ctx, &facts, reader, &mut job);
                }
                crate::policy::judge_retype(&ctx, &facts, &mut job);
                Ok(job)
            }));
            match r {
                Ok(Err(PlanFailure::Load(e))) => {
                    rep.emit_job(
                        Some(&key(&f.output)),
                        None,
                        Some(&f.path),
                        EventKind::Warning(Warning::new(load_code(&e), e.to_string())),
                    );
                    failed.push(FailedFile {
                        path: f.path.clone(),
                        output: f.output.clone(),
                        stage: Stage::Load,
                        error: e.to_string(),
                        set: None,
                    });
                }
                Ok(Err(_)) => unreachable!("a single source only loads"),
                Ok(Ok(mut job)) => {
                    job.source = old.source;
                    job.warnings.extend(grass_note(&job));
                    job.provenance.insert("target".into(), target_src.clone());
                    jobs.push(job);
                }
                Err(p) => failed.push(FailedFile {
                    path: f.path.clone(),
                    output: f.output.clone(),
                    stage: Stage::Resolve,
                    error: format!("internal error: {}", panic_message(&*p)),
                    set: None,
                }),
            }
        }
        // Spec §6.4 (M2.5): channel packing. Pass 1 decides the recipes; pass 2 assembles, analyses and resolves
        // each under the same memory admission and panic isolation as the files above.
        let failed_paths: Vec<PathBuf> = failed.iter().map(|f| f.path.clone()).collect();
        // Note CN26 (O6): the raw heights whose landscape `_p` a Vanilla derive keeps, each with its set's key (a height can
        // be lent to a set that is left out).
        let mut derive_heights: BTreeMap<String, BTreeSet<PathBuf>> = BTreeMap::new();
        let vanilla = (req.derive.iter()).filter(|d| d.mode == crate::derive::DeriveMode::Vanilla);
        for s in (vanilla.flat_map(|d| &d.sets))
            .filter(|s| s.shader == crate::shader::Shader::PbrLandscape)
        {
            if let Some(pack::ChannelSource::Source {
                path,
                role: crate::config::RawMap::Height,
                ..
            }) = &s.height
            {
                let key = crate::sets::set_key(&req.output_root, &s.id);
                derive_heights.entry(key).or_default().insert(path.clone());
            }
        }
        // DECISIONS DS8: six face files become one cube job, and one-file cubes get their layout.
        let mut lost_cubes = BTreeMap::new();
        let lost = req.keep_lost.then_some(&mut lost_cubes);
        crate::cube::plan::plan_cubes(&cube_facts, &mut jobs, &mut skipped, lost);
        // Note DY: helper alpha fills, decided before packing so a helper an alpha fill uses is not reported unused.
        let mut fills =
            crate::helper::plan::plan_fills(&ctx, &sets, files, &mut jobs, &alpha_facts);
        // Note HF9: a no-set file writes nothing, so it neither claims nor loses a path.
        let no_set = p.no_set.as_ref();
        // Note HH4: by set, so another set's recipe whose first source is a shared no-set helper still writes.
        let all_no_set = |sets: &[TextureSet]| -> BTreeSet<String> {
            (sets.iter())
                .filter(|s| {
                    !s.members.is_empty()
                        && s.members.iter().all(|&i| no_set.contains(&files[i].path))
                })
                .map(|s| s.key.clone())
                .collect()
        };
        let mut packed = pack::plan::plan_packing(
            &ctx,
            &sets,
            files,
            &mut jobs,
            &failed_paths,
            &cancelled,
            &mut skipped,
            &p.packed_outputs,
            &derive_heights,
            &flat_b,
            &flat_a,
            &fills,
            &req.output_root,
            &all_no_set(&sets),
        );
        for (at, why) in std::mem::take(&mut packed.skipped_targets) {
            fills.skipped_targets.entry(at).or_default().extend(why);
        }
        // As step 3b drops its losers, so later steps never read a replaced generated AO.
        for s in &mut sets {
            s.members
                .retain(|&i| !packed.gen_replaced.contains(&files[i].path));
            s.shares
                .retain(|&i| !packed.gen_replaced.contains(&files[i].path));
        }
        // Pass 1 may add a recipe job it fails at once (sources of different sizes); like every job it records the
        // target's origin (`BatchRequest::target`, ruling W1).
        for j in &mut jobs {
            j.provenance
                .entry("target".into())
                .or_insert_with(|| target_src.clone());
        }
        // Fills live only in the pack map. Check once before pass 2 can populate it.
        let cold_fills = !fills.candidates.is_empty() && cache.packs_empty();
        // Pass 2 and the derive step share `admit_all`; the pass-1 block above keeps its own loop (it returns an
        // analysis and source info with each job, and counts progress).
        let pack_results = admit_all(
            &pool,
            &budget,
            cancel,
            &packed.candidates,
            |c| {
                // One decoded source beside the output (the first, counted at the common size when it is enlarged).
                Some(
                    grown_bytes(c.job.sources.iter().map(|s| s.path.as_path()))
                        .first()
                        .copied()
                        .unwrap_or(0),
                )
            },
            |c| &c.virtual_input.output,
            |c, admitted, stage| {
                let _input =
                    profile_first_source(req.profile.as_ref(), &c.job.sources, |s| &s.path);
                let _span = profile::span(Timing::PlanPack);
                // The key includes every source's stamp, so an edited source misses the cache. A recipe
                // without a key (a source with no stamp) is assembled every time and never stored.
                let key = pack_cache_key(&c.job);
                let hints = crate::checks::hints_for_subtype(c.kind.subtype(), cache.checks);
                let entry = match key.as_deref().and_then(|k| cache.pack(k, hints)) {
                    Some(e) => {
                        drop(admitted);
                        e
                    }
                    None => {
                        // `check_sizes_found` (in `assemble`) enforces MAX_DIM per source before the canvas
                        // is allocated; its `TooLarge` maps to DIM-TOO-LARGE like `load_image`'s.
                        let asm = pack::assemble::assemble(&c.job, c.job.gray)
                            .map_err(PlanFailure::of_pack)?;
                        cache.count_loads(c.job.sources.len() as u64);
                        stage.set(Stage::Analyse);
                        let e = PackEntry {
                            analysis: analyse_with(&asm.image, &asm.info, hints),
                            info: asm.info,
                            non_gray: asm.non_gray,
                            ignored_alpha: asm.ignored_alpha,
                            thumb: cache.make_thumb(&asm.image, &asm.info),
                            hints,
                        };
                        drop(asm.image);
                        drop(admitted);
                        if let Some(key) = key {
                            cache.put_pack(key, e.clone());
                        }
                        e
                    }
                };
                stage.set(Stage::Resolve);
                let set = set_by_key(&sets, &c.set_key).expect("a candidate's set is planned");
                Ok(pack::plan::finish_recipe(
                    &ctx,
                    c,
                    set,
                    &entry.analysis,
                    &entry.info,
                    &entry.non_gray,
                    &entry.ignored_alpha,
                ))
            },
        );
        // A pass-2 or derive failure as (stage, error).
        let failure = |output: &Path, f: PlanFailure| match f {
            PlanFailure::Load(e) => {
                // The same §10 warning as a pass-1 load failure, so a JSON consumer sees the code; it names the
                // source that failed, the `file_failed` the caller records names the recipe's input.
                let (LoadError::TooLarge { path: bad, .. } | LoadError::Decode { path: bad, .. }) =
                    &e;
                rep.emit_job(
                    Some(&key(output)),
                    None,
                    Some(bad),
                    EventKind::Warning(Warning::new(load_code(&e), e.to_string())),
                );
                (Stage::Load, e.to_string())
            }
            PlanFailure::Deferred(_) => unreachable!("deferred reads have been admitted"),
            PlanFailure::Pack(e) => (Stage::Load, e),
            PlanFailure::Panic(stage, e) => (stage, e),
        };
        for (c, r) in packed.candidates.iter().zip(pack_results) {
            let path = c.job.sources[0].path.clone();
            let output = c.virtual_input.output.clone();
            let Some(r) = r else {
                // Cancelled before its sources were loaded: the recipe has no job (Note M11, ruling W7).
                pack::plan::fail_report(
                    &mut packed.reports,
                    &c.set_key,
                    &output,
                    "cancelled".into(),
                );
                packed.lost.push(c.lost_keys(ctx.files));
                packed.failed_recipes.push(FailedRecipe {
                    set_key: c.set_key.clone(),
                    kind: c.kind,
                    sources: c.job.sources.iter().map(|s| s.path.clone()).collect(),
                    unnamed: Some((output.clone(), CANCELLED.into())),
                });
                cancelled_to.push((path.clone(), output));
                cancelled.push(path);
                continue;
            };
            match r {
                Ok(mut job) => {
                    // As `resolve_one` does for every other job; `finish_recipe` cannot (it has no `target_src`).
                    job.provenance.insert("target".into(), target_src.clone());
                    jobs.push(job);
                }
                Err(f) => {
                    let (stage, error) = failure(&output, f);
                    pack::plan::fail_report(
                        &mut packed.reports,
                        &c.set_key,
                        &output,
                        error.clone(),
                    );
                    packed.lost.push(c.lost_keys(ctx.files));
                    packed.failed_recipes.push(FailedRecipe {
                        set_key: c.set_key.clone(),
                        kind: c.kind,
                        sources: c.job.sources.iter().map(|s| s.path.clone()).collect(),
                        unnamed: None,
                    });
                    failed.push(FailedFile {
                        path,
                        output,
                        stage,
                        error,
                        set: Some(c.set_key.clone()),
                    });
                }
            }
        }
        if has_extras {
            extra_jobs.extend(jobs.extract_if(.., |j| {
                j.offer.extra = file_scopes.extra_index(&j.input);
                j.offer.extra.is_some()
            }));
        }
        // Note DY: each filled target is loaded, filled and analysed again, then re-resolved as 6c does, so alpha
        // policy, format, coverage and cutout all see the filled image. It runs before the derive step, so a target
        // a derive replaces loses its fill with it (Ruling 15). The filled analysis is cached in memory by both files'
        // stamps and the fill (Note FM31), so a re-plan of unchanged files loads nothing here.
        let mut plain = HashMap::new();
        if !fills.candidates.is_empty() {
            for (i, j) in jobs.iter().enumerate() {
                visit!(FillLookups, 1);
                if j.pack.is_none() && j.derive.is_none() && j.cube.is_none() {
                    plain.entry(j.input.as_path()).or_insert(i);
                }
            }
        }
        let fill_items: Vec<_> = fills
            .candidates
            .iter()
            .filter_map(|c| {
                visit!(FillLookups, 1);
                let &ji = plain.get(c.target.as_path())?;
                let set = set_by_key(&sets, &c.set_key)?;
                // A fill targets a member, never a share. Discovery keeps one file per path (Note BQ1).
                let f = set.members.iter().map(|&i| &files[i]).find(|f| {
                    visit!(FillLookups, 1);
                    f.path == c.target
                })?;
                Some((c, ji, set, f))
            })
            .collect();
        // Review 4 I1: every consumed helper with the output it fills (a size-mismatch error job carries its `fill`),
        // so one whose target job is later gone (failed, cancelled, derived away) still ends with that output.
        let fill_owner: Vec<(PathBuf, PathBuf, String)> = fill_items
            .iter()
            .map(|&(c, ji, ..)| (&c.fill, &jobs[ji]))
            .chain(
                jobs.iter()
                    .filter_map(|j| j.fill.as_ref().map(|fl| (fl, j))),
            )
            .map(|(fl, j)| (fl.source.path.clone(), j.output.clone(), j.set_key.clone()))
            .collect();
        // Test hook: `SDC_TEST_CANCEL_ON=<target output name>` cancels the batch as the fill step starts (pass 1 is
        // named by inputs, so only this step matches an output name).
        #[cfg(feature = "test-hooks")]
        for &(_, ji, ..) in &fill_items {
            cancel_on_load_for_test(&jobs[ji].output, cancel);
        }
        let fill_bytes = |c: &crate::helper::plan::FillCandidate| {
            estimated_bytes(&c.target) + estimated_bytes(&c.fill.source.path)
        };
        let fill_results = admit_all(
            &pool,
            &budget,
            cancel,
            &fill_items,
            |(c, ..)| cold_fills.then(|| fill_bytes(c)),
            |(_, ji, ..)| jobs[*ji].output.as_path(),
            |&(c, ji, set, f), mut admitted, stage| {
                let _input = req.profile.as_ref().map(|r| r.enter_input(&c.target));
                let _span = profile::span(Timing::PlanFill);
                let old = &jobs[ji];
                // Fuzz-1a: against the set 6c resolved this member with.
                let read = member_set(set, f, &f_sets);
                let set: &TextureSet = &read;
                let split = split_for((set, f));
                let gras_diffuse = gras.contains(&crate::shader::gras_key(&f.game_path, &f.output));
                // Review 4 I2, Note NS17: the resolved profile may change `alpha.exr_straight` or what the fill's enlarge
                // resolves its edges from (`mips.edge`, sub-type, mesh evidence), so the image is loaded again under the
                // final profile: the analysed image is the one the run writes.
                // shortcut: one retry is not chased further (the edge changes the filled alpha, so a rule on it can
                // flip back and forth, as a wrap edge can lift a stray low column to constant 255); loop until stable
                // if a real set needs it. At the limit the fill is analysed once more under the final job's profile
                // and paired with that job: the kept analysis always comes from the edges the job exports with.
                let hints = hints_of(&ctx, set, f, &split);
                let hair_flow = c.fill.two_channel();
                let role = c.fill.source.role;
                let mut filled = |prof: &crate::config::Profile| -> Result<_, PlanFailure> {
                    let key = fill_cache_key(&c.target, old.source, &c.fill, prof);
                    let mut load = || {
                        admitted.reserve(|| fill_bytes(c))?;
                        stage.set(Stage::Load);
                        let straight = prof.alpha.exr_straight || hair_flow;
                        let (mut img, mut info) = crate::load::load_image_as(&c.target, straight)
                            .map_err(PlanFailure::Load)?;
                        let replaced =
                            crate::helper::apply_fill(&mut img, &mut info, &c.fill, prof)
                                .map_err(PlanFailure::Pack)?;
                        cache.count_loads(2);
                        check_reload(&c.target, old.source)?;
                        check_reload(&c.fill.source.path, c.fill.source.stamp)?;
                        stage.set(Stage::Analyse);
                        Ok::<_, PlanFailure>((img, info, replaced))
                    };
                    let mut pixels = None;
                    let (mut a, info) = match key.as_deref().and_then(|k| cache.fill(k, hints)) {
                        Some(hit) => hit,
                        None => {
                            let (img, info, replaced) = load()?;
                            let mut a = analyse_with(&img, &info, hints);
                            a.nonfinite[0] += replaced;
                            if let Some(&dxgi) = load_meta.get(&c.target) {
                                a.dds_dxgi = dxgi.filter(|&d| d != 0);
                            }
                            pixels = Some(img);
                            (a, info)
                        }
                    };
                    let job = resolve_colour(
                        &ctx,
                        (set, f, &split),
                        &mut a,
                        &info,
                        &|facts| {
                            stage.set(Stage::Resolve);
                            crate::policy::resolve_filled(&ctx, facts, gras_diffuse, role, old)
                        },
                        &mut pixels,
                        &mut |_| Ok(load()?.0),
                    )?;
                    if let (Some(k), Some(img)) = (key, pixels) {
                        cache.put_fill(k, hints, a.clone(), info, cache.make_thumb(&img, &info));
                    }
                    Ok((job, a))
                };
                let mut later: Option<crate::config::Profile> = None;
                let mut tries = 0;
                let (mut job, a) = loop {
                    let prof = later.as_ref().unwrap_or(&old.profile);
                    let (job, a) = filled(prof)?;
                    let same = crate::session::fill_shape(&job.profile, role)
                        == crate::session::fill_shape(prof, role);
                    if same {
                        break (job, a);
                    }
                    if tries == 1 {
                        let (_, a) = filled(&job.profile)?;
                        break (job, a);
                    }
                    later = Some(job.profile);
                    tries += 1;
                };
                // The retry limit pairs the job with a later analysis than the one it was resolved on.
                job.opaque_alpha = crate::policy::alpha_surely_opaque(&job.profile, &a);
                // Mirrors opaque_alpha so the fact follows the job that is exported; unobservable while both analyses of one fill agree on the profile and on source alpha.
                job.data_alpha = crate::policy::alpha_is_data(&job.profile, &a);
                drop(admitted);
                let refused = match job.profile.subtype {
                    // Note PB1: cubes are planned before the fills, so this job would be written as a flat 2D texture.
                    st if st.is_cubemap() => Some("a cubemap, and a helper cannot fill a cubemap"),
                    // Note PP: a one-channel fill leaves the normal's Z in B, which would be read as flow X.
                    st if st.is_packed_hair() && !hair_flow => {
                        Some("hair_normal_flow, and a one-channel helper cannot fill a flow")
                    }
                    _ => None,
                };
                if let Some(why) = refused {
                    let helper = c.fill.source.path.file_name().unwrap_or_default();
                    return Err(PlanFailure::Pack(format!(
                        "with its helper {} applied it becomes {why}: set its sub-type, or remove the helper",
                        helper.to_string_lossy()
                    )));
                }
                job.source = old.source;
                // Judged above, on the file and its readers; the fill changes neither.
                job.read_by_non_pbr = old.read_by_non_pbr;
                job.keeps_blue = old.keeps_blue;
                job.offer = crate::policy::OfferFacts {
                    alpha: job.offer.alpha,
                    ..old.offer
                };
                job.warnings
                    .extend(c.size_warning(job.profile.subtype).cloned());
                job.warnings.extend(picks.get(&job.set_key).and_then(|p| {
                    crate::shader::pbr_grass_albedo_note(p, job.profile.subtype, a.corner_err)
                }));
                job.provenance.insert("target".into(), target_src.clone());
                let replaced = hair_flow && alpha_facts.get(&c.target).is_some_and(|a| !a.empty);
                if replaced {
                    job.warnings
                        .push(crate::helper::plan::alpha_replaced_warning(
                            &c.target,
                            &c.fill.source.path,
                        ));
                }
                let alone = [("fill.a", c.fill.read.map(|r| r.channel()))];
                let reads = if hair_flow {
                    &[("fill.b", Some(0)), ("fill.a", Some(1))][..]
                } else {
                    &alone[..]
                };
                for &(key, channel) in reads {
                    let read = pack::ChannelSource::Source {
                        path: c.fill.source.path.clone(),
                        role: c.fill.source.role,
                        invert: c.fill.invert,
                        channel,
                    };
                    if let Some(p) = read.provenance(GraySource::R) {
                        job.provenance.insert(key.into(), p);
                    }
                }
                job.fill = Some(c.fill.clone());
                Ok(job)
            },
        );
        // A target that failed or was cancelled here has no job, as a pass-2 recipe.
        let mut gone = BTreeSet::new();
        for (&(c, ji, ..), r) in fill_items.iter().zip(fill_results) {
            match r {
                Some(Ok(job)) => jobs[ji] = job,
                Some(Err(e)) => {
                    let output = jobs[ji].output.clone();
                    let (stage, error) = failure(&output, e);
                    failed.push(FailedFile {
                        path: c.target.clone(),
                        output,
                        stage,
                        error,
                        set: None,
                    });
                    gone.insert(ji);
                }
                None => {
                    cancelled.push(c.target.clone());
                    cancelled_to.push((c.target.clone(), jobs[ji].output.clone()));
                    gone.insert(ji);
                }
            }
        }
        let mut i = 0;
        jobs.retain(|_| {
            i += 1;
            !gone.contains(&(i - 1))
        });
        // Track A (DECISIONS Note CN): the derive step replaces each PBR set's jobs with derived jobs, after packing
        // (a packed member's job goes too) and before the shader assignment, so a derived set carries its vanilla
        // shader (TA29). Without `derive` nothing below runs (C6).
        let mut derive_own = BTreeSet::new();
        let mut left_out: Vec<InputFile> = vec![];
        let mut lost_sets = vec![];
        let derived = req.derive.as_ref().map(|d| {
            crate::derive::plan::plan_derived(&ctx, d, req, files, &mut jobs, &mut skipped, &failed)
        });
        if let Some(dp) = derived {
            // The derived jobs resolve under their derived pick.
            picks.extend(dp.picks);
            left_out = dp.left_out;
            lost_sets = dp.lost;
            let ctx = ResolveCtx {
                shaders: &picks,
                ..base_ctx
            };
            // Error jobs (sources of different sizes, TA12 conflicts) record the target, as pass 1's do.
            for j in &mut jobs {
                j.provenance
                    .entry("target".into())
                    .or_insert_with(|| target_src.clone());
            }
            // Test hook: `SDC_TEST_CANCEL_ON=<derived output name>` cancels the batch as the derive step starts.
            #[cfg(feature = "test-hooks")]
            for c in &dp.candidates {
                cancel_on_load_for_test(&c.input.output, cancel);
            }
            // shortcut: P25: a derived image's analysis is not cached (never under its albedo's path, which would
            // replace the albedo's own), so each plan assembles it again; key it on `identity_sha256` if
            // re-planning an Also export gets slow.
            let results = admit_all(
                &pool,
                &budget,
                cancel,
                &dp.candidates,
                |c| {
                    Some(
                        grown_bytes(c.job.sources.iter().map(|s| s.path.as_path()))
                            .iter()
                            .sum(),
                    )
                },
                |c| &c.input.output,
                |c, admitted, stage| {
                    let _input =
                        profile_first_source(req.profile.as_ref(), &c.job.sources, |s| &s.path);
                    let _span = profile::span(Timing::PlanDerive);
                    let (asm, mean_rough, float_albedo) =
                        crate::derive::assemble::assemble_for_plan(&c.job)
                            .map_err(PlanFailure::of_pack)?;
                    cache.count_loads(c.job.sources.len() as u64);
                    stage.set(Stage::Analyse);
                    let analysis = analyse_with(
                        &asm.image,
                        &asm.info,
                        crate::checks::hints_for(c.job.kind.suffix(), cache.checks),
                    );
                    drop(asm.image);
                    drop(admitted);
                    stage.set(Stage::Resolve);
                    #[cfg(feature = "test-hooks")]
                    panic_while_planning_for_test(&c.input.output, Stage::Resolve);
                    let set = set_by_key(&sets, &c.set_key).expect("a candidate's set is planned");
                    let mut job = crate::derive::plan::finish_derived(
                        &ctx, c, set, &analysis, &asm.info, mean_rough,
                    );
                    if float_albedo {
                        // TI6: the albedo is the first source. Its role is part of the path-free
                        // recipe identity, so only these outputs lose their 3.7.0 match.
                        let recipe = job.derive.as_mut().expect("a derived job");
                        recipe.sources[0].role.push_str(":linear-to-srgb");
                    }
                    Ok(job)
                },
            );
            let failed_before = failed.len();
            for (c, r) in dp.candidates.iter().zip(results) {
                let path = c.input.path.clone();
                match r {
                    None => {
                        cancelled_to.push((path.clone(), c.input.output.clone()));
                        cancelled.push(path);
                    }
                    Some(Ok(mut job)) => {
                        job.provenance.insert("target".into(), target_src.clone());
                        jobs.push(job);
                    }
                    Some(Err(f)) => {
                        let (stage, error) = failure(&c.input.output, f);
                        failed.push(FailedFile {
                            path,
                            output: c.input.output.clone(),
                            stage,
                            error,
                            set: None,
                        });
                    }
                }
            }
            if let Some(d) = &req.derive {
                // A derived candidate that failed here ends its own-key source with its `file_failed`.
                let written: BTreeSet<String> = jobs
                    .iter()
                    .map(|j| key(&j.output))
                    .chain(failed[failed_before..].iter().map(|f| key(&f.output)))
                    .collect();
                let members = crate::derive::plan::members(d);
                derive_own = files
                    .iter()
                    .filter(|f| {
                        members.contains(f.path.as_path()) && written.contains(&key(&f.output))
                    })
                    .map(|f| f.path.clone())
                    .collect();
                crate::derive::plan::report_unread(
                    d,
                    &dp.member_sets,
                    files,
                    &jobs,
                    &mut skipped,
                    &failed[..failed_before],
                    &cancelled,
                    &derive_own,
                );
            }
        }
        jobs.append(&mut extra_jobs);
        // Note FM44: a `resize_relative_to` reads its set's final members (after packing and derive), before the bakes
        // and `file_planned` read the sizes. A cube's size comes from pass 1's facts; any other map's
        // from `input_dims`, which reads the file's header again (a few header reads per relative job).
        let known = |p: &Path| {
            cube_facts
                .get(p)
                .map(|&(w, h, _)| (w, h))
                .or_else(|| input_dims(p))
        };
        // Audits 08d-1 / 08e-3 (Note BV2): the last word on output paths, whatever made two jobs meet (default
        // packed names, moved raw maps, re-encoded DDS). Both would write the path (the last rename wins) and append
        // two manifest records; the first in plan order keeps it and every later one is IN-DUPLICATE.
        // Not run on a partial: it sees only its scope's jobs. `Session::replan_sets` falls back instead when the scope
        // holds a set of the last full plan's collisions or the partial writes an output another job writes
        // (`Skeleton::writer_clash`). It runs before the size references and the bakes, which read the surviving jobs (Note NS19).
        // CS no longer reads a grey `skin_wet`: it gets no job, the rest of the batch is written (also on a partial).
        jobs.retain(|j: &ResolvedJob| {
            let Some(w) = j.warnings.iter().find(|w| w.code == Code::SkinWetGrey) else {
                return true;
            };
            skipped.push(SkippedFile {
                path: j.input.clone(),
                output: j.output.clone(),
                set: Some(j.set_key.clone()),
                code: Some(Code::SkinWetGrey),
                reason: w.message.clone(),
            });
            false
        });
        let mut writers: BTreeMap<String, PathBuf> = BTreeMap::new();
        // Note FQ1: the faces of the cubes refused below, each with its cube's set; a cube's first face has the refusal.
        let mut faces: Vec<(String, PathBuf)> = vec![];
        // Again: packing can take a generated map out of a set.
        let no_set_sets = all_no_set(&sets);
        jobs.retain(|j: &ResolvedJob| {
            if scope.is_some()
                || !matches!(j.status, JobStatus::Ready)
                || no_set_sets.contains(&j.set_key)
            {
                return true;
            }
            let Some(first) = writers.get(&output_key(&req.output_root, &j.output)) else {
                writers.insert(output_key(&req.output_root, &j.output), j.input.clone());
                return true;
            };
            skipped.push(SkippedFile {
                path: j.input.clone(),
                output: j.output.clone(),
                set: Some(j.set_key.clone()),
                code: Some(Code::InDuplicate),
                reason: format!(
                    "{BV2_REASON}({} is also written from {}); change an output path or move a file",
                    slash(&j.output),
                    slash(first)
                ),
            });
            let why = skipped.last().map_or("", |s| &s.reason);
            refuse_sources(j, why, &mut packed, &mut faces);
            false
        });
        // Note PX53.
        let mut refused: Vec<ResolvedJob> = vec![];
        let refused_from = failed.len();
        let cm = (req.derive.as_ref()).is_some_and(|d| d.mode == crate::derive::DeriveMode::Cm);
        let records = std::cell::LazyCell::new(|| {
            // An unreadable manifest ends the run, which reads it again.
            Manifest::at(&req.output_root).read().unwrap_or_default()
        });
        jobs.retain(|j: &ResolvedJob| {
            // The CM folder gets the derived files alone.
            if !matches!(j.status, JobStatus::Ready)
                || no_set_sets.contains(&j.set_key)
                || cm && j.derive.is_none()
            {
                return true;
            }
            let ours = |sha: &str| {
                let own = planned_record(&records, req, &j.output);
                own.is_some_and(|e| e.wrote(&j.output, sha))
            };
            let Some(error) = sources.refuses(&j.output, ours) else {
                return true;
            };
            refuse_sources(j, &error, &mut packed, &mut faces);
            refused.push(j.clone());
            failed.push(FailedFile {
                path: j.input.clone(),
                output: j.output.clone(),
                stage: Stage::Write,
                error,
                set: Some(j.set_key.clone()),
            });
            false
        });
        // Note SQ: taken before the steps below, which a removed job changes for the jobs that stay.
        let mut unrefused = (req.shown.is_some() && !refused.is_empty()).then(|| {
            let all: Vec<ResolvedJob> = jobs.iter().chain(&refused).cloned().collect();
            (all, refused_from..failed.len())
        });
        let writes = |j: &ResolvedJob| !no_set_sets.contains(&j.set_key);
        // Not run on a partial, as above.
        if scope.is_none() {
            if let Some((all, _)) = &mut unrefused {
                for (i, other) in pack::plan::key_clashes(req, all, writes) {
                    pack::plan::refuse_key(&mut all[i], &other, &mut Default::default());
                }
            }
            for (i, other) in pack::plan::key_clashes(req, &jobs, writes) {
                let r = pack::plan::refuse_key(&mut jobs[i], &other, &mut packed.reports);
                packed.failed_recipes.extend(r);
            }
        }
        // Note PT: the recipes in the run. Those of sets outside it are left out, and so are the PBR sets of an Also
        // export, derived or not: what they would pack on their own is not due.
        if let (Some(d), false) = (&req.derive, packed.failed_recipes.is_empty()) {
            let ids = d.sets.iter().map(|s| &s.id).chain(d.left_out.ids.iter());
            let ids: BTreeSet<&str> = ids.map(String::as_str).collect();
            packed.failed_recipes.retain(|r| {
                !ids.contains(crate::sets::set_id(&req.output_root, &r.set_key).as_str())
            });
        }
        let only = req.write_only.as_ref();
        let written =
            |set: &String| !no_set_sets.contains(set) && only.is_none_or(|w| w.contains(set));
        // As `run` filters the skips and failures.
        let listed =
            |set: &Option<String>| only.is_none_or(|w| set.as_ref().is_none_or(|s| w.contains(s)));
        packed
            .failed_recipes
            .retain(|r| only.is_none_or(|w| w.contains(&r.set_key)));
        let hidden: Vec<_> = packed
            .failed_recipes
            .extract_if(.., |r| no_set_sets.contains(&r.set_key))
            .collect();
        let mut no_set_inputs = Vec::new();
        // Note FV1: a failed file's set, from the final sets (joins and `[sets]` edits applied).
        let set_of: BTreeMap<&Path, &str> = sets
            .iter()
            .flat_map(|s| {
                s.members
                    .iter()
                    .chain(file_scopes.extra_members(&s.key))
                    .map(move |&i| (files[i].path.as_path(), s.key.as_str()))
            })
            .collect();
        // Note FQ1: every source of a refused recipe ends exactly once, against what ends in this run. Not before here: a
        // job can be refused this late. Not later: the skips name files for the `[files]` keys.
        if !packed.failed_recipes.is_empty() || !faces.is_empty() || !hidden.is_empty() {
            let ended: BTreeSet<&Path> = (jobs.iter())
                .filter(|j| written(&j.set_key))
                .flat_map(crate::unmade::files_of)
                .chain((skipped.iter().filter(|s| listed(&s.set))).map(|s| &*s.path))
                // A load failure and a cancelled file have their set only below: the lender's, which a run that
                // exports the borrower alone leaves out.
                .chain(
                    (failed.iter())
                        .filter(|f| {
                            let set = f.set.as_deref();
                            let set = set.or_else(|| set_of.get(f.path.as_path()).copied());
                            only.is_none_or(|w| set.is_none_or(|s| w.contains(s)))
                        })
                        .map(|f| &*f.path),
                )
                .chain(
                    (cancelled.iter().map(PathBuf::as_path))
                        .filter(|p| listed(&set_of.get(p).map(|k| k.to_string()))),
                )
                .chain(derive_own.iter().map(PathBuf::as_path))
                // A helper whose fill has no job ends with the output it was to fill.
                .chain(
                    (fill_owner.iter())
                        .filter(|(_, _, set)| listed(&Some(set.clone())))
                        .map(|(h, ..)| h.as_path()),
                )
                .collect();
            // A shared source gets its ordinary export outcome first. No set can only add missing inputs.
            let editor = (!hidden.is_empty()).then(|| ended.clone());
            let lost = pack::plan::end_lost_sources(&packed.failed_recipes, &faces, files, ended);
            if let Some(mut all) = editor {
                all.extend(lost.iter().map(|s| s.path.as_path()));
                all.extend(
                    jobs.iter()
                        .filter(|j| no_set_sets.contains(&j.set_key))
                        .flat_map(crate::unmade::files_of),
                );
                no_set_inputs = pack::plan::end_lost_sources(&hidden, &[], files, all);
            }
            skipped.extend(lost);
        }
        // Note NS19: a kept colour `.dds` is read only for a set the reference reaches: a slot-1 relative resize of a
        // non-cube map, no slot-1 job, and one candidate (two leave no single map, so no size is consumed). It
        // counts when `read_dds_header` (`read_dds`'s checks on the header and the file length) parses it as decode
        // does and it is no cube or array.
        let (mut has_slot1, mut wants) = (BTreeSet::new(), BTreeSet::new());
        // A refused job still wants its set's kept colour map read, for the unrefused jobs above.
        let jobs_in_run = jobs.iter().map(|j| (j, true));
        for (j, in_run) in jobs_in_run.chain(refused.iter().map(|j| (j, false))) {
            let p = &j.profile;
            if crate::resize::reference_slot(j) == Some(1) {
                if in_run {
                    has_slot1.insert(j.set_key.clone());
                }
            } else if !p.resize.is_none()
                && p.resize_relative_to.slot() == Some(1)
                && !p.subtype.is_cubemap()
            {
                wants.insert(j.set_key.clone());
            }
        }
        // Audit 08b-2: an in-place run's own earlier output is no candidate, or each run would size from the last.
        let mut candidates: Vec<&(String, PathBuf)> = kept_colour
            .iter()
            .filter(|(k, _)| wants.contains(k) && !has_slot1.contains(k))
            .collect();
        if !candidates.is_empty() {
            let mut outputs: BTreeMap<&str, Vec<&Path>> = BTreeMap::new();
            // Note HE7: a raw packing input writes nothing at its own output, so that path is no earlier output.
            let writes = |j: &&ResolvedJob| !matches!(j.status, JobStatus::PackingInput { .. });
            for j in jobs
                .iter()
                .filter(|j| wants.contains(&j.set_key))
                .filter(writes)
            {
                outputs.entry(&j.set_key).or_default().push(&j.output);
            }
            candidates.retain(|(k, p)| {
                !outputs
                    .get(k.as_str())
                    .is_some_and(|o| o.iter().any(|out| crate::dds::same_file(p, out)))
            });
        }
        let mut per_set: BTreeMap<&str, usize> = BTreeMap::new();
        for (k, _) in &candidates {
            *per_set.entry(k.as_str()).or_default() += 1;
        }
        let mut kept_refs: Vec<(String, Option<(u32, u32)>)> = vec![];
        for (k, p) in &candidates {
            let alone = per_set[k.as_str()] == 1;
            let dims = alone
                .then(|| {
                    use std::io::Read;
                    // Review I1: the header and the file length decide; the payload is never read here.
                    let file = std::fs::File::open(p).ok()?;
                    let len = file.metadata().ok()?.len();
                    let mut head = Vec::with_capacity(crate::dds::DDS_HEADER_MAX);
                    file.take(crate::dds::DDS_HEADER_MAX as u64)
                        .read_to_end(&mut head)
                        .ok()?;
                    let f = crate::dds::read_dds_header(&head, len).ok()?;
                    let single = !f.is_cubemap && f.dx10.is_none_or(|d| d.array_size <= 1);
                    let dim = |v: u32| v.min(crate::load::MAX_DIM);
                    single.then(|| (dim(f.width), dim(f.height)))
                })
                .flatten();
            kept_refs.push((k.clone(), dims));
        }
        let size_references = |jobs: &mut [ResolvedJob], kept_refs| {
            for j in jobs.iter_mut() {
                if j.assembled() {
                    j.offer.canvas = canvas(j, known(&j.input), &known);
                }
            }
            crate::resize::plan_references(jobs, kept_refs, |j| {
                let own = known(&j.input);
                match &j.cube {
                    Some(c) => own.map(|d| {
                        let s = crate::cube::layout::source_cell(c.layout, d);
                        (s, s)
                    }),
                    None => j.offer.canvas.or(own),
                }
            });
        };
        if let Some((all, _)) = &mut unrefused {
            size_references(all, kept_refs.clone());
        }
        size_references(&mut jobs, kept_refs);
        let ctx = ResolveCtx {
            shaders: &picks,
            ..base_ctx
        };
        // Spec §6.2–6.3 (M4): the set-level variance bake, after packing so a packed roughness member counts, and
        // before `set_resolved` and `file_planned` so both carry the decision.
        let shared: BTreeSet<String> = req
            .shared_roughness
            .iter()
            .map(|id| crate::sets::set_key(&req.output_root, id))
            .collect();
        let borrowed: BTreeMap<String, String> = req
            .borrowed_normal
            .iter()
            .map(|(b, o)| {
                (
                    crate::sets::set_key(&req.output_root, b),
                    crate::sets::set_key(&req.output_root, o),
                )
            })
            .collect();
        for j in &mut jobs {
            if j.offer.extra.is_none() {
                j.shader = picks.get(&j.set_key).cloned();
            }
        }
        let helpers = crate::helper::report::reports(
            &ctx,
            &sets,
            files,
            &jobs,
            &fills,
            &packed.cs_kinds,
            &packed.refused_green,
        );
        let bake_cx = crate::bake::plan::BakeCtx {
            target,
            sets: &sets,
            files,
            aliases: registry.alias_table(),
            shared: &shared,
            groups: &req.shared_roughness_groups,
            output_root: &req.output_root,
            borrowed: &borrowed,
        };
        let baking = {
            let by_set = crate::bake::plan::jobs_by_set(&jobs);
            let mut baking = crate::bake::plan::plan_bakes(&bake_cx, &mut jobs, &by_set);
            // Note CL40: the complex `_m` gloss bake, any target.
            baking.extend(crate::bake::plan::plan_gloss_bakes(
                &bake_cx, &mut jobs, &by_set,
            ));
            baking
        };
        if let Some((all, _)) = &mut unrefused {
            for j in all.iter_mut() {
                if j.offer.extra.is_none() {
                    j.shader = picks.get(&j.set_key).cloned();
                }
            }
            let by_set = crate::bake::plan::jobs_by_set(all);
            crate::bake::plan::plan_bakes(&bake_cx, all, &by_set);
            crate::bake::plan::plan_gloss_bakes(&bake_cx, all, &by_set);
        }
        let peak_admitted_bytes = budget.peak.load(Ordering::Relaxed);
        // DECISIONS N2, Note PT8: a [files] key that names nothing planned is reported once (it stays in the file).
        // Batch-wide: a partial keeps the full plan's verdict (a value edit never changes which keys match).
        let mut keys: BTreeSet<&String> = BTreeSet::new();
        if scope.is_none() {
            keys.extend(file_scopes.allow.keys());
            keys.extend(file_scopes.overrides.iter().filter_map(|o| match &o.scope {
                Scope::Path(k) => Some(k),
                _ => None,
            }));
        }
        let mut rels: Vec<String> = vec![];

        let derived_m =
            |j: &ResolvedJob| (j.derive.as_ref()).is_some_and(|d| d.kind.suffix() == Some("m"));
        let rel_of_path = |p: &Path| -> Option<String> {
            #[cfg(feature = "test-hooks")]
            KEY_PATH_FORMS.fetch_add(1, Ordering::Relaxed);
            let f = InputFile {
                path: p.to_path_buf(),
                rel: PathBuf::from(p.file_name()?),
                game_path: String::new(),
                output: PathBuf::new(),
                kind: InputKind::Image,
                real_rel: None,
            };
            project_rel(file_scopes.root.as_deref()?, &f)
        };
        // No key to check (the usual plan, and every partial one): no match forms are built.
        if file_scopes.root.is_some() && !keys.is_empty() {
            for j in &jobs {
                // A packed output, or a derived `_m` (TA15, Note CN19): the folder of its name (`name_path`) plus its
                // stem (e.g. `rock01_rmaos`; a packed output's own name, Note HS2, whatever output path it has),
                // compared with the extension-less key. A packed output's raw sources count too.
                match crate::pack::plan::matched_stem(j) {
                    // A derived `_m` under the name on disk of its albedo: policy reads it under the alias alone
                    // (`key_stem`), which is added below.
                    Some(_) if derived_m(j) => {}
                    Some(stem) => {
                        if let Some(r) = rel_of_path(crate::pack::plan::name_path(j)) {
                            let dir = r
                                .rsplit_once('/')
                                .map_or(String::new(), |(d, _)| format!("{d}/"));
                            // The output's file name too, in the first source's extension (`virtual_input_as`).
                            let ext = Path::new(&r).extension().and_then(|e| e.to_str());
                            // `KeyForms` takes the extension off: the bare stem would lose what follows a dot in it.
                            rels.push(format!("{dir}{stem}.{}", ext.unwrap_or("png")));
                        }
                    }
                    None => rels.extend(rel_of_path(&j.input)),
                }
                if let Some(pk) = &j.pack {
                    rels.extend(pk.sources.iter().filter_map(|s| rel_of_path(&s.path)));
                }
                // Backlog T18: a cube's faces, and its output stem (folder of the first face + the output's name).
                if let Some(cj) = &j.cube {
                    rels.extend(cj.sources.iter().filter_map(|s| rel_of_path(&s.path)));
                    if let (Some(r), Some(stem)) = (rel_of_path(&j.input), j.output.file_stem()) {
                        let dir = r.rsplit_once('/').map_or("", |(d, _)| d);
                        rels.push(
                            format!("{dir}/{}", stem.to_string_lossy())
                                .trim_start_matches('/')
                                .to_string(),
                        );
                    }
                }
                rels.extend(j.fill.iter().filter_map(|f| rel_of_path(&f.source.path)));
            }
            rels.extend(
                skipped
                    .iter()
                    .chain(&no_set_inputs)
                    .filter_map(|s| rel_of_path(&s.path)),
            );
            // Note DY: a helper consumed by a fill or a recipe, or one that fills nothing, is a planned file.
            rels.extend(helpers.iter().filter_map(|h| rel_of_path(&h.path)));
            // The derive step removed the jobs of PBR set members (Note CN); their keys still name planned files.
            if let Some(d) = &req.derive {
                let members = d.sets.iter().flat_map(|s| &s.members).chain(&d.drop);
                rels.extend(members.filter_map(|p| rel_of_path(p)));
            }
            rels.extend(failed.iter().filter_map(|f| rel_of_path(&f.path)));
            rels.extend(cancelled.iter().filter_map(|p| rel_of_path(p)));
        }
        // Every form a key can match, so each key is one lookup (DECISIONS AV3).
        let mut matched: std::collections::HashSet<String> = rels
            .iter()
            .flat_map(|r| {
                let KeyForms { full, stem } = KeyForms::of(r);
                std::iter::once(full).chain(stem)
            })
            .collect();
        let lost_recipe = !packed.lost.is_empty();
        if !keys.is_empty() {
            matched.extend(packed.lost.into_iter().flatten());
            for j in &jobs {
                let Some(pk) = &j.pack else { continue };
                matched.extend(pack::plan::recipe_keys(ctx.files, pk.kind, &j.entries).cloned());
            }
        }
        let mut unmatched_keys: Vec<String> = (keys.into_iter())
            .filter(|key| !matched.contains(&key.to_lowercase()))
            .cloned()
            .collect();
        // Note PT: a set with a map that could not be read is not derived, and its shader may be another one: its outputs
        // have no name here, so nothing is said to match nothing.
        let unsure = cancel.is_cancelled() || (req.derive.is_some() && !failed.is_empty());
        if !unmatched_keys.is_empty() {
            // A refused recipe's job has the output's name in `game_path` alone, and so has an `_m` of an aliased albedo,
            // so the check above misses them.
            left_out.extend(
                jobs.iter()
                    .filter_map(|j| {
                        let named = || j.game_path.rsplit('/').next().unwrap_or_default();
                        crate::pack::plan::refused_name(j)
                            .or_else(|| derived_m(j).then(|| j.input.with_file_name(named())))
                    })
                    .map(|path| InputFile {
                        rel: PathBuf::from(path.file_name().unwrap_or_default()),
                        path,
                        game_path: String::new(),
                        output: PathBuf::new(),
                        kind: InputKind::Image,
                        real_rel: None,
                    }),
            );
            let names: std::collections::HashSet<String> = (left_out.iter())
                .filter_map(|f| file_scopes.forms_of(f))
                .flat_map(|n| {
                    let KeyForms { full, stem } = n.into_owned();
                    std::iter::once(full).chain(stem)
                })
                .collect();
            unmatched_keys.retain(|k| !names.contains(&k.to_lowercase()));
        }
        let scan = scope.is_none() && req.derive.is_none() && !req.keep_lost;
        let skipped_sources = (scan && !p.outputs.is_empty())
            .then(|| crate::discover::skipped_sources(p, &mut unmatched_keys, cancel))
            .flatten();
        // PT8: the events still name genuine unmatched keys when the text stays silent.
        for key in &unmatched_keys {
            rep.emit(
                None,
                None,
                EventKind::Warning(
                    Warning::new(Code::CfgFileUnmatched, unmatched_key(key))
                        .with_data(serde_json::json!({ "key": key })),
                ),
            );
        }
        if unsure || lost_recipe {
            unmatched_keys.clear();
        }
        // Lines for stderr, never events, so the event stream stays as it is.
        let mut notices = if scope.is_none() && !unsure {
            file_scopes.glob_warnings()
        } else {
            vec![]
        };
        notices.extend((unmatched_keys.iter()).filter(|k| k.contains(['*', '?', '[', '{'])).map(|k| {
            format!(
                "warning: [files] \"{k}\" matches no file: keys are exact paths. Put a pattern in [[rules]] (match.glob)."
            )
        }));
        // Note NQ9: one run-level note for an ignored key, naming the layers that set it. A partial keeps the full plan's.
        if scope.is_none() {
            if p.rules.is_some() {
                replacement_notices(jobs.iter().filter(|j| written(&j.set_key)), rep);
            }
            let from: BTreeSet<String> = jobs
                .iter()
                .filter_map(|j| j.provenance.get("mips.anti_ringing"))
                .map(ToString::to_string)
                .collect();
            if !from.is_empty() {
                let from: Vec<String> = from.into_iter().collect();
                let named = from
                    .iter()
                    .map(|id| crate::policy::layer_label(id))
                    .collect::<Vec<_>>();
                rep.emit(
                    None,
                    None,
                    EventKind::Warning(
                        Warning::new(
                            Code::CfgKeyIgnored,
                            format!(
                                "mips.anti_ringing is ignored: Kaiser mips and resizes are always clamped to their source range, Mitchell's never; delete it from {}",
                                named.join(", ")
                            ),
                        )
                        .with_data(serde_json::json!({ "key": "mips.anti_ringing", "from": from })),
                    ),
                );
            }
            // Note NR2: one run-level note for textures RDO leaves alone for a reason a later measurement could lift.
            let reasons: BTreeSet<&str> = jobs
                .iter()
                .filter(|j| j.profile.encoder.rdo != crate::config::RdoLevel::Off)
                .filter_map(|j| crate::rdo::noted_no_level_reason(&j.profile))
                .collect();
            if !reasons.is_empty() {
                let said: Vec<&str> = reasons
                    .iter()
                    .map(|r| r.trim_start_matches("no effect: "))
                    .collect();
                rep.emit(
                    None,
                    None,
                    EventKind::Warning(
                        Warning::new(
                            Code::RdoNoLevel,
                            format!(
                                "encoder.rdo is on, but some textures get no Archive size saving: {}",
                                said.join("; ")
                            ),
                        )
                        .with_data(serde_json::json!({ "reasons": reasons })),
                    ),
                );
            }
        }
        let index = crate::shader::JobIndex::new(&jobs);
        let kept_dds = KeptDds::new(&skipped);
        let mut pbr_sets = BTreeSet::new();
        for set in &sets {
            // Fuzz-1a: the `_f` the fuzz map writes counts here, on a copy (`with_f`), as it does for the other
            // members (`member_set`). `sets` never gains it: the fill step and pass 2 resolve the fuzz map with the
            // set again, and its `f` would take the fuzz map's `<base>_f.dds` (the rename guard) or make it a packing
            // input (the `_f` arm).
            let copy;
            let read = if f_sets.contains(&set.key) {
                copy = with_f(set);
                &copy
            } else {
                set
            };
            let group = file_scopes.group(&set.key);
            let Some(pbr) = (if group.is_some()
                || set.members.is_empty() && file_scopes.extras(&set.key).is_some()
            {
                Some(false)
            } else {
                set_is_pbr(target, read, files)
            }) else {
                continue;
            };
            if pbr {
                pbr_sets.insert(set.key.clone());
            }
            let members = set
                .members
                .iter()
                .chain(file_scopes.extra_members(&set.key))
                .map(|&m| slash(&files[m].path))
                .collect();
            let pick = picks.get(&set.key).cloned();
            let mut warnings = vec![];
            if let Some(b) = file_scopes.extras(&set.key) {
                warnings.extend_from_slice(&b.warnings);
            }
            if let Some(p) = pick
                .as_ref()
                .filter(|_| group.is_some() || !set.members.is_empty())
            {
                warnings.extend(crate::shader::pick_notes(p, target));
                // Note HG2: a shared set holds only the maps other skin sets use, so no map is missing or extra.
                if let Some(group) = group {
                    warnings.extend_from_slice(&group.maps.warnings);
                    for &i in &set.members {
                        let f = &files[i];
                        if let (Some(kept), Some(slot)) =
                            (kept_paths.get_mut(&f.path), group.maps.slot(f))
                        {
                            kept.map = Some(crate::shader::MemberMap {
                                name: f
                                    .output
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned(),
                                suffix: slot.suffix.strip_prefix('_').map(str::to_ascii_lowercase),
                                subtype: Some(
                                    crate::policy::subtype_override(&ctx, f).unwrap_or(slot.st),
                                ),
                            });
                        }
                    }
                } else if !set.shared_skin {
                    let maps = map_members(
                        &ctx,
                        set,
                        &f_sets,
                        files,
                        &index,
                        &kept_dds,
                        registry.alias_table(),
                        &mut kept_paths,
                    );
                    warnings.extend(crate::shader::check_maps(p, target, &maps));
                    let reads_fuzz = || {
                        let Some(shader) = p.shader.builtin() else {
                            return false;
                        };
                        let spec = shader.spec_for(target);
                        spec.required
                            .iter()
                            .chain(spec.optional)
                            .any(|role| role.matches(Some("f"), Some(Subtype::PbrFuzz)))
                    };
                    // A typed pbr_fuzz share has no raw "fuzz" suffix after drop_typed_roles.
                    if !set.shares.is_empty()
                        && target == Target::Cs
                        && !read.suffixes.contains("f")
                    {
                        let alone = !pbr
                            && p.shader == crate::shader::Shader::Default
                            && matches!(p.provenance, crate::shader::ShaderOrigin::Auto(_))
                            && !set
                                .members
                                .iter()
                                .any(|&i| crate::group::is_fuzz_map_image(&files[i]));
                        let reads = reads_fuzz();
                        warnings.extend(set.shares.iter().filter_map(|&i| {
                            let f = &files[i];
                            if hand[i].is_some()
                                || !crate::group::is_fuzz_map_image(f)
                                || !(alone
                                    || reads
                                        && pack::plan::fuzz_reading(&ctx, set, f)
                                            == pack::plan::FuzzReading::Pbr)
                            {
                                return None;
                            }
                            let lender = set_of.get(f.path.as_path())?;
                            pack::plan::unused_fuzz_share(
                                &index,
                                set,
                                lender,
                                f,
                                &req.output_root,
                                alone,
                            )
                        }));
                    }
                }
            }
            rep.emit(
                Some(&set.key),
                None,
                EventKind::SetResolved {
                    members,
                    pbr,
                    bake: baking.contains(&set.key),
                    recipes: packed.reports.remove(&set.key).unwrap_or_default(),
                    shader: pick,
                    shader_name: group.map(|g| g.group.name.clone()),
                    warnings,
                },
            );
        }
        for job in &jobs {
            emit_job(req, rep, job);
        }
        // Review 4 I1: a consumed helper that no surviving job, skip, failure or cancellation ends (a helper-free plan
        // skips the walk).
        let fill_ends: Vec<(PathBuf, PathBuf, String)> = if fill_owner.is_empty() {
            vec![]
        } else {
            let ended: BTreeSet<&Path> = jobs
                .iter()
                .flat_map(|j| {
                    let pack = j
                        .pack
                        .iter()
                        .flat_map(|p| p.sources.iter().map(|s| &s.path));
                    let derive = j
                        .derive
                        .iter()
                        .flat_map(|d| d.sources.iter().map(|s| &s.path));
                    let fill = j.fill.iter().map(|f| &f.source.path);
                    std::iter::once(&j.input)
                        .chain(pack)
                        .chain(derive)
                        .chain(fill)
                })
                .chain(skipped.iter().map(|s| &s.path))
                .chain(failed.iter().map(|f| &f.path))
                .chain(&cancelled)
                .chain(&derive_own)
                .map(PathBuf::as_path)
                .collect();
            let mut seen = BTreeSet::new();
            fill_owner
                .into_iter()
                .filter(|(h, ..)| !ended.contains(h.as_path()) && seen.insert(h.clone()))
                .collect()
        };
        for f in &mut failed {
            f.set = f
                .set
                .take()
                .or_else(|| set_of.get(f.path.as_path()).map(|k| k.to_string()));
        }
        // Note HF9: a file cancelled while planning is listed only when its set is in the run (`run` filters the
        // rest; a cancelled path keeps no set, so it is done here, where the sets are known).
        if let Some(only) = &req.write_only {
            let listed = |p: &Path| set_of.get(p).is_none_or(|k| only.contains(*k));
            cancelled.retain(|p| listed(p));
            cancelled_to.retain(|(p, _)| listed(p));
        }
        // Note PT: judged last, when every job, skip and failure is known.
        lost_sets.retain(|n| written(&crate::sets::set_key(&req.output_root, &n.id)));
        let unmade = crate::unmade::of_recipes(
            &packed.failed_recipes,
            jobs.iter().filter(|j| written(&j.set_key)),
            skipped.iter().filter(|s| listed(&s.set)),
            failed.iter().filter(|f| listed(&f.set)),
            &cancelled,
        );
        let plan = Plan {
            preview: req.plan_only,
            request: req.clone(),
            registry: PresetRegistry::clone(registry),
            preset_id: preset_id.clone(),
            target,
            rules: p.rules.clone(),
            jobs,
            skipped,
            no_set_inputs,
            kept_dds: kept_paths,
            failed,
            peak_admitted_bytes,
            cancelled,
            shaders: picks,
            derive_own,
            fill_ends,
            helpers,
            no_set: no_set.clone(),
            no_set_sets,
            rfaos_inherited: packed.rfaos_inherited,
            groups: file_scopes.groups.clone(),
            recipe_names: packed.recipe_names,
            carried_not_written: Vec::new(),
            kept_twins: KeptTwins::default(),
            notices,
            skipped_sources,
            unmatched_keys,
            unmade,
            unread: vec![],
            read_as: (files.iter())
                .filter(|f| f.real_rel.is_some())
                .map(|f| (f.path.clone(), f.rel.clone()))
                .collect(),
            lost_sets,
            lost_cubes,
            lost_details,
            sources: Arc::new(sources),
            unrefused,
            cancelled_to,
        };
        Ok((plan, pbr_sets, f_sets))
    }
}

pub(super) fn emit_job(req: &super::BatchRequest, rep: &Reporter, job: &ResolvedJob) {
    let key = |out: &Path| output_key(&req.output_root, out);
    let set = req.manual.is_none().then_some(job.set_key.as_str());
    rep.emit_job(
        Some(&key(&job.output)),
        set,
        Some(&job.input),
        EventKind::FilePlanned {
            job: Box::new(job.clone()),
        },
    );
    for w in &job.warnings {
        rep.emit_job(
            Some(&key(&job.output)),
            set,
            Some(&job.input),
            EventKind::Warning(w.clone()),
        );
    }
}

/// The final jobs alone count. Shader and recipe passes may discard earlier choices.
fn replacement_notices<'a>(jobs: impl Iterator<Item = &'a ResolvedJob>, rep: &Reporter) {
    let mut seen = BTreeSet::new();
    for (from, to) in jobs
        .filter(|j| j.status == JobStatus::Ready)
        .filter_map(|j| j.target_replacement)
    {
        if seen.insert((from, to)) {
            rep.emit(
                None,
                None,
                EventKind::Warning(
                    Warning::new(
                        Code::FmtTargetReplaced,
                        format!("The target replaces {} with {}.", from.id(), to.id()),
                    )
                    .with_data(serde_json::json!({"from": from, "to": to})),
                ),
            );
        }
    }
}
