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

#[derive(Default)]
pub(super) struct WindowTargets {
    pub active: Arc<CommandTargets>,
    pub pending: Option<Arc<CommandTargets>>,
    menu: Vec<Arc<TargetRules>>,
    pub id: Option<Arc<str>>,
    revision: u64,
    choices: Vec<Pairs>,
    // The document can change before its plan lands. Keep Also out of that
    // request too, without looking up the target text on each frame.
    custom: bool,
}

#[derive(Clone, Copy)]
pub struct Mode<'a> {
    pub(crate) base: Target,
    pub(crate) rules: Option<&'a TargetRules>,
    choices: &'a [Pairs],
}

impl From<Target> for Mode<'_> {
    fn from(base: Target) -> Self {
        Self {
            base,
            rules: None,
            choices: &[],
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
        self.rules.is_none_or(|r| r.allows(f))
    }

    pub fn legacy_only(self) -> bool {
        self.rules.is_some_and(TargetRules::legacy_only)
    }
    pub(crate) fn lock(self, st: Subtype) -> Option<&'static str> {
        use engine::policy::{availability_with, Availability};
        (availability_with(self.base, st, self.rules) != Availability::Available)
            .then_some("this target does not have the type")
    }

    pub fn offered(self, st: Subtype, grass: bool) -> bool {
        engine::policy::offered_for(self.base, st, grass)
            && (self.rules.is_none() || self.lock(st).is_none())
    }
}

impl AppModel {
    pub(super) fn begin_mode(&mut self) {
        if self.export_mode.is_none() {
            self.targets.custom = match self.project.as_ref().filter(|p| p.target_text().is_some())
            {
                Some(doc) => doc.target().is_none(),
                None => self.custom_id().is_some(),
            };
        }
    }

    pub(super) fn land_targets(&mut self) {
        let old = self.mode_key();
        let t = &mut self.targets;
        if let Some(snapshot) = t.pending.take() {
            // Folded ids compare equal even after a case-only rename.
            let spelling_changed =
                snapshot
                    .loaded()
                    .zip(t.active.loaded())
                    .is_some_and(|(a, b)| {
                        a.rules
                            .keys()
                            .map(TargetId::as_str)
                            .ne(b.rules.keys().map(TargetId::as_str))
                    });
            if snapshot.loaded() != t.active.loaded() || spelling_changed {
                t.revision += 1;
                t.menu.clear();
                if let Some(files) = snapshot.loaded() {
                    t.menu.extend(files.rules.values().cloned());
                    t.menu.sort_by_cached_key(|r| r.name.to_lowercase());
                }
            }
            t.active = snapshot;
        }
        t.id = self
            .target_rules
            .as_ref()
            .map(|r| &r.id)
            .or_else(|| t.active.requested_custom())
            .map(|id| Arc::from(id.as_str()));
        t.custom = t.id.is_some() && self.export_mode.is_none();
        if old != self.mode_key() || self.target_rules.is_none() {
            self.targets.choices.clear();
            if self.target_rules.is_some() {
                self.targets
                    .choices
                    .resize_with(Subtype::ALL.len(), OnceCell::new);
            }
        }
    }

    pub(crate) fn mode_key(&self) -> ModeKey {
        ModeKey(self.target, self.targets.id.clone(), self.targets.revision)
    }

    pub(crate) fn modes(&self) -> &[Arc<TargetRules>] {
        &self.targets.menu
    }

    pub(crate) fn custom_id(&self) -> Option<&str> {
        self.targets.id.as_deref()
    }

    pub(crate) fn mode_label(&self) -> &str {
        self.target_rules
            .as_ref()
            .map(|r| r.name.as_str())
            .or_else(|| self.custom_id())
            .unwrap_or_else(|| code_text::target_label(self.target))
    }

    pub(crate) fn mode_name(&self) -> &str {
        if self.custom_id().is_some() {
            self.mode_label()
        } else {
            code_text::target_name(self.target)
        }
    }

    pub(crate) fn custom_mode(&self) -> bool {
        self.targets.custom
    }

    pub fn type_mode(&self) -> Mode<'_> {
        let base = self.type_target();
        if base != self.target {
            return base.into();
        }
        Mode {
            base,
            rules: self.target_rules.as_deref(),
            choices: &self.targets.choices,
        }
    }

    pub(super) fn target_problems(&self) -> impl Iterator<Item = (TargetProblem, bool)> + '_ {
        let snap = &self.targets.active;
        let files = snap.loaded();
        let failed = files.and_then(|f| f.choose(snap.requested_custom()?).err());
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

    pub fn set_target_id(&mut self, id: TargetId) {
        self.edit("Mode", move |p| p.set_target_id(&id));
    }
}
