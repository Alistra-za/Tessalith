//! Planning entry points and batch-wide discovery, grouping and output preparation.

use super::budget::{budget_limit, ProfileCall};
use super::error::{CancelToken, EngineError};
#[cfg(doc)]
use super::grouping::join_members;
use super::grouping::{
    base_ctx, detail_host, group_files, reencodes, waiting_images, GroupInputs, Grouping,
};
use super::plan::{Checked, Plan, SkippedFile};
use super::request::BatchRequest;
use super::settings::{project_root, Engine, Setup};
use crate::codes::{Code, Warning};
use crate::config::*;
use crate::discover::{canonicalise_outputs, find, Found, InputFile, InputKind};
use crate::events::{EventKind, Reporter};
use crate::group::TextureSet;
use crate::manifest::{output_key, slash};
use crate::overrides::FileScopes;
use crate::policy::*;
use crate::presets::*;
use crate::profile::{self, Stage as Timing};
use crate::session::AnalysisCache;
use crate::shader::SetShader;
use crate::unmade::Unmade;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The global half of a plan ([`Engine::prepare`]): everything before the per-set work, owned, so
/// [`Engine::plan_sets`] can build its `ResolveCtx` from a borrow of it.
#[derive(Clone)]
pub(crate) struct Prepared {
    pub(crate) req: BatchRequest,
    // The fields below that are `Arc`s are shared by a skeleton patch's copy (Note LH5); a patch writes only
    // `req`, `project_config`, `file_scopes`, `typed` (replaced whole) and, through `Arc::make_mut`, `sets`.
    pub(crate) registry: Arc<PresetRegistry>,
    pub(crate) user_config: Option<Arc<ConfigFile>>,
    pub(crate) project_config: Option<ConfigFile>,
    pub(crate) target: Target,
    pub(crate) rules: Option<Arc<crate::target_file::TargetRules>>,
    pub(crate) target_src: Provenance,
    pub(crate) preset_id: String,
    pub(crate) files: Arc<Vec<InputFile>>,
    /// `group_sets_with`'s sets, before `drop_typed_roles` and the joins.
    pub(crate) grouped: Arc<Vec<TextureSet>>,
    pub(crate) pre_groups: Option<std::sync::Arc<crate::shader_groups::Picks>>,
    /// The sets after [`join_members`], before set edits.
    pub(crate) joined: Arc<Vec<TextureSet>>,
    /// The sets of [`group_files`], before a generated map that loses to a real one leaves its set.
    pub(crate) made: Arc<Vec<TextureSet>>,
    /// Final membership, before the predicted packing suffixes. Sorted by key: `set_by_key` and the joins search it,
    /// so every producer (grouping, set edits, scope filters) must keep that order.
    pub(crate) sets: Arc<Vec<TextureSet>>,
    // A skeleton patch changes suffixes, never set keys, shader choices or file identities (Note TN).
    pub(super) explicit: Arc<BTreeMap<String, SetShader>>,
    pub(super) stale_shaders: Arc<Vec<String>>,
    pub(super) no_set: Arc<BTreeSet<PathBuf>>,
    pub(crate) file_scopes: FileScopes,
    pub(crate) hand: Arc<Vec<Option<crate::helper::HelperRole>>>,
    pub(crate) typed: Arc<BTreeSet<usize>>,
    pub(crate) dup_idx: Arc<BTreeSet<usize>>,
    /// Kept landscape input index to the plain input winning its path.
    pub(super) plain_winners: BTreeMap<usize, usize>,
    /// The detail maps in `dup_idx`, a list per set.
    pub(super) details: Arc<Vec<Vec<usize>>>,
    pub(crate) gen_replaced: Arc<Vec<SkippedFile>>,
    pub(crate) packed_outputs: Arc<BTreeMap<(String, String), PathBuf>>,
    /// Note RL9: the output each file of `BatchRequest::prefixed_outputs` has without its explicit path, by input path.
    pub(super) own_names: Arc<BTreeMap<PathBuf, PathBuf>>,
    pub(crate) outputs: BTreeMap<PathBuf, PathBuf>,
    /// The entries discovery could not read. `plan_full` moves them to its plan, so no skeleton copies them.
    unreadable: Vec<(PathBuf, String)>,
}

impl Prepared {
    /// The pass-1 `ResolveCtx` over this skeleton ([`base_ctx`]).
    pub(crate) fn ctx(&self) -> ResolveCtx<'_> {
        base_ctx(
            &self.req,
            (self.target, self.rules.as_deref()),
            &self.registry,
            &self.preset_id,
            self.user_config.as_deref(),
            self.project_config.as_ref(),
            &self.file_scopes,
        )
    }
}

impl Engine {
    /// [`Engine::plan_cached`] of a request that is checked already.
    pub fn plan_checked(
        &self,
        checked: Checked,
        rep: &Reporter,
        cancel: &CancelToken,
        cache: &AnalysisCache,
    ) -> Result<Plan, EngineError> {
        let Checked { req, setup } = checked;
        self.plan_of(&req, Some(setup), None, rep, cancel, cache)
            .map(|(plan, ..)| plan)
    }

    /// Discover, group, load, analyse and resolve every input, emitting `batch_started`, `file_discovered`,
    /// `set_resolved`, `file_planned` and every warning. Presets, configs, rules and `--set` values are
    /// checked first ([`Engine::preflight`]): one it refuses is an error (exit 2) before any file is read, and a value
    /// outside its range fails each file it reaches (`CFG-INVALID`).
    /// Once `cancel` is set, no further file is loaded; those files are returned in `Plan::cancelled`. Each file's
    /// Load, Analyse and Resolve run under `catch_unwind`: a panic fails that file alone (`Plan::failed`).
    pub fn plan(
        &self,
        req: BatchRequest,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<Plan, EngineError> {
        self.plan_cached(req, rep, cancel, &AnalysisCache::default())
    }

    /// [`Engine::plan`] reusing `cache`: a file whose size and modification time are unchanged is not reloaded, and
    /// neither is a packed image whose recipe and sources are unchanged (M3a spec §4.4).
    pub fn plan_cached(
        &self,
        req: BatchRequest,
        rep: &Reporter,
        cancel: &CancelToken,
        cache: &AnalysisCache,
    ) -> Result<Plan, EngineError> {
        self.plan_full(&req, rep, cancel, cache)
            .map(|(plan, ..)| plan)
    }

    /// The files `req` names, as [`Engine::plan`] looks for them.
    pub fn find_inputs(&self, req: &BatchRequest) -> Result<Found, EngineError> {
        let _span = profile::span(Timing::PlanDiscover);
        let skip = req.skip_root.as_deref();
        let own: &[PathBuf] = if req.own_layout_only {
            &[]
        } else {
            &req.own_exports
        };
        find(&req.inputs, &req.output_root, req.recursive, skip, own)
            .map_err(|e| EngineError::Usage(format!("discover: {e}")))
    }

    /// [`Engine::plan`] of the files [`Engine::find_inputs`] gave for the same `req`, so that a caller which reports on
    /// them itself speaks of the same ones.
    pub fn plan_found(
        &self,
        req: BatchRequest,
        found: Found,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<Plan, EngineError> {
        self.plan_of(
            &req,
            None,
            Some(found),
            rep,
            cancel,
            &AnalysisCache::default(),
        )
        .map(|(plan, ..)| plan)
    }

    /// The one composition of a full plan: [`Engine::prepare`] then every set through [`Engine::plan_sets`].
    /// Also returns the `Prepared`, the PBR set keys and the keys of the sets read with `f` (Fuzz-1a), which a
    /// session keeps as its skeleton.
    pub(crate) fn plan_full(
        &self,
        req: &BatchRequest,
        rep: &Reporter,
        cancel: &CancelToken,
        cache: &AnalysisCache,
    ) -> Result<(Plan, Prepared, BTreeSet<String>, BTreeSet<String>), EngineError> {
        req.check_prefixes()?;
        self.plan_of(req, None, None, rep, cancel, cache)
    }

    /// [`Engine::plan_full`], with `setup` when `req` is checked already, and of `found` when the caller has looked for the
    /// files already.
    fn plan_of(
        &self,
        req: &BatchRequest,
        setup: Option<Setup>,
        found: Option<Found>,
        rep: &Reporter,
        cancel: &CancelToken,
        cache: &AnalysisCache,
    ) -> Result<(Plan, Prepared, BTreeSet<String>, BTreeSet<String>), EngineError> {
        let mut timing = ProfileCall::begin(req, profile::CallKind::Plan);
        let _batch = timing.as_ref().map(|t| t.recorder.enter_batch(t.id));
        let _span = profile::span(Timing::Plan);
        let mut p = self.prepare(req, setup, found, rep)?;
        let (mut plan, pbr, f) = self.plan_sets(&p, None, rep, cancel, cache)?;
        plan.unread = std::mem::take(&mut p.unreadable);
        let unreadable = plan.unread.iter().map(|(_, text)| text.clone());
        plan.unmade.extend(unreadable.map(Unmade::unreadable));
        if let Some(t) = &mut timing {
            t.limit = budget_limit(req);
            t.peak = plan.peak_admitted_bytes;
            t.recorder.note_request(
                req.inputs.first().map(PathBuf::as_path),
                &req.output_root,
                req.jobs,
                &plan.preset_id,
                plan.target_id().as_str(),
            );
        }
        Ok((plan, p, pbr, f))
    }

    /// The global half of [`Engine::plan_cached`]: setup, discover, grouping, `[files]` scopes, set edits, output
    /// paths and duplicates. Emits, in order: `batch_started`; the CFG-PRESET-SKIPPED and CFG-SKIPPED warnings, then the
    /// `[inputs]` read-as warnings; one IN-UNREADABLE per unreadable file; one SET-EDIT-STALE per skipped set edit; one
    /// `file_discovered` per input.
    pub(crate) fn prepare(
        &self,
        req: &BatchRequest,
        setup: Option<Setup>,
        found: Option<Found>,
        rep: &Reporter,
    ) -> Result<Prepared, EngineError> {
        let _span = profile::span(Timing::PlanPrepare);
        let Setup {
            registry,
            user_config,
            project_config,
            target,
            rules,
            target_src,
            preset_id,
            warnings,
        } = setup.map_or_else(|| self.setup(req), Ok)?;

        for i in &req.inputs {
            if !i.exists() {
                return Err(EngineError::Usage(format!(
                    "input not found: {}",
                    i.display()
                )));
            }
        }
        let found = found.map_or_else(|| self.find_inputs(req), Ok)?;
        let unreadable = found.unreadable_entries();
        let (mut files, unread) = (found.files, found.unread);
        let layout_warning = (req.manual.is_none() && req.export_root.is_none())
            .then(|| {
                crate::discover::mixed_layout(
                    &req.inputs,
                    &req.output_root,
                    &req.own_exports,
                    &files,
                )
            })
            .flatten();
        // F3b: `[inputs]` aliases rename files before anything reads their names.
        let alias_root = req
            .project_config
            .as_deref()
            .and_then(Path::parent)
            .map(crate::overrides::absolute_or_same)
            .or_else(|| project_root(req));
        let read_as_warnings = match (&project_config, alias_root) {
            (Some(c), Some(root)) if !c.inputs.is_empty() => {
                // Discovery checks aliases against the spelling of the input folder. A junction
                // or UNC path to that same folder must use the same spelling too.
                let project = project_root(req).filter(|p| {
                    req.project_config_inline.is_some()
                        && *p != root
                        && crate::publish::same_file(p, &root).unwrap_or(false)
                });
                let root = project.as_deref().unwrap_or(&root);
                crate::discover::apply_read_as(&mut files, root, &req.output_root, &c.inputs)
            }
            _ => vec![],
        };
        // Task 26a: canonical output names before grouping, so alias/canonical collisions are IN-DUPLICATE.
        if req.manual.is_some() {
            super::manual::layout(&mut files, &req.output_root);
            super::manual::omit_outputs(&mut files, req);
        } else {
            canonicalise_outputs(&mut files, registry.alias_table());
        }
        rep.emit(
            None,
            None,
            EventKind::BatchStarted {
                target: rules
                    .as_ref()
                    .map_or_else(|| target.into(), |r| r.id.clone()),
                target_name: rules.as_ref().map(|r| r.name.clone()),
                preset: preset_id.clone(),
                inputs: files.len(),
            },
        );
        for w in warnings
            .into_iter()
            .chain(layout_warning)
            .chain(read_as_warnings)
        {
            rep.emit(None, None, EventKind::Warning(w));
        }
        for (_, u) in &unread {
            rep.emit(
                None,
                None,
                EventKind::Warning(Warning::new(Code::InUnreadable, format!("skipped: {u}"))),
            );
        }
        let key = |out: &Path| output_key(&req.output_root, out);
        // M3b planning sequence (spec §2.1, DECISIONS P1). It is load-bearing:
        // 1. `discover`, then `[inputs]` aliases (`apply_read_as`, F3b), then `canonicalise_outputs` (above).
        // 2. `group_only_with` gives the automatic sets (`group_sets_with` without its duplicate-output groups). On cs,
        //    `join_skin_wet` then moves a skin `_wet` member into its Advanced skin set.
        // 3. `apply_set_edits`. Set keys are fixed from here on: output overrides never change a key.
        // 4. `apply_output_paths` (Task 3).
        // 5. `duplicate_outputs_with` on the final paths, so two sets writing one file are caught after paths change.
        // 6. Predicted packing suffixes (they read the explicit shaders of 6a, Note AZ), the skip/work loop, then pass
        //    1 (Load, Analyse, Resolve with no shaders).
        // 6a. Explicit shader choices (`explicit_shaders`): `BatchRequest::set_shaders`, then `--set set:<id>.shader`.
        // 6b. One `ShaderPick` per set (`shader::pick_for_set`) from the pass-1 sub-types; `ctx.shaders` holds them.
        // 6c. Members of a set whose shader has member defaults are resolved again with the picks; then packing.
        //     A set that reads its fuzz map as the PBR fuzz texture (`pbr_read_fuzz`, Fuzz-1a) resolves its other
        //     members against a clone holding `f`, and its `set_resolved` reads a copy with `f`.
        let scope_root =
            project_root(req).or_else(|| req.inputs.first().filter(|p| p.is_dir()).cloned());
        let no_set = crate::sets::no_set_paths(&files, scope_root.as_deref(), &req.set_edits);
        let Grouping {
            pre_groups,
            file_scopes,
            hand,
            typed,
            grouped,
            joined,
            mut sets,
            explicit,
            stale_shaders,
            stale,
        } = if req.manual.is_some() {
            Grouping::default()
        } else {
            group_files(
                &GroupInputs {
                    req,
                    target,
                    rules: rules.as_deref(),
                    registry: &registry,
                    preset_id: &preset_id,
                    user_config: user_config.as_ref(),
                    project_config: project_config.as_ref(),
                    scope_root: scope_root.as_deref(),
                    no_set: &no_set,
                },
                &mut files,
            )?
        };
        let made = sets.clone();
        for s in &stale {
            rep.emit(
                None,
                None,
                EventKind::Warning(
                    Warning::new(
                        Code::SetEditStale,
                        format!("set edit skipped: {}", s.reason),
                    )
                    .with_data(serde_json::json!({ "edit": s.edit, "reason": s.reason })),
                ),
            );
        }
        let ctx = base_ctx(
            req,
            (target, rules.as_deref()),
            &registry,
            &preset_id,
            user_config.as_ref(),
            project_config.as_ref(),
            &file_scopes,
        );
        // Note HQ1: explicit paths are under the export folder, which may hold the output root.
        let paths_root = req.export_root.as_deref().unwrap_or(&req.output_root);
        let own_names = crate::sets::apply_output_paths(
            &mut files,
            scope_root.as_deref(),
            paths_root,
            &req.output_paths,
            &req.prefixed_outputs,
        );
        // Read by 3b too (CO102): a DDS at a packed output's explicit path is that output's earlier export.
        let packed_outputs =
            crate::sets::packed_outputs(&req.output_root, paths_root, &req.output_paths);
        // 3b, Note CO (the M9 fold): a generated member loses to a real map for its slot before duplicates and
        // pack planning see it, since a generated `_p` and a real `_p` share one output.
        let mut gen_replaced: Vec<SkippedFile> = vec![];
        let mut losers: BTreeSet<PathBuf> = BTreeSet::new();
        for (g, r) in crate::group::generated_losers(
            &sets,
            &files,
            registry.alias_table(),
            target,
            &packed_outputs,
            &file_scopes.own_diffuses,
        ) {
            let set = sets
                .iter_mut()
                .find(|s| s.members.contains(&g))
                .expect("a loser is a set member");
            if file_scopes.group(&set.key).is_some() {
                continue;
            }
            set.members.retain(|&i| i != g);
            let suffix_of = |i: usize| {
                let stem = files[i]
                    .rel
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                crate::group::split_suffix_with(&stem, registry.alias_table()).suffix
            };
            if let Some(sfx) = suffix_of(g) {
                if !set
                    .members
                    .iter()
                    .any(|&i| suffix_of(i).as_ref() == Some(&sfx))
                {
                    set.suffixes.remove(&sfx);
                }
            }
            let name = |i: usize| {
                files[i]
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
            };
            let dds = if files[r].kind == InputKind::Dds {
                " (a DDS: not written to the output unless DDS inputs are re-encoded)"
            } else {
                ""
            };
            losers.insert(files[g].path.clone());
            gen_replaced.push(SkippedFile {
                path: files[g].path.clone(),
                output: files[g].output.clone(),
                set: Some(set.key.clone()),
                code: Some(Code::GenReplaced),
                reason: format!("generated {} replaced by {}{dds}", name(g), name(r)),
            });
        }
        for f in &files {
            rep.emit_job(
                Some(&key(&f.output)),
                None,
                Some(&f.path),
                EventKind::FileDiscovered {
                    output: slash(&f.output),
                },
            );
        }
        let waits = waiting_images(&ctx, target, &sets, &files, &typed, &hand);
        // Note HF1: a no-set file writes nothing, so it blocks no same-named file.
        let counts = |f: &InputFile| {
            !losers.contains(&f.path)
                && !waits.contains(&f.path)
                && !no_set.contains(&f.path)
                && (f.kind != InputKind::Dds || reencodes(&ctx, f))
        };
        let mut dups = crate::group::duplicate_outputs_with(&files, counts);
        let mut plain_winners = BTreeMap::new();
        let changed = !req.also_paths_changed.is_empty() && !dups.is_empty();
        if let (Some(d), Some(root)) = (
            req.derive.as_ref().filter(|_| changed),
            scope_root.as_deref(),
        ) {
            let moved = crate::sets::changed_files(&files, root, &req.also_paths_changed);
            let members = crate::derive::plan::members(d);
            let kept = crate::derive::plan::kept_members(d);
            dups.retain_mut(|group| {
                if !group.iter().any(|i| moved.contains(i)) {
                    return true;
                }
                let plain = |i: usize| !members.contains(files[i].path.as_path());
                group.retain(|&i| plain(i) || kept.contains(files[i].path.as_path()));
                if group.len() < 2 {
                    return false;
                }
                // Keep every loser refused even when the plain file fails later. Two plain
                // files or two kept maps alone have no winner (VH6).
                let mut writers = group.iter().copied().filter(|&i| plain(i));
                if let (Some(winner), None) = (writers.next(), writers.next()) {
                    group.retain(|&i| i != winner);
                    plain_winners.extend(group.iter().map(|&i| (i, winner)));
                }
                true
            });
        }
        // Note GW1: two detail maps of one host write different files for one slot.
        let details = crate::group::duplicate_details(
            &sets,
            &files,
            registry.alias_table(),
            detail_host(&ctx, &files, &explicit),
            counts,
        );
        let mut dup_idx: BTreeSet<usize> = dups.iter().chain(&details).flatten().copied().collect();
        if let Some(groups) = &file_scopes.groups {
            dup_idx.extend(&groups.duplicates);
        }
        let mut req = req.clone();
        // A stored recipe may predate the mode change or the set edit that chose this group.
        if let (Some(_), Some(d)) = (&file_scopes.groups, &mut req.derive) {
            let grouped: BTreeSet<_> = sets
                .iter()
                .filter(|s| file_scopes.group(&s.key).is_some())
                .flat_map(|s| s.members.iter().map(|&i| &files[i].path))
                .collect();
            d.sets.retain(|s| {
                !s.members.iter().any(|p| grouped.contains(p))
                    && file_scopes
                        .group(&crate::sets::set_key(&req.output_root, &s.id))
                        .is_none()
            });
            d.drop.retain(|p| !grouped.contains(p));
            if d.sets.is_empty() && d.drop.is_empty() && d.left_out.ids.is_empty() {
                req.derive = None;
            }
        }
        req.use_installed_id(rules.as_deref());
        Ok(Prepared {
            req,
            registry: Arc::new(registry),
            user_config: user_config.map(Arc::new),
            project_config,
            target,
            rules,
            target_src,
            preset_id,
            files: Arc::new(files),
            pre_groups,
            grouped: Arc::new(grouped),
            joined: Arc::new(joined),
            made: Arc::new(made),
            sets: Arc::new(sets),
            explicit: Arc::new(explicit),
            stale_shaders: Arc::new(stale_shaders),
            no_set: Arc::new(no_set),
            file_scopes,
            hand: Arc::new(hand),
            typed: Arc::new(typed),
            dup_idx: Arc::new(dup_idx),
            plain_winners,
            details: Arc::new(details),
            gen_replaced: Arc::new(gen_replaced),
            packed_outputs: Arc::new(packed_outputs),
            own_names: Arc::new(own_names),
            outputs: found.outputs,
            unreadable,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// Fast re-plan Task 2: one `Prepared` planned twice gives the same plan and events, so `plan_sets` neither
    /// consumes nor changes what it borrows (the cloned `sets`).
    #[test]
    fn prepared_plans_twice_equal() {
        use crate::events::VecSink;
        use image::{ImageBuffer, Luma, Rgb};
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("in/textures/pbr");
        std::fs::create_dir_all(&dir).unwrap();
        ImageBuffer::from_fn(32, 32, |x, y| Rgb([(x * 7) as u8, (y * 5) as u8, 90]))
            .save(dir.join("iron.png"))
            .unwrap();
        for (name, v) in [("iron_roughness.png", 120u8), ("iron_ao.png", 200)] {
            ImageBuffer::from_fn(32, 32, |x, _| Luma([v.wrapping_add(x as u8)]))
                .save(dir.join(name))
                .unwrap();
        }
        let desc = crate::dds::DdsDesc {
            width: 4,
            height: 4,
            format: crate::config::Format::Rgba8,
            srgb: false,
            header: crate::dds::ResolvedHeader::Dx10,
        };
        let dds = crate::dds::dds_bytes(&desc, &[vec![0u8; 64]]).unwrap();
        std::fs::write(dir.join("plain.dds"), dds).unwrap();
        let mut req =
            BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
        req.recursive = true;
        let engine = Engine::new().unwrap();
        let cache = AnalysisCache::default();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(VecSink::default()), "t");
        let p = engine.prepare(&req, None, None, &rep).unwrap();
        let run = || {
            let sink = Arc::new(VecSink::default());
            let rep = Reporter::new(sink.clone(), "t");
            let plan = engine.plan_sets(&p, None, &rep, &cancel, &cache).unwrap().0;
            let events: Vec<Value> = sink
                .take()
                .into_iter()
                .map(|e| {
                    let mut v = serde_json::to_value(e).unwrap();
                    v.as_object_mut().unwrap().remove("ts");
                    v
                })
                .collect();
            (
                serde_json::to_value(&plan.jobs).unwrap(),
                format!("{:?}", plan.skipped),
                format!("{:?}", plan.failed),
                format!("{:?}", plan.helpers),
                events,
            )
        };
        let (a, b) = (run(), run());
        let jobs = a.0.as_array().unwrap();
        assert!(
            jobs.iter()
                .any(|j| j.get("pack").is_some_and(|v| !v.is_null())),
            "a packed job"
        );
        assert!(a.1.contains("InDdsSkipped"), "a DDS skip: {}", a.1);
        assert!(
            a.4.iter()
                .any(|e| e.to_string().contains("\"set_resolved\"")),
            "set_resolved events"
        );
        assert_eq!(a, b);
    }
}
