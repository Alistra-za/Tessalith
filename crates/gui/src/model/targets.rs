//! A plan reads targets on its worker. Keep its directory snapshot for the menu,
//! Problems, previews and export until the next plan lands.
use super::{code_text, AppModel};
use engine::config::{ColorTag, Format, Subtype, Target};
use engine::target_file::{CommandTargets, TargetId, TargetProblem, TargetRules};
use std::cell::OnceCell;
use std::sync::Arc;

type Pairs = OnceCell<Vec<(Format, ColorTag)>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModeKey(Target, Option<Arc<str>>, u64);

pub(crate) struct MenuMode {
    pub rules: Arc<TargetRules>,
    pub label: String,
}

// A pick is visible immediately. Only a full plan can change the rules a write was reviewed under.
#[derive(Default)]
pub(super) struct WindowTargets {
    pub pending: Option<Arc<CommandTargets>>,
    active: Option<Arc<CommandTargets>>,
    menu: Vec<MenuMode>,
    revision: u64,
    selected: Option<Selection>,
}

struct Selection {
    id: Arc<str>,
    label: String,
    rules: Option<Arc<TargetRules>>,
    choices: Vec<Pairs>,
}

impl WindowTargets {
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
    unavailable: bool,
}

impl From<Target> for Mode<'_> {
    fn from(base: Target) -> Self {
        Self {
            base,
            rules: None,
            choices: &[],
            unavailable: false,
        }
    }
}

impl Mode<'_> {
    // The engine's static lists cover only immutable built-in bases. Each custom
    // mode keeps the intersection for this id and directory revision.
    pub(super) fn encodings(self, st: Subtype) -> Vec<(Format, ColorTag)> {
        let base = || engine::policy::allowed_encodings(st, self.base);
        let Some(cache) = self.choices.get(st as usize) else {
            return base();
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
        (availability_with(self.base, st, self.rules) != Availability::Available)
            .then_some("this target does not have the type")
    }

    pub fn offered(self, st: Subtype, grass: bool) -> bool {
        !self.unavailable
            && engine::policy::offered_for(self.base, st, grass)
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
            let old = t.active.as_ref().and_then(|s| s.loaded());
            let files = snapshot.loaded();
            let renamed = files.zip(old).is_some_and(|(a, b)| {
                a.rules
                    .keys()
                    .map(TargetId::as_str)
                    .ne(b.rules.keys().map(TargetId::as_str))
            });
            if files != old || renamed {
                t.revision += 1;
                t.menu.clear();
                t.selected = None;
                if let Some(files) = files {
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
        ModeKey(
            self.type_target(),
            self.targets.selected.as_ref().map(|s| s.id.clone()),
            self.targets.revision,
        )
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
        let Some(s) = &self.targets.selected else {
            if self.export_mode.is_some() {
                return self.target.into();
            }
            return self
                .project
                .as_ref()
                .and_then(|p| p.target())
                .unwrap_or(self.target)
                .into();
        };
        Mode {
            base: s.rules.as_ref().map_or(self.target, |r| r.base),
            rules: s.rules.as_deref(),
            choices: &s.choices,
            unavailable: s.rules.is_none(),
        }
    }

    pub(super) fn target_problems(&self) -> impl Iterator<Item = (TargetProblem, bool)> + '_ {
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
        broken.chain(missing)
    }

    // Commands pin one snapshot for the whole run. Window writes must still match
    // the plan the user saw, including when the target was edited outside the app.
    pub(super) fn target_changed(&mut self) -> Option<String> {
        if self.export_mode.is_some() {
            return None;
        }
        if (self.custom_mode() || self.target_rules.is_some()) && self.full_plan_pending() {
            return Some("Wait for the new plan, then export again.".into());
        }
        let r = self.target_rules.as_ref()?;
        if r.id
            .resolve(self.targets_dir.as_deref())
            .is_ok_and(|c| c.rules() == Some(r.as_ref()))
        {
            return None;
        }
        let why = format!(
            "{}.toml changed or can't be read. Check the new plan before exporting.",
            r.id.as_str()
        );
        self.drop_waiting_export();
        self.replan();
        Some(why)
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
        assert!(m.target_problems().any(|(_, used)| used));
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
