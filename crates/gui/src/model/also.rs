//! Track A (DECISIONS Note CN): "Also export as" Vanilla and Complex Material in the GUI model (Task 11, C1 under
//! layout v2). The ticks and settings are `[export]` in `sdc.toml` (TA9), the location is `[project] also_location`
//! in `sdc-project.toml` (TA10). Review opens whenever a tick is on, and its Export is the only way out (CA2).
use super::sets::SetView;
use super::{messages, sets, AppModel, SetTarget};
use crate::project::ProjectDoc;
use engine::also::{AlsoSpec, AlsoSummary, Phase};
use engine::config::Target;
use engine::presets::{AlsoTarget, ExportConfig};
use engine::sets::OutputKey;
use engine::shader::Shader;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// TA20, the engine's refusal text: a project in the vanilla mode has no PBR folder to derive from.
pub const NEEDS_CS: &str = "Also export needs the cs mode: the PBR folder is the cs export";
/// Review Focus 5 (P9): the gate's reason while `sdc.toml` has the read-only flag and a tick is on.
pub const TOML_READ_ONLY: &str = "sdc.toml is read-only: Also export settings could not be saved";
/// Every Also edit is refused while an export runs; the status line, and the hover of the disabled controls.
pub const EXPORT_RUNNING: &str = "Wait for the export to finish";

/// TA11: a set Vanilla and CM derive from, by its PBR-phase shader pick (as `engine::also::derive_sets` reads it).
pub fn is_pbr_set(v: &sets::SetView) -> bool {
    v.shader.as_ref().is_some_and(|p| p.shader.is_pbr_family())
}

// Document-only cards have no engine shader pick. Use their saved shader or borrowed diffuse.
pub(crate) fn document_pbr_set(v: &sets::SetView) -> bool {
    v.key.is_empty() && v.shader_choice.map_or(v.pbr, Shader::is_pbr_family)
}

/// (Vanilla, CM) ticked in configuration `c`.
fn ticks_of(c: &ExportConfig) -> (bool, bool) {
    (
        c.also.contains(&AlsoTarget::Vanilla),
        c.also.contains(&AlsoTarget::Cm),
    )
}

/// Why an "Also export as" tick (`on`: ticked now) is off, in one order for Export to ▾, Review and the set editor's
/// Also export tab (Note JI2): `busy` (the caller's text), no folder (the model's edit would be a silent no-op), a
/// read-only `sdc.toml`, then TA20 for an unticked box outside the cs mode (a tick left from it stays clickable).
pub fn tick_off(m: &AppModel, on: bool, busy: Option<&str>) -> Option<String> {
    busy.map(str::to_string)
        .or_else(|| {
            m.project
                .is_none()
                .then(|| "Open a folder first".to_string())
        })
        .or_else(|| m.toml_read_only_reason())
        .or_else(|| (!on && m.target != Target::Cs).then(|| NEEDS_CS.to_string()))
}

pub(super) fn phase_name(p: Phase) -> &'static str {
    match p {
        Phase::Pbr => "PBR",
        Phase::Vanilla => "Vanilla",
        Phase::Cm => "CM",
    }
}

pub(crate) const CUSTOM_MODE: &str =
    "Also export needs the Community Shaders (cs) mode. Your settings stay in sdc.toml.";

impl AppModel {
    /// `[export]` of the project (the default without a usable `sdc.toml`).
    pub fn also_config(&self) -> ExportConfig {
        self.export_project()
            .map(ProjectDoc::export_config)
            .unwrap_or_default()
    }

    /// Reads `[export]` by borrow (the default without a usable `sdc.toml`), for per-frame and per-entry callers.
    pub(crate) fn with_also_config<T>(&self, read: impl FnOnce(&ExportConfig) -> T) -> T {
        match self.export_project() {
            Some(p) => p.with_export_config(read),
            None => read(&ExportConfig::default()),
        }
    }

    fn export_project(&self) -> Option<&ProjectDoc> {
        #[cfg(feature = "test-hooks")]
        sets::count_root_read(true);
        self.project
            .as_ref()
            .filter(|p| !p.read_only() && !self.custom_mode())
    }

    /// (Vanilla, CM) from `[export] also`.
    pub fn also_ticks(&self) -> (bool, bool) {
        self.also_summary().0
    }

    pub(crate) fn also_summary(&self) -> ((bool, bool), usize) {
        self.export_project()
            .map(|p| p.with_export_config(|c| (ticks_of(c), c.skip.len())))
            .unwrap_or_default()
    }

    /// Either tick is on.
    pub fn also_on(&self) -> bool {
        let (v, c) = self.also_ticks();
        v || c
    }

    /// Note HF10: the ticks run on a whole-project export only (owner: "Also export can be left to a whole project
    /// export"), so they neither open Review for a scoped one nor gate it.
    pub fn also_runs(&self) -> bool {
        self.also_on() && self.export_scope().is_none()
    }

    /// One `[export]` edit, one undo step, planned again (the PBR folder is the plan's output root, TA10).
    fn edit_export(&mut self, label: &str, f: impl FnOnce(&mut ProjectDoc)) {
        if self.custom_mode() {
            self.status_line = CUSTOM_MODE.into();
            return;
        }
        // So the plan on screen and the NIF root match the running export (the finishers use roots captured at its
        // start). Undo and Redo are not guarded: harmless for the same reason (review M4).
        if self.export.running.is_some() {
            self.status_line = EXPORT_RUNNING.into();
            return;
        }
        self.edit(label, f);
    }

    fn edit_config(&mut self, label: &str, f: impl FnOnce(&mut ExportConfig)) {
        let mut c = self.also_config();
        f(&mut c);
        self.edit_export(label, move |p| p.set_export_config(&c));
    }

    /// Tick or untick "Also export as" Vanilla or CM. Ticking is refused (no edit) outside the cs mode, with TA20's
    /// reason; unticking always works, so a tick left from the cs mode can be cleared.
    pub fn set_also_tick(&mut self, t: AlsoTarget, on: bool) {
        if on && self.target != Target::Cs {
            self.status_line = NEEDS_CS.into();
            return;
        }
        self.edit_config("Also export as", |c| {
            // The other one stays where the user has it.
            c.also.retain(|x| *x != t || on);
            if on && !c.also.contains(&t) {
                let at = if t == AlsoTarget::Vanilla {
                    0
                } else {
                    c.also.len()
                };
                c.also.insert(at, t);
            }
        });
    }

    /// The names, Keep metal brightness and its strength and the `[export.legacy]` recipe values.
    pub fn set_also_settings(&mut self, f: impl FnOnce(&mut ExportConfig)) {
        self.edit_config("Also export settings", f);
    }

    /// C2: leave a set out of Vanilla and CM (TA9 `[export] skip`), one undo step.
    pub fn set_skip_also(&mut self, set_id: &str, on: bool) {
        if let Some(why) = self.renaming() {
            self.status_line = why.into();
            return;
        }
        let id = set_id.to_string();
        self.edit_export("Skip vanilla/CM for this set", move |p| {
            p.set_skip_also(&id, on)
        });
    }

    /// Note JI2 (correction 6): the set Review's "Recipe settings…" opens: the selected set when it is PBR, else
    /// the first PBR set in list order that is not skipped, else the first PBR set; `None` without a PBR set.
    pub fn recipe_set(&self) -> Option<SetTarget> {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::RecipeSearches);
        let all = sets::views(self);
        let pbr = || all.iter().filter(|v| is_pbr_set(v) || document_pbr_set(v));
        if let Some(target) = self.selection.set_target() {
            if let Some(v) = pbr().find(|v| target.matches(v)) {
                return Some(SetTarget::view(v));
            }
        }
        self.with_also_config(|c| {
            pbr()
                .find(|v| !c.skip.iter().any(|s| engine::sets::same_id(s, &v.id)))
                .or_else(|| pbr().next())
                .map(SetTarget::view)
        })
    }

    /// Whether `recipe_set` finds a set: any PBR set. Review draws its "Recipe settings…" link by this each frame, and
    /// building the target would search the skip list for it.
    pub fn has_recipe_set(&self) -> bool {
        sets::views(self)
            .iter()
            .any(|v| is_pbr_set(v) || document_pbr_set(v))
    }

    /// C2: set `id` is in `[export] skip`.
    pub fn also_skipped(&self, id: &str) -> bool {
        self.with_also_config(|c| c.skip.iter().any(|s| engine::sets::same_id(s, id)))
    }

    /// TA10: `[project] also_location`, one undo step (with the `sdc-project.toml` text), planned again.
    pub fn set_also_location(&mut self, p: &Path) {
        if self.export.running.is_some() {
            self.status_line = EXPORT_RUNNING.into();
            return;
        }
        let p = p.to_path_buf();
        self.edit_docs("Also export location", None, true, move |_, s| {
            s.set_also_location(&p)
        });
    }

    /// TA10: where the three folders go: `[project] also_location`, else the export folder.
    pub fn also_location(&self) -> PathBuf {
        self.chosen_also_location()
            .unwrap_or_else(|| self.export_root())
    }

    /// `sdc export`'s `-o`, else `[project] also_location`, if set.
    fn chosen_also_location(&self) -> Option<PathBuf> {
        let out = self.export_mode.as_ref().and_then(|mode| mode.out.clone());
        out.or_else(|| self.sets_doc.as_ref().and_then(|d| d.also_location()))
    }

    /// The project name the engine names the folders by: the opened folder's name (`also::project_name`). From the
    /// path alone (Note ST1): the frame asks for it, and the engine's own looks on the disk whether it is a file, which
    /// an opened folder is not.
    fn also_project(&self) -> Result<String, String> {
        let root = self.root.as_ref().ok_or("Open a folder first")?;
        let abs = std::path::absolute(root).unwrap_or_else(|_| root.clone());
        abs.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| format!("{} has no folder name", abs.display()))
    }

    /// The PBR, Vanilla and CM folders: the location joined with `[export.names]` (default `<project> PBR`, …).
    pub fn also_folders(&self) -> [PathBuf; 3] {
        let loc = self.also_location();
        self.with_also_config(|c| self.folders_in(c, loc))
    }

    /// `also_folders` under location `loc`, named by configuration `c`.
    pub(super) fn folders_in(&self, c: &ExportConfig, loc: PathBuf) -> [PathBuf; 3] {
        c.folder_names(&self.also_project().unwrap_or_default())
            .map(|n| loc.join(n))
    }

    /// The PBR folder whenever a tick is on (not "while running": the finishers run after `running` is cleared).
    /// Review M1: only in the cs mode, so a tick left from it never sends the plan or the NIF edits into a PBR folder
    /// no export can fill (Review names TA20 instead).
    pub fn also_root(&self) -> Option<PathBuf> {
        self.also_root_in(&self.export_root())
    }

    /// Borrow the cached configuration: a root lookup on a warm Assign frame never copies the skip list.
    fn also_root_in(&self, export: &Path) -> Option<PathBuf> {
        self.export_project()?.with_export_config(|c| {
            let (vanilla, cm) = ticks_of(c);
            ((vanilla || cm) && self.target == Target::Cs).then(|| {
                let loc = self
                    .chosen_also_location()
                    .unwrap_or_else(|| export.to_path_buf());
                let [pbr, ..] = self.folders_in(c, loc);
                pbr
            })
        })
    }

    /// The folder the plan and the PBR outputs are under: the PBR folder while a tick is on, else the export folder.
    pub fn output_root(&self) -> PathBuf {
        // E7 (test hook, ruling 3c-49): a call made while `review_writes` runs is one of its file-system queries.
        #[cfg(feature = "test-hooks")]
        if self.review_writes_probe.get() {
            self.review_writes_fs.set(self.review_writes_fs.get() + 1);
        }
        self.output_root_in(&self.export_root())
    }

    /// `sets::output_roots` already read the export folder; use that same path for both roots.
    pub(crate) fn output_root_in(&self, export: &Path) -> PathBuf {
        self.also_root_in(export)
            .unwrap_or_else(|| export.to_path_buf())
    }

    /// Note CI29 / P16: where NIF edits go, handed to the Meshes model every frame by `app.rs`: `output_root()` when
    /// an export folder is chosen for the project, else `None` (no fallback mod, Note GD5; Note FB1: never `<root>\sdc-out`).
    pub fn nif_export_root(&self) -> Option<PathBuf> {
        self.export_folder_chosen().map(|_| self.output_root())
    }

    /// The chosen destination for "Copy CLI command" (XA13). Never offer the fallback sdc-out.
    pub fn cli_output(&self) -> Option<PathBuf> {
        if self.also_on() {
            if let Some(location) = self.chosen_also_location() {
                return Some(location);
            }
        }
        self.export_folder_chosen()
    }

    /// Re-check A5: the file a Problems `At::File` key names when it is a Vanilla or CM row of the last Also export
    /// (`"<folder name>/…"`); `None` for any other key, which selects its texture as before.
    pub fn also_file(&self, key: &str) -> Option<PathBuf> {
        let folders = self.also_written.as_ref()?;
        folders[1..].iter().find_map(|f| {
            let name = f.file_name()?.to_string_lossy();
            let rest = key
                .get(..name.len() + 1)
                .filter(|h| h.eq_ignore_ascii_case(&format!("{name}/")))
                .map(|_| &key[name.len() + 1..])?;
            Some(f.join(rest))
        })
    }

    /// The three folders the last Also export wrote (from its summary), for as long as this folder is open.
    pub fn also_folders_written(&self) -> Option<&[PathBuf; 3]> {
        self.also_written.as_ref()
    }

    /// Task 13 M3: a PBR grass set is not skipped, so the CM folder gets its complex-grass stack (Review's CM text).
    pub fn also_grass(&self) -> bool {
        sets::views(self).iter().any(|v| {
            v.shader
                .as_ref()
                .is_some_and(|p| p.shader == Shader::PbrGrass)
                && !self.excluded_sets().contains(&v.key)
                && !self.also_skipped(&v.id)
        })
    }

    /// Note HF11: the export's `skip` list includes the sets of excluded groups.
    fn also_run_config(&self) -> ExportConfig {
        let mut cfg = self.also_config();
        cfg.skip.extend(
            self.sets_doc
                .iter()
                .flat_map(|d| d.groups())
                .filter(|g| g.excluded)
                .flat_map(|g| g.sets),
        );
        cfg
    }

    /// The outputs whose path the PBR folder alone takes, each with the one the Vanilla and CM folders take instead (Note
    /// RL4). There a file lies at its own set's place: the one the user typed, else its source's. The `pbr` folder of a
    /// path goes in the engine (`engine::derive::vanilla_rel`).
    fn pbr_only(&self, views: &[SetView]) -> BTreeMap<OutputKey, Option<PathBuf>> {
        let homes = sets::packed_owners(views);
        let mut by_id: HashMap<&str, &SetView> = HashMap::new();
        for v in views {
            by_id.entry(&*v.id).or_insert(v);
        }
        let sent = self.last_inputs.as_ref().map(|l| &l.output_paths);
        let mut out = BTreeMap::new();
        // As in add_stored_names, a named member takes precedence over a borrower's candidate.
        let mut named = std::collections::BTreeSet::new();
        for name in sets::stored_names(self, views) {
            if name.also.is_some() && sent.is_none_or(|s| s.get(&name.key) == Some(&name.path)) {
                out.insert(name.key.clone(), name.also);
            }
            named.insert(name.key);
        }
        for (owner, key, path) in sets::output_candidates(self, views) {
            // A path of a mapping is not in the candidates and stays.
            if named.contains(&key) || sent.is_some_and(|s| s.get(&key) != Some(&path)) {
                continue;
            }
            let home = match &key {
                OutputKey::File(file) => homes.get(&**file).copied(),
                OutputKey::Packed { set, .. } => Some(&**set),
            };
            let typed = home.and_then(|id| sets::typed_prefix(self, by_id.get(id)?));
            let place = match typed {
                Some(_) if home == Some(&*owner) => continue,
                Some(prefix) => (by_id.get(&*owner))
                    .and_then(|v| path.to_str()?.get(v.prefix.as_ref()?.len()..))
                    .map(|suffix| format!("{}{suffix}", prefix.replace('\\', "/")).into()),
                None => None,
            };
            out.insert(key, place);
        }
        out
    }

    /// The PBR folder's file of each `pbr_only` output → where the Vanilla folder has it, before the fold of
    /// `engine::derive::vanilla_rel`.
    pub(super) fn vanilla_places(&self, views: &[SetView]) -> HashMap<PathBuf, PathBuf> {
        let moved = self.pbr_only(views);
        let Some(defaults) = sets::DefaultOutputs::new(self).filter(|_| !moved.is_empty()) else {
            return HashMap::new();
        };
        let owners = sets::packed_owners(views);
        let members: HashMap<&str, &[String]> =
            views.iter().map(|v| (&*v.id, &*v.members)).collect();
        let root = self.output_root();
        (self.items.iter())
            .filter_map(|item| {
                let key = sets::item_output_key_in(&owners, item)?;
                let job = item.job.as_ref()?;
                let place = match moved.get(&key)? {
                    Some(path) => root.join(path),
                    None => {
                        let set = owners.get(&*item.key).and_then(|id| members.get(id));
                        defaults.output(item, set.copied().unwrap_or_default())?
                    }
                };
                Some((job.output.clone(), place))
            })
            .collect()
    }

    /// What `run_also` needs besides the request: the config, the location, TA13's `scanned` and `pbr_only`.
    pub fn also_spec(&self) -> AlsoSpec {
        AlsoSpec {
            pbr_only: self.pbr_only(&sets::views(self)),
            cfg: self.also_run_config(),
            location: self.also_location(),
            scanned: !self.mesh_votes.is_empty(),
        }
    }

    /// `sdc.toml`'s writability as Review's gate reads it, with a tick on: taken when Review opens and again before
    /// its Export runs (P9), never per frame (ui-rules 9.4). `None` in export mode, which saves nothing (Note PX).
    pub(super) fn also_toml_unwritable(&self) -> Option<String> {
        if self.saves_nothing() || !self.also_runs() {
            return None;
        }
        self.toml_unwritable_now()
    }

    /// Why `sdc.toml` cannot be saved now (one metadata read), whatever the scope; `None`: writable. The whole-project
    /// header's drawing cache reads it (ruling 3c-28), Review through `also_toml_unwritable`.
    pub(super) fn toml_unwritable_now(&self) -> Option<String> {
        self.sdc_toml_writable()
            .err()
            .map(|_| TOML_READ_ONLY.to_string())
    }

    /// Review's Also rows, in A9's order: the read-only `sdc.toml`, the cs mode (TA20), the location (TA19), the
    /// `[export]` values. The first `Err` is the button's reason.
    pub fn also_gate(&self) -> Result<(), String> {
        self.also_gate_with(
            self.review
                .as_ref()
                .and_then(|r| r.toml_unwritable.as_deref()),
        )
    }

    /// `also_gate` for a writability reading the caller took (`None`: writable): Review's own, taken when it opened,
    /// or the whole-project header's (ruling 3c-28).
    pub(super) fn also_gate_with(&self, toml_unwritable: Option<&str>) -> Result<(), String> {
        if let Some(why) = toml_unwritable {
            return Err(why.to_string());
        }
        self.also_settings(true)
    }

    /// Status can check the saved names and target before a location is chosen.
    pub(super) fn also_settings(&self, destination: bool) -> Result<(), String> {
        if self.target != Target::Cs {
            return Err(NEEDS_CS.into());
        }
        // The engine refuses an input with no folder name (a drive root) when it names the folders.
        let project = self.also_project()?;
        if destination {
            let root = self.root.clone().unwrap_or_default();
            engine::also::check_location(&[root], &self.also_location(), &self.also_folders())?;
        }
        let cfg = self.also_config();
        cfg.check()?;
        // Review M3: a custom name equal to another folder's default, refused here rather than at run time.
        engine::also::check_names(&cfg, &project)
    }

    /// Note PV: the folder names while a tick puts every output under the PBR folder (`also_root_in`): a scoped export
    /// and a NIF edit write there without `also_gate`.
    pub(super) fn check_also_names(&self) -> Result<(), String> {
        if !self.also_on() || self.target != Target::Cs {
            return Ok(());
        }
        let cfg = self.also_config();
        cfg.check_names()?;
        engine::also::check_names(&cfg, &self.also_project()?)
    }

    /// Note JF1: the folders an Also export writes beside the PBR folder, as the count's texts name them (CM needs
    /// Vanilla, TA30). They get no number: their files are planned by the export itself, after the PBR folder.
    pub fn also_extra_folders(&self) -> &'static str {
        if self.also_ticks().1 {
            "Vanilla and CM folders"
        } else {
            "Vanilla folder"
        }
    }

    /// The worker's `AlsoFinished`: the summary becomes notes, never a dialog. A phase error is an error (CN56: a
    /// PBR-run failure is `Ok` from `run_also`), not a success.
    pub(super) fn also_finished(&mut self, s: AlsoSummary) {
        self.export.notes.extend(s.notes.iter().cloned());
        // CN99: why a PBR set got no Vanilla or CM files (left out, undecided, DDS, ...).
        self.export
            .notes
            .extend(s.sets.iter().map(|n| format!("{}: {}", n.id, n.why)));
        if s.copied > 0 {
            self.export.notes.push(format!(
                "{} Vanilla file{} copied from the PBR folder",
                s.copied,
                if s.copied == 1 { "" } else { "s" }
            ));
        }
        if let Some(p) = s.cancelled_after {
            self.export.notes.push(format!(
                "Also export cancelled after the {} phase",
                phase_name(p)
            ));
        }
        self.also_phases = s
            .phases
            .iter()
            .map(|(p, b)| {
                (
                    *p,
                    b.failed > 0 || s.error.as_ref().is_some_and(|e| e.0 == *p),
                )
            })
            .collect();
        if let Some((phase, msg, code)) = &s.error {
            if !self.also_phases.iter().any(|(p, _)| p == phase) {
                self.also_phases.push((*phase, true));
            }
            let t = format!(
                "Also export: the {} phase failed (exit {code}): {msg}",
                phase_name(*phase)
            );
            self.export.notes.push(t.clone());
            // Review M2: a PBR-phase error is the export's `Err`, logged and shown once by `export_ended`.
            if *phase != Phase::Pbr {
                self.messages.notify(messages::Severity::Error, t.clone());
                self.also_error = Some(t);
            }
        }
        let phases = s
            .phases
            .iter()
            .filter_map(|(phase, batch)| {
                let idx = match phase {
                    Phase::Pbr => return None,
                    Phase::Vanilla => 1,
                    Phase::Cm => 2,
                };
                Some((
                    *phase,
                    self.export.secondary_outcomes(batch, &s.folders[idx]),
                ))
            })
            .collect();
        self.export.result = Some(super::export::ExportResult {
            phases,
            copied: s.copied,
            phase_error: self.also_error.clone(),
            ..Default::default()
        });
        self.also_written = Some(s.folders);
    }

    /// Final review I2: the worker's `AlsoWalked`, after the JSON: the walk's notes (only theirs), then the export
    /// ends. A late one, after a panic or a new export, is dropped.
    pub(super) fn also_walked(&mut self, s: AlsoSummary) {
        let Some(failure) = self.also_tail.take() else {
            return;
        };
        // Note GF8: a cancel in this phase abandons the queued NIF export, as one during the conversion does.
        if self.export.running.take().is_some_and(|c| c.is_cancelled()) {
            self.abandon_nif_export();
            self.export.cancelled = true;
        }
        self.export.notes.extend(s.notes.iter().cloned());
        let run = self.export.detail.as_mut().and_then(|d| d.run.as_mut());
        if let Some(super::export::RunDetail::Also(all)) = run {
            all.notes.extend(s.notes);
        }
        self.after_export(failure);
    }
}

/// Final review I2: the files of `files` (`/`-separated paths under `root`, with their text) that now hold exactly
/// that text: written by this export or found current. Their paths go to the Also export's walk.
pub(super) fn current_files(root: &Path, files: &[(String, String)]) -> Vec<PathBuf> {
    files
        .iter()
        .map(|(rel, text)| (root.join(rel), text))
        .filter(|(p, text)| {
            #[cfg(feature = "test-hooks")]
            super::hot(super::Hot::WalkListReads);
            std::fs::read(p).is_ok_and(|b| b == text.as_bytes())
        })
        .map(|(p, _)| p)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::export::RowState;
    use super::super::tests::{bare_model, panicked};
    use engine::also::{AlsoSummary, Phase};
    use engine::events::{EngineEvent, EventKind, EVENT_SCHEMA};

    #[test]
    fn repeated_also_reads_borrow_the_same_skip_list_until_an_edit() {
        let dir = tempfile::tempdir().unwrap();
        let mut doc = super::ProjectDoc::open(dir.path());
        doc.set_skip_also("rock", true);
        doc.with_export_config(|first| {
            assert_eq!(first.skip, ["rock"]);
            doc.with_export_config(|second| assert!(std::ptr::eq(&first.skip[0], &second.skip[0])));
        });
        doc.set_skip_also("rock", false);
        doc.with_export_config(|cfg| assert!(cfg.skip.is_empty()));
    }

    fn discovered(m: &mut super::AppModel, job: &str) {
        m.export.on_event(EngineEvent {
            schema: EVENT_SCHEMA,
            seq: 0,
            ts: String::new(),
            batch: "b".into(),
            job: Some(job.into()),
            set: None,
            path: Some(format!("in/{job}")),
            kind: EventKind::FileDiscovered {
                output: format!("out/{job}"),
            },
        });
    }

    /// Task 7 review L3: a refusal or plan error after the PBR plan emitted its rows (no `BatchDone`) leaves no row
    /// queued: each ends as failed with the reason.
    #[test]
    fn an_also_export_error_ends_every_queued_row() {
        let mut m = bare_model();
        m.export.running = Some(Default::default());
        discovered(&mut m, "a.dds");
        discovered(&mut m, "textures Vanilla/a.dds");
        m.end_export_with(Err(super::NEEDS_CS.into()));
        assert!(m
            .export
            .rows
            .iter()
            .all(|r| r.state == RowState::Failed(format!("not run: {}", super::NEEDS_CS))));
    }

    /// A cancel ends the rows the engine never reached (a cancelled copy has no event) as cancelled.
    #[test]
    fn a_cancelled_also_export_ends_its_queued_rows_as_cancelled() {
        let mut m = bare_model();
        let c = engine::api::CancelToken::default();
        c.cancel();
        m.export.running = Some(c);
        discovered(&mut m, "textures Vanilla/a.dds");
        m.end_export_with(Ok(Default::default()));
        assert_eq!(m.export.rows[0].state, RowState::Cancelled);
    }

    /// A summary with 2 converted in the PBR phase, 3 copies, and an error in `phase`.
    fn summary(phase: Option<Phase>) -> AlsoSummary {
        AlsoSummary {
            phases: vec![(
                Phase::Pbr,
                engine::api::BatchSummary {
                    converted: 2,
                    ..Default::default()
                },
            )],
            copied: 3,
            sets: vec![],
            folders: Default::default(),
            notes: vec![],
            helper_lines: vec![],
            cancelled_after: None,
            error: phase.map(|p| (p, "plan broke".to_string(), 3)),
            unmade: vec![],
            not_run: vec![],
        }
    }

    /// CN56 in the worker: a PBR-phase error is the export's `Err` (nothing written after it); a later phase's is
    /// `Ok` with the copies counted as written.
    #[test]
    fn the_worker_maps_a_pbr_phase_error_to_err() {
        use crate::worker::also_done;
        assert_eq!(
            also_done(&summary(Some(Phase::Pbr))),
            Err("plan broke".into())
        );
        for p in [None, Some(Phase::Vanilla), Some(Phase::Cm)] {
            assert_eq!(also_done(&summary(p)).map(|b| b.converted), Ok(5), "{p:?}");
        }
    }

    /// Review M2: a PBR-phase error is logged once ("Export failed", plus the dialog), as a plain export's.
    #[test]
    fn a_pbr_phase_error_is_logged_once() {
        let mut m = bare_model();
        m.export.running = Some(Default::default());
        m.also_finished(summary(Some(Phase::Pbr)));
        m.end_export_with(Err("plan broke".into()));
        let n = m
            .messages
            .entries()
            .filter(|e| e.text.contains("plan broke"))
            .count();
        assert_eq!(n, 1);
        assert!(matches!(m.dialog, Some(super::super::Dialog::Error(_))));
    }

    /// Note ST1: the frame's read of the project name looks at no disk. A root that is a file tells the two apart: a
    /// look would name its folder.
    #[test]
    fn the_project_name_comes_from_the_opened_path_alone() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("Mod");
        std::fs::write(&root, "").unwrap();
        let mut m = bare_model();
        m.root = Some(root);
        assert_eq!(m.also_project(), Ok("Mod".to_string()));
    }

    /// Note FP2 (supersedes "a plain export keeps its rows"): a plain export that ends with an error sweeps too.
    #[test]
    fn a_plain_export_error_ends_its_rows() {
        let mut m = bare_model();
        m.export.running = Some(Default::default());
        discovered(&mut m, "a.dds");
        m.end_export_with(Err("x".into()));
        assert_eq!(
            m.export.rows[0].state,
            RowState::Failed("not run: x".into())
        );
    }

    /// CN56 carried: a later phase's error in `AlsoSummary::error` is an error, and the export's end is logged as
    /// one, not as a success; the PBR folder's finishers still run (the summary is `Ok`).
    #[test]
    fn a_later_phase_error_is_shown_as_an_error() {
        use super::super::messages::Severity;
        let mut m = bare_model();
        m.export.running = Some(Default::default());
        discovered(&mut m, "textures Vanilla/a.dds");
        m.also_finished(summary(Some(Phase::Vanilla)));
        m.end_export_with(Ok(Default::default()));
        let last = m.messages.entries().next_back().unwrap();
        assert_eq!(last.severity, Severity::Error, "{}", last.text);
        assert!(m.messages.entries().any(|e| e
            .text
            .contains("the Vanilla phase failed (exit 3): plan broke")));
        assert!(matches!(&m.export.rows[0].state, RowState::Failed(e) if e.contains("plan broke")));
    }

    /// Re-review N2: only a file whose bytes equal this export's text goes to the walk; a different or missing
    /// one does not.
    #[test]
    fn current_files_takes_only_files_that_hold_this_exports_text() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("sub")).unwrap();
        std::fs::write(d.path().join("sub/same.json"), "{}").unwrap();
        std::fs::write(d.path().join("other.json"), "{\"edited\":1}").unwrap();
        let files = [
            ("sub/same.json".to_string(), "{}".to_string()),
            ("other.json".to_string(), "{}".to_string()),
            ("missing.json".to_string(), "{}".to_string()),
        ];
        assert_eq!(
            super::current_files(d.path(), &files),
            [d.path().join("sub/same.json")]
        );
    }

    /// Final review I2: a panic while the walk runs ends the export once; a late `AlsoWalked` is then dropped.
    #[test]
    fn a_panic_while_walking_ends_the_export_and_a_late_walk_result_is_dropped() {
        let mut m = bare_model();
        m.export.running = Some(Default::default());
        m.also_tail = Some(None);
        m.handle(panicked("export"));
        assert!(m.export.running.is_none() && m.also_tail.is_none());
        let n = m
            .messages
            .entries()
            .filter(|e| e.text.starts_with("Export failed"))
            .count();
        assert_eq!(n, 1);
        m.export.running = Some(Default::default());
        let mut s = summary(None);
        s.notes = vec!["late".into()];
        m.also_walked(s);
        assert!(m.export.running.is_some(), "another export's token stays");
        assert!(!m.export.notes.contains(&"late".to_string()));
    }

    /// Note GF8: a cancel while the walk runs (the re-armed token) abandons the queued NIF export, as a cancel during
    /// the conversion does; app.rs writes NIF edits only on `take_nif_export_due`.
    #[test]
    fn a_cancel_while_walking_makes_no_nif_export_due() {
        let mut m = bare_model();
        m.export.running = Some(Default::default());
        m.export.running.as_ref().unwrap().cancel();
        m.also_tail = Some(None);
        m.nif_export_queued = Some(Default::default());
        m.also_walked(summary(None));
        assert!(m.export.running.is_none());
        assert!(
            !m.take_nif_export_due(),
            "a cancelled run writes no NIF edits"
        );
        assert!(
            m.nif_clear_answers_request,
            "and drops its Review answers (GF9)"
        );
        // An uncancelled walk still hands the NIF export over.
        m.export.running = Some(Default::default());
        m.also_tail = Some(None);
        m.nif_export_queued = Some(Default::default());
        m.also_walked(summary(None));
        assert!(m.take_nif_export_due());
    }

    /// The worker tags its panic "export": an Also export's panic ends the export, so Export works again.
    #[test]
    fn an_also_export_panic_ends_the_export() {
        let mut m = bare_model();
        m.export.running = Some(Default::default());
        discovered(&mut m, "textures Vanilla/a.dds");
        m.handle(panicked("export"));
        assert!(m.export.running.is_none());
        assert!(m.export.rows.iter().all(|r| r.state != RowState::Queued));
    }
}
