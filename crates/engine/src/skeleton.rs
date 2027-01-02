//! Fast re-plan (R2 §1, §2): the global half of the last full plan (`Prepared`), kept per session and patched for
//! changed `[files]` keys. A patch either names the sets those keys hit or says why a full plan is needed.
use crate::api::{
    check_file_overrides, drop_typed_roles, explicit_shaders, group_files, hand_role, is_typed,
    join_members, pre_edit_shaders, predict_suffixes, reencodes, set_is_pbr, skin_fuzz,
    waiting_images, EngineError, GroupInputs, Plan, Prepared, BV2_REASON,
};
use crate::config::Target;
use crate::cube::plan::face_tag;
use crate::discover::{apply_read_as, canonicalise_outputs, InputFile, InputKind};
use crate::group::{fold, split_suffix_with, TextureSet};
use crate::manifest::output_key;
use crate::overrides::{
    project_rel, FileScopes, KeyForms, Scope, SetOverride, RECIPE_FIELD, SUBTYPE_FIELD,
};
use crate::pack::plan::{key_clashes, key_refused, pack_keys, project_base, raw_role, set_edited};
use crate::policy::{subtype_override, JobStatus, ResolveCtx};
use crate::presets::ReadAs;
use crate::sets::{set_id, SetEdit};
use crate::shader::SetShader;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// Why an edit cannot be patched in: the caller plans in full.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NeedsFull(pub &'static str);

pub const NO_SKELETON: &str = "no skeleton";
pub const GLOBAL_CHANGE: &str = "global change";
pub const HITS_NOTHING: &str = "key hits no planned file";
pub const BAD_ENTRY: &str = "invalid [files] entry";
pub const REENCODE_CHANGE: &str = "reencode change";
pub const HELPER_ROLE_CHANGE: &str = "helper.role change";
pub const PBR_SUBTYPE: &str = "subtype on a PBR set member";
/// Fuzz-19: a sub-type edit in a set with a fuzz map can change how the set reads it (skin evidence, Fuzz-5).
pub const FUZZ_SUBTYPE: &str = "subtype in a set with a fuzz map";
pub const MEMBERSHIP_CHANGE: &str = "membership change";
/// A file moved in or out of the set of images that write nothing while another file folds to its output: which of
/// them is a duplicate changes (Note HE7).
pub const DUPLICATE_CHANGE: &str = "duplicate change";
pub const PBR_CHANGE: &str = "set PBR status change";
pub const PATCHED: &str = "patched skeleton";
/// A skipped setting of the edited config needs the user's choice (Note PV): the full plan says which.
pub const OPEN_CHOICE: &str = "open choice";
/// An Also export's derive step reads its PBR sets as a whole (`plan_derived`, `report_unread`).
pub const DERIVE: &str = "derive request";
/// The scope holds a set in a BV2 writer collision, or the partial writes an output another job writes.
pub const WRITER_CLASH: &str = "output writer clash";
/// A `packing.recipe` edit renames a packed output (and the GUI's output paths follow the suffix).
pub const RECIPE_CHANGE: &str = "packing.recipe change";
/// Note PY7: a type that makes a member a set's diffuse, or no longer one, can rename the set's packed outputs.
pub const DIFFUSE_CHANGE: &str = "diffuse type change";
/// The partial plan was cancelled: some scope sets have no jobs.
pub const CANCELLED: &str = "partial plan cancelled";

/// Note PY7: a packed output that is off is in no plan, so a partial can't see which entries it would read.
pub const ENABLED_CHANGE: &str = "packing.enabled change";

const ENABLED_FIELD: &str = "packing.enabled";

/// The packed-output suffixes a `[files]` key can name (`RecipeKind::suffix`).
pub const PACKED_SUFFIXES: [&str; 4] = ["rmaos", "rfaos", "p", "m"];

/// What [`Skeleton::regroup`] finds. The members of its sets are places in `files`, which are the same in every one
/// that comes from one skeleton.
#[derive(Debug, Clone, PartialEq)]
pub struct Regrouped {
    /// The project-relative path of each file, as on disk.
    pub files: Vec<String>,
    /// The `[files]` key, without its suffix, of a packed output that is named after each file.
    pub bases: Vec<String>,
    /// The same for a set that names its packed outputs after its own diffuse (Note PY7), by id.
    pub own: BTreeMap<String, String>,
    /// The automatic sets by id, before any set edit.
    pub auto: Vec<(String, TextureSet)>,
    /// Slot endings after regrouping, by on-disk file. A file can leave or join
    /// a group when the user changes even one other input name.
    pub group_endings: BTreeMap<String, String>,
    /// The sets by id.
    pub sets: Vec<(String, TextureSet)>,
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static GROUPINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The times this thread grouped every file for [`Skeleton::regroup`].
#[cfg(feature = "test-hooks")]
pub fn groupings() -> usize {
    GROUPINGS.get()
}

impl Regrouped {
    /// The `[files]` key, without its suffix, of the packed output of set `id` whose first source is `file`.
    pub fn packed_base(&self, id: &str, file: usize) -> &str {
        self.own.get(id).unwrap_or(&self.bases[file])
    }
}

#[derive(Clone)]
pub struct Skeleton {
    /// [`crate::api::BatchRequest::sig_without_files`] of the request it was planned with.
    pub(crate) req_sig: u64,
    pub(crate) prepared: Prepared,
    /// File index → index into `prepared.sets`; `u32::MAX` for a file in no set.
    pub(crate) set_of: Arc<Vec<u32>>,
    /// Lower-cased key form (each member's full and stem form, and the packed-output keys of each set that packs)
    /// → the sets it names.
    pub(crate) key_sets: Arc<HashMap<String, Vec<u32>>>,
    /// Sets whose `set_resolved` said `pbr` in the full plan.
    pub(crate) pbr_sets: Arc<BTreeSet<u32>>,
    /// Sets with a fuzz map (Fuzz-19): a member fuzz map image (`group::is_fuzz_map_image`), or a set
    /// that lists one, also shared in (`pack::plan::has_fuzz_map`, the gate the Advanced Skin evidence reads).
    pub(crate) fuzz_sets: Arc<BTreeSet<u32>>,
    /// Sets whose `set_resolved` read them with `f` in the full plan, from a fuzz map read as the PBR fuzz texture
    /// (Fuzz-1a, `api::pbr_read_fuzz`): the PBR check's clone gains it too.
    pub(crate) f_sets: Arc<BTreeSet<u32>>,
    /// A clone `patch` returned: never patched again.
    pub(crate) patched: bool,
    /// The partner groups [`Skeleton::scope`] closes over (set keys), built once per full plan.
    pub(crate) partners: Arc<Vec<BTreeSet<String>>>,
    /// Output key of each `Ready` job of the full plan → its set (index into `prepared.sets`).
    pub(crate) writers: Arc<HashMap<String, u32>>,
    /// [`crate::pack::plan::pack_keys`] of the full plan.
    pack_keys: Arc<HashMap<String, String>>,
    /// Keys of the sets in a BV2 writer collision of the full plan, winners and losers alike.
    pub(crate) clash_sets: Arc<BTreeSet<String>>,
    /// Two files fold to one output path: only then can which image writes nothing change a duplicate verdict.
    pub(crate) shared_output: bool,
}

impl Skeleton {
    /// The skeleton of a full plan: `prepared` as `plan` was planned from, `pbr` its PBR set keys and `f` the keys of
    /// its sets read with `f` (Fuzz-1a).
    pub(crate) fn new(
        prepared: Prepared,
        plan: &Plan,
        pbr: &BTreeSet<String>,
        f: &BTreeSet<String>,
    ) -> Skeleton {
        let mut set_of = vec![u32::MAX; prepared.files.len()];
        let mut key_sets: HashMap<String, Vec<u32>> = HashMap::new();
        let mut fuzz_sets: BTreeSet<u32> = BTreeSet::new();
        let mut add = |form: String, s: u32| {
            let v = key_sets.entry(form).or_default();
            if !v.contains(&s) {
                v.push(s);
            }
        };
        let by_key: HashMap<&str, u32> = prepared
            .sets
            .iter()
            .enumerate()
            .map(|(i, s)| (s.key.as_str(), i as u32))
            .collect();
        for (si, set) in prepared.sets.iter().enumerate() {
            if crate::pack::plan::has_fuzz_map(set) {
                fuzz_sets.insert(si as u32);
            }
            for &m in &set.members {
                set_of[m] = si as u32;
                let file = &prepared.files[m];
                if crate::group::is_fuzz_map_image(file) {
                    fuzz_sets.insert(si as u32);
                }
                if let Some(f) = prepared.file_scopes.forms_of(file) {
                    add(f.full.clone(), si as u32);
                    if let Some(s) = &f.stem {
                        add(s.clone(), si as u32);
                    }
                }
            }
        }
        // A packed output's key (`dir/x_rmaos`) names no real file: every recipe suffix on its base names its set,
        // since a recipe edit can change which one is built.
        if let Some(root) = prepared.file_scopes.root.as_deref() {
            for j in &plan.jobs {
                let (Some(pk), Some(&si)) = (&j.pack, by_key.get(j.set_key.as_str())) else {
                    continue;
                };
                let virt = InputFile {
                    path: crate::pack::plan::name_path(j).to_path_buf(),
                    rel: format!("{}.dds", crate::pack::plan::files_stem(j, pk.kind)).into(),
                    game_path: String::new(),
                    output: j.output.clone(),
                    kind: InputKind::Image,
                    real_rel: None,
                };
                let stem = project_rel(root, &virt).and_then(|r| KeyForms::of(&r).stem);
                if matches!(pk.kind, crate::pack::RecipeKind::Group { .. }) {
                    if let Some(key) = stem {
                        add(key, si);
                    }
                    continue;
                }
                let tail = format!("_{}", pk.kind.suffix());
                if let Some(base) = stem.as_deref().and_then(|s| s.strip_suffix(&tail)) {
                    for sfx in PACKED_SUFFIXES {
                        add(format!("{base}_{sfx}"), si);
                    }
                }
            }
        }
        let indices = |keys: &BTreeSet<String>| {
            keys.iter()
                .filter_map(|k| by_key.get(k.as_str()).copied())
                .collect()
        };
        let (pbr_sets, f_sets) = (indices(pbr), indices(f));
        let root = &prepared.req.output_root;
        let writers: HashMap<String, u32> = plan
            .jobs
            .iter()
            .filter(|j| matches!(j.status, JobStatus::Ready))
            .filter_map(|j| {
                Some((
                    output_key(root, &j.output),
                    *by_key.get(j.set_key.as_str())?,
                ))
            })
            .collect();
        let mut clash_sets = BTreeSet::new();
        for s in plan
            .skipped
            .iter()
            .filter(|s| s.reason.starts_with(BV2_REASON))
        {
            clash_sets.extend(s.set.clone());
            if let Some(&w) = writers.get(&output_key(root, &s.output)) {
                clash_sets.insert(prepared.sets[w as usize].key.clone());
            }
        }
        // The refused output's key is not in `plan`, so every set that packs plans in full while there is such a clash.
        if plan.jobs.iter().any(key_refused) {
            let packs = (plan.jobs.iter()).filter(|j| j.pack.is_some() || key_refused(j));
            clash_sets.extend(packs.map(|j| j.set_key.clone()));
        }
        let pack_keys = pack_keys(&prepared.req, &plan.jobs);
        let mut outs = HashSet::new();
        let shared_output = !prepared.files.iter().all(|f| outs.insert(fold(&f.output)));
        Skeleton {
            shared_output,
            req_sig: prepared.req.sig_without_files(),
            partners: Arc::new(partner_groups(&prepared)),
            prepared,
            set_of: Arc::new(set_of),
            key_sets: Arc::new(key_sets),
            pbr_sets: Arc::new(pbr_sets),
            fuzz_sets: Arc::new(fuzz_sets),
            f_sets: Arc::new(f_sets),
            patched: false,
            writers: Arc::new(writers),
            pack_keys: Arc::new(pack_keys),
            clash_sets: Arc::new(clash_sets),
        }
    }

    /// Whether `plan` (a partial over `scope`) writes an output another job writes in the next full plan: twice
    /// itself, or one the last full plan wrote from a set outside the scope (BV2, which a partial does not run). The same
    /// for a `[files]` key of a packed output (Note PY7).
    pub(crate) fn writer_clash(&self, scope: &BTreeSet<String>, plan: &Plan) -> bool {
        let root = &self.prepared.req.output_root;
        let req = &self.prepared.req;
        let mut keys = pack_keys(req, &plan.jobs).into_keys();
        if keys.any(|k| (self.pack_keys.get(&k)).is_some_and(|set| !scope.contains(set)))
            || !key_clashes(req, &plan.jobs, |_| true).is_empty()
        {
            return true;
        }
        let mut seen = BTreeSet::new();
        plan.jobs
            .iter()
            .filter(|j| matches!(j.status, JobStatus::Ready))
            .any(|j| {
                let k = output_key(root, &j.output);
                let outside = self
                    .writers
                    .get(&k)
                    .is_some_and(|&w| !scope.contains(&self.prepared.sets[w as usize].key));
                outside || !seen.insert(k)
            })
    }

    /// [`Skeleton::patch`] on the session's skeleton, checked against the current request's signature first.
    pub fn patch_sig(
        skel: Option<&Skeleton>,
        req_sig: u64,
        changed: &[(String, Option<toml::Table>)],
    ) -> Result<(Skeleton, BTreeSet<String>), NeedsFull> {
        let s = skel.ok_or(NeedsFull(NO_SKELETON))?;
        if s.req_sig != req_sig {
            return Err(NeedsFull(GLOBAL_CHANGE));
        }
        s.patch(changed)
    }

    /// A clone with each `(key, entry)` set in its `[files]` layer (`None` removes the key), and the keys of the
    /// sets those keys hit. `NeedsFull` when an edit could change membership, outputs or duplicates (R2 §2).
    /// Checks, first hit wins: a patched skeleton; per key, a key that hits nothing, then a bad entry; per hit file, a
    /// `reencode` change, then a `helper.role` change, then a diffuse type change in a set the set edits changed; the
    /// membership joins; a sub-type edit in a set with a fuzz map; a sub-type edit on a PBR set's member; a hit set
    /// whose PBR status flips.
    pub fn patch(
        &self,
        changed: &[(String, Option<toml::Table>)],
    ) -> Result<(Skeleton, BTreeSet<String>), NeedsFull> {
        // The GUI sends every key changed since the full plan, so a patch always starts from a full plan's skeleton
        // (`key_sets` and `pbr_sets` are only right for that one).
        if self.patched {
            return Err(NeedsFull(PATCHED));
        }
        let p = &self.prepared;
        let mut next = self.clone();
        next.patched = true;
        let mut hit_sets: BTreeSet<u32> = BTreeSet::new();
        let mut hit_files: BTreeSet<usize> = BTreeSet::new();
        let mut subtype_sets: BTreeSet<u32> = BTreeSet::new();
        let mut packing_changed = None;
        for (key, entry) in changed {
            let sets = self
                .key_sets
                .get(&key.to_lowercase())
                .ok_or(NeedsFull(HITS_NOTHING))?;
            // The entry as `ConfigFile::files` holds it: once, for the layer and both documents.
            let value = entry
                .as_ref()
                .map(serde_json::to_value)
                .transpose()
                .map_err(|_| NeedsFull(BAD_ENTRY))?;
            let n = &mut next.prepared;
            n.file_scopes
                .set_entry(key, value.as_ref())
                .map_err(|_| NeedsFull(BAD_ENTRY))?;
            if let Some(codes) = n.req.file_allow.get(key) {
                n.file_scopes
                    .allow
                    .entry(key.clone())
                    .or_default()
                    .extend(codes.iter().copied());
                n.file_scopes.rebuild_keys();
            }
            // shortcut: the [files] documents, the request and file_scopes (all but the shared `forms`) are copied
            // whole on every patch, since patch writes them; upgrade when a re-plan of a project with a large [files]
            // table shows them in the allocation profile.
            // Keep the documents in step with the layer, as a fresh `prepare` would read them.
            for doc in [
                n.project_config.as_mut(),
                n.req.project_config_inline.as_mut(),
            ]
            .into_iter()
            .flatten()
            {
                match &value {
                    Some(v) => doc.files.insert(key.clone(), v.clone()),
                    None => doc.files.remove(key),
                };
            }
            let values = |ovs: &[SetOverride], field: &str| -> Vec<serde_json::Value> {
                ovs.iter()
                    .filter(|o| o.field == field && matches!(&o.scope, Scope::Path(k) if k == key))
                    .map(|o| o.value.clone())
                    .collect()
            };
            let differs = |field| {
                values(&p.file_scopes.overrides, field) != values(&n.file_scopes.overrides, field)
            };
            for (field, why) in [
                (RECIPE_FIELD, RECIPE_CHANGE),
                (ENABLED_FIELD, ENABLED_CHANGE),
            ] {
                if differs(field) {
                    packing_changed.get_or_insert(why);
                }
            }
            if differs(SUBTYPE_FIELD) {
                subtype_sets.extend(sets.iter().copied());
            }
            hit_sets.extend(sets.iter().copied());
            for &s in sets {
                for &m in &p.sets[s as usize].members {
                    if p.file_scopes
                        .forms_of(&p.files[m])
                        .is_some_and(|f| f.matches(key))
                    {
                        hit_files.insert(m);
                    }
                }
            }
        }

        // A value the full plan's up-front checks refuse (a wrong type, say) is that plan's config error, not a partial.
        let edited: Vec<&SetOverride> = next
            .prepared
            .file_scopes
            .overrides
            .iter()
            .filter(|o| matches!(&o.scope, Scope::Path(k) if changed.iter().any(|(c, _)| c == k)))
            .collect();
        check_file_overrides(&next.prepared, &edited).map_err(|_| NeedsFull(BAD_ENTRY))?;
        // What the edits change per hit file, under the old and the new layer (`prepare`'s own rules).
        let mut typed = (*p.typed).clone();
        {
            let (old_ctx, new_ctx) = (p.ctx(), next.prepared.ctx());
            for &i in &hit_files {
                let f = &p.files[i];
                if f.kind == InputKind::Dds && reencodes(&old_ctx, f) != reencodes(&new_ctx, f) {
                    return Err(NeedsFull(REENCODE_CHANGE));
                }
                let hand = hand_role(&new_ctx, f);
                if hand != p.hand[i] {
                    return Err(NeedsFull(HELPER_ROLE_CHANGE));
                }
                let set = p.sets.get(self.set_of[i] as usize);
                if set.is_some_and(|s| set_edited(s, &p.joined)) {
                    let other = |ctx: &ResolveCtx| {
                        subtype_override(ctx, f).is_some_and(|st| !st.is_diffuse())
                    };
                    let stem = f.rel.file_stem().unwrap_or_default().to_string_lossy();
                    let split = split_suffix_with(&stem, p.registry.alias_table());
                    if matches!(split.suffix.as_deref(), None | Some("d"))
                        && other(&old_ctx) != other(&new_ctx)
                    {
                        return Err(NeedsFull(DIFFUSE_CHANGE));
                    }
                }
                let slot = set.and_then(|s| p.file_scopes.bindings(&s.key)?.slot(f));
                let now_typed =
                    is_typed(&new_ctx, f, hand) || (slot.is_some() && raw_role(f).is_some());
                // An unclaimed ingredient can become a real map (or vice versa), changing
                // which groups fit, including sets that previously matched none.
                if now_typed != typed.contains(&i)
                    && p.rules.as_ref().is_some_and(|r| !r.endings.is_empty())
                {
                    return Err(NeedsFull(MEMBERSHIP_CHANGE));
                }
                if now_typed {
                    typed.insert(i);
                } else {
                    typed.remove(&i);
                }
            }
            // Note HE7: which images write nothing (`prepare`'s `waiting_images`) decides the duplicates. Run it on
            // the old and the new state over every set, so a skin `_f` (no `typed` flip), or a neighbour's edit
            // that unmakes the skin set, is seen too; a file that moved in or out and shares an output with
            // another file changes that pair's verdict.
            if self.shared_output {
                let mut sets = p.sets.to_vec();
                for s in typed
                    .symmetric_difference(&p.typed)
                    .map(|&i| self.set_of[i])
                    .filter(|&s| s != u32::MAX)
                    .collect::<BTreeSet<u32>>()
                {
                    refresh_suffixes(&mut sets[s as usize], &p.files, &typed);
                }
                let old_waits =
                    waiting_images(&old_ctx, p.target, &p.sets, &p.files, &p.typed, &p.hand);
                let new_waits =
                    waiting_images(&new_ctx, p.target, &sets, &p.files, &typed, &p.hand);
                if p.files.iter().any(|f| {
                    old_waits.contains(&f.path) != new_waits.contains(&f.path)
                        && p.files
                            .iter()
                            .any(|g| g.path != f.path && fold(&g.output) == fold(&f.output))
                }) {
                    return Err(NeedsFull(DUPLICATE_CHANGE));
                }
            }
            // Membership check: rerun `prepare`'s joins on its grouping under the new layer; any set whose members
            // differ from the kept joins means a full plan. All sets, since a join reaches its partner by key.
            let mut joined = p.grouped.to_vec();
            drop_typed_roles(&mut joined, &p.files, &typed);
            let explicit = pre_edit_shaders(&next.prepared.req, &joined);
            // This is the pre-edit join. Skin and detail checks must not see the final picks either.
            let final_groups = next.prepared.file_scopes.groups.take();
            join_members(
                &mut joined,
                &p.files,
                p.registry.alias_table(),
                &next.prepared.ctx(),
                &p.hand,
                &explicit,
                p.pre_groups
                    .as_ref()
                    .map(|held| move |key: &str| held.groups.contains_key(key)),
            );
            if let Some(picks) = &p.pre_groups {
                picks.join_extras(&mut joined, &p.files, p.registry.alias_table());
            }
            next.prepared.file_scopes.groups = final_groups;
            let same = |a: &TextureSet, b: &TextureSet| {
                a.key == b.key && a.members == b.members && a.shared_skin == b.shared_skin
            };
            if joined.len() != p.joined.len()
                || !joined.iter().zip(p.joined.iter()).all(|(a, b)| same(a, b))
            {
                return Err(NeedsFull(MEMBERSHIP_CHANGE));
            }
        }
        // Fuzz-19: a sub-type is skin evidence for a set with a fuzz map (Fuzz-5), so it can change the set's reading.
        if p.target == Target::Cs && subtype_sets.iter().any(|s| self.fuzz_sets.contains(s)) {
            return Err(NeedsFull(FUZZ_SUBTYPE));
        }
        // DECISIONS P1: a PBR member's sub-type moves the GUI's output paths, which the request carries.
        if p.target == Target::Cs && subtype_sets.iter().any(|s| self.pbr_sets.contains(s)) {
            return Err(NeedsFull(PBR_SUBTYPE));
        }
        // The suffixes of the sets whose `typed` members changed: every raw role back, then `prepare`'s drop.
        let n = &mut next.prepared;
        let changed: Vec<usize> = typed.symmetric_difference(&n.typed).copied().collect();
        // Note HH1: and the sets that share a changed file.
        let sharing = (0..n.sets.len())
            .filter(|&s| n.sets[s].shares.iter().any(|i| changed.contains(i)))
            .map(|s| s as u32);
        let flipped: BTreeSet<u32> = changed
            .iter()
            .map(|&i| self.set_of[i])
            .chain(sharing)
            .filter(|&s| s != u32::MAX)
            .collect();
        n.typed = Arc::new(typed);
        for s in flipped {
            if n.file_scopes.group(&n.sets[s as usize].key).is_some() {
                continue;
            }
            refresh_suffixes(
                &mut Arc::make_mut(&mut n.sets)[s as usize],
                &n.files,
                &n.typed,
            );
        }
        // A hit set whose PBR status flips moves output paths too (P1); decided as `set_resolved` decides it.
        let ctx = n.ctx();
        for &s in &hit_sets {
            let mut set = n.sets[s as usize].clone();
            let (explicit, _) = explicit_shaders(&n.req, std::slice::from_ref(&set));
            let complex = explicit
                .get(&set.key)
                .is_some_and(|s| *s == crate::shader::Shader::ComplexMaterial);
            if ctx.files.group(&set.key).is_some() {
                continue;
            }
            let skin_fuzz = skin_fuzz(&ctx, &set, &n.files);
            predict_suffixes(
                &mut set, skin_fuzz, n.target, complex, &n.files, &n.typed, &n.hand,
            );
            // Fuzz-1a: the `f` the full plan's `set_resolved` read. Only on this clone: in `n.sets` it would reach the
            // partial's pass 1. Edits that change the reading plan in full already (FUZZ_SUBTYPE and the joins).
            if self.f_sets.contains(&s) {
                set.suffixes.insert("f".into());
            }
            if set_is_pbr(n.target, &set, &n.files).is_some_and(|b| b != self.pbr_sets.contains(&s))
            {
                return Err(NeedsFull(PBR_CHANGE));
            }
        }
        // Last, so the more specific reasons above win (a recipe that unmakes skin is a membership change).
        if let Some(why) = packing_changed {
            return Err(NeedsFull(why));
        }
        let keys = hit_sets
            .iter()
            .map(|&s| p.sets[s as usize].key.clone())
            .collect();
        Ok((next, keys))
    }

    /// The sets a full plan would make of this skeleton's files with `inputs`, `set_edits` and `set_shaders` in place of
    /// its request's. It reads no disk, and groups nothing when they are its request's.
    pub fn regroup(
        &self,
        inputs: &BTreeMap<String, ReadAs>,
        set_edits: Vec<SetEdit>,
        set_shaders: BTreeMap<String, SetShader>,
    ) -> Result<Regrouped, EngineError> {
        let p = &self.prepared;
        let own = p.project_config.as_ref().map(|c| &c.inputs);
        if own.map_or(inputs.is_empty(), |own| own == inputs)
            && p.req.set_edits == set_edits
            && p.req.set_shaders == set_shaders
        {
            let (joined, made) = (p.joined.to_vec(), p.made.to_vec());
            return Ok(self.regrouped(&p.files, joined, made, &p.file_scopes));
        }
        #[cfg(feature = "test-hooks")]
        GROUPINGS.set(GROUPINGS.get() + 1);
        let mut req = p.req.clone();
        req.set_edits = set_edits;
        req.set_shaders = set_shaders;
        let aliases = p.registry.alias_table();
        let root = p.file_scopes.root.as_deref();
        let mut files: Vec<InputFile> = p
            .files
            .iter()
            .map(|f| f.as_found(&req.output_root))
            .collect();
        if let Some(root) = root {
            apply_read_as(&mut files, root, &req.output_root, inputs);
        }
        canonicalise_outputs(&mut files, aliases);
        let g = group_files(
            &GroupInputs {
                req: &req,
                target: p.target,
                rules: p.rules.as_deref(),
                registry: &p.registry,
                preset_id: &p.preset_id,
                user_config: p.user_config.as_deref(),
                project_config: p.project_config.as_ref(),
                scope_root: root,
                no_set: &crate::sets::no_set_paths(&files, root, &req.set_edits),
            },
            &mut files,
        )?;
        Ok(self.regrouped(&files, g.joined, g.sets, &g.file_scopes))
    }

    fn regrouped(
        &self,
        files: &[InputFile],
        joined: Vec<TextureSet>,
        sets: Vec<TextureSet>,
        scopes: &FileScopes,
    ) -> Regrouped {
        let root = scopes.root.as_deref();
        let id = |key: &str| set_id(&self.prepared.req.output_root, key);
        let named = |sets: Vec<TextureSet>| sets.into_iter().map(|s| (id(&s.key), s)).collect();
        let rel = |f| root.and_then(|r| project_rel(r, f)).unwrap_or_default();
        let rels: Vec<String> = files.iter().map(rel).collect();
        let own = scopes.own_diffuses.iter();
        let mut group_endings = BTreeMap::new();
        if scopes.groups.is_some() {
            for set in &sets {
                if let Some(g) = scopes.bindings(&set.key) {
                    for (&tail, &i) in &g.loose {
                        group_endings.insert(rels[i].clone(), tail.to_owned());
                    }
                    for &i in &set.members {
                        if let Some(slot) = g.slot(&files[i]) {
                            group_endings.insert(rels[i].clone(), slot.suffix.clone());
                        }
                    }
                }
            }
        }
        Regrouped {
            group_endings,
            bases: rels
                .iter()
                .zip(files)
                .map(|(r, f)| project_base(r, f))
                .collect(),
            own: own
                .map(|(key, f)| (id(key), project_base(&rel(f), f)))
                .collect(),
            files: rels,
            auto: named(joined),
            sets: named(sets),
        }
    }

    /// `hit` closed under the partners of R2 §2, repeated until nothing new is added: the sets of one cube (and a
    /// set writing the merged cube's output, `plan_cubes`' clash check), a borrowed normal's owner and every borrower,
    /// and the shared-roughness sets. The `_wet` and helper joins are not partners: `patch` refuses a membership change.
    pub fn scope(&self, hit: &BTreeSet<String>) -> BTreeSet<String> {
        let mut scope = hit.clone();
        loop {
            let before = scope.len();
            for g in self.partners.iter() {
                if g.iter().any(|k| scope.contains(k)) {
                    scope.extend(g.iter().cloned());
                }
            }
            if scope.len() == before {
                return scope;
            }
        }
    }
}

/// A set whose `typed` members changed: every raw role back, then `prepare`'s drop.
fn refresh_suffixes(set: &mut TextureSet, files: &[InputFile], typed: &BTreeSet<usize>) {
    let roles: Vec<String> = set
        .members
        .iter()
        .chain(&set.shares)
        .filter_map(|&i| raw_role(&files[i]).map(|r| r.id().to_owned()))
        .collect();
    set.suffixes.extend(roles);
    drop_typed_roles(std::slice::from_mut(set), files, typed);
}

/// [`Skeleton::scope`]'s partner groups (set keys; a set may sit in several).
fn partner_groups(p: &Prepared) -> Vec<BTreeSet<String>> {
    let root = &p.req.output_root;
    let mut groups: Vec<BTreeSet<String>> = vec![];
    // Cube: `plan_cubes` groups face jobs by (folded output folder, base minus the face tag). Any sub-type, since
    // an edit can make or unmake a face; an untagged output named like the base clashes with the merged cube.
    let mut cube: HashMap<(String, String), (bool, BTreeSet<String>)> = HashMap::new();
    for set in p.sets.iter() {
        if p.file_scopes.group(&set.key).is_some() {
            continue;
        }
        for &m in &set.members {
            let out = &p.files[m].output;
            let Some(stem) = out.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let (base, tagged) = match face_tag(stem) {
                Some((b, _)) => (b, true),
                None => (stem, false),
            };
            let dir = fold(out.parent().unwrap_or(std::path::Path::new("")));
            let g = cube.entry((dir, base.to_lowercase())).or_default();
            g.0 |= tagged;
            g.1.insert(set.key.clone());
        }
    }
    groups.extend(
        cube.into_values()
            .filter(|(tagged, keys)| *tagged && keys.len() > 1)
            .map(|(_, keys)| keys),
    );
    // A borrowed normal: the owner and all its borrowers (`plan_bakes`' `lent` reads every borrower).
    let mut owners: HashMap<String, BTreeSet<String>> = HashMap::new();
    for (b, o) in &p.req.borrowed_normal {
        let o = crate::sets::set_key(root, o);
        owners
            .entry(o.clone())
            .or_insert_with(|| BTreeSet::from([o]))
            .insert(crate::sets::set_key(root, b));
    }
    groups.extend(owners.into_values());
    let shared: BTreeSet<String> = p
        .req
        .shared_roughness
        .iter()
        .map(|id| crate::sets::set_key(root, id))
        .collect();
    if !shared.is_empty() {
        groups.push(shared);
    }
    for group in &p.req.shared_roughness_groups {
        let ids = std::iter::once(&group.producer)
            .chain(group.users.keys())
            .chain(group.users.values().flatten().map(|(owner, _)| owner));
        groups.push(ids.map(|id| crate::sets::set_key(root, id)).collect());
    }
    // Note HH1: a set that shares helpers and the own set of each.
    for set in p.sets.iter().filter(|s| !s.shares.is_empty()) {
        let mut g = BTreeSet::from([set.key.clone()]);
        g.extend(
            p.sets
                .iter()
                .filter(|o| o.members.iter().any(|m| set.shares.contains(m)))
                .map(|o| o.key.clone()),
        );
        groups.push(g);
    }
    groups
}

#[cfg(test)]
#[path = "../tests/common/fast_fixture.rs"]
mod fast_fixture;

#[cfg(test)]
mod tests {
    use super::fast_fixture::{fast_fixture, with_entry};
    use super::*;
    use crate::api::{BatchRequest, CancelToken, Engine};
    use crate::events::{NullSink, Reporter};
    use crate::session::AnalysisCache;
    use std::sync::Arc;

    fn prepare(req: &BatchRequest) -> Prepared {
        let rep = Reporter::new(Arc::new(NullSink), "t");
        Engine::new()
            .unwrap()
            .prepare(req, None, None, &rep)
            .unwrap()
    }

    fn skeleton(req: &BatchRequest) -> Skeleton {
        let rep = Reporter::new(Arc::new(NullSink), "t");
        let (plan, p, pbr, f) = Engine::new()
            .unwrap()
            .plan_full(
                req,
                &rep,
                &CancelToken::default(),
                &AnalysisCache::default(),
            )
            .unwrap();
        Skeleton::new(p, &plan, &pbr, &f)
    }

    fn table(s: &str) -> toml::Table {
        toml::from_str(s).unwrap()
    }

    /// The set ids (`dir/x`) `key` names.
    fn ids(s: &Skeleton, key: &str) -> Vec<String> {
        let root = &s.prepared.req.output_root;
        let mut v: Vec<String> = s
            .key_sets
            .get(&key.to_lowercase())
            .into_iter()
            .flatten()
            .map(|&i| crate::sets::set_id(root, &s.prepared.sets[i as usize].key))
            .collect();
        v.sort();
        v
    }

    fn set_ids(s: &Skeleton, keys: &BTreeSet<String>) -> Vec<String> {
        keys.iter()
            .map(|k| crate::sets::set_id(&s.prepared.req.output_root, k))
            .collect()
    }

    /// The `[files]` layer and grouping a patch must leave as a fresh `prepare` of the edited request does.
    fn layer(p: &Prepared) -> String {
        format!(
            "{:?}",
            (
                &p.file_scopes.overrides,
                &p.file_scopes.allow,
                &p.sets,
                &p.typed,
                &p.hand,
                &p.project_config,
                &p.req.project_config_inline,
            )
        )
    }

    /// `s` regrouped as `req` asks is what a plan of `req` makes: the same automatic sets, and the same sets less the
    /// generated maps that lose to a real one, which leave theirs after the edits.
    fn regroups_as(s: &Skeleton, req: &BatchRequest) -> Regrouped {
        let inputs = &req.project_config_inline.as_ref().unwrap().inputs;
        let ask = |s: &Skeleton| s.regroup(inputs, req.set_edits.clone(), req.set_shaders.clone());
        let before = groupings();
        let got = ask(s).unwrap();
        let grouped = groupings() - before;
        // The plan of `req` has them already, a generated map that loses included.
        assert_eq!(ask(&skeleton(req)).unwrap(), got);
        assert_eq!(groupings() - before, grouped, "nothing is grouped again");
        let p = prepare(req);
        let root = p.file_scopes.root.as_deref().unwrap();
        let rels: Vec<_> = p
            .files
            .iter()
            .map(|f| project_rel(root, f).unwrap())
            .collect();
        assert_eq!(got.files, rels);
        let named = |sets: &[TextureSet]| -> Vec<_> {
            let id = |s: &TextureSet| set_id(&req.output_root, &s.key);
            sets.iter().map(|s| (id(s), s.clone())).collect()
        };
        assert_eq!(got.auto, named(&p.joined));
        let lost = |i: &usize| p.gen_replaced.iter().any(|g| g.path == p.files[*i].path);
        let members = |sets: &[(String, TextureSet)]| -> Vec<_> {
            let kept = |s: &TextureSet| s.members.iter().copied().filter(|i| !lost(i)).collect();
            sets.iter()
                .map(|(id, s)| (id.clone(), kept(s), s.shares.clone()))
                .collect::<Vec<(String, Vec<usize>, Vec<usize>)>>()
        };
        assert_eq!(members(&got.sets), members(&named(&p.sets)));
        got
    }

    #[test]
    fn regroup_makes_the_sets_of_a_plan() {
        let fx = fast_fixture();
        // A generated map that loses to a real one: it leaves its set after the grouping.
        let at = fx.req.inputs[0].join("dir");
        for name in ["a_p.png", "a_p_generated.png"] {
            std::fs::copy(at.join("a.png"), at.join(name)).unwrap();
        }
        assert_eq!(prepare(&fx.req).gen_replaced.len(), 1, "premise");
        let read_as = |req: &mut BatchRequest, key: &str, path: &str| {
            let config = req.project_config_inline.as_mut().unwrap();
            config
                .inputs
                .insert(key.into(), ReadAs { path: path.into() });
        };
        // The plan's own names and paths: what `prepare` wrote into the files must not be read again.
        let mut req = fx.req.clone();
        read_as(&mut req, "dir/d.png", "dir/moved.png");
        read_as(&mut req, "dir/d_n", "dir/moved_n");
        let explicit = crate::sets::OutputKey::File("dir/a.png".into());
        req.output_paths.insert(explicit, "elsewhere/x.dds".into());
        let s = skeleton(&req);
        let same = regroups_as(&s, &req);
        assert!(same.auto.iter().any(|(id, _)| id == "dir/moved"), "premise");
        let d = same.files.iter().position(|f| f == "dir/d_n.png");
        assert_eq!(same.packed_base("dir/moved", d.unwrap()), "dir/moved");

        // Other ones: an alias gone, `x_detail` beside set `b`, a landscape path, and an edit and a shader for ids that
        // only the new names make.
        let mut next = fx.req.clone();
        read_as(&mut next, "dir/a.png", "dir/b_detail.png");
        read_as(&mut next, "dir/q.png", "textures/landscape/o_detail.png");
        for f in ["", "_sk", "_wet"] {
            read_as(
                &mut next,
                &format!("dir/h{f}.png"),
                &format!("dir/cave{f}.png"),
            );
        }
        next.set_edits.push(SetEdit::Rename {
            from: "dir/cave".into(),
            to: "dir/grotto".into(),
        });
        next.set_shaders.insert(
            "dir/grotto".into(),
            crate::shader::Shader::AdvancedSkin.into(),
        );
        let other = regroups_as(&s, &next);
        let set = |id: &str| {
            let at = other.sets.iter().find(|(i, _)| i == id);
            let set = &at.unwrap_or_else(|| panic!("{id}")).1;
            let name = |i: &usize| other.files[*i].clone();
            set.members.iter().map(name).collect::<Vec<_>>()
        };
        assert!(set("dir/b").contains(&"dir/a.png".into()));
        assert_eq!(set("textures/landscape/o"), ["dir/q.png"]);
        assert!(set("dir/grotto").contains(&"dir/h_sk.png".into()));
    }

    #[test]
    fn key_sets_cover_forms() {
        let fx = fast_fixture();
        let s = skeleton(&fx.req);
        for (key, want) in [
            ("dir/a_n.png", "dir/a"),
            ("DIR/A_N", "dir/a"),
            ("dir/e_p", "dir/e"),
            ("dir/e_rmaos", "dir/e"),
            ("dir/h_rmaos", "dir/h"),
            ("dir/b_mask", "dir/b"),
            ("dir/b_mask.png", "dir/b"),
            ("dir/k.png", "dir/j"),
            ("dir/h_wet", "dir/h"),
            ("dir/f", "dir/f"),
            ("dir/f.dds", "dir/f"),
            ("dir/q_p", "dir/q"),
        ] {
            assert_eq!(ids(&s, key), vec![want.to_string()], "{key}");
        }
        assert!(ids(&s, "dir/zzz.png").is_empty());
        // `g.png` and `g.tga` share one stem and one set.
        assert_eq!(ids(&s, "dir/g"), vec!["dir/g".to_string()]);
        let a = s
            .prepared
            .sets
            .iter()
            .position(|t| t.key.ends_with("/dir/a"))
            .unwrap() as u32;
        assert!(s.pbr_sets.contains(&a), "set a is PBR");
        let q = s
            .prepared
            .sets
            .iter()
            .position(|t| t.key.ends_with("/dir/q"))
            .unwrap() as u32;
        assert!(!s.pbr_sets.contains(&q), "set q is not PBR");
        for (i, f) in s.prepared.files.iter().enumerate() {
            // A generated loser is in no set.
            let Some(si) = Some(s.set_of[i]).filter(|&x| x != u32::MAX) else {
                continue;
            };
            let si = si as usize;
            assert!(
                s.prepared.sets[si].members.contains(&i),
                "{}",
                f.path.display()
            );
        }
    }

    #[test]
    fn patch_scopes_alpha_edit() {
        let fx = fast_fixture();
        let s = skeleton(&fx.req);
        let t = table("alpha.policy = \"cutout\"");
        let (next, hit) = s.patch(&[("dir/a.png".into(), Some(t.clone()))]).unwrap();
        assert_eq!(set_ids(&s, &hit), vec!["dir/a".to_string()]);
        assert_eq!(
            layer(&next.prepared),
            layer(&prepare(&with_entry(&fx.req, "dir/a.png", Some(&t))))
        );
        assert_eq!(next.req_sig, s.req_sig);
        // The index stays exact after the patch.
        assert!(next.prepared.file_scopes.keys.is_some());
    }

    /// Removing a key, and a raw map's sub-type flipping it to an ordinary file and back, patch to what a fresh
    /// `prepare` builds (`typed`, suffixes). Each step patches a skeleton of a full plan, never a patched one.
    #[test]
    fn patch_matches_fresh_prepare() {
        let fx = fast_fixture();
        let s = skeleton(&fx.req);
        let (next, hit) = s.patch(&[("dir/c_px".into(), None)]).unwrap();
        assert_eq!(set_ids(&s, &hit), vec!["dir/c_px".to_string()]);
        let removed = with_entry(&fx.req, "dir/c_px", None);
        assert_eq!(layer(&next.prepared), layer(&prepare(&removed)));

        let t = table("subtype = \"diffuse\"");
        let (typed, hit) = s
            .patch(&[("dir/q_height.png".into(), Some(t.clone()))])
            .unwrap();
        assert_eq!(set_ids(&s, &hit), vec!["dir/q".to_string()]);
        let edited = with_entry(&fx.req, "dir/q_height.png", Some(&t));
        let fresh = prepare(&edited);
        assert_ne!(fresh.typed, s.prepared.typed, "the edit types q_height");
        assert_eq!(layer(&typed.prepared), layer(&fresh));
        // And back, from the edited project's own full plan: the role returns to the set's suffixes.
        let (back, _) = skeleton(&edited)
            .patch(&[("dir/q_height.png".into(), None)])
            .unwrap();
        assert_eq!(layer(&back.prepared), layer(&s.prepared));
    }

    /// Note LH5: a patch shares what it does not write and leaves the session's skeleton as it was, also when it
    /// rewrites a set's suffixes (the q_height edit types a member). `layer` includes `sets`.
    #[test]
    fn a_patch_leaves_the_kept_skeleton_as_it_was() {
        let fx = fast_fixture();
        let s = skeleton(&fx.req);
        let before = (
            layer(&s.prepared),
            format!("{:?}", (&s.set_of, &s.pbr_sets, &s.fuzz_sets, &s.f_sets)),
        );
        let t = table("subtype = \"diffuse\"");
        let (next, _) = s
            .patch(&[("dir/q_height.png".into(), Some(t.clone()))])
            .unwrap();
        assert_ne!(
            layer(&next.prepared),
            before.0,
            "the edit changes the patched copy"
        );
        let after = (
            layer(&s.prepared),
            format!("{:?}", (&s.set_of, &s.pbr_sets, &s.fuzz_sets, &s.f_sets)),
        );
        assert_eq!(after, before, "the kept skeleton is unchanged");
        assert!(!s.patched && next.patched);
        assert!(Arc::ptr_eq(&s.prepared.files, &next.prepared.files));
        assert!(Arc::ptr_eq(&s.prepared.grouped, &next.prepared.grouped));
        assert!(Arc::ptr_eq(&s.key_sets, &next.key_sets));
    }

    /// Minor 7: a file name with upper-case letters is hit by its lower-cased and its exact-case key.
    #[test]
    fn mixed_case_names_are_hit_by_any_case() {
        let fx = fast_fixture();
        let s = skeleton(&fx.req);
        for key in [
            "dir/MixedCase.png",
            "dir/mixedcase.png",
            "dir/MixedCase",
            "DIR/MIXEDCASE",
        ] {
            assert_eq!(ids(&s, key), vec!["dir/mixedcase".to_string()], "{key}");
        }
        let t = table("alpha.policy = \"cutout\"");
        let (next, hit) = s
            .patch(&[("dir/MixedCase.png".into(), Some(t.clone()))])
            .unwrap();
        assert_eq!(set_ids(&s, &hit), vec!["dir/mixedcase".to_string()]);
        assert_eq!(
            layer(&next.prepared),
            layer(&prepare(&with_entry(
                &fx.req,
                "dir/MixedCase.png",
                Some(&t)
            )))
        );
    }

    /// Minor 8, Note DT31: all six cube faces in one call scope the six face sets.
    #[test]
    fn one_patch_of_six_cube_faces_scopes_six_sets() {
        let fx = fast_fixture();
        let s = skeleton(&fx.req);
        let t = table("subtype = \"cubemap\"\nalpha.policy = \"cutout\"");
        let faces = ["px", "nx", "py", "ny", "pz", "nz"];
        let changed: Vec<(String, Option<toml::Table>)> = faces
            .iter()
            .map(|f| (format!("dir/c_{f}"), Some(t.clone())))
            .collect();
        let (next, hit) = s.patch(&changed).unwrap();
        let mut want: Vec<String> = faces.iter().map(|f| format!("dir/c_{f}")).collect();
        want.sort();
        assert_eq!(set_ids(&s, &hit), want);
        let mut edited = fx.req.clone();
        for (k, e) in &changed {
            edited = with_entry(&edited, k, e.as_ref());
        }
        assert_eq!(layer(&next.prepared), layer(&prepare(&edited)));
    }

    #[test]
    fn patch_needs_full_for() {
        let fx = fast_fixture();
        let s = skeleton(&fx.req);
        let one = |key: &str, entry: Option<&str>| {
            s.patch(&[(key.to_string(), entry.map(table))])
                .err()
                .map(|e| e.0)
        };
        assert_eq!(
            one("dir/f.dds", Some("reencode = true")),
            Some(REENCODE_CHANGE)
        );
        assert_eq!(one("dir/b_mask", None), Some(HELPER_ROLE_CHANGE));
        assert_eq!(
            one("dir/b.png", Some("helper.role = \"opacity\"")),
            Some(HELPER_ROLE_CHANGE)
        );
        // Without the recipe `h` is no longer Advanced skin, so `h_wet` would leave its set.
        assert_eq!(one("dir/h_rmaos", None), Some(MEMBERSHIP_CHANGE));
        // Typing both raw maps leaves `h` nothing to pack `_rfaos` from: no longer skin, `h_wet` leaves.
        let diffuse = table("subtype = \"diffuse\"");
        assert_eq!(
            s.patch(&[
                ("dir/h_roughness.png".into(), Some(diffuse.clone())),
                ("dir/h_ao.png".into(), Some(diffuse.clone())),
            ])
            .err(),
            Some(NeedsFull(MEMBERSHIP_CHANGE))
        );
        // Untyped, `q_rough` makes `q` pack `_rmaos`: the set turns PBR, which moves output paths (Note P1).
        assert_eq!(one("dir/q_rough", None), Some(PBR_CHANGE));
        // A patched skeleton is never patched again.
        let (patched, _) = s
            .patch(&[("dir/a.png".into(), Some(table("alpha.policy = \"cutout\"")))])
            .unwrap();
        assert_eq!(
            patched
                .patch(&[("dir/b.png".into(), Some(table("alpha.policy = \"cutout\"")))])
                .err(),
            Some(NeedsFull(PATCHED))
        );
        assert_eq!(
            one("dir/a.png", Some("subtype = \"diffuse\"")),
            Some(PBR_SUBTYPE)
        );
        assert_eq!(
            one("dir/zzz.png", Some("alpha.policy = \"cutout\"")),
            Some(HITS_NOTHING)
        );
        assert_eq!(one("dir/a.png", Some("no_such = 1")), Some(BAD_ENTRY));
        let sig = fx.req.sig_without_files();
        assert_eq!(
            Skeleton::patch_sig(None, sig, &[]).err(),
            Some(NeedsFull(NO_SKELETON))
        );
        let mut global = fx.req.clone();
        global.target = Some(Target::Vanilla.into());
        assert_eq!(
            Skeleton::patch_sig(Some(&s), global.sig_without_files(), &[]).err(),
            Some(NeedsFull(GLOBAL_CHANGE))
        );
        assert!(Skeleton::patch_sig(Some(&s), sig, &[]).is_ok());
    }

    /// Note HG2: a shader choice that makes a colourless set shared changes no member, only the flag, and still plans
    /// in full. A request's shader choice is part of its signature, so this edits the kept request as a patch would
    /// see it after a shader change.
    // Defensive: this builds a state no user path reaches (a real shader change is GLOBAL_CHANGE) and pins the flag
    // clause in `same`.
    #[test]
    fn a_shader_edit_that_makes_a_shared_set_needs_a_full_plan() {
        let fx = fast_fixture();
        for f in ["w_normal", "w_sk"] {
            image::RgbImage::new(16, 16)
                .save(fx.dir.path().join(format!("in/dir/{f}.png")))
                .unwrap();
        }
        let s = skeleton(&fx.req);
        let mut shaded = s.clone();
        shaded
            .prepared
            .req
            .set_shaders
            .insert("dir/w".into(), crate::shader::Shader::AdvancedSkin.into());
        assert_eq!(
            shaded
                .patch(&[(
                    "dir/w_sk.png".into(),
                    Some(table("alpha.policy = \"cutout\""))
                )])
                .err(),
            Some(NeedsFull(MEMBERSHIP_CHANGE))
        );
        // Without the choice the same edit patches.
        assert!(s
            .patch(&[(
                "dir/w_sk.png".into(),
                Some(table("alpha.policy = \"cutout\""))
            )])
            .is_ok());
    }

    /// Note HG2: a file patch reruns the joins, so it resolves a renamed host's shader as `prepare` does, and it keeps
    /// the flag `prepare` set after set edits. Without the first it asks for a full plan on every edit.
    #[test]
    fn a_file_patch_keeps_a_renamed_or_created_host_shared() {
        use crate::sets::SetEdit;
        let host = |edits: Vec<SetEdit>, key: &str| {
            let mut fx = fast_fixture();
            for f in ["w_normal", "w_sk", "w_wet"] {
                image::RgbImage::new(16, 16)
                    .save(fx.dir.path().join(format!("in/dir/{f}.png")))
                    .unwrap();
            }
            fx.req
                .set_shaders
                .insert("dir/y".into(), crate::shader::Shader::AdvancedSkin.into());
            fx.req.set_edits = edits;
            let s = skeleton(&fx.req);
            let (next, _) = s
                .patch(&[(
                    format!("dir/{key}.png"),
                    Some(table("alpha.policy = \"cutout\"")),
                )])
                .unwrap_or_else(|e| panic!("{e:?}"));
            let y = next
                .prepared
                .sets
                .iter()
                .find(|t| t.key.ends_with("/dir/y"))
                .expect("set y");
            assert!(y.shared_skin, "{y:?}");
        };
        let rename = SetEdit::Rename {
            from: "dir/w".into(),
            to: "dir/y".into(),
        };
        host(vec![rename], "w_sk");
        let mut created = vec![SetEdit::Create {
            set: "dir/y".into(),
        }];
        created.extend(["w_normal", "w_sk"].map(|f| SetEdit::Move {
            file: format!("dir/{f}.png"),
            to: "dir/y".into(),
        }));
        host(created, "w_sk");
    }

    #[test]
    fn sig_ignores_only_the_files_table() {
        let fx = fast_fixture();
        let sig = fx.req.sig_without_files();
        let edited = with_entry(
            &fx.req,
            "dir/a.png",
            Some(&table("alpha.policy = \"cutout\"")),
        );
        assert_eq!(edited.sig_without_files(), sig);
        let mut r = fx.req.clone();
        r.plan_progress = Some(Default::default());
        assert_eq!(r.sig_without_files(), sig, "live counters are not an input");
        let mut r = fx.req.clone();
        r.set_edits.clear();
        assert_ne!(r.sig_without_files(), sig);
        let mut r = fx.req.clone();
        r.project_config_inline.as_mut().unwrap().preset = Some("cs-quality".into());
        assert_ne!(r.sig_without_files(), sig);
    }

    /// Minor 4: equal requests built in different insertion orders sign equally.
    #[test]
    fn sig_ignores_insertion_order() {
        let fx = fast_fixture();
        let build = |order: &[usize]| {
            let mut r = fx.req.clone();
            let entries = [
                ("dir/a.png", crate::codes::Code::InDuplicate),
                ("dir/b.png", crate::codes::Code::InDdsSkipped),
                ("dir/c_px", crate::codes::Code::InDuplicate),
            ];
            for &i in order {
                let (k, c) = entries[i];
                r.file_allow.entry(k.into()).or_default().insert(c);
                r.pinned_files.insert(k.into());
                r.set_shaders
                    .insert(format!("set{i}"), crate::shader::Shader::Pbr.into());
            }
            let text = if order[0] == 0 {
                "[defaults]\nmips.filter = \"kaiser\"\nalpha.policy = \"cutout\"\n"
            } else {
                "[defaults]\nalpha.policy = \"cutout\"\nmips.filter = \"kaiser\"\n"
            };
            r.project_config_inline = Some(crate::presets::ConfigFile::parse(text, "t").unwrap());
            r
        };
        assert_eq!(
            build(&[0, 1, 2]).sig_without_files(),
            build(&[2, 1, 0]).sig_without_files()
        );
    }

    #[test]
    fn session_keeps_the_skeleton_of_its_last_full_plan() {
        let fx = fast_fixture();
        let session = crate::session::Session::new().unwrap();
        assert!(session.skeleton().is_none());
        let rep = Reporter::new(Arc::new(NullSink), "t");
        session
            .plan_and_keep(fx.req.clone(), &rep, &CancelToken::default())
            .unwrap();
        let s = session.skeleton().expect("a full plan stores its skeleton");
        assert_eq!(s.req_sig, fx.req.sig_without_files());
        assert!(!s.key_sets.is_empty());
    }

    /// Note FL3: a partial whose plan writes one output twice, or writes one a set outside its scope wrote in the
    /// last full plan, needs the full plan. No `[files]` edit the patch lets through moves an output (a cube face's
    /// edit pulls in the set its merged output meets), so the plan is edited by hand here.
    #[test]
    fn writer_clash_catches_a_new_collision() {
        let fx = fast_fixture();
        let session = crate::session::Session::new().unwrap();
        let rep = Reporter::new(Arc::new(NullSink), "t");
        let full = session
            .plan_and_keep(fx.req.clone(), &rep, &CancelToken::default())
            .unwrap();
        let s = session.skeleton().unwrap();
        let ready = |p: &Plan| {
            p.jobs
                .iter()
                .filter(|j| matches!(j.status, JobStatus::Ready) && !j.set_key.is_empty())
                .cloned()
                .collect::<Vec<_>>()
        };
        let jobs = ready(&full);
        let (a, b) = (
            &jobs[0],
            jobs.iter().find(|j| j.set_key != jobs[0].set_key).unwrap(),
        );
        let scope = |j: &crate::policy::ResolvedJob| BTreeSet::from([j.set_key.clone()]);
        let mut plan = full;
        plan.jobs = vec![a.clone()];
        assert!(!s.writer_clash(&scope(a), &plan), "its own output");
        plan.jobs = vec![a.clone(), a.clone()];
        assert!(s.writer_clash(&scope(a), &plan), "twice itself");
        let mut moved = a.clone();
        moved.output = b.output.clone();
        plan.jobs = vec![moved];
        assert!(
            s.writer_clash(&scope(a), &plan),
            "b's output, b out of scope"
        );
    }

    /// Note HH: the fixture with `n_ao` (a member of set `n`) shared into set `d`.
    fn with_share(req: &BatchRequest) -> BatchRequest {
        let mut r = req.clone();
        r.set_edits.push(crate::sets::SetEdit::Share {
            file: "dir/n_ao.png".into(),
            to: "dir/d".into(),
        });
        r
    }

    #[test]
    fn a_shared_helper_makes_its_sets_partners() {
        let fx = fast_fixture();
        let key = |id: &str| crate::sets::set_key(&fx.req.output_root, id);
        let hit = BTreeSet::from([key("dir/n")]);
        assert!(!skeleton(&fx.req).scope(&hit).contains(&key("dir/d")));
        assert!(skeleton(&with_share(&fx.req))
            .scope(&hit)
            .contains(&key("dir/d")));
    }

    #[test]
    fn a_patch_on_a_shared_helper_matches_fresh_prepare() {
        let fx = fast_fixture();
        let req = with_share(&fx.req);
        let s = skeleton(&req);
        let t = table("helper.invert = true");
        let (next, hit) = s
            .patch(&[("dir/n_ao.png".into(), Some(t.clone()))])
            .unwrap();
        assert_eq!(set_ids(&s, &hit), vec!["dir/n".to_string()]);
        let edited = with_entry(&req, "dir/n_ao.png", Some(&t));
        assert_eq!(layer(&next.prepared), layer(&prepare(&edited)));
    }
}
