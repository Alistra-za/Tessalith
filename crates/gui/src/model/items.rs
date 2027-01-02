//! What the columns show, built from a plan and its events (M3a spec §2.2–2.3).
use super::helpers::{fill_text, target_file};
use engine::api::Plan;
use engine::codes::{Code, Severity, Warning};
use engine::config::{AlphaPolicy, Subtype, Target};
use engine::discover::{InputFile, InputKind};
use engine::events::{EngineEvent, EventKind, RecipeReport};
use engine::helper::report::HelperReport;
use engine::helper::FillTarget;
use engine::manifest::output_key;
use engine::overrides::project_rel;
use engine::pack::plan::{files_stem, name_path, refused_name};
use engine::pack::RecipeKind;
use engine::policy::{near_binary, JobStatus, Need, ResolvedJob, SourceStamp};
use engine::session::{Session, Thumbnail};
use engine::suggest::suggest_alpha;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Image,
    Packed,
    Dds,
    /// Note DY16: a helper file (AO, masks, layers…): a row under the tiles, never a tile.
    Helper,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemStatus {
    Ready,
    /// Unresolved or blocked: the amber border (M3a spec §2.2).
    NeedsDecision,
    Error(Vec<Code>),
    Failed(String),
    Skipped(String),
    /// A raw map consumed by a recipe: the packed output's job key.
    PackedInto(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Subtype {
        suggested: Option<Subtype>,
    },
    AlphaMeaning,
    /// A single image that is not six faces, a cross or a strip (`Need::CubeLayout`); its only answer is a sub-type.
    NotACubeSource,
    Acknowledge(Code),
    /// Note JF3: a blocking code that `allow` cannot clear ([`ack_clears`]). The question names the change that
    /// ends it, never Acknowledge; a type the mode does not have offers the type picker.
    Change(Code),
}

/// Note JF3: offer Acknowledge only for a block the engine can lift.
pub use engine::policy::allow_lifts as ack_clears;

#[derive(Debug, Clone)]
pub struct TextureItem {
    /// Optional target slot, including its sources and kept DDS inputs.
    pub extra: Option<usize>,
    /// The `[files]` key: project-relative, packed outputs without extension.
    pub key: String,
    /// The output key (`""` when the item has no output).
    pub job_key: String,
    /// A kept DDS's game path (`Plan::kept_dds`), as it has no job to say it; `None` for every other item.
    pub game_path: Option<String>,
    pub kept_map: Option<engine::shader::MemberMap>,
    pub input: PathBuf,
    /// The file name shown under the thumbnail (packed: `<stem>.<recipe>`).
    pub name: String,
    pub set_key: Option<String>,
    pub kind: ItemKind,
    pub job: Option<ResolvedJob>,
    pub status: ItemStatus,
    pub decisions: Vec<Decision>,
    pub warnings: Vec<Warning>,
    pub thumb: Option<std::sync::Arc<Thumbnail>>,
    /// The cached analysis, check stats included (DECISIONS Note CL); `None` for skipped, failed and packed-source
    /// items.
    pub analysis: Option<std::sync::Arc<engine::analyse::Analysis>>,
    /// Note PP: for a normal with a flow packed into it, the analysis of the normal's own file, which its checks read
    /// (`checks::texture_checks`); `None` for every other item.
    pub source_normal: Option<std::sync::Arc<engine::analyse::Analysis>>,
    /// Note NC5: the source facts the BC6H lock reads (`fields::format_option_lock`), from the same cache entry as
    /// `analysis`; `None` wherever `analysis` is, and for a derived job.
    pub source: Option<engine::image::SourceInfo>,
    pub changed_on_disk: bool,
    /// The files, with the stamps the plan took, of the jobs whose items have this one's key and so aren't listed: two
    /// packed outputs can share one.
    pub other_sources: Vec<(PathBuf, Option<SourceStamp>)>,
    /// DDS inputs and loose ingredients have no job of their own. Their tile
    /// images use this stamp to reject a stale reply from the thumbnail worker.
    pub stamp: Option<SourceStamp>,
    /// Note DY16: the engine's report for a `Helper` item.
    pub helper: Option<std::sync::Arc<HelperReport>>,
    /// Note GY5: the job waits for a type (`ResolvedJob::waits_for_type`); alone in its set, it has no set card.
    pub waiting: bool,
    /// Note RJ4: the engine could not load this source file, which is why the item is `Failed`.
    pub unreadable: bool,
    pub(super) recipe_names: Option<std::sync::Arc<engine::pack::plan::RecipeNames>>,
}

impl TextureItem {
    /// Sidecars, records and mesh lookups read only the built-in shader's maps.
    pub(super) fn shader_map(&self) -> bool {
        self.extra.is_none()
            && self.job.as_ref().is_none_or(|j| {
                !j.profile.subtype.is_custom()
                    && j.shader
                        .as_ref()
                        .is_none_or(|p| p.shader.builtin().is_some())
            })
    }

    pub(super) fn shader_job(&self) -> Option<&ResolvedJob> {
        self.job.as_ref().filter(|_| self.shader_map())
    }

    pub(super) fn extra_tail<'a>(&self, m: &super::AppModel, stem: &'a str) -> Option<&'a str> {
        let slot = m.target_rules.as_ref()?.extras.get(self.extra?)?;
        let matches = |suffix: &str| {
            stem.get(stem.len().checked_sub(suffix.len())?..)
                .filter(|end| end.eq_ignore_ascii_case(suffix))
        };
        slot.ingredients()
            .filter_map(matches)
            .chain(matches(&slot.suffix))
            .max_by_key(|tail| tail.len())
    }

    pub(super) fn recipe_base(&self) -> Option<&str> {
        self.recipe_names
            .as_ref()
            .map(|n| n.entry_base.as_str())
            .or_else(|| self.key.strip_suffix("_rmaos"))
            .or_else(|| self.key.strip_suffix("_rfaos"))
    }

    /// An item with no job, set, thumbnail, analysis, stamp or helper report, and nothing decided or warned.
    pub(super) fn inert(
        key: String,
        input: PathBuf,
        name: String,
        kind: ItemKind,
        status: ItemStatus,
    ) -> TextureItem {
        TextureItem {
            extra: None,
            key,
            job_key: String::new(),
            game_path: None,
            kept_map: None,
            input,
            name,
            set_key: None,
            kind,
            job: None,
            status,
            decisions: vec![],
            warnings: vec![],
            thumb: None,
            analysis: None,
            source_normal: None,
            source: None,
            changed_on_disk: false,
            other_sources: vec![],
            stamp: None,
            helper: None,
            waiting: false,
            unreadable: false,
            recipe_names: None,
        }
    }

    /// A DDS input kept as it is, copied and never encoded again (Note FI3). `ItemKind::Dds` is only built for a
    /// skipped DDS, which has no job; a DDS encoded again (`reencode = true`) is an `Image` item with a job. The job
    /// test states the rule and does not change the answer today.
    pub fn kept_dds(&self) -> bool {
        self.kind == ItemKind::Dds && self.job.is_none()
    }

    /// The thumbnail's alpha is data (a packed map's specular) or absent from the output, never opacity: the tile
    /// draws it opaque. A colour map (Blend, Cutout, CutoutBlend) and a non-packed item with no job keep their transparency.
    pub fn alpha_is_data(&self) -> bool {
        self.kind == ItemKind::Packed
            || (self.kind != ItemKind::Dds && self.stamp.is_some())
            || self.job.as_ref().is_some_and(|j| {
                matches!(
                    j.profile.alpha.policy,
                    AlphaPolicy::Data | AlphaPolicy::Remove
                )
            })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SetItem {
    pub group_slots: Option<std::sync::Arc<std::collections::HashMap<PathBuf, usize>>>,
    pub key: String,
    /// Item keys.
    pub members: Vec<String>,
    pub recipes: Vec<RecipeReport>,
    /// `Plan::rfaos_inherited` names this set.
    pub rfaos_inherited: bool,
    pub pbr: bool,
    /// M6: the engine's shader pick and the set's SHADER-* warnings (`SetResolved`).
    pub shader: Option<engine::shader::ShaderPick>,
    pub warnings: Vec<Warning>,
}

/// A plan job kept before item keys are de-duplicated, including packs hidden by a shared first source.
#[derive(Debug, Clone)]
pub struct Producer {
    pub kind: Option<super::sets::SlotKind>,
    pub ready: bool,
    pub output: PathBuf,
    pub sources: Vec<String>,
    pub game_key: Option<String>,
    pub output_key: engine::sets::OutputKey,
    /// A packed name, including a refused recipe's claim. Only packed() outputs are inputs.
    pub(super) virtual_key: Option<String>,
    game_path: String,
}

impl Producer {
    pub(super) fn project(&mut self, m: &super::AppModel, roots: &[PathBuf; 2]) {
        // A displaced pack can land under textures/pbr without an entry in slot_paths.
        let landed = roots
            .iter()
            .find_map(|root| self.output.strip_prefix(root).ok())
            .map(|rel| super::txst_map::game_key(&rel.to_string_lossy()))
            .filter(|path| path.starts_with("textures/"));
        self.game_key = super::sets::projected_job_slot(
            m,
            roots,
            &self.output,
            landed.as_deref().unwrap_or(&self.game_path),
            Some(&self.output_key),
        )
        .map(|path| path.to_ascii_lowercase());
    }

    pub(super) fn packed(&self) -> bool {
        matches!(self.output_key, engine::sets::OutputKey::Packed { .. })
    }
}

/// The usable `packing.recipe` entries of a plan request: packed name (lower case, no extension) -> spelling -> value.
pub type Recipes = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Debug, Clone)]
pub struct PlanView {
    /// Of the request this plan was made from, set by the worker that made it.
    pub recipes: Recipes,
    pub producers: BTreeMap<String, Vec<Producer>>,
    pub input_count: usize,
    pub target: Target,
    pub rules: Option<std::sync::Arc<engine::target_file::TargetRules>>,
    /// The preset the batch resolved from (the request, the configs, or the target's default).
    pub preset_id: String,
    /// `(id, file)` of every user preset the plan's registry loaded.
    pub user_presets: Vec<(String, String)>,
    /// The plan registry's suffix aliases (the table the engine grouped with), for reading kept members by name.
    pub suffix_aliases: std::collections::BTreeMap<String, String>,
    /// `(file, reason)` of every user preset file the plan skipped (CFG-PRESET-SKIPPED).
    pub skipped_user_presets: Vec<(String, String)>,
    /// Note PV: the plan's CFG-SKIPPED data: what the user config, the presets and a preset that isn't there leave out.
    pub skipped: Vec<engine::config_clean::Skipped>,
    /// Note FC3 (Y4): the batch's IN-UNREADABLE warnings (entries the discovery skipped).
    pub unreadable: Vec<Warning>,
    pub layout_warning: Option<Warning>,
    pub skipped_sources: Option<String>,
    pub items: Vec<TextureItem>,
    pub sets: Vec<SetItem>,
    pub unmatched: Vec<String>,
    /// The full plan's CFG-KEY-IGNORED warnings (Note NQ9); the model logs them to Messages when they change.
    pub ignored_keys: Vec<Warning>,
    /// The export folder the plan ran with: set keys are under it (audit 08c-3).
    pub output_root: PathBuf,
    /// `old_names::planned` of a full plan; empty in a partial one, which moves no path.
    pub planned: std::sync::Arc<std::collections::HashSet<String>>,
    /// Note SQ: of a full plan; `None` in a partial one.
    pub print: Option<std::sync::Arc<engine::print::PlanPrint>>,
}

/// The `[files]` key of a path under `root` (DECISIONS N2).
pub(crate) fn key_of(root: &Path, path: &Path) -> String {
    let f = InputFile {
        path: path.to_path_buf(),
        rel: PathBuf::from(path.file_name().unwrap_or_default()),
        game_path: String::new(),
        output: PathBuf::new(),
        kind: InputKind::Image,
        real_rel: None,
    };
    project_rel(root, &f).unwrap_or_else(|| path.to_string_lossy().replace('\\', "/"))
}

/// The file name of a `[files]` key or a game path, without its folders (either separator).
pub(crate) fn key_file_name(key: &str) -> &str {
    key.rsplit(['/', '\\']).next().unwrap_or(key)
}

/// A packed job's key: the folder of its name (`name_path`) plus the stem of its own output name (`files_stem`, Note HS2),
/// without extension (as the engine scopes `[files]`; an output path does not change it).
fn packed_key(root: &Path, job: &ResolvedJob, kind: RecipeKind) -> String {
    let named = key_of(root, name_path(job));
    let dir = named
        .rsplit_once('/')
        .map_or(String::new(), |(d, _)| format!("{d}/"));
    format!("{dir}{}", files_stem(job, kind))
}

/// The file name a packed output with item key `key` also has for the engine's `[files]` match (`pack::plan::virtual_input`):
/// the key with its first source's extension.
pub(crate) fn virtual_key(key: &str, job: &ResolvedJob) -> String {
    match job.game_path.rsplit_once('.') {
        Some((_, ext)) => format!("{key}.{ext}"),
        None => key.to_string(),
    }
}

pub fn decisions_of(job: &ResolvedJob) -> Vec<Decision> {
    let mut out = vec![];
    if let JobStatus::Unresolved { needs, .. } = &job.status {
        for n in needs {
            out.push(match n {
                Need::Subtype => Decision::Subtype {
                    suggested: job.suggestions.first().map(|s| s.subtype),
                },
                Need::AlphaMeaning => Decision::AlphaMeaning,
                Need::CubeLayout => Decision::NotACubeSource,
            });
        }
    }
    // Note FM35: while the alpha is asked, its type answers LOSS-ALPHA-DATA too (Remove is an explicit drop, any other
    // type is kept), so that code is no second question. Once asked and answered it can come back for a format that
    // cannot store the type, and is then its own Acknowledge.
    let alpha_asked = out.contains(&Decision::AlphaMeaning);
    let type_asked = out
        .iter()
        .any(|d| matches!(d, Decision::Subtype { .. } | Decision::NotACubeSource));
    for w in &job.warnings {
        let merged = alpha_asked && w.code == Code::LossAlphaData;
        if w.severity == Severity::Blocking && w.code != Code::SugLowConfidence && !merged {
            // Note JF3: Acknowledge only where it ends the block. A type the mode does not have is answered by the
            // type question when that is asked already, so it is no second one.
            if ack_clears(job, w.code) {
                out.push(Decision::Acknowledge(w.code));
            } else if !(type_asked && w.code == Code::CfgUnavailable) {
                out.push(Decision::Change(w.code));
            }
        }
    }
    out
}

/// Note FM35: the type the alpha question opens on, for an item that asks it. A mesh's alpha property settles the
/// question in the engine (such an item is Ready, never asked), so this is always the engine's proposal.
pub fn alpha_asked(item: &TextureItem) -> Option<AlphaPolicy> {
    let job = item
        .job
        .as_ref()
        .filter(|_| item.decisions.contains(&Decision::AlphaMeaning))?;
    let proposed = item
        .analysis
        .as_deref()
        .and_then(|a| suggest_alpha(job.profile.subtype, a.alpha, near_binary(a)));
    Some(proposed.map_or(job.profile.alpha.policy, |p| p.0))
}

/// Note DY16: where a helper went, from the engine's report: "fills RMAOS R, D alpha" or "not used: <reason>".
pub fn helper_target_text(h: &HelperReport) -> String {
    target_line(h, "not used", |_, t| fill_text(t))
}

/// Note JW7: the trailing helper tile keeps "unused" in its accessible name and hover.
pub fn helper_tag_text(h: &HelperReport) -> String {
    target_line(h, "unused", |_, t| fill_text(t))
}

/// Note HP: `helper_target_text` with the file after each fill ("fills RMAOS R  x_rmaos, D alpha  x").
pub fn helper_target_files(h: &HelperReport, tails: super::sets::Tails) -> String {
    target_line(h, "not used", |h, t| {
        format!("{}  {}", fill_text(t), target_file(h, t, tails))
    })
}

/// Note HH7: for a helper its own set leaves out but a sharing set uses, the base names of the sets it lands in
/// ("stone, slab"); `None` otherwise, also when a set shares it but none uses it (that one is "not used").
pub fn used_by(h: &HelperReport) -> Option<String> {
    let bases: Vec<&str> = h
        .used_by
        .iter()
        .map(|k| k.rsplit(['/', '\\']).next().unwrap_or(k))
        .collect();
    (h.fills.is_empty() && !bases.is_empty()).then(|| bases.join(", "))
}

/// `word` describes a helper that fills nothing ("not used", or "unused" on a set card).
fn target_line(
    h: &HelperReport,
    word: &str,
    one: impl Fn(&HelperReport, FillTarget) -> String,
) -> String {
    if let Some(sets) = used_by(h) {
        return format!("used by {sets}");
    }
    if h.fills.is_empty() {
        return match h.not_used.as_deref().filter(|r| !r.is_empty()) {
            Some(r) => format!("{word}: {r}"),
            None => word.to_string(),
        };
    }
    let to: Vec<String> = h.fills.iter().map(|t| one(h, *t)).collect();
    format!("fills {}", to.join(", "))
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

impl PlanView {
    pub fn build(plan: &Plan, events: &[EngineEvent], session: &Session, root: &Path) -> PlanView {
        let out_root = &plan.request.output_root;
        let mut items = vec![];
        let mut producers = BTreeMap::<String, Vec<Producer>>::new();
        // Note DY16: a file with a helper report is one Helper item; its own raw job and its pack-source item are not.
        let helper_paths: std::collections::HashSet<&Path> =
            plan.helpers.iter().map(|h| h.path.as_path()).collect();
        let mut helper_warnings: BTreeMap<&Path, Vec<Warning>> = BTreeMap::new();
        // Note HF1 (GY1 guard): a no-set file never waits for a type, so no question, set or count is made of it.
        // The engine keeps it waiting (a suggestion there would be recorded into `[files]`) and never writes it.
        let mut refused_inputs = Vec::new();
        let mut ingredients = std::collections::HashMap::new();
        for job in &plan.jobs {
            let recipe = job.displayed_pack();
            let packed = recipe.is_some();
            let key = if let Some(pk) = recipe {
                packed_key(root, job, pk.kind)
            } else {
                key_of(root, &job.input)
            };
            let producer_key = match recipe {
                Some(pack) => engine::sets::OutputKey::Packed {
                    set: engine::sets::set_id(out_root, &job.set_key),
                    suffix: pack.kind.suffix().into(),
                },
                None => engine::sets::OutputKey::File(key.clone()),
            };
            producers
                .entry(job.set_key.clone())
                .or_default()
                .push(Producer {
                    kind: super::sets::job_slot(job),
                    ready: matches!(job.status, JobStatus::Ready),
                    output: job.output.clone(),
                    sources: recipe.map_or_else(
                        || vec![key.clone()],
                        |p| p.sources.iter().map(|s| key_of(root, &s.path)).collect(),
                    ),
                    output_key: producer_key,
                    virtual_key: if packed {
                        Some(virtual_key(&key, job))
                    } else {
                        refused_name(job).map(|p| key_of(root, &p))
                    },
                    game_path: job.game_path.clone(),
                    game_key: None,
                });
            if matches!(job.status, JobStatus::PackingInput { .. })
                && helper_paths.contains(job.input.as_path())
            {
                // Kept on the helper's item, so PACK-UNUSED-INPUT still reaches Problems.
                helper_warnings
                    .entry(job.input.as_path())
                    .or_default()
                    .extend(job.warnings.iter().cloned());
                continue;
            }
            let status = match &job.status {
                JobStatus::Ready => ItemStatus::Ready,
                JobStatus::Unresolved { .. } | JobStatus::Blocked { .. } => {
                    ItemStatus::NeedsDecision
                }
                JobStatus::Error { codes } => ItemStatus::Error(codes.clone()),
                JobStatus::PackingInput { role } => {
                    ItemStatus::Skipped(format!("raw {} map, not packed", role.id()))
                }
            };
            let name = if packed {
                job.output
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            } else if job.cube.as_ref().is_some_and(|c| c.sources.len() == 6) {
                format!(
                    "{} (6 faces)",
                    job.output.file_stem().unwrap_or_default().to_string_lossy()
                )
            } else {
                file_name(&job.input)
            };
            let kind = if packed {
                ItemKind::Packed
            } else {
                ItemKind::Image
            };
            items.push(TextureItem {
                job_key: output_key(out_root, &job.output),
                extra: job.offer.extra,
                set_key: Some(job.set_key.clone()),
                decisions: decisions_of(job),
                warnings: job.warnings.clone(),
                thumb: session.thumbnail(job),
                analysis: session.cache().analysis(job).map(std::sync::Arc::new),
                source_normal: (job.fill.as_ref())
                    .filter(|f| f.two_channel())
                    .and_then(|_| session.cache().analysis_of(&job.input, job.source?))
                    .map(std::sync::Arc::new),
                source: session.cache().source_info(job),
                recipe_names: plan.recipe_names(job),
                waiting: job.waits_for_type() && !plan.no_set.contains(&job.input),
                job: Some(job.clone()),
                ..TextureItem::inert(key, job.input.clone(), name, kind, status)
            });
            if let Some(pk) = recipe {
                for s in &pk.sources {
                    if s.role == engine::config::RawMap::Ingredient {
                        if let Some(stamp) = s.stamp {
                            ingredients.insert(s.path.as_path(), stamp);
                        }
                    }
                    if helper_paths.contains(s.path.as_path()) {
                        continue;
                    }
                    // A failed job accounts for its first input itself. Keep a row for renaming
                    // it, behind any successful pack that reads the same file.
                    let (rows, status) = if job.pack.is_some() {
                        (
                            &mut items,
                            ItemStatus::PackedInto(output_key(out_root, &job.output)),
                        )
                    } else if s.path == job.input {
                        (
                            &mut refused_inputs,
                            ItemStatus::Skipped(engine::unmade::recipe_failed(&s.path, pk.kind)),
                        )
                    } else {
                        continue;
                    };
                    rows.push(TextureItem {
                        set_key: Some(job.set_key.clone()),
                        thumb: session.cache().thumbnail_of(&s.path),
                        extra: job.offer.extra,
                        ..TextureItem::inert(
                            key_of(root, &s.path),
                            s.path.clone(),
                            file_name(&s.path),
                            ItemKind::Image,
                            status,
                        )
                    });
                }
            }
        }
        // First, so the de-duplication below keeps the helper over any other item for its file.
        let mut helpers: Vec<TextureItem> = plan
            .helpers
            .iter()
            .map(|h| {
                // Another set's recipe can name this helper as its first source: that failure is not the helper's
                // (Note NW5).
                let failed = plan.failed.iter().find(|f| {
                    f.path == h.path && f.set.as_ref().is_none_or(|set| *set == h.set_key)
                });
                let status = match (failed, h.outputs.first()) {
                    (Some(f), _) => ItemStatus::Failed(f.error.clone()),
                    (None, Some(o)) => ItemStatus::PackedInto(output_key(out_root, o)),
                    (None, None) => ItemStatus::Skipped(h.not_used.clone().unwrap_or_default()),
                };
                TextureItem {
                    set_key: Some(h.set_key.clone()),
                    warnings: helper_warnings.remove(h.path.as_path()).unwrap_or_default(),
                    thumb: session.cache().thumbnail_of(&h.path),
                    helper: Some(std::sync::Arc::new(h.clone())),
                    ..TextureItem::inert(
                        key_of(root, &h.path),
                        h.path.clone(),
                        file_name(&h.path),
                        ItemKind::Helper,
                        status,
                    )
                }
            })
            .collect();
        items.append(&mut refused_inputs);
        helpers.append(&mut items);
        let mut items = helpers;
        for s in plan.skipped.iter().chain(&plan.no_set_inputs) {
            let dds = s.code == Some(Code::InDdsSkipped);
            let kept = plan.kept_dds.get(&s.path).filter(|_| dds);
            let kind = if dds { ItemKind::Dds } else { ItemKind::Image };
            items.push(TextureItem {
                job_key: output_key(out_root, &s.output),
                extra: plan.extra_slot(&s.path),
                game_path: kept.map(|k| k.game_path.clone()),
                kept_map: kept.and_then(|k| k.map.clone()),
                set_key: s.set.clone(),
                // Preflight P4: GEN-REPLACED stays on the item (Info: never a Problems row) for the rival's name.
                // SKIN-WET-GREY is a Warning: the grey `_wet` gets no job, so its row is the only place it shows.
                warnings: match s.code {
                    Some(c @ (Code::GenReplaced | Code::SkinWetGrey)) => {
                        vec![Warning::new(c, s.reason.clone())]
                    }
                    _ => vec![],
                },
                stamp: if dds || s.code == Some(Code::PackConflict) {
                    SourceStamp::of(&s.path)
                } else {
                    None
                },
                ..TextureItem::inert(
                    key_of(root, &s.path),
                    s.path.clone(),
                    file_name(&s.path),
                    kind,
                    ItemStatus::Skipped(s.reason.clone()),
                )
            });
        }
        for f in &plan.failed {
            items.push(TextureItem {
                job_key: output_key(out_root, &f.output),
                extra: plan.extra_slot(&f.path),
                set_key: f.set.clone(),
                // A source DDS that its own output would overwrite fails at the same stage; it reads.
                unreadable: f.stage == engine::events::Stage::Load
                    && !engine::dds::same_file(&f.path, &f.output),
                ..TextureItem::inert(
                    key_of(root, &f.path),
                    f.path.clone(),
                    file_name(&f.path),
                    ItemKind::Image,
                    ItemStatus::Failed(f.error.clone()),
                )
            });
        }
        // De-duplicate by key (a raw source can feed two recipes): keep the first. A failure item is also keyed by its
        // set: a failed recipe whose first source is another set's helper must not be dropped for the helper (Note NW5). The
        // same for a refused one, whose job has its first source as input: by its output too, since two of a set can have one
        // first source (Note PY7).
        let mut seen = BTreeMap::new();
        let mut kept: Vec<TextureItem> = Vec::with_capacity(items.len());
        for i in items {
            let failed = matches!(i.status, ItemStatus::Failed(_) | ItemStatus::Error(_));
            let set = failed.then(|| i.set_key.clone());
            let refused = i.job.as_ref().is_some_and(|j| refused_name(j).is_some());
            let at = seen
                .entry((i.key.clone(), set, refused.then(|| i.job_key.clone())))
                .or_insert(kept.len());
            match kept.get_mut(*at) {
                Some(first) => {
                    let sources = super::job_sources(&i).map(|(p, s)| (p.to_path_buf(), s));
                    first.other_sources.extend(sources);
                }
                None => kept.push(i),
            }
        }
        let mut items = kept;
        // A group source can be a Helper or an Image. The file cache may
        // still hold its thumbnail from before it joined the group.
        if !ingredients.is_empty() {
            for item in &mut items {
                if item.kind != ItemKind::Packed {
                    if let Some(&stamp) = ingredients.get(item.input.as_path()) {
                        item.stamp = Some(stamp);
                        item.thumb = None;
                    }
                }
            }
        }
        items.sort_by_cached_key(|i| {
            #[cfg(feature = "test-hooks")]
            super::hot(super::Hot::SortKeys);
            i.key.to_lowercase()
        });

        // Note HS2: not packed items: two sets' packed outputs can share a first source; each joins by `set_key` below.
        let by_input: BTreeMap<String, Vec<String>> = items
            .iter()
            .filter(|i| i.kind != ItemKind::Packed)
            .fold(BTreeMap::new(), |mut m, i| {
                m.entry(i.input.to_string_lossy().replace('\\', "/"))
                    .or_default()
                    .push(i.key.clone());
                m
            });
        // Keyed by set key; each bucket holds that set's packed items in item order.
        let mut packed_of: std::collections::HashMap<&str, Vec<&String>> = Default::default();
        for i in items.iter().filter(|i| i.kind == ItemKind::Packed) {
            if let Some(set) = i.set_key.as_deref() {
                packed_of.entry(set).or_default().push(&i.key);
            }
        }
        let mut sets = vec![];
        let mut unmatched = vec![];
        let mut ignored_keys = vec![];
        let mut skipped_user_presets = vec![];
        let mut skipped = vec![];
        let mut layout_warning = None;
        let mut unreadable = vec![];
        for e in events {
            match &e.kind {
                EventKind::SetResolved {
                    members,
                    pbr,
                    recipes,
                    shader,
                    warnings,
                    ..
                } => {
                    let key = e.set.clone().unwrap_or_default();
                    let mut keys: Vec<String> = members
                        .iter()
                        .flat_map(|m| by_input.get(m).cloned().unwrap_or_default())
                        .collect();
                    if let Some(packed) = packed_of.get(key.as_str()) {
                        #[cfg(feature = "test-hooks")]
                        (0..packed.len()).for_each(|_| super::hot(super::Hot::PackedJoinVisits));
                        keys.extend(packed.iter().map(|k| (*k).clone()));
                    }
                    keys.sort();
                    keys.dedup();
                    sets.push(SetItem {
                        group_slots: plan.group_slots(&key).cloned(),
                        rfaos_inherited: plan.rfaos_inherited.contains(&key),
                        key,
                        members: keys,
                        recipes: recipes.clone(),
                        pbr: *pbr,
                        shader: shader.clone(),
                        warnings: warnings.clone(),
                    });
                }
                EventKind::Warning(w) if w.code == Code::CfgFileUnmatched => {
                    if let Some(k) = w.data["key"].as_str() {
                        unmatched.push(k.to_string());
                    }
                }
                EventKind::Warning(w) if w.code == Code::CfgKeyIgnored => {
                    ignored_keys.push(w.clone())
                }
                EventKind::Warning(w) if w.code == Code::CfgPresetSkipped => {
                    let s = |k: &str| w.data[k].as_str().unwrap_or_default().to_string();
                    skipped_user_presets.push((s("file"), s("reason")));
                }
                EventKind::Warning(w) if w.code == Code::CfgSkipped => {
                    skipped.extend(serde_json::from_value(w.data.clone()).ok())
                }
                EventKind::Warning(w) if w.code == Code::InNestedTextures => {
                    layout_warning = Some(w.clone())
                }
                EventKind::Warning(w) if w.code == Code::InUnreadable => unreadable.push(w.clone()),
                _ => {}
            }
        }
        // The engine applies a table under a packed output's virtual name, but leaves that name out of this check.
        if !unmatched.is_empty() {
            let names: std::collections::HashSet<String> = producers
                .values()
                .flatten()
                .filter(|p| p.packed())
                .filter_map(|p| Some(p.virtual_key.as_ref()?.to_lowercase()))
                .chain(plan.jobs.iter().filter_map(refused_name).flat_map(|p| {
                    [p.with_extension(""), p].map(|p| key_of(root, &p).to_lowercase())
                }))
                .collect();
            unmatched.retain(|k| !names.contains(&k.to_lowercase()));
        }
        PlanView {
            recipes: Default::default(),
            producers,
            input_count: events
                .iter()
                .filter(|e| matches!(e.kind, EventKind::FileDiscovered { .. }))
                .filter_map(|e| e.path.as_deref())
                .collect::<std::collections::HashSet<_>>()
                .len(),
            target: plan.target,
            rules: plan.rules.clone(),
            preset_id: plan.preset_id.clone(),
            user_presets: plan
                .registry
                .user_presets()
                .into_iter()
                .map(|(id, src)| (id.to_string(), src.to_string()))
                .collect(),
            suffix_aliases: plan.registry.alias_table().clone(),
            skipped_user_presets,
            skipped,
            unreadable,
            layout_warning,
            skipped_sources: plan.skipped_sources.clone(),
            items,
            sets,
            unmatched,
            ignored_keys,
            output_root: out_root.clone(),
            planned: Default::default(),
            print: None,
        }
    }
}

impl super::AppModel {
    /// The texture's message list (the settings panel's): its warnings and its check results.
    pub fn item_messages(&self, key: &str) -> Vec<Warning> {
        let mut ws = self
            .item(key)
            .map(|i| i.warnings.clone())
            .unwrap_or_default();
        ws.extend(self.check_warnings(key).iter().cloned());
        ws
    }
}
