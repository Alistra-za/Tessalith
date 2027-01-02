//! Engine setup, configuration sources, preset and target selection, and up-front override checks.

use super::error::EngineError;
use super::plan::{Checked, Preflight};
use super::prepare::Prepared;
use super::request::BatchRequest;
use crate::codes::Warning;
use crate::config::*;
use crate::config_clean::{
    judge, judge_tables, preset_not_loaded, typed_config, ChoiceId, Origin, Skipped,
};
use crate::overrides::{to_patch, Scope, SetOverride};
use crate::policy::*;
use crate::presets::*;
use crate::target_file::{Chosen, TargetId, TargetProblem, TargetRules};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A preset or config file error.
pub(super) fn config_err(e: PresetError) -> EngineError {
    EngineError::Config(e.to_string())
}

/// A preset error reached through a flag (`--preset <id>`): `Alias` stays a config error.
fn preset_err(e: PresetError) -> EngineError {
    match e {
        PresetError::Alias(m) => EngineError::Config(m),
        e => EngineError::Usage(e.to_string()),
    }
}

/// The preset named by the request, then the project, then the user config.
pub fn chosen_preset(
    req_preset: Option<&str>,
    project: Option<&ConfigFile>,
    user: Option<&ConfigFile>,
) -> Option<String> {
    req_preset
        .or_else(|| project.and_then(|config| config.preset.as_deref()))
        .or_else(|| user.and_then(|config| config.preset.as_deref()))
        .map(str::to_owned)
}

/// The [`chosen_preset`] when it is loaded with all its bases, else `None`: the target's default stands in for it, not
/// the next one named.
pub fn usable_preset(
    registry: &PresetRegistry,
    req_preset: Option<&str>,
    project: Option<&ConfigFile>,
    user: Option<&ConfigFile>,
) -> Option<String> {
    chosen_preset(req_preset, project, user).filter(|id| registry.missing_from(id).is_none())
}

/// The first explicit name wins, even if loading it fails.
fn named_id<'a>(
    req: &'a BatchRequest,
    project: Option<&'a ConfigFile>,
    user: Option<&'a ConfigFile>,
) -> Option<(&'a TargetId, Provenance)> {
    if let Some(id) = &req.target {
        return Some((id, Provenance::User));
    }
    if let Some(id) = project.and_then(|c| c.target.as_ref()) {
        return Some((id, Provenance::ProjectConfig));
    }
    user?.target.as_ref().map(|id| (id, Provenance::UserConfig))
}

fn named_target(
    req: &BatchRequest,
    snapshot: &crate::target_file::CommandTargets,
    sources: &[Option<ConfigSource>; 2],
) -> Result<Option<(Chosen, Provenance)>, EngineError> {
    let [user, project] = sources.each_ref().map(|s| s.as_ref().map(|s| &s.config));
    let Some((id, from)) = named_id(req, project, user) else {
        return Ok(None);
    };
    let chosen = match snapshot.choose(id, req.targets_dir.as_deref()) {
        Ok(target) => target,
        Err(problem) => {
            let context = match from {
                Provenance::UserConfig => sources[0].as_ref(),
                Provenance::ProjectConfig => sources[1].as_ref(),
                _ => None,
            };
            let mut message = problem.to_string();
            if let Some(source) = context {
                let at = source.target_location(req);
                message = format!("{at}: target = \"{}\". {message}", id.as_str());
            } else if from == Provenance::User {
                message = format!("--target {}: {message}", id.as_str());
            }
            return Err(EngineError::Config(message));
        }
    };
    Ok(Some((chosen, from)))
}

pub struct Engine {
    registry: PresetRegistry,
}

/// Note PX26: an export into `folder` would take the place of a project file, of an input folder's project or of the one
/// `req`'s config belongs to.
pub(crate) fn refuse_project_files(req: &BatchRequest, folder: &Path) -> Result<(), EngineError> {
    let inputs = req.inputs.iter().filter(|p| p.is_dir()).cloned();
    let mut roots = inputs.chain(project_root(req));
    match roots.find_map(|r| crate::also::project_file_problem(&r, folder)) {
        Some(why) => Err(EngineError::Usage(why)),
        None => Ok(()),
    }
}

/// The folder `[files]` keys are relative to (DECISIONS N2, N4).
pub fn project_root(req: &BatchRequest) -> Option<PathBuf> {
    let first_dir = || req.inputs.first().filter(|p| p.is_dir()).cloned();
    if req.project_config_inline.is_some() {
        return first_dir();
    }
    match &req.project_config {
        // `--config sdc.toml` has an empty parent: that is the current directory.
        Some(p) => p.parent().map(crate::overrides::absolute_or_same),
        None => first_dir().filter(|d| d.join("sdc.toml").exists()),
    }
}

/// A config of a request, and what was taken out of it (Note PV). A file is cleaned at most once, and only when the
/// strict reading of it, or a check of the whole run that it causes, refuses it: a bad value that another layer hides
/// stays as it is, unsaid.
struct ConfigSource {
    config: ConfigFile,
    origin: Origin,
    /// `None` for a config the caller sent.
    path: Option<PathBuf>,
    /// The file's text until it is cleaned; `None` also for a config the caller sent, which is never cleaned here.
    text: Option<String>,
    skipped: Vec<Skipped>,
}

impl ConfigSource {
    /// Inline configs and configs that needed cleaning have no original text here.
    /// Read it only when reporting a bad target.
    fn target_location(&self, req: &BatchRequest) -> String {
        let path = self
            .path
            .clone()
            .or_else(|| req.project_config.clone())
            .or_else(|| req.inputs.first().map(|root| root.join("sdc.toml")))
            .unwrap_or_else(|| "sdc.toml".into());
        let original;
        let text = match &self.text {
            Some(text) => text,
            None => {
                original = config_text(&path).unwrap_or_default();
                &original
            }
        };
        // A command can supply an in-memory edit. Do not point at a different name on disk.
        if self.path.is_none() {
            let disk = config_table(text, "sdc.toml").ok();
            let value = disk
                .as_ref()
                .and_then(|t| t.get("target"))
                .and_then(toml::Value::as_str);
            if value != self.config.target.as_ref().map(TargetId::as_str) {
                return "Run settings".into();
            }
        }
        target_location(text, &path.display().to_string())
    }

    fn load(path: &Path, origin: Origin) -> Result<Self, PresetError> {
        let text = crate::presets::config_text(path)?;
        let strict = ConfigFile::parse(&text, &path.display().to_string())
            .and_then(|c| judge_tables(&c, origin).map(|()| c));
        let mut source = ConfigSource {
            config: ConfigFile::default(),
            origin,
            path: Some(path.to_path_buf()),
            text: Some(text),
            skipped: vec![],
        };
        match strict {
            Ok(config) => source.config = config,
            Err(refusal) => source.clean().map_err(|_| refusal)?,
        }
        Ok(source)
    }

    /// Reads the file again without the settings that can't be used.
    fn clean(&mut self) -> Result<(), PresetError> {
        let (Some(path), Some(text)) = (&self.path, self.text.take()) else {
            return Ok(());
        };
        let name = match (self.origin, path.file_name()) {
            (Origin::Project, Some(name)) => name.to_string_lossy().into_owned(),
            _ => path.display().to_string(),
        };
        let table = crate::presets::config_table(&text, &name)?;
        (self.config, self.skipped) = typed_config(table, self.origin, &name)?;
        Ok(())
    }

    /// Whether the file has settings, by itself, that can't be used and that are still in it.
    fn is_refused(&self) -> bool {
        self.text.is_some() && judge(&self.config, self.origin).is_err()
    }
}

/// The user config and the project config: the inline one, `--config`, or the first input folder's `sdc.toml`.
fn config_sources(req: &BatchRequest) -> Result<[Option<ConfigSource>; 2], EngineError> {
    let load = |path: Option<PathBuf>, origin| {
        path.map(|p| ConfigSource::load(&p, origin))
            .transpose()
            .map_err(config_err)
    };
    let user = load(req.user_config.clone().filter(|p| p.exists()), Origin::User)?;
    let project = match &req.project_config_inline {
        Some(config) => Some(ConfigSource {
            config: config.clone(),
            origin: Origin::Project,
            path: None,
            text: None,
            skipped: req.project_skips.clone(),
        }),
        None => load(
            req.project_config.clone().or_else(|| {
                req.inputs
                    .first()
                    .filter(|p| p.is_dir())
                    .map(|p| p.join("sdc.toml"))
                    .filter(|p| p.exists())
            }),
            Origin::Project,
        )?,
    };
    Ok([user, project])
}

/// Whether `req`, or `above` (the project's config, for a choice of the user config), decides the lost `target` or
/// `preset` that `choice` is.
fn settles(req: &BatchRequest, above: Option<&ConfigFile>, choice: Option<ChoiceId>) -> bool {
    match choice {
        Some(ChoiceId::Target) => req.target.is_some() || above.is_some_and(|c| c.target.is_some()),
        Some(ChoiceId::Preset) => req.preset.is_some() || above.is_some_and(|c| c.preset.is_some()),
        _ => false,
    }
}

/// Settles what is decided anyway.
fn settle(req: &BatchRequest, sources: &mut [Option<ConfigSource>; 2]) {
    let [user, project] = sources;
    let above = project.as_ref().map(|p| &p.config);
    for s in user.iter_mut().flat_map(|s| &mut s.skipped) {
        s.settled = settles(req, above, s.choice);
    }
    for s in project.iter_mut().flat_map(|s| &mut s.skipped) {
        s.settled = settles(req, None, s.choice);
    }
}

/// Whether the list that came with an inline config stops a plan of `req` that is to be run, as [`Engine::check`] would.
pub(crate) fn has_open_choice(req: &BatchRequest) -> bool {
    let open = |s: &Skipped| s.choice.is_some() && !settles(req, None, s.choice);
    !req.plan_only && req.project_config_inline.is_some() && req.project_skips.iter().any(open)
}

/// What was taken out of the configs, the user's first. `--config` can name the user config: what both say about the one
/// file is there once.
fn skipped_settings(sources: &[Option<ConfigSource>; 2]) -> Vec<&Skipped> {
    let [user, project] = sources.each_ref().map(Option::as_ref);
    let [users, projects] = [user, project].map(|s| s.map_or(&[][..], |s| &s.skipped));
    let paths = user.and_then(|u| Some((u.path.as_ref()?, project?.path.as_ref()?)));
    let one_file = !users.is_empty()
        && !projects.is_empty()
        && paths.is_some_and(|(u, p)| crate::publish::same_file(u, p).unwrap_or(false));
    let said = |s: &Skipped| {
        let as_users = |u: &Skipped| Skipped {
            origin: s.origin,
            file: s.file.clone(),
            ..u.clone()
        };
        one_file && users.iter().any(|u| u.path == s.path && as_users(u) == *s)
    };
    let theirs = projects.iter().filter(|s| !said(s));
    users.iter().chain(theirs).collect()
}

/// What [`Engine::preflight`]'s checks resolve, kept for planning.
pub(crate) struct Setup {
    pub(super) registry: PresetRegistry,
    pub(super) user_config: Option<ConfigFile>,
    pub(super) project_config: Option<ConfigFile>,
    pub(super) target: Target,
    pub(super) rules: Option<Arc<TargetRules>>,
    pub(super) target_src: Provenance,
    pub(super) preset_id: String,
    pub(super) warnings: Vec<Warning>,
}

fn file_type(o: &SetOverride) -> Option<(&str, &str)> {
    let Scope::Path(key) = &o.scope else {
        return None;
    };
    (o.field == "subtype").then(|| (key.as_str(), o.value.as_str().unwrap_or_default()))
}

/// The first `[files]` entry of each distinct (field, value) that goes into a profile: a repeat gives the same answer,
/// and its key is only in the error.
fn distinct_file_values<'a>(
    ovs: impl IntoIterator<Item = &'a SetOverride>,
) -> Vec<&'a SetOverride> {
    let mut seen = HashSet::new();
    ovs.into_iter()
        .filter(|o| {
            // Only a `[files]` entry is checked, so no other may stand for its value.
            matches!(o.scope, Scope::Path(_))
                && o.field != "subtype"
                && !crate::overrides::is_selector(&o.field)
                && seen.insert((o.field.as_str(), &o.value))
        })
        .collect()
}

/// DECISIONS N2: any other `[files]` value must build `st`'s profile over `doc` ([`chain_doc`]) (`check_up_front`).
fn check_file_value(
    doc: &serde_json::Value,
    target: Target,
    st: Subtype,
    o: &SetOverride,
) -> Result<(), EngineError> {
    let Scope::Path(key) = &o.scope else {
        return Ok(());
    };
    #[cfg(feature = "test-hooks")]
    FILE_VALUES.with(|n| n.set(n.get() + 1));
    let mut d = doc.clone();
    merge_json(&mut d, &to_patch(&o.field, &o.value));
    finish_profile(d, target, st)
        .map(|_| ())
        .map_err(|e| EngineError::Config(format!("[files.\"{key}\"] {}={}: {e}", o.field, o.value)))
}

/// `check_up_front`'s `[files]` checks on `ovs` only, against `p`'s preset chain and configs: a skeleton patch holds
/// the entries it changes to them, so an entry the full plan would refuse never plans as a partial.
pub(crate) fn check_file_overrides(p: &Prepared, ovs: &[&SetOverride]) -> Result<(), EngineError> {
    for o in ovs {
        if let Some((key, id)) = file_type(o) {
            p.registry
                .types
                .resolve(id)
                .map_err(|why| EngineError::Config(format!("[files.\"{key}\"] subtype: {why}")))?;
        }
    }
    let values = distinct_file_values(ovs.iter().copied());
    if values.is_empty() {
        return Ok(());
    }
    let chain = p.registry.chain(&p.preset_id).map_err(preset_err)?;
    let configs: Vec<&ConfigFile> = p
        .user_config
        .as_deref()
        .into_iter()
        .chain(p.project_config.iter())
        .collect();
    for st in p.registry.types.all() {
        let doc = chain_doc(&chain, &configs, st);
        for o in &values {
            check_file_value(&doc, p.target, st, o)?;
        }
    }
    Ok(())
}

/// [`chosen_preset`] of `req` and its configs.
fn chosen_of(req: &BatchRequest, sources: &[Option<ConfigSource>; 2]) -> Option<String> {
    let [user, project] = sources.each_ref().map(|s| s.as_ref().map(|s| &s.config));
    chosen_preset(req.preset.as_deref(), project, user)
}

/// The entry for the chosen preset `id`, which isn't loaded, where it is chosen.
fn missing_preset(
    req: &BatchRequest,
    registry: &PresetRegistry,
    sources: &[Option<ConfigSource>; 2],
    id: &str,
) -> Option<Skipped> {
    let project = sources[1].as_ref().map(|s| &s.config);
    let (origin, file) = if req.preset.is_some() {
        (Origin::Project, "--preset".to_string())
    } else if project.is_some_and(|c| c.preset.is_some()) {
        let given = req.project_config.as_deref();
        let name = given.and_then(Path::file_name);
        let name = name.map(|n| n.to_string_lossy().into_owned());
        (Origin::Project, name.unwrap_or_else(|| "sdc.toml".into()))
    } else {
        let path = req.user_config.as_deref()?;
        (Origin::User, path.display().to_string())
    };
    let why = match registry.refused_as(id) {
        Some(r) => format!("{} was skipped: {}", r.file.display(), r.reason),
        None => "the preset is not installed".to_string(),
    };
    Some(preset_not_loaded(origin, file, id, &why))
}

/// [`PresetRegistry::clean_failing`] for the chains that [`check_up_front`] checks, and what there is of a chosen preset
/// without its base.
fn clean_presets(
    req: &BatchRequest,
    selected: Option<&(Chosen, Provenance)>,
    registry: &mut PresetRegistry,
    sources: &[Option<ConfigSource>; 2],
) -> Result<bool, PresetError> {
    let Ok((target, _, preset_id)) = resolve_batch(req, selected, registry, sources) else {
        return Ok(false);
    };
    let ids = |id: &str, chain: Result<Vec<&PresetFile>, PresetError>| match chain {
        Ok(chain) => chain.iter().map(|p| p.id.clone()).collect(),
        Err(_) => {
            let there = registry.reach(id).0.into_iter().rev();
            there.map(str::to_string).collect::<Vec<_>>()
        }
    };
    let chosen = chosen_of(req, sources).filter(|id| *id != preset_id);
    let chosen = chosen.iter().chain([&preset_id]);
    let aliases = registry.alias_presets().into_iter();
    let chains: Vec<Vec<String>> = chosen
        .map(|id| ids(id, registry.chain(id)))
        .chain(aliases.map(|id| ids(id, registry.alias_chain(id, target))))
        .collect();
    let configs: Vec<_> = sources.iter().flatten().map(|s| &s.config).collect();
    let types = Arc::clone(&registry.types);
    registry.clean_failing(&chains, |c| {
        check_chain_for(c, &configs, target, types.all()).is_ok()
    })
}

/// The batch target, where it came from, and the preset. An explicitly chosen preset may state the target; otherwise the
/// target picks the default preset, which also stands in for a chosen one that isn't loaded or has no whole chain: the
/// caller says so, once it knows what else is wrong.
fn resolve_batch(
    req: &BatchRequest,
    selected: Option<&(Chosen, Provenance)>,
    registry: &PresetRegistry,
    sources: &[Option<ConfigSource>; 2],
) -> Result<(Target, Provenance, String), EngineError> {
    let [user, project] = sources.each_ref().map(|s| s.as_ref().map(|s| &s.config));
    let chosen = usable_preset(registry, req.preset.as_deref(), project, user);
    let (target, target_src) = match selected {
        Some((target, from)) => (target.base(), from.clone()),
        None => {
            let chain = match &chosen {
                Some(id) => registry.chain(id).map_err(preset_err)?,
                None => vec![],
            };
            preset_target(&chain)
        }
    };
    let preset_id = chosen.unwrap_or_else(|| default_preset_for(target).to_string());
    Ok((target, target_src, preset_id))
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static UP_FRONT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FILE_VALUES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tests: how many profiles this thread built to check `[files]` values up front.
#[cfg(feature = "test-hooks")]
pub fn file_value_checks() -> usize {
    FILE_VALUES.with(std::cell::Cell::get)
}

/// Tests: how many times this thread ran the up-front checks of a whole request.
#[cfg(feature = "test-hooks")]
pub fn up_front_checks() -> usize {
    UP_FRONT.with(std::cell::Cell::get)
}

/// [`resolve_batch`], once [`check_up_front`] accepts it with the configs in `sources`.
fn check_sources(
    req: &BatchRequest,
    selected: Option<&(Chosen, Provenance)>,
    registry: &PresetRegistry,
    sources: &[Option<ConfigSource>; 2],
    problems: &mut Vec<TargetProblem>,
) -> Result<(Target, Provenance, String), EngineError> {
    problems.clear();
    #[cfg(feature = "test-hooks")]
    UP_FRONT.with(|n| n.set(n.get() + 1));
    let (target, target_src, preset_id) = resolve_batch(req, selected, registry, sources)?;
    let chain = registry.chain(&preset_id).map_err(preset_err)?;
    check_up_front(
        req,
        registry,
        target,
        &chain,
        sources,
        matches!(selected, Some((Chosen::Custom(_), _))),
        problems,
    )?;
    Ok((target, target_src, preset_id))
}

/// Spec §8: a preset, config, rule or `--set` with an unknown field, a value its field can't hold or a glob that does not
/// compile, or a setting unavailable for the whole batch, is an error (exit 2) before any work. Profiles are built for
/// every sub-type from the batch preset chain and the configs, then with each rule's and each `--set` override's patch;
/// every suffix alias preset's chain (spec §3.7) must build too. Ranges are not checked here: a value outside its range,
/// such as `alpha.threshold=0`, fails only the files it reaches (`CFG-INVALID`, exit 1).
fn check_up_front(
    req: &BatchRequest,
    registry: &PresetRegistry,
    target: Target,
    chain: &[&PresetFile],
    sources: &[Option<ConfigSource>; 2],
    custom: bool,
    problems: &mut Vec<TargetProblem>,
) -> Result<(), EngineError> {
    let usage = EngineError::Usage;
    req.ev.check_types(&registry.types).map_err(usage)?;
    for o in &req.overrides {
        let check = |id: &str| {
            registry
                .types
                .resolve(id)
                .map_err(|why| usage(format!("--set {:?}.{}: {why}", o.scope, o.field)))
        };
        if let Scope::Subtype(st) = o.scope {
            check(st.id())?;
        }
        if o.field == "subtype" {
            check(o.value.as_str().unwrap_or_default())?;
        }
    }
    let mut alias_chains = vec![];
    for pid in registry.alias_presets() {
        let c = registry.alias_chain(pid, target);
        let c = c.map_err(|e| config_err(registry.name_refused(e)))?;
        alias_chains.push((pid, c));
    }
    // A window shows each bad installation once, even across repeated references.
    let window = req.command_targets.as_ref().filter(|s| s.window);
    let mut failures = std::collections::BTreeMap::new();
    let mut first = None;
    let mut check = |id: &str, at: String| {
        if let Err(why) = registry.types.resolve(id) {
            let error = EngineError::Config(format!("{at}: {why}"));
            if window.is_none() {
                return Err(error);
            }
            first.get_or_insert(error);
            failures
                .entry(id.to_owned())
                .or_insert_with(|| registry.types.problem(id));
        }
        Ok(())
    };
    let mut file_overrides = vec![];
    let mut configs = Vec::with_capacity(sources.len());
    for source in sources.iter().flatten() {
        let path = source
            .path
            .as_deref()
            .or(req.project_config.as_deref())
            .unwrap_or(Path::new("sdc.toml"));
        let c = &source.config;
        configs.push(c);
        let (entries, _) = c.file_entries().map_err(config_err)?;
        for o in &entries {
            if let Some((key, id)) = file_type(o).filter(|(_, id)| Subtype::from_id(id).is_none()) {
                check(id, format!("{} [files.\"{key}\"] subtype", path.display()))?;
            }
        }
        file_overrides.extend(entries);
        crate::type_file::check_references(&c.subtypes, &c.rules, |st, at| {
            check(st.id(), format!("{} {at}", path.display()))
        })?;
    }
    for preset in chain
        .iter()
        .chain(alias_chains.iter().flat_map(|(_, c)| c.iter()))
    {
        crate::type_file::check_references(&preset.subtypes, &preset.rules, |st, at| {
            check(st.id(), format!("preset '{}' {at}", preset.id))
        })?;
    }
    if let Some(error) = first {
        problems.extend(failures.into_values());
        return Err(error);
    }
    // Audit #7 (Note BC): a glob that does not compile would match nothing, silently.
    for o in &req.overrides {
        if let Scope::File(g) = &o.scope {
            crate::policy::compile_glob(g)
                .map_err(|e| usage(format!("--set file:{g}.{}: {e}", o.field)))?;
        }
    }
    // Audit EC-6 (Note BJ): the rule and profile checks are `presets validate`'s, for the batch chain with the
    // configs and for every suffix alias preset's chain.
    check_chain_for(chain, &configs, target, registry.types.all()).map_err(config_err)?;
    for (pid, c) in &alias_chains {
        check_chain_for(c, &configs, target, registry.types.all())
            .map_err(|e| EngineError::Config(format!("suffix alias preset '{pid}': {e}")))?;
    }
    let file_values = distinct_file_values(&file_overrides);
    for st in registry.types.all() {
        let doc = chain_doc(chain, &configs, st);
        for o in req.overrides.iter().filter(|o| {
            o.field != "subtype"
                && !crate::overrides::is_selector(&o.field)
                && !matches!(o.scope, Scope::Set(_))
        }) {
            let mut d = doc.clone();
            merge_json(&mut d, &to_patch(&o.field, &o.value));
            finish_profile(d, target, st)
                .map_err(|e| usage(format!("--set {}={}: {e}", o.field, o.value)))?;
        }
        for o in &file_values {
            check_file_value(&doc, target, st, o)?;
        }
    }
    // Spec §8: an unsupported setting for the whole batch exits 2 before work starts.
    for o in req.overrides.iter().filter(|o| o.scope == Scope::All) {
        let bad = match o.field.as_str() {
            "format" => {
                !custom
                    && target != Target::Cs
                    && serde_json::from_value::<Format>(o.value.clone()).is_ok_and(Format::is_hdr)
            }
            "color.tag" => o.value == "srgb" && target != Target::Cs,
            "subtype" => o
                .value
                .as_str()
                .and_then(|s| registry.types.resolve(s).ok())
                .is_some_and(|st| !matches!(availability(target, st), Availability::Available)),
            _ => false,
        };
        if bad {
            return Err(usage(format!(
                "--set {}={} is unavailable for the whole batch under {target:?} (CFG-UNAVAILABLE / TAG-SRGB-VANILLA)",
                o.field, o.value
            )));
        }
    }
    Ok(())
}

// A saved choice or flag has to be checked even for a set with no matching files.
// Group ids cannot go through the built-in picker as Auto.
fn check_set_shaders(
    req: &BatchRequest,
    target: Target,
    rules: Option<&TargetRules>,
) -> Result<(), EngineError> {
    use crate::shader::{SetShader, Shader};
    let refused = |set: &str, id: &str, source: &str| {
        let mode = rules.map_or_else(|| TargetId::from(target), |r| r.id.clone());
        let choices = Shader::available(target)
            .iter()
            .map(|s| s.id().to_owned())
            .chain(
                rules
                    .into_iter()
                    .flat_map(|r| r.groups.iter().map(|g| format!("{} ({})", g.name, g.id))),
            )
            .collect::<Vec<_>>()
            .join(", ");
        EngineError::Config(format!("{source} set '{set}': unknown shader '{id}' for target '{}'. Choose one of: {choices}.", mode.as_str()))
    };
    let known = |id: &str| rules.is_some_and(|r| r.group_ids.contains_key(id));
    for (set, shader) in &req.set_shaders {
        if let SetShader::Group(id) = shader {
            if known(id) {
                continue;
            }
            // Use the planner's exact and short-id matching for command-line repairs.
            let key = crate::sets::set_key(&req.output_root, set);
            let (replacement, _) = super::match_shaders(
                &req.output_root,
                std::iter::once(&key),
                &Default::default(),
                &req.overrides,
            );
            if replacement.is_empty() {
                return Err(refused(set, id, "sdc-project.toml"));
            }
        }
    }
    for o in &req.overrides {
        if let Scope::Set(set) = &o.scope {
            let id = o.value.as_str().unwrap_or_default();
            if !Shader::ALL.iter().any(|s| s.id() == id) && !known(id) {
                return Err(refused(set, id, "--set"));
            }
        }
    }
    Ok(())
}

impl Engine {
    pub fn new() -> Result<Self, EngineError> {
        Ok(Engine {
            registry: PresetRegistry::builtin().map_err(|e| EngineError::Fatal(e.to_string()))?,
        })
    }

    pub fn registry(&self) -> &PresetRegistry {
        &self.registry
    }

    /// [`Engine::preflight`]'s checks of `req`, kept for [`Engine::plan_checked`]: a caller that needs the config before
    /// the plan ([`Checked::export`]) has it checked once.
    pub fn check(&self, mut req: BatchRequest) -> Result<Checked, EngineError> {
        req.check_prefixes()?;
        let setup = self.setup(&req)?;
        req.use_installed_id(setup.rules.as_deref());
        Ok(Checked { req, setup })
    }

    /// Spec §8 up-front checks without reading any input: load the preset files and the configs (the user
    /// config, `--config` or the first input folder's `sdc.toml`), resolve the target and preset, and build every
    /// profile with each rule and `--set` value. One that can't be read or built is an error (exit 2); a value outside
    /// its range is not, and fails the files it reaches in the plan. `plan` runs the same checks first; `inspect` calls
    /// this on its own so a DDS-only or empty input is held to them too (Codex-CLI 2). A setting of a config file that
    /// can't be used is skipped and listed; a choice the user still has to make is an error (Note PV).
    pub fn preflight(&self, req: &BatchRequest) -> Result<Preflight, EngineError> {
        self.setup(req).map(|s| Preflight {
            target: s.rules.map_or(Chosen::Builtin(s.target), Chosen::Custom),
            warnings: s.warnings,
            file_entries: s.project_config.is_some_and(|c| !c.files.is_empty()),
        })
    }

    pub(super) fn setup(&self, req: &BatchRequest) -> Result<Setup, EngineError> {
        let local = crate::target_file::CommandTargets::default();
        let snapshot = req.command_targets.as_deref().unwrap_or(&local);
        let files = snapshot.load(req.targets_dir.as_deref());
        let mut registry = self.registry.clone();
        registry.types = files.types.clone();
        // What the presets need the user to choose. The checks go on, to ask for everything at once.
        let mut asked = vec![];
        match registry.add_user(req.user_presets.as_deref(), &req.preset_files) {
            Ok(_) => {}
            Err(PresetError::NeedsChoice(asks)) => asked = asks,
            Err(e) => return Err(config_err(e)),
        }
        let mut sources = config_sources(req)?;
        let named = named_target(req, snapshot, &sources)?;
        refuse_project_files(req, req.export_root.as_ref().unwrap_or(&req.output_root))?;
        let selected = named.as_ref();
        // A retry may discard an invalid reference. Publish only the last check's problems.
        let mut problems = vec![];
        let mut checked = check_sources(req, selected, &registry, &sources, &mut problems);
        if matches!(checked, Err(EngineError::Config(_))) {
            // A file that can't be used even so keeps the error it has.
            let mut cleaned = false;
            for s in sources.iter_mut().flatten().filter(|s| s.is_refused()) {
                cleaned |= s.clean().is_ok();
            }
            if cleaned {
                checked = check_sources(req, selected, &registry, &sources, &mut problems);
            }
        }
        let chosen = chosen_of(req, &sources);
        // The default stands in for a chosen preset without its base, and passes.
        let lost = |r: &PresetRegistry| r.missing_from(chosen.as_deref()?).map(str::to_string);
        if matches!(checked, Err(EngineError::Config(_))) || lost(&registry).is_some() {
            match clean_presets(req, selected, &mut registry, &sources) {
                Ok(false) => {}
                Ok(true) => {
                    checked = check_sources(req, selected, &registry, &sources, &mut problems)
                }
                Err(PresetError::NeedsChoice(asks)) => asked.extend(asks),
                Err(e) => checked = Err(config_err(e)),
            }
        }
        if !problems.is_empty() {
            snapshot.type_problems.get_or_init(|| problems);
        }
        settle(req, &mut sources);
        let skipped = skipped_settings(&sources);
        // Before the check's own error, which can come from what is used meanwhile.
        let mut open: Vec<String> = skipped.iter().filter_map(|s| s.ask()).collect();
        // A preview goes on without a preset of the folder, but not without a file that was given.
        let stops = !asked.is_empty();
        let in_use = chosen
            .as_deref()
            .into_iter()
            .chain(registry.alias_presets());
        let mut reasons = vec![];
        for e in registry.missing_reasons(in_use) {
            match e {
                PresetError::NeedsChoice(asks) => {
                    for ask in asks {
                        if !asked.contains(&ask) {
                            asked.push(ask);
                        }
                    }
                }
                e => reasons.push(e.to_string()),
            }
        }
        if stops || (!(open.is_empty() && asked.is_empty()) && !req.plan_only) {
            if !asked.is_empty() {
                open.push(PresetError::NeedsChoice(asked).to_string());
                open.extend(reasons);
            }
            return Err(EngineError::Config(open.join("\n")));
        }
        let lost = lost(&registry);
        let lost = lost.as_deref();
        if let Some(id) = lost.filter(|id| !req.plan_only || Some(*id) != chosen.as_deref()) {
            let unknown = PresetError::Unknown(id.to_string());
            return Err(preset_err(registry.name_refused(unknown)));
        }
        let (target, target_src, preset_id) = checked?;
        let rules = match named {
            Some((Chosen::Custom(r), _)) => Some(r),
            _ => None,
        };
        if let Some(r) = &rules {
            let chain = registry.chain(&preset_id).map_err(preset_err)?;
            r.check_preset(&preset_id, &chain)
                .map_err(EngineError::Config)?;
        }
        check_set_shaders(req, target, rules.as_deref())?;
        let said = lost.and_then(|id| registry.refused_as(id));
        let mut warnings = registry.warnings_without(said.as_slice());
        let missing = lost.and_then(|id| missing_preset(req, &registry, &sources, id));
        let theirs = req.project_config_inline.is_some();
        warnings.extend(
            skipped
                .iter()
                .filter(|s| !(theirs && s.origin == Origin::Project))
                .map(|s| s.warning()),
        );
        warnings.extend(missing.map(|entry| entry.warning()));
        let [user_config, project_config] = sources.map(|s| s.map(|s| s.config));
        Ok(Setup {
            registry,
            user_config,
            project_config,
            target,
            rules,
            target_src,
            preset_id,
            warnings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_origin_follows_precedence() {
        let reg = PresetRegistry::builtin().unwrap();
        let chain = reg.chain("vanilla-quality").unwrap();
        let mut req = BatchRequest::new(vec![], "out".into(), Target::Cs);
        let cfg = |t: Target| ConfigFile {
            target: Some(t.into()),
            ..Default::default()
        };
        let (proj, user) = (cfg(Target::Vanilla), cfg(Target::Cs));
        assert_eq!(
            named_id(&req, Some(&proj), Some(&user)),
            Some((&Target::Cs.into(), Provenance::User))
        );
        req.target = None;
        assert_eq!(
            named_id(&req, Some(&proj), Some(&user)),
            Some((&Target::Vanilla.into(), Provenance::ProjectConfig))
        );
        assert_eq!(
            named_id(&req, None, Some(&user)),
            Some((&Target::Cs.into(), Provenance::UserConfig))
        );
        assert_eq!(
            preset_target(&chain),
            (
                Target::Vanilla,
                Provenance::Preset("vanilla-quality".into())
            )
        );
        assert_eq!(preset_target(&[]), (Target::Cs, Provenance::Builtin));
    }
}
