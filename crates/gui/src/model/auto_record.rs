//! Note FC1 (amends U3/U5): what the settled plan decided on its own is written into `sdc.toml`, so Save keeps it and
//! `sdc convert` plans the same. An accepted High suggestion (mesh-vote and GRAS sub-types are High suggestions too)
//! writes `subtype`, and so does an explicit shader pick's re-type of a member (Note NR12); a mesh-alpha verdict (`remove` too, Note HR2) writes `alpha.policy` and its threshold; the clamp
//! mode the meshes agree on for both axes of an `auto` edge writes `mips.edge` (Note NR9). A written value is a plain
//! project value, as if the user had accepted it: later evidence never rewrites it (an edge the user sets back to
//! `auto` is the one exception: it is decided again).
//!
//! R5 (amends R1): a user action that re-types (a set-shader pick, PBR follow, a preset alias change) treats an
//! untouched recorded sub-type, one equal to what auto-accept picks from the plan, as not set, as before FC1. Scan
//! evidence still never rewrites one.
// The hover lists file names, not folders or game paths (the folder is in the Textures tree).
use super::items::key_file_name as file_name;
use super::items::{ItemKind, ItemStatus};
use super::sets::{SlotFill, SlotKind};
use super::{fields, AppModel, PlanCause};
use crate::project::ProjectDoc;
use engine::config::{MipEdge, PackRecipe, Subtype, Target};
use engine::edge_evidence::recordable;
use engine::group::{is_fuzz_stem, split_suffix_with};
use engine::policy::{AcceptSuggestions, Provenance};
use engine::shader::{member_subtype, Shader, ShaderOrigin};
use engine::suggest::Confidence;
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

/// The last recording, for its Problems row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AutoNote {
    /// Only a shader follow has a command the row can undo.
    pub step: Option<u64>,
    /// The row's count is the number of decisions, then the first three distinct file names and how many more.
    pub text: String,
    /// `file name: value`, one per written value (a threshold rides on its policy's line), for the row's hover; a
    /// blank line and the paragraph on when Tessalith decides end it when a first sub-type was set (not a retype).
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FuzzNote {
    pub text: String,
    pub lines: Vec<String>,
    pub step: u64,
}

/// A written value as the row lists it: `cutout`, a number.
fn show(v: &serde_json::Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

/// A written sub-type as the type picker shows it (`landscape diffuse`), not its id.
fn show_type(mode: &super::targets::WindowTargets, v: &serde_json::Value) -> String {
    serde_json::from_value::<Subtype>(v.clone())
        .map_or_else(|_| show(v), |st| super::labels::subtype_name(mode.bind(st)))
}

/// Ends the row's hover, after a blank line, only when a first automatic sub-type was set, not a guarded retype such
/// as a normal follow (Note FI11, A17).
const HIGH_CONFIDENCE: &str = "Tessalith sets a type on its own only when the evidence is clear: a known file ending such as _n, the folder it is in, or the meshes and grass that use it. Anything less sure stays Undecided for you.";

/// Note NR9: the field the scanned meshes' clamp mode is recorded into.
const EDGE_FIELD: &str = "mips.edge";

/// Every field `record_auto_decisions` writes.
pub(super) const AUTO_FIELDS: [&str; 4] =
    ["subtype", "alpha.policy", "alpha.threshold", EDGE_FIELD];

/// Note NR9: follows the per-file lines of a recorded edge, after a blank line.
const EDGE_RECORDED: &str = "The meshes that use it decide this edge, so Tessalith recorded it. It stays until you set the file's edge back to auto.";

/// Note NR9: whether the recorder may write an edge verdict into a file's `[files]` entry: nothing is held there but
/// `auto` (the user's re-arm), and the table is the file's alone (`safe`). The one predicate of the recorder and of the
/// request filter (`recordable_edge_keys`), so a hint is sent only where it can be recorded.
fn edge_write_allowed(held: Option<&serde_json::Value>, safe: impl FnOnce() -> bool) -> bool {
    held.is_none_or(|v| *v == json!(MipEdge::Auto)) && safe()
}

/// Fuzz-8: ends the switch row's hover.
pub const FUZZ_SWITCH_HOVER: &str = "A _fuzz or _sheen map alone no longer makes a set Advanced Skin. To keep a set skin, choose Advanced Skin as its shader.";

/// Fuzz-8: the switch on open while its step is still being completed (the recording that joins it).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FuzzSwitch {
    /// The step's history merge key; the recording joins it through `reencode_follow` (Note FI3).
    merge: String,
    /// The joined recording's lines.
    lines: Vec<String>,
    /// The Diffuse-slot keys whose `skin_albedo` the switch cleared.
    keys: Vec<String>,
    /// The switch row offers Undo while its step (including any joined recording) is on top.
    step: u64,
}

impl AppModel {
    /// What auto-accept picks for `key` from the plan: its top name-based suggestion when High (a `[files]` sub-type
    /// leaves `job.suggestions` as they would be without it), re-typed by `shader` as the engine does (S-shader-4).
    pub(crate) fn auto_pick(&self, key: &str, shader: Option<Shader>) -> Option<Subtype> {
        if self.accept != AcceptSuggestions::High {
            return None;
        }
        let job = self.item(key)?.job.as_ref()?;
        let s = job
            .suggestions
            .first()
            .filter(|s| s.confidence == Confidence::High)?;
        Some(
            shader
                .and_then(|sh| member_subtype(sh, s.subtype))
                .map_or(s.subtype, |(st, _)| st),
        )
    }

    /// R5: `key`'s `[files]` sub-type is untouched: it is what auto-accept picks from the plan, with or without the
    /// set's current `shader`, so a re-typing user action may replace it; so is a `skin_albedo` recorded only because
    /// of a fuzz map (Fuzz-5, `fuzz_recorded_skin`), in every accept mode. A different value is the user's.
    pub(crate) fn untouched_subtype(&self, key: &str, shader: Option<Shader>) -> bool {
        let Some(v) = self
            .project
            .as_ref()
            .and_then(|p| p.file_value(key, "subtype"))
            .and_then(|v| serde_json::from_value::<Subtype>(v).ok())
        else {
            return false;
        };
        self.auto_pick(key, None) == Some(v)
            || (shader.is_some() && self.auto_pick(key, shader) == Some(v))
            || self.fuzz_recorded_skin(key)
    }

    /// Fuzz-5: `key`'s `[files]` `skin_albedo` is one an older Tessalith recorded only because its set holds a fuzz
    /// map, so it is untouched: on cs, in the set whose own Diffuse slot holds `key` (Fuzz-30: a borrower's view never
    /// decides the lender's file), with an automatic shader, an untyped fuzz map image with no hand role, `key`
    /// neither made skin by a pick (`auto_skin`) nor locked, no recipe written on the set's packed key, and no other
    /// skin evidence (a skin-typed member, a hand-set fuzz role on a member or a shared file, a real `_rfaos` file, a
    /// shared skin set). The cheap `[files]` check runs first, as `presets_saved` asks this of every item.
    pub fn fuzz_recorded_skin(&self, key: &str) -> bool {
        let Some(p) = self.project.as_ref() else {
            return false;
        };
        let typed = |k: &str| {
            p.file_value(k, "subtype")
                .and_then(|v| serde_json::from_value::<Subtype>(v).ok())
        };
        if typed(key) != Some(Subtype::SkinAlbedo) || self.target != Target::Cs {
            return false;
        }
        let views = super::sets::views(self);
        let Some(v) = views.iter().find(|v| {
            matches!(v.slots.get(&SlotKind::Diffuse), Some(SlotFill::Own { item }) if item == key)
        }) else {
            return false;
        };
        if v.shared
            || v.shader
                .as_ref()
                .is_some_and(|s| s.provenance == ShaderOrigin::Set)
        {
            return false;
        }
        if self
            .sets_doc
            .as_ref()
            .is_some_and(|s| s.auto_skin().contains_key(key))
            || super::sets::locked_items(self).contains_key(key)
        {
            return false;
        }
        let stem = |k: &str| {
            Path::new(k)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        // A recipe written on the set's packed key, `<folder>/<base>_rfaos` (or `_rmaos`), built from `key` as the
        // engine names a set's packed output after its diffuse (Note PY7); `explicit_recipe` reads both keys.
        let read = self.read_as_of(key);
        let name = stem(read.as_deref().unwrap_or(key));
        let base = split_suffix_with(&name, &self.suffix_aliases).base;
        let packed = match key.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{base}_rfaos"),
            None => format!("{base}_rfaos"),
        };
        if self.explicit_recipe(&packed) != PackRecipe::Auto {
            return false;
        }
        // Fuzz-22: a hand-set fuzz role is skin evidence, on a member or on a file shared in (Note HH). On an image
        // only, as the engine's `hand_role` reads it: a kept DDS takes no role.
        let hand_fuzz = |k: &str| {
            !k.to_ascii_lowercase().ends_with(".dds")
                && p.file_value(k, engine::helper::ROLE_FIELD) == Some(json!("fuzz"))
        };
        if v.shared_helpers.iter().any(|k| hand_fuzz(k)) {
            return false;
        }
        let mut fuzz = false;
        for k in &v.members {
            // Packed outputs are not files: the set's own `_rfaos` output is no evidence.
            if self.item(k).is_none_or(|i| i.kind == ItemKind::Packed) {
                continue;
            }
            if hand_fuzz(k) {
                return false;
            }
            let s = stem(k);
            // An image, as the engine's `untyped_fuzz_map`: a kept DDS is no fuzz map here.
            if is_fuzz_stem(&s)
                && !k.to_ascii_lowercase().ends_with(".dds")
                && typed(k).is_none()
                && p.file_value(k, engine::helper::ROLE_FIELD).is_none()
            {
                fuzz = true;
            }
            let skin_typed = typed(k).is_some_and(Subtype::is_skin);
            let rfaos = split_suffix_with(&s, &self.suffix_aliases)
                .suffix
                .as_deref()
                == Some("rfaos");
            if (k != key && skin_typed) || rfaos {
                return false;
            }
        }
        fuzz
    }

    /// Fuzz-8: once per open, the settled plan clears each Diffuse-slot `skin_albedo` an older Tessalith recorded only
    /// because of a fuzz map (`fuzz_recorded_skin`), in one undo step the next recording joins. True when it wrote
    /// (a re-plan follows). Fuzz-26: nothing else is cleared; Fuzz-18: nothing is recorded on the fuzz map.
    pub(super) fn switch_fuzz_sets(&mut self) -> bool {
        if self.fuzz_switch_checked {
            return false;
        }
        // As the recording (Note FB5): a plan under a running export or the crash restore leaves the switch for the
        // next settled plan.
        if self.export.running.is_some() || self.crash_restore_on_top() {
            return false;
        }
        self.fuzz_switch_checked = true;
        // A read-only `sdc.toml` (unloadable, or flagged read-only so the change cannot be saved) is not switched.
        if !self.switch_fuzz_on_open || self.sdc_toml_writable().is_err() {
            return false;
        }
        let keys: Vec<String> = {
            let safe = super::shared_alpha::safe_subtype_write(self);
            self.items
                .iter()
                .filter(|i| self.fuzz_recorded_skin(&i.key) && safe(&i.key))
                .map(|i| i.key.clone())
                .collect()
        };
        if keys.is_empty() {
            return false;
        }
        let merge = format!("fuzz-switch-{}", self.history.pushes);
        let n = keys.len();
        let s = if n == 1 { "" } else { "s" };
        let label = format!("Switch {n} fuzz-map set{s} off Advanced Skin");
        let clear = |p: &ProjectDoc| -> Vec<_> {
            let was = Some(json!(Subtype::SkinAlbedo));
            let clear = |k: &String| p.auto_write(k, "subtype", json!(null), was.clone());
            keys.iter().map(clear).collect()
        };
        let cleared = self.project.as_ref().map_or_else(Vec::new, clear);
        self.automatic_step = Some(super::AutomaticStep::FuzzSwitch);
        self.edit_docs(&label, Some(merge.clone()), true, |p, _| {
            p.touch_switch(&cleared)
        });
        self.automatic_step = None;
        self.reencode_follow = Some(merge.clone());
        self.fuzz_switch = Some(FuzzSwitch {
            merge,
            lines: vec![],
            keys,
            step: self.history.pushes,
        });
        true
    }

    /// Fuzz-8: a fresh read of the documents (an open or a reload) drops the previous switch, its row and a step
    /// still waiting for its recording, and lets the next settled plan switch the text it read.
    pub(super) fn reset_fuzz_switch(&mut self) {
        self.fuzz_note = None;
        if let Some(sw) = self.fuzz_switch.take() {
            if self.reencode_follow.as_ref() == Some(&sw.merge) {
                self.reencode_follow = None;
            }
        }
        self.fuzz_switch_checked = false;
    }

    /// Fuzz-8: once the switch's step is complete (the plan settled with nothing more to record), its Problems row:
    /// each cleared file with the type it now plans, the joined recording's lines, then `FUZZ_SWITCH_HOVER`.
    pub(super) fn finish_fuzz_switch(&mut self) {
        let Some(switch) = self.fuzz_switch.take() else {
            return;
        };
        let n = switch.keys.len();
        let s = if n == 1 { "" } else { "s" };
        let was = super::labels::subtype_name(Subtype::SkinAlbedo);
        let lines = switch
            .keys
            .iter()
            .map(|k| {
                // A file with no job by now (deleted, unreadable) has no type to name.
                match self.item(k).and_then(|i| i.job.as_ref()) {
                    Some(j) => format!(
                        "{}: {was} → {}",
                        file_name(k),
                        super::labels::subtype_name(j.profile.subtype)
                    ),
                    None => format!("{}: {was}", file_name(k)),
                }
            })
            .chain(switch.lines)
            .chain([FUZZ_SWITCH_HOVER.to_string()])
            .collect();
        self.fuzz_note = Some(FuzzNote {
            text: format!(
                "{n} set{s} left Advanced Skin (a _fuzz or _sheen map alone no longer picks it)"
            ),
            lines,
            // The switch's own step (I2): a user edit since then is the top step, and the row offers no Undo.
            step: switch.step,
        });
        // Fuzz-29: as after `auto_note`, so the cached rows show it on the next frame.
        self.invalidate_views();
    }

    /// Each set member's current shader (chosen or automatic).
    fn shaders_by_member(&self) -> std::collections::HashMap<String, Shader> {
        let mut out = std::collections::HashMap::new();
        for v in super::sets::views(self).iter() {
            if let Some(shader) = v.shader.as_ref().and_then(|p| p.shader.builtin()) {
                for m in &v.members {
                    out.insert(m.clone(), shader);
                }
            }
        }
        out
    }

    /// The presets folder was saved (an alias may re-map a suffix): remember the untouched recorded sub-types, and
    /// plan again; the settled plan re-types those whose pick changed (R5).
    pub fn presets_saved(&mut self) {
        let shaders = self.shaders_by_member();
        let mut keep = vec![];
        for i in &self.items {
            if self.untouched_subtype(&i.key, shaders.get(&i.key).copied()) {
                if let Some(v) = self
                    .project
                    .as_ref()
                    .and_then(|p| p.file_value(&i.key, "subtype"))
                {
                    keep.push((i.key.clone(), v));
                }
            }
        }
        self.history.retype_untouched = keep;
        self.replan();
    }

    /// Note NR9: the scan keys (`edge_evidence::edge_key`) of the plan's `auto` outputs whose edge verdict
    /// `record_auto_decisions` could write (`edge_write_allowed`). Evidence for any other key is neither read nor sent, so
    /// the GUI plans the seam ratio there, as `sdc convert` does from the same project.
    pub(super) fn recordable_edge_keys(&self) -> std::collections::BTreeSet<String> {
        if self.recording_held() {
            return Default::default();
        }
        let Some(doc) = self
            .project
            .as_ref()
            .filter(|p| !p.read_only() && self.sets_doc.is_some())
        else {
            return Default::default();
        };
        // Built only once an output qualifies: a project with no `auto` edge pays nothing per plan.
        let tables = std::cell::LazyCell::new(|| super::shared_alpha::Tables::of(doc));
        let safe =
            std::cell::LazyCell::new(|| super::shared_alpha::subtype_write_guard(self, &*tables));
        let export = std::cell::LazyCell::new(|| self.export_root());
        self.items
            .iter()
            .filter(|i| {
                matches!(i.kind, ItemKind::Image | ItemKind::Dds)
                    && !matches!(i.status, ItemStatus::PackedInto(_) | ItemStatus::Skipped(_))
            })
            .filter_map(|i| Some((i, i.job.as_ref()?)))
            .filter(|(_, j)| {
                j.pack.is_none()
                    && !j
                        .shader
                        .as_ref()
                        .is_some_and(|p| p.shader.builtin().is_none())
                    && j.offer.extra.is_none()
                    && engine::edge_evidence::qualifies(j)
            })
            .filter(|(i, _)| {
                let held = tables
                    .file_key(&i.key)
                    .and_then(|k| doc.file_value(k, EDGE_FIELD));
                edge_write_allowed(held.as_ref(), || safe(&i.key))
            })
            .filter_map(|(_, j)| engine::edge_evidence::edge_key(j, &export))
            .collect()
    }

    /// Note FB5: the recorder writes nothing over a running export, nor over the crash restore its toast can still undo.
    /// The scan verdicts it would record (the edge hint, the mesh alpha) are not sent then either, so the plan, and an
    /// export started now, uses what the project holds, as `sdc convert` does.
    pub(super) fn recording_held(&self) -> bool {
        self.export.running.is_some() || self.crash_restore_on_top()
    }

    pub(super) fn automatic_values(
        &self,
        key: &str,
        j: &engine::policy::ResolvedJob,
    ) -> [(&'static str, Option<serde_json::Value>); 4] {
        // Branch review #1: a Set pick's re-type is recorded too when it is the
        // value `untouched_subtype` reads as untouched, so leaving the pick still takes it back.
        let st = fields::auto_subtype_reason(j)
            .is_some()
            .then_some(j.profile.subtype)
            .or_else(|| {
                let pick = j
                    .shader
                    .as_ref()
                    .filter(|p| p.provenance == ShaderOrigin::Set)?;
                matches!(j.provenance.get("subtype"), Some(Provenance::Shader(_)))
                    .then_some(j.profile.subtype)
                    .filter(|st| self.auto_pick(key, pick.shader.builtin()) == Some(*st))
            })
            .map(|st| json!(st));
        let mesh = |f: &str| j.provenance.get(f) == Some(&Provenance::MeshAlpha);
        let mesh_policy = mesh("alpha.policy");
        let alpha = mesh_policy.then(|| json!(j.profile.alpha.policy));
        let threshold =
            (mesh_policy && mesh("alpha.threshold")).then(|| json!(j.profile.alpha.threshold));
        // Note NR9: the planner's hint on an `auto` output; `recordable` is the one filter.
        let edge = (j.profile.mips.edge == MipEdge::Auto)
            .then(|| j.profile.edge_evidence.and_then(|e| recordable(&e)))
            .flatten()
            .map(|e| json!(e));
        [
            ("subtype", st),
            ("alpha.policy", alpha),
            ("alpha.threshold", threshold),
            (EDGE_FIELD, edge),
        ]
    }

    /// Record planner decisions into the baseline. Only a recording caused by a re-encode joins its step.
    pub(super) fn record_auto_decisions(&mut self) -> bool {
        if self.recording_held() {
            return false;
        }
        let Some(doc) = self.project.as_ref().filter(|p| !p.read_only()) else {
            return false;
        };
        // A target can be picked after the first plan has recorded file types under cs.
        // Keep the actual writes whenever the Mode menu offers shader groups.
        let groups = self
            .modes()
            .iter()
            .any(|mode| !mode.rules.groups.is_empty() || !mode.rules.extras.is_empty());
        // R5: after a presets save, an untouched sub-type follows the new pick (`presets_saved`). Taken only once the
        // recording can write, so a blocked recording keeps it for the next one.
        let retype = std::mem::take(&mut self.history.retype_untouched);
        let mut writes = vec![];
        let tables = std::cell::LazyCell::new(|| super::shared_alpha::Tables::of(doc));
        let safe =
            std::cell::LazyCell::new(|| super::shared_alpha::subtype_write_guard(self, &*tables));

        if !retype.is_empty() {
            let shaders = self.shaders_by_member();
            for (k, old) in retype {
                let new = self
                    .auto_pick(&k, shaders.get(&k).copied())
                    .map(|st| json!(st));
                if let Some(new) =
                    new.filter(|n| *n != old && tables.subtype(&k).as_ref() == Some(&old))
                {
                    if safe(&k) {
                        writes.push(doc.auto_write(&k, "subtype", new, Some(old)));
                    }
                }
            }
        }
        // Note JS5: a type the list cannot hold is never written: with `sdc-project.toml` read-only the recorder
        // writes the engine's own types only, as `pbr_follow` skips its propagation then.
        let sets = self.sets_doc.as_ref().filter(|s| !s.read_only());
        let auto_data = std::cell::LazyCell::new(|| {
            sets.map(|s| s.auto_data().into_iter().collect::<HashSet<_>>())
                .unwrap_or_default()
        });
        // A slot can appear without a Shader edit (discovery, a Mode or target
        // change, or a membership edit). Use the assignments of the landed plan.
        if let Some(d) = sets.filter(|_| self.has_target_slots()) {
            for set in &self.sets {
                let Some(slots) = &set.group_slots else {
                    continue;
                };
                for key in &set.members {
                    let Some(word) = d.recorded_type(key) else {
                        continue;
                    };
                    if !self.item(key).is_some_and(|i| slots.contains_key(&i.input))
                        || (crate::sets_doc::normal_word(word)
                            && self.untouched_normal(key).is_none())
                    {
                        continue;
                    }
                    let Some(held) = tables.subtype(key).filter(|v| v.as_str() == Some(word))
                    else {
                        continue;
                    };
                    if safe(key) {
                        writes.push(doc.auto_write(key, "subtype", json!(null), Some(held)));
                    }
                }
            }
        }
        // Note JS5 (N-17, G1): an untouched normal follows its set's settled pick into PBR, in this step and its row.
        // A deliberate Undo of a follow stays undone until a shader pick releases the marker.
        let mut follows = Vec::new();
        let retyped: HashSet<_> = writes.iter().map(|w| w.key.clone()).collect();
        let mut promote = vec![];
        let listing = std::cell::OnceCell::new();
        let mut into_pbr = HashSet::new();
        let spared = super::file_tables::spared(self);
        // shortcut: an automatic pick alone keeps a recorded PBR normal. It is itself PBR evidence, and an explicit
        // shader or input name change can release it (TY3). Revisit if removing the other PBR maps strands a set.
        if let Some(s) = sets.filter(|_| self.target == Target::Cs) {
            let locked = super::sets::locked_items(self);
            for v in super::sets::views(self)
                .iter()
                .filter(|v| v.shader.as_ref().is_some_and(|p| p.bakes_any_tangent()))
            {
                let Some(SlotFill::Own { item: k }) = v.slots.get(&SlotKind::Normal) else {
                    continue;
                };
                if locked.contains_key(k)
                    || spared(k)
                    || self.item(k).is_none_or(|i| i.kept_dds())
                    || !super::normal_follow::free_alpha_holders(
                        tables.alpha(k).into_iter(),
                        |holder| auto_data.contains(holder),
                    )
                {
                    continue;
                }
                // The same free slot can promote a first recording or follow an already listed subtype.
                into_pbr.insert(k.clone());
                let Some(word) = listing.get_or_init(|| s.recorded_types()).get(k) else {
                    continue;
                };
                let Some(held) = tables
                    .subtype(k)
                    .and_then(|v| super::normal_follow::listed_tangent(word, v))
                else {
                    continue;
                };
                if held.is_pbr_normal()
                    || retyped.contains(k)
                    || self.history.normal_followed.contains(k)
                    || !safe(k)
                {
                    continue;
                }
                let old = json!(held);
                follows.push(doc.auto_write(k, "subtype", old.clone(), Some(old)));
            }
        }
        for i in &self.items {
            let own = matches!(i.kind, ItemKind::Image | ItemKind::Dds)
                && !matches!(i.status, ItemStatus::PackedInto(_) | ItemStatus::Skipped(_));
            let Some(j) = i.job.as_ref().filter(|_| own && !spared(&i.key)) else {
                continue;
            };
            for (f, v) in self.automatic_values(&i.key, j) {
                let Some(v) = v else { continue };
                let held = tables.file_key(&i.key).and_then(|k| doc.file_value(k, f));
                // Note NR9: `auto` written into `[files]` is the user's re-arm, so the verdict replaces it.
                let rearm = f == EDGE_FIELD && held.is_some();
                if f == EDGE_FIELD {
                    if !edge_write_allowed(held.as_ref(), || safe(&i.key)) {
                        continue;
                    }
                } else if held.is_some() || !safe(&i.key) {
                    continue;
                }
                let subtype = j.profile.subtype;
                if f == "subtype"
                    && into_pbr.contains(&i.key)
                    && matches!(subtype, Subtype::Normal | Subtype::LandscapeNormal)
                {
                    promote.push(writes.len());
                }
                writes.push(doc.auto_write(&i.key, f, v, held.filter(|_| rearm)));
            }
        }
        drop((safe, spared));
        // Note FI3: after a re-encode step still on top, the recording joins it (`set_reencode`).
        let mut join = self
            .reencode_follow
            .take()
            .filter(|k| self.history.undo.last().and_then(|c| c.merge.as_ref()) == Some(k));
        // A follow has its own command. If other writes join Re-encode, its replan picks up the follow.
        let mut followed = HashSet::new();
        if writes.is_empty() || join.is_none() {
            join = None;
            for w in follows {
                followed.insert(w.key.clone());
                promote.push(writes.len());
                writes.push(w);
            }
        }
        if writes.is_empty() {
            return false;
        }
        let n = writes
            .iter()
            .filter(|w| w.field != "alpha.threshold")
            .count();
        let noun = if writes.iter().all(|w| w.field == "subtype") {
            "type"
        } else {
            "value"
        };
        let s = if n == 1 { "" } else { "s" };
        let decisions = writes.len();
        let cubes = self.cube_face_keys();
        let joins_switch = join
            .as_ref()
            .is_some_and(|k| self.fuzz_switch.as_ref().is_some_and(|sw| &sw.merge == k));
        let mut before_step = (join.is_some() || !followed.is_empty())
            .then(|| Self::snapshot_of(self.project.as_ref(), self.sets_doc.as_ref()));
        let p = self
            .project
            .as_mut()
            .expect("writable project checked above");
        let Some(sets) = self.sets_doc.as_mut() else {
            return false;
        };
        let mut listing = listing
            .into_inner()
            .unwrap_or_else(|| sets.recorded_types());
        let old_listing = listing.clone();
        let revs = (p.rev(), sets.rev());
        // Only promote when the listing took, including in a parseable document with a scalar project.
        let mut promoted = HashSet::new();
        if !promote.is_empty() {
            for &idx in &promote {
                listing.insert(writes[idx].key.clone(), "pbr_normal".into());
            }
            sets.set_recorded_types(&listing);
            for idx in promote {
                let w = &mut writes[idx];
                if sets.auto_normal_word(&w.key) == Some("pbr_normal") {
                    w.value = json!(Subtype::PbrNormal);
                    promoted.insert(w.key.clone());
                } else if let Some(old) = old_listing.get(&w.key) {
                    listing.insert(w.key.clone(), old.clone());
                } else {
                    listing.remove(&w.key);
                }
            }
        }
        for (key, faces) in &cubes {
            let others: Vec<_> = writes
                .iter()
                .filter(|w| w.key == *key)
                .flat_map(|w| {
                    let write =
                        |f: &String| p.auto_write(f, w.field, w.value.clone(), w.only_if.clone());
                    faces.iter().map(write).collect::<Vec<_>>()
                })
                .collect();
            writes.extend(others);
        }
        let mode = &self.targets;
        let lines: Vec<_> = writes[..decisions]
            .iter()
            .filter(|w| w.field != "alpha.threshold")
            .map(|w| {
                let name = file_name(&w.key);
                let line = if w.value.is_null() {
                    format!("{name}: use the type from the target slot")
                } else if w.field == "subtype" {
                    match &w.only_if {
                        Some(old) => {
                            format!(
                                "{name}: {} → {}",
                                show_type(mode, old),
                                show_type(mode, &w.value)
                            )
                        }
                        None => format!("{name}: {}", show_type(mode, &w.value)),
                    }
                } else if w.field == EDGE_FIELD {
                    format!("{name}: edge {}", show(&w.value))
                } else {
                    format!("{name}: {}", show(&w.value))
                };
                (w.key.clone(), line)
            })
            .collect();
        // Choose subtype destinations before alpha can create an extension-less sibling table.
        writes.sort_by_key(|w| w.field != "subtype");
        let spared = p.baseline_skipped(&cubes);
        let baseline_protected = super::normal_follow::protected_normals(
            p.baseline(),
            &spared,
            sets.baseline(),
            &writes,
            &followed,
            &promoted,
            groups,
        );
        let joins_user = join.is_some() && !joins_switch;
        if joins_user {
            p.record_writes(&writes);
        } else if joins_switch {
            p.touch_switch(&writes);
        } else {
            let allowed = super::normal_follow::allowed_writes(&writes, &baseline_protected);
            p.touch_auto(&writes, allowed.as_deref().unwrap_or(&writes));
        }
        super::normal_follow::list_types(p, sets, &mut listing, &writes, groups);
        let listing_changed = sets.rev() != revs.1 && old_listing != listing;
        let mut baseline_pruned = if listing_changed && !joins_user {
            let allowed =
                super::normal_follow::allowed_listing(&old_listing, &listing, &baseline_protected);
            sets.touch_auto_normals(&old_listing, &allowed)
        } else {
            BTreeMap::new()
        };
        if revs == (p.rev(), sets.rev()) {
            return false;
        }
        if join.is_none() {
            let other = super::normal_follow::allowed_writes(&writes, &followed);
            let replay = other.as_deref().unwrap_or(&writes);
            let prior = super::normal_follow::allowed_listing(&old_listing, &listing, &followed);
            // A follow's incidental pruning belongs to its command unless an ordinary recording also lists a normal.
            let lists = old_listing != *prior
                && replay
                    .iter()
                    .any(|w| super::normal_follow::listed_write(w, groups));
            if lists {
                self.history
                    .apply_auto_in(replay, &cubes, |state, new, skipped, absent, apply| {
                        let mut protected =
                            if new.is_some_and(|entries| entries.can_append(&state.sdc_toml)) {
                                HashSet::new()
                            } else {
                                super::normal_follow::protected_normals(
                                    &state.sdc_toml,
                                    skipped,
                                    &state.project,
                                    replay,
                                    &followed,
                                    &promoted,
                                    groups,
                                )
                            };
                        if let Some(mut writes) =
                            super::normal_follow::allowed_writes(replay, &protected)
                        {
                            writes.retain(|w| !absent.contains(&w.key));
                            state.sdc_toml = crate::project::apply_auto_beside(
                                &state.sdc_toml,
                                skipped,
                                &writes,
                            );
                        } else {
                            apply(&mut state.sdc_toml);
                        }
                        protected.extend(absent.iter().cloned());
                        let allowed =
                            super::normal_follow::allowed_listing(&old_listing, &prior, &protected);
                        let mut removed = BTreeMap::new();
                        if old_listing != *allowed {
                            removed = crate::sets_doc::SetsDoc::apply_auto_normals(
                                &mut state.project,
                                Some(&state.sdc_toml),
                                &old_listing,
                                &allowed,
                            );
                            removed.retain(|key, word| baseline_pruned.get(key) == Some(word));
                        }
                        // RH3, VB4: Duplicate must remove the word the baseline accepted. A later
                        // recording confined to the live copy cannot replace that word.
                        for key in absent.iter().filter(|k| !baseline_protected.contains(*k)) {
                            if let Some(word) = prior.get(key) {
                                removed.insert(key.clone(), word.clone());
                            }
                        }
                        removed
                    });
            } else if !replay.is_empty() {
                self.history.apply_auto(replay, &cubes);
            }
            if let Some(before) = before_step.as_mut().filter(|_| !replay.is_empty()) {
                // The document as it is now, whose spared entries are in none of these writes.
                before.sdc_toml = crate::project::apply_auto(&before.sdc_toml, replay);
                if lists {
                    let removed = crate::sets_doc::SetsDoc::apply_auto_normals(
                        &mut before.project,
                        Some(&before.sdc_toml),
                        &old_listing,
                        &prior,
                    );
                    baseline_pruned.retain(|key, word| removed.get(key) != Some(word));
                }
            }
        }
        self.history
            .normal_followed
            .extend(followed.iter().cloned());
        if let Some(before) = before_step {
            let after = Self::snapshot_of(Some(p), Some(sets));
            self.history.push(super::history::Command {
                before,
                after,
                label: format!("Set {n} {noun}{s} automatically"),
                merge: join.clone(),
                created_file: None,
                type_alpha: !joins_user,
                normal_prunes: [BTreeMap::new(), baseline_pruned],
                follow: Vec::new(),
                auto_fixed: Vec::new(),
                set_moves: Vec::new(),
                set_left: Vec::new(),
                released_normals: Vec::new(),
                id: 0,
            });
        }
        if let Some(k) = join {
            if let Some(sw) = self.fuzz_switch.as_mut().filter(|sw| sw.merge == k) {
                sw.lines.extend(
                    lines
                        .into_iter()
                        .filter(|(k, _)| !sw.keys.contains(k))
                        .map(|(_, l)| l),
                );
                sw.step = self.history.pushes;
            }
        } else {
            // A first automatic type, not a guarded retype (a normal follow): only that claims the evidence was clear.
            let typed = writes[..decisions]
                .iter()
                .any(|w| w.field == "subtype" && w.only_if.is_none());
            let edged = writes[..decisions].iter().any(|w| w.field == EDGE_FIELD);
            // Distinct file names in recording order; same-named files in different folders read as one name.
            let mut seen = HashSet::new();
            let mut files: Vec<&str> = Vec::new();
            for (key, _) in &lines {
                let name = file_name(key);
                if seen.insert(name) {
                    files.push(name);
                }
            }
            let more = files.len().saturating_sub(3);
            let listed = files[..files.len() - more].join(", ");
            let listed = if more > 0 {
                format!("{listed}, and {more} more")
            } else {
                listed
            };
            let text = format!("{n} {noun}{s} set automatically: {listed}");
            self.auto_note = Some(AutoNote {
                step: if followed.is_empty() {
                    self.auto_note
                        .as_ref()
                        .and_then(|n| n.step)
                        .filter(|&step| step == self.history.pushes)
                } else {
                    Some(self.history.pushes)
                },
                text,
                lines: lines
                    .into_iter()
                    .map(|(_, l)| l)
                    .chain(edged.then(|| format!("\n{EDGE_RECORDED}")))
                    .chain(typed.then(|| format!("\n{HIGH_CONFIDENCE}")))
                    .collect(),
            });
        }
        self.invalidate_views();
        self.replan_changed(!listing_changed, PlanCause::Other);
        true
    }
}
