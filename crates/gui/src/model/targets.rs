//! A plan reads targets on its worker. Keep its directory snapshot for the menu,
//! Problems, previews and export until the next plan lands.
use super::{code_text, AppModel};
use engine::config::{ColorTag, Format, Subtype, Target};
use engine::target_file::{CommandTargets, TargetId, TargetProblem, TargetRules};
use std::cell::OnceCell;
use std::sync::Arc;

type Pairs = OnceCell<Vec<(Format, ColorTag)>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModeKey {
    folder: u64,
    planned: Target,
    selected: Target,
    id: Option<Arc<str>>,
    revision: u64,
}

pub(crate) struct MenuMode {
    pub rules: Arc<TargetRules>,
    pub label: String,
}

// A pick is visible immediately. Only a full plan can change the rules a write was reviewed under.
#[derive(Default)]
pub(crate) struct WindowTargets {
    pub pending: Option<Arc<CommandTargets>>,
    active: Option<Arc<CommandTargets>>,
    menu: Vec<MenuMode>,
    pub(super) installed: Vec<Subtype>,
    revision: u64,
    selected: Option<Selection>,
}

struct Selection {
    id: Arc<str>,
    label: String,
    rules: Option<Arc<TargetRules>>,
    choices: Vec<Pairs>,
}

// TargetId compares without case. A spelling change still needs a fresh menu.
pub(super) fn same_files(old: &CommandTargets, new: &CommandTargets) -> bool {
    let (a, b) = (old.loaded(), new.loaded());
    a == b
        && a.zip(b).is_none_or(|(a, b)| {
            a.rules
                .keys()
                .map(TargetId::as_str)
                .eq(b.rules.keys().map(TargetId::as_str))
        })
}

impl WindowTargets {
    pub(super) fn bind(&self, st: Subtype) -> Subtype {
        self.active
            .as_ref()
            .and_then(|s| s.loaded())
            .and_then(|f| f.types.bind(st))
            .unwrap_or_else(|| st.text_key())
    }

    pub(crate) fn label<'a>(&self, id: &'a str) -> &'a str {
        self.active
            .as_ref()
            .and_then(|s| s.loaded())
            .and_then(|f| f.types.lookup(id))
            .and_then(|st| st.definition())
            .map_or(id, |d| d.name.as_str())
    }

    pub(super) fn snapshot(&self) -> Arc<CommandTargets> {
        self.active
            .clone()
            .unwrap_or_else(|| Arc::new(CommandTargets::window()))
    }

    fn select(&mut self, id: Option<&TargetId>, rules: Option<Arc<TargetRules>>) {
        let Some(id) = id.filter(|id| id.builtin().is_none()) else {
            self.selected = None;
            return;
        };
        let rules = rules.or_else(|| self.active.as_ref()?.loaded()?.rules.get(id).cloned());
        if self
            .selected
            .as_ref()
            .is_some_and(|s| s.id.as_ref() == id.as_str() && s.rules == rules)
        {
            return;
        }
        let id = rules.as_ref().map_or(id, |r| &r.id);
        self.selected = Some(Selection {
            id: Arc::from(id.as_str()),
            label: self
                .menu
                .iter()
                .find(|e| e.rules.id == *id)
                .map_or_else(|| id.as_str().into(), |e| e.label.clone()),
            choices: (0..Subtype::ALL.len()).map(|_| OnceCell::new()).collect(),
            rules,
        });
    }
}

#[derive(Clone, Copy)]
pub struct Mode<'a> {
    pub(crate) base: Target,
    pub(crate) rules: Option<&'a TargetRules>,
    choices: &'a [Pairs],
    types: Option<&'a WindowTargets>,
    pub(crate) installed: &'a [Subtype],
    pub(crate) revision: u64,
    unavailable: bool,
}

impl From<Target> for Mode<'_> {
    fn from(base: Target) -> Self {
        Self {
            base,
            rules: None,
            choices: &[],
            types: None,
            installed: &[],
            revision: 0,
            unavailable: false,
        }
    }
}

impl Mode<'_> {
    /// Text from the document has no revision. Keep it visible even if the file is missing.
    pub(crate) fn bind(self, st: Subtype) -> Subtype {
        self.types.map_or(st, |types| types.bind(st))
    }

    // The engine's static lists cover only immutable built-in bases. Each custom
    // mode keeps the intersection for this id and directory revision.
    pub(super) fn encodings(self, st: Subtype) -> Vec<(Format, ColorTag)> {
        let info = st.info();
        let base = || info.encoding_pairs(self.base).to_vec();
        let Some(cache) = info.builtin_index().and_then(|i| self.choices.get(i)) else {
            return base()
                .into_iter()
                .filter(|(f, _)| self.allows(*f))
                .collect();
        };
        cache
            .get_or_init(|| {
                let mut pairs = base();
                pairs.retain(|(f, _)| self.allows(*f));
                pairs
            })
            .clone()
    }

    pub fn allows(self, f: Format) -> bool {
        !self.unavailable && self.rules.is_none_or(|r| r.allows(f))
    }

    pub fn legacy_only(self) -> bool {
        self.unavailable || self.rules.is_some_and(TargetRules::legacy_only)
    }
    pub(crate) fn lock(self, st: Subtype) -> Option<&'static str> {
        use engine::policy::{availability_with, Availability};
        if self.unavailable {
            return Some("Choose a mode with a readable target file");
        }
        let st = self.bind(st);
        (availability_with(self.base, st, self.rules) != Availability::Available).then_some(
            if st.is_custom() {
                if st.definition().is_none() {
                    "Install this type file first"
                } else {
                    "No format in this mode can store all the channels"
                }
            } else {
                "this target does not have the type"
            },
        )
    }

    pub fn offered(self, st: Subtype, grass: bool) -> bool {
        !self.unavailable
            && engine::policy::offered_for(self.base, self.bind(st), grass)
            && (self.rules.is_none() || self.lock(st).is_none())
    }
}

impl AppModel {
    pub(super) fn begin_mode(&mut self) {
        let flag = self
            .export_mode
            .as_ref()
            .and_then(|m| m.settings.target.as_ref());
        let doc = self.project.as_ref().and_then(|p| p.target_text());
        if flag.is_some() || doc.is_some() || self.user_config.is_none() {
            let own = doc.and_then(|s| s.parse().ok());
            self.targets.select(flag.or(own.as_ref()), None);
        }
    }

    pub(super) fn land_targets(&mut self, success: bool) {
        let t = &mut self.targets;
        if let Some(snapshot) = t.pending.take() {
            let files = snapshot.loaded();
            if !t
                .active
                .as_ref()
                .is_some_and(|old| same_files(old, &snapshot))
            {
                t.revision += 1;
                t.menu.clear();
                t.installed.clear();
                t.selected = None;
                if let Some(files) = files {
                    t.installed
                        .extend(files.types.all().filter(|s| s.is_custom()));
                    t.installed
                        .sort_by_cached_key(|&s| super::labels::type_info(s).label.to_lowercase());
                    let mut counts = std::collections::BTreeMap::new();
                    for label in [Target::Cs, Target::Vanilla]
                        .map(code_text::target_label)
                        .into_iter()
                        .chain(files.rules.values().map(|r| r.name.as_str()))
                    {
                        *counts.entry(label.to_lowercase()).or_insert(0) += 1;
                    }
                    for r in files.rules.values() {
                        let label = if counts[&r.name.to_lowercase()] > 1 {
                            format!("{} ({})", r.name, r.id.as_str())
                        } else {
                            r.name.clone()
                        };
                        t.menu.push(MenuMode {
                            rules: r.clone(),
                            label,
                        });
                    }
                    t.menu.sort_by_cached_key(|m| m.rules.name.to_lowercase());
                }
            }
            t.active = Some(snapshot);
        }
        // The same directory and id can now have a different plan refusal (for example a preset mismatch).
        if !success {
            t.revision += 1;
        }
        let rules = self.target_rules.as_ref().filter(|_| success);
        let id = rules
            .map(|r| r.id.clone())
            .or_else(|| t.active.as_ref()?.requested_custom().cloned());
        t.select(id.as_ref(), rules.cloned());
    }

    pub(crate) fn mode_key(&self) -> ModeKey {
        ModeKey {
            folder: self.folder_epoch,
            planned: self.target,
            selected: self.type_target(),
            id: self.targets.selected.as_ref().map(|s| s.id.clone()),
            revision: self.targets.revision,
        }
    }

    pub(crate) fn modes(&self) -> &[MenuMode] {
        &self.targets.menu
    }

    pub(crate) fn custom_id(&self) -> Option<&str> {
        self.targets.selected.as_ref().map(|s| s.id.as_ref())
    }

    pub(crate) fn mode_label(&self) -> &str {
        match &self.targets.selected {
            Some(s) => &s.label,
            None => code_text::target_label(self.type_target()),
        }
    }

    // Unmatched entries describe the last full plan, even while another Mode is selected.
    pub(crate) fn planned_mode_name(&self) -> &str {
        self.target_rules
            .as_ref()
            .map_or_else(|| code_text::target_name(self.target), |r| &r.name)
    }

    pub(crate) fn mode_name(&self) -> &str {
        if self.custom_mode() {
            self.mode_label()
        } else {
            code_text::target_name(self.type_target())
        }
    }

    pub(crate) fn custom_mode(&self) -> bool {
        self.targets.selected.is_some()
    }

    pub fn type_mode(&self) -> Mode<'_> {
        let types = Some(&self.targets);
        if let Some(s) = &self.targets.selected {
            return Mode {
                base: s.rules.as_ref().map_or(self.target, |r| r.base),
                rules: s.rules.as_deref(),
                choices: &s.choices,
                unavailable: s.rules.is_none(),
                types,
                installed: &self.targets.installed,
                revision: self.targets.revision,
            };
        }
        let base = if self.export_mode.is_some() {
            self.target
        } else {
            self.project
                .as_ref()
                .and_then(|p| p.target())
                .unwrap_or(self.target)
        };
        Mode {
            types,
            installed: &self.targets.installed,
            revision: self.targets.revision,
            ..base.into()
        }
    }

    pub(super) fn target_problems(&self) -> impl Iterator<Item = (TargetProblem, bool, bool)> + '_ {
        let snap = self.targets.active.as_ref();
        let files = snap.and_then(|s| s.loaded());
        let failed = files.and_then(|f| f.choose(snap?.requested_custom()?).err());
        let (missing, active) = match failed {
            Some(e @ TargetProblem::Missing(_)) => (Some((e, true)), None),
            Some(TargetProblem::Broken(e)) => (None, Some(e)),
            None => (None, None),
        };
        let broken = files.into_iter().flat_map(|f| &f.broken).map(move |e| {
            let used = active.as_ref() == Some(e);
            (TargetProblem::Broken(e.clone()), used)
        });
        let referenced = snap.map_or(&[][..], |s| s.type_problems());
        let used_by_slot = move |id: &str| {
            files
                .and_then(|f| f.unresolved_slots.get(id))
                .is_some_and(|set| {
                    snap.and_then(|s| s.requested_custom())
                        .is_some_and(|id| set.contains(id))
                })
        };
        let type_errors = files
            .into_iter()
            .flat_map(|f| &f.types.broken)
            .map(move |e| {
                let used = used_by_slot(&e.id)
                    || referenced
                        .iter()
                        .any(|p| matches!(p, TargetProblem::Broken(b) if b == e));
                (TargetProblem::Broken(e.clone()), used)
            });
        let missing_type = referenced
            .iter()
            .filter(|e| matches!(e, TargetProblem::Missing(_)))
            .cloned()
            .map(|e| (e, true));
        let slot_errors = files.into_iter().flat_map(move |f| {
            f.unresolved_slots.keys().filter_map(move |id| {
                let problem = f.types.problem(id);
                (matches!(&problem, TargetProblem::Missing(_))
                    && !referenced
                        .iter()
                        .any(|p| matches!(p,TargetProblem::Missing(e) if e.id==*id)))
                .then(|| (problem, used_by_slot(id)))
            })
        });
        broken
            .chain(missing)
            .map(|(e, used)| (e, used, false))
            .chain(
                type_errors
                    .chain(missing_type)
                    .chain(slot_errors)
                    .map(|(e, used)| (e, used, true)),
            )
    }

    fn reviewed_types(&self) -> impl Iterator<Item = Subtype> + '_ {
        self.items
            .iter()
            .filter_map(|item| item.job.as_ref().map(|j| j.profile.subtype))
    }

    pub(super) fn type_export_error(&self) -> Option<String> {
        self.reviewed_types()
            .find_map(engine::type_file::export_error)
    }

    pub(super) fn changed_type_message(&self) -> Option<String> {
        let old = self.targets.active.as_ref()?.loaded()?;
        let new = self.targets.pending.as_ref()?.loaded()?;
        old.types
            .changed(&new.types, self.reviewed_types())
            .map(|path| {
                format!(
                    "{} changed. Review the new plan before exporting.",
                    path.display()
                )
            })
    }

    // Preview requests reuse the plan's snapshot. A write resolves the effective target again,
    // including choices inherited from a user config or a preset. Pin this check for the worker.
    pub(super) fn check_write_target(
        &mut self,
        req: &mut engine::api::BatchRequest,
    ) -> Result<(), String> {
        if self.export_mode.is_some() {
            return Ok(());
        }
        if (self.custom_mode() || self.target_rules.is_some()) && self.full_plan_pending() {
            return Err("Wait for the new plan, then export again.".into());
        }
        let Some(session) = &self.session else {
            return Ok(());
        };
        req.command_targets = Some(Arc::default());
        // Normally the open document includes unsaved edits. If another program has edited it,
        // compare the on-disk choice before allowing even a NIF or sidecar write.
        let changed = self.project.as_ref().is_some_and(|p| p.changed_on_disk());
        let inline = changed.then(|| req.project_config_inline.take());
        let checked = session.engine().preflight(req);
        if let Some(doc) = inline {
            req.project_config_inline = doc;
        }
        let changed_type = self
            .targets
            .active
            .as_ref()
            .and_then(|s| s.loaded())
            .zip(req.command_targets.as_ref().and_then(|s| s.loaded()))
            .and_then(|(a, b)| a.types.changed(&b.types, self.reviewed_types()));
        let why = match (checked, changed_type) {
            (Ok(_), Some(path)) => format!(
                "{} changed. Review the new plan before exporting.",
                path.display()
            ),
            (Ok(p), None)
                if p.target.base() == self.target
                    && p.target.rules() == self.target_rules.as_deref() =>
            {
                if let Some(why) = self.type_export_error() {
                    return Err(why);
                }
                return Ok(());
            }
            (Ok(p), None) => self.changed_mode_message(p.target.rules()),
            (Err(e), _) => e.to_string(),
        };
        self.drop_waiting_export();
        if changed {
            self.take_hand_edit();
        }
        self.replan();
        Err(why)
    }

    pub(super) fn changed_mode_message(&self, new: Option<&TargetRules>) -> String {
        let what = self.target_rules.as_deref().or(new).map_or_else(
            || "The mode".into(),
            |r| format!("The plan for {}.toml", r.id.as_str()),
        );
        format!("{what} changed. Check the new plan before exporting again.")
    }

    pub fn set_target_id(&mut self, id: TargetId) {
        self.edit("Mode", move |p| p.set_target_id(&id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path, time::Duration};

    const TRIAL: &str = "schema_version=1\nname='Trial'\nbased_on='cs'\nnewest_format='bc7'\n";
    const WAIT: Duration = Duration::from_secs(60);

    fn window(dir: &Path, text: &str) -> AppModel {
        let root = dir.join("mod");
        fs::create_dir_all(root.join("textures")).unwrap();
        image::RgbImage::from_pixel(32, 32, image::Rgb([128, 128, 255]))
            .save(root.join("textures/wall_n.png"))
            .unwrap();
        fs::write(dir.join("Trial.toml"), TRIAL).unwrap();
        fs::write(root.join("sdc.toml"), text).unwrap();
        let mut m = AppModel::new(
            Default::default(),
            None,
            Arc::new(engine::session::Session::new().unwrap()),
        );
        m.targets_dir = Some(dir.into());
        m.open_folder(root);
        assert!(m.wait_idle(WAIT));
        m
    }

    #[test]
    fn all_missing_files_are_visible_and_unselected_types_do_not_hold_a_write() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("targets");
        let types = d.path().join("types");
        fs::create_dir_all(&types).unwrap();
        let typo = window(&dir, "[files.'textures/wall_n.png']\nsubtype='difuse'");
        assert!(typo
            .target_problems()
            .any(|(e, used, _)| used && e.to_string().contains("did you mean 'diffuse'")));
        drop(typo);
        let m = window(&dir, "[subtypes.first-map]\nformat='bc3'\n[files.'textures/wall_n.png']\nsubtype='second-map'");
        assert_eq!(m.target_problems().filter(|(_, used, _)| *used).count(), 2);
        drop(m);
        let file = types.join("unused.toml");
        fs::write(
            &file,
            "schema_version=1\nname='Unused'\nlayout='values'\nformat='bc7'\n[r]\nkind='data'",
        )
        .unwrap();
        let mut m = window(&dir, "");
        fs::remove_file(file).unwrap();
        assert_eq!(m.write_refused(), None);
    }

    #[test]
    fn bulk_reads_the_reviewed_definition_of_a_text_id() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("targets");
        let types = d.path().join("types");
        fs::create_dir_all(&types).unwrap();
        fs::write(types.join("stone.toml"), "schema_version=1\nname='Stone'\nlayout='normal_ag'\nformat='bc7'\n[normal]\n[r]\nkind='roughness'").unwrap();
        let m = window(&dir, "[files.'textures/wall_n.png']\nsubtype='stone'");
        let item = &m.items[0];
        let st = item.job.as_ref().unwrap().profile.subtype;
        assert_eq!(st.id(), "stone");
        assert_eq!(m.own_type(&item.key), Some(st));
        assert!(m.format_write_ok(&item.key, "format", &serde_json::json!("bc3")));
        assert!(!m.format_write_ok(&item.key, "format", &serde_json::json!("bc5")));
    }

    #[test]
    fn type_files_join_problems_and_the_review_snapshot() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("targets");
        let types = d.path().join("types");
        fs::create_dir_all(&types).unwrap();
        let file = types.join("stone.toml");
        fs::write(&file, "bad=1").unwrap();
        let mut m = window(&dir, "[files.'textures/wall_n.png']\nsubtype='stone'");
        assert!(m
            .target_problems()
            .any(|(e, _, _)| e.to_string().contains("stone.toml")));
        fs::remove_file(&file).unwrap();
        m.replan();
        assert!(m.wait_idle(WAIT));
        assert!(m
            .target_problems()
            .any(|(e, used, _)| used && e.to_string().contains("stone.toml")));
        let text =
            "schema_version=1\nname='Stone'\nlayout='values'\nformat='bc7'\n[r]\nkind='data'\n";
        fs::write(&file, text).unwrap();
        m.replan();
        assert!(m.wait_idle(WAIT));
        assert!(m.target_problems().next().is_none());
        fs::write(&file, format!("{text}# new")).unwrap();
        assert!(m.write_refused().is_some_and(|s| s.contains("stone.toml")));
    }

    #[test]
    fn final_review_window_writes_check_the_source_of_the_mode() {
        for (project, text) in [
            (false, "target='Trial'"),
            (false, "target='vanilla'"),
            (false, "preset='vanilla-quality'"),
            (true, "target='Trial'"),
        ] {
            for texture in [false, true] {
                let d = tempfile::tempdir().unwrap();
                let dir = d.path();
                let mut m = window(dir, "");
                let user = dir.join("config.toml");
                fs::write(&user, "target='cs'").unwrap();
                m.user_config = Some(user.clone());
                m.set_export_folder(dir.join("out"));
                m.replan();
                assert!(m.wait_idle(WAIT));
                assert!(m.target_rules.is_none() && m.target == Target::Cs);
                assert_eq!(m.write_refused(), None);
                let path = if project {
                    dir.join("mod/sdc.toml")
                } else {
                    user
                };
                fs::write(&path, text).unwrap();
                let before = m.generation;
                if texture {
                    m.start_export_pass_with(None, false);
                    assert!(m.export.running.is_none() && m.dialog.is_some(), "{text}");
                } else {
                    assert!(m.write_refused().is_some(), "{text}");
                }
                assert!(m.generation > before && m.wait_idle(WAIT));
                assert_eq!(fs::read_to_string(&path).unwrap(), text);
                assert!(
                    m.target_rules.is_some() || m.target == Target::Vanilla,
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn final_review_unreadable_config_supersedes_the_target_error() {
        let d = tempfile::tempdir().unwrap();
        let mut m = window(d.path(), "target='Lost'");
        assert!(m.refused_plan().unwrap().contains("Lost.toml"));
        m.dialog = None;
        fs::write(d.path().join("mod/sdc.toml"), "target = [").unwrap();
        m.reload_documents();
        assert!(m.wait_idle(WAIT) && m.toml_unusable());
        assert_eq!(m.plan_exit_code, None);
        assert!(m.refused_plan().is_none());
        assert!(m
            .nif_export_hold()
            .is_some_and(|e| e.contains("sdc.toml") && !e.contains("Lost")));
        assert!(!super::super::bottom::problems(&m)
            .iter()
            .any(|p| p.text.contains("Lost.toml")));
    }

    #[test]
    fn custom_mode_rechecks_before_texture_and_independent_writes() {
        for change in [
            None,
            Some("broken"),
            Some(&TRIAL.replace("bc7", "bc5")[..]),
            Some(&format!("{TRIAL}# edit")[..]),
        ] {
            for texture in [false, true] {
                let d = tempfile::tempdir().unwrap();
                let dir = d.path();
                let mut m = window(
                    dir,
                    "target='Trial'\n[files.'textures/wall_n.png']\nsubtype='normal'",
                );
                m.set_export_folder(dir.join("out"));
                assert!(m.wait_idle(WAIT));
                assert_eq!(m.write_refused(), None);
                let file = dir.join("Trial.toml");
                match change {
                    None => fs::remove_file(file).unwrap(),
                    Some(text) => fs::write(file, text).unwrap(),
                }
                let before = m.generation;
                if texture {
                    m.start_export_pass_with(None, false);
                    assert!(m.export.running.is_none());
                    assert!(
                        matches!(m.dialog, Some(super::super::Dialog::Error(ref s)) if s.contains("Trial.toml"))
                    );
                } else {
                    assert!(m.write_refused().is_some_and(|s| s.contains("Trial.toml")));
                }
                assert!(m.generation > before && m.wait_idle(WAIT));
                assert!(!dir.join("out/textures/wall_n.dds").exists());
            }
        }
    }

    #[test]
    fn custom_mode_replan_cannot_carry_an_export_to_different_rules() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let mut m = window(
            dir,
            "target='Trial'\n[files.'textures/wall_n.png']\nsubtype='normal'",
        );
        m.set_export_folder(dir.join("out"));
        assert!(m.wait_idle(WAIT));
        fs::write(dir.join("Trial.toml"), TRIAL.replace("bc7", "bc5")).unwrap();
        m.replan();
        m.export_clicked();
        assert!(m.export_queued());
        assert!(m.wait_idle(WAIT));
        assert!(
            matches!(m.dialog, Some(super::super::Dialog::Error(ref s)) if s.contains("Trial.toml")),
            "{:?}",
            m.dialog
        );
        assert!(!dir.join("out/textures/wall_n.dds").exists());
    }

    #[test]
    fn custom_mode_review_drops_cached_also_paths_after_refusal() {
        let d = tempfile::tempdir().unwrap();
        let mut m = window(d.path(), "[export]\nalso=['vanilla']");
        m.open_review();
        assert!(m.wait_idle(WAIT));
        let user = d.path().join("config.toml");
        fs::write(&user, "target='Missing'").unwrap();
        m.user_config = Some(user);
        m.replan();
        let pending = m.review_writes();
        assert!(m.wait_idle(WAIT));
        assert_eq!(m.plan_exit_code, Some(2));
        assert!(!m.also_on());
        assert!(!Arc::ptr_eq(&pending, &m.review_writes()));
    }

    #[test]
    fn custom_mode_never_crosses_folder_boundaries() {
        let d = tempfile::tempdir().unwrap();
        let mut m = window(d.path(), "target='Lost'");
        assert!(m.target_problems().any(|(_, used, _)| used));
        m.dialog = None;
        let next = d.path().join("other");
        fs::create_dir(&next).unwrap();
        m.open_folder(next);
        assert!(m.target_problems().next().is_none());
        assert_eq!(m.plan_exit_code, None);
        assert!(m.wait_idle(WAIT));
    }

    #[test]
    fn custom_mode_cancel_first_open_forgets_pending_target() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("sdc.toml"), "target='Lost'").unwrap();
        let mut m = AppModel::new(
            Default::default(),
            None,
            Arc::new(engine::session::Session::new().unwrap()),
        );
        m.open_folder(d.path().to_owned());
        m.cancel_open();
        assert!(m.root.is_none());
        assert!(!m.custom_mode() && m.targets.pending.is_none());
    }
}
