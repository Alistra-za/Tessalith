//! Task 9 (owner, 2026-10-13; DECISIONS Z11), Note JG (owner, 2026-11-15): encoding follows type. A texture whose
//! resolved format and tag its sub-type does not allow (`format_rule::allowed`) is fixed on the settled plan: an
//! explicit pair is cleared, so the type's default applies; else the best allowed pair is pinned.
use super::bulk::textures;
use super::fields::{format_label, requested_pair};
use super::format_rule::{allowed, best};
use super::{history, AppModel};
use crate::project::ProjectDoc;
use engine::config::{ColorTag, Format, Subtype, Target};
use std::collections::HashMap;

/// Note NS12: what a fix judged, for the hold: a texture's key, lower-cased as `[files]` keys compare (Note BF), its
/// resolved sub-type and its requested pair.
pub type Judged = (String, Subtype, (Format, ColorTag));

/// `type_cause` from an Undo, Redo, open or reload to the next settled plan: no step made this chain. `History::pushes`
/// is 1 or more once a step was recorded.
const STEPPED: u64 = 0;

/// What a cleanup did, waiting for the plan that shows the new formats.
#[derive(Debug, Default)]
pub(super) struct Pending {
    fixed: Vec<Fixed>,
    /// 1 after the first round (clear or pin), 2 after the round that pins what a clear left disallowed.
    round: u8,
    /// Folded into a user step, whose Undo takes the fix back with it (JG3).
    undo: bool,
    /// `History::pushes` as the last round's step left it: a step pushed since is not the cleanup's (Note PB6).
    step: u64,
}

#[derive(Debug)]
struct Fixed {
    key: String,
    /// "name: old type → new type", or "name: <pair> is not valid for <type>".
    head: String,
    pinned: bool,
}

/// What the cleanup does with one texture.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The sub-type allows the pair (or allows nothing: it is not written).
    Keep,
    /// The explicit pair is not allowed: clear it, so the type's default applies.
    Clear,
    /// Not allowed and nothing explicit to clear: pin the best allowed pair.
    Pin((Format, ColorTag)),
}

/// The rule for a texture of sub-type `st` resolving to `pair`: `explicit` when its `[files]` entry sets the format
/// or tag. Note JG3: no lock keeps a pair the type does not allow.
pub fn verdict(target: Target, st: Subtype, pair: (Format, ColorTag), explicit: bool) -> Verdict {
    decide(&allowed(st, target), target, st, pair, explicit)
}

fn decide(
    list: &[(Format, ColorTag)],
    target: Target,
    st: Subtype,
    pair: (Format, ColorTag),
    explicit: bool,
) -> Verdict {
    if list.is_empty() || list.contains(&pair) {
        return Verdict::Keep;
    }
    if explicit {
        return Verdict::Clear;
    }
    best(st, target, pair).map_or(Verdict::Keep, Verdict::Pin)
}

fn type_name(st: Subtype) -> String {
    super::labels::subtype_name(st)
}

impl AppModel {
    /// Each planned texture's sub-type, by item key.
    pub(super) fn subtypes(&self) -> HashMap<String, Subtype> {
        self.items
            .iter()
            .filter_map(|i| Some((i.key.clone(), i.job.as_ref()?.profile.subtype)))
            .collect()
    }

    /// DECISIONS Z11: keep the sub-types before this plan chain; a fix's note names a change between them.
    pub(super) fn keep_type_base(&mut self) {
        if self.type_base.is_none() {
            self.type_base = Some(self.subtypes());
        }
    }

    /// Forget the cleanup state: an undo, redo, open or reload restores a state as it was, and a note or pending
    /// cleanup of before no longer applies. Its plan still runs the rule (Note JG3).
    pub(super) fn reset_type_follow(&mut self) {
        self.reset_cleanup();
        self.type_cause = Some(STEPPED);
        self.forget_new_sets();
    }

    /// `reset_type_follow` for a reload of `sdc-project.toml` alone (Note PB6): the type choices are in `sdc.toml`, so the
    /// settled plan still says which sets they made.
    pub(super) fn reset_cleanup(&mut self) {
        self.encoding_note = None;
        // Note NC5: so is a preset switch's note of the formats it kept.
        self.pin_note = None;
        self.type_pending = None;
        self.type_base = None;
        self.type_cause = None;
        self.type_cleaned = false;
    }

    /// A user edit recorded a step and re-plans: a cleanup on its settled plan folds into that step.
    pub(super) fn type_edit_recorded(&mut self) {
        self.encoding_note = None;
        self.type_pending = None;
        self.type_cause = Some(self.history.pushes);
        self.type_cleaned = false;
    }

    /// The fixes this settled plan needs, as (key, verdict, head, what was judged). Round 1 looks at every texture; round 2 only pins
    /// a texture round 1 cleared whose default is not allowed either.
    fn format_fixes(
        &self,
        doc: &ProjectDoc,
        base: &HashMap<String, Subtype>,
        prev: Option<&Pending>,
        round: u8,
    ) -> Vec<(String, Verdict, String, Judged)> {
        let mut lists: HashMap<Subtype, Vec<(Format, ColorTag)>> = HashMap::new();
        let fixed = prev.map_or(&[][..], |p| &p.fixed);
        // Notes BF, PB6: a file renamed only in case since the first round is the same texture.
        let fixed: HashMap<String, &Fixed> =
            fixed.iter().map(|f| (f.key.to_lowercase(), f)).collect();
        let mut out = vec![];
        let spared = super::file_tables::spared(self);
        for i in &self.items {
            let Some(j) = &i.job else { continue };
            let st = j.profile.subtype;
            let e = requested_pair(&j.profile);
            let list = lists.entry(st).or_insert_with(|| allowed(st, self.target));
            if list.is_empty() || list.contains(&e) || spared(&i.key) {
                continue;
            }
            let judged = (i.key.to_lowercase(), st, e);
            if self.history.follow_held.contains(&judged) {
                continue;
            }
            let earlier = fixed.get(&judged.0);
            let tables = self.row_tables(&i.key, "format");
            let ex = tables.owns(doc, "format");
            if round == 2 && (earlier.is_none_or(|f| f.pinned) || ex) {
                continue;
            }
            let head = earlier
                .map(|f| f.head.clone())
                .unwrap_or_else(|| match base.get(&i.key) {
                    Some(&old) if old != st => {
                        format!("{} → {}", type_name(old), type_name(st))
                    }
                    _ => format!(
                        "{} is not valid for {}",
                        format_label(e.0, e.1),
                        type_name(st)
                    ),
                });
            match decide(list, self.target, st, e, ex) {
                Verdict::Keep => {}
                // Nothing this texture alone is named by can hold the pair; the plan's own message stands.
                Verdict::Pin(_) if tables.off(doc, "format").is_some() => {}
                v => out.push((i.key.clone(), v, head, judged)),
            }
        }
        out
    }

    /// Run from `finish_plan` when a plan chain has settled (the final pass: output paths agree with sub-types).
    /// Writes the note of a cleanup this plan shows, then fixes every texture whose pair its sub-type does not allow
    /// (Note JG3): one edit and one replan. The edit is folded into the user step that started the chain, else it is
    /// its own step. True when it re-planned. The cleanup's own plan (`type_cleaned`) only runs a second, pinning
    /// round for what the first cleared, so a chain cleans at most twice; it does not use `auto_replans`.
    pub(super) fn settle_types(&mut self) -> bool {
        let base = self.type_base.take().unwrap_or_default();
        let prev = self.type_pending.take();
        let stepped = self.type_cause == Some(STEPPED);
        // Note RQ3: with steps on Redo, a step of its own would drop them, so the cleanup joins the top step.
        let cause = match self.type_cause.take() {
            Some(STEPPED) => self.history.can_redo(),
            step => step == Some(self.history.pushes),
        };
        let cleaned = std::mem::take(&mut self.type_cleaned);
        let round = match (&prev, cleaned) {
            (Some(p), true) => p.round + 1,
            _ => 1,
        };
        // Note NS12: with nothing left to Redo, a hold whose texture has another type or pair is spent. A texture with no
        // job (its file cannot be read now) has neither, so its hold stays.
        if self.history.redo.is_empty() && !self.history.follow_held.is_empty() {
            let mut now: HashMap<String, Vec<_>> = HashMap::new();
            for i in &self.items {
                if let Some(j) = &i.job {
                    let judged = (j.profile.subtype, requested_pair(&j.profile));
                    now.entry(i.key.to_lowercase()).or_default().push(judged);
                }
            }
            let held = &mut self.history.follow_held;
            held.retain(|(k, st, pair)| now.get(k).is_none_or(|l| l.contains(&(*st, *pair))));
        }
        let fixes = match self.project.as_ref().filter(|p| !p.read_only()) {
            Some(doc) if round <= 2 => self.format_fixes(doc, &base, prev.as_ref(), round),
            _ => vec![],
        };
        if fixes.is_empty() {
            if let Some(p) = prev {
                self.set_type_note(p);
            }
            return false;
        }
        let mut pending = match prev {
            Some(p) if round == 2 => p,
            _ => Pending::default(),
        };
        pending.round = round;
        let before = Self::snapshot_of(self.project.as_ref(), self.sets_doc.as_ref());
        // The user step that started this chain, or the first round's step: the cleanup folds into it below.
        let own = cause || (round == 2 && pending.step == self.history.pushes);
        let folds = |m: &Self| {
            let top = m.history.undo.last();
            own && top.is_some_and(|last| last.after == before)
        };
        // Note NF4: a follow-up a fix queues (a Format reset's dropped weighting) joins the step the cleanup lands in:
        // under that step's merge key when it has one, else under a key that step then takes.
        self.batch_merge = folds(self)
            .then(|| self.history.undo.last().and_then(|last| last.merge.clone()))
            .flatten();
        self.begin_batch();
        let places: HashMap<String, usize> = (pending.fixed.iter().enumerate())
            .map(|(n, f)| (f.key.to_lowercase(), n))
            .collect();
        let mut judged = Vec::new();
        for (k, v, head, j) in fixes {
            judged.push(j);
            let pinned = match v {
                // Clearing the format clears the explicit tag too (`clear_field`).
                Verdict::Clear => {
                    self.clear_field(&k, "format");
                    false
                }
                Verdict::Pin((f, t)) => {
                    self.set_format(&k, f, t);
                    true
                }
                Verdict::Keep => continue,
            };
            match places.get(&k.to_lowercase()) {
                Some(&n) => {
                    pending.fixed[n].key = k;
                    pending.fixed[n].pinned = pinned;
                }
                None => pending.fixed.push(Fixed {
                    key: k,
                    head,
                    pinned,
                }),
            }
        }
        self.end_writes(&[]);
        self.release_batch();
        let merge = self.batch_merge.take();
        let follow = self.follows_of(merge.as_deref());
        let after = Self::snapshot_of(self.project.as_ref(), self.sets_doc.as_ref());
        if after == before {
            self.set_type_note(pending);
            return false;
        }
        let fold = folds(self);
        if fold {
            // The undone steps that start from this `sdc.toml` keep the cleanup on Redo.
            let states =
                (self.history.redo.iter_mut().rev()).flat_map(|c| [&mut c.before, &mut c.after]);
            for s in states.take_while(|s| s.sdc_toml == before.sdc_toml) {
                s.sdc_toml.clone_from(&after.sdc_toml);
                s.skipped.clone_from(&after.skipped);
            }
        }
        if round == 1 {
            // The top step need not be the one that made the pair invalid, so the note does not offer its Undo.
            pending.undo = fold && !stepped;
        }
        match self.history.undo.last_mut() {
            // One undo restores the edit, the cleanup and its follow-ups.
            Some(last) if fold => {
                last.after = after;
                if last.merge.is_none() {
                    last.merge = merge;
                }
                last.follow.extend(follow);
            }
            // A change no step caused (an open, a reload, a scan vote) is its own step, and so is a round after another
            // step.
            _ => self.history.push(history::Command {
                label: "Encoding follows type".into(),
                before,
                after,
                merge,
                created_file: None,
                type_alpha: false,
                normal_prunes: Default::default(),
                follow,
                auto_fixed: judged,
                set_moves: Vec::new(),
                id: 0,
            }),
        }
        pending.step = self.history.pushes;
        self.type_pending = Some(pending);
        self.type_cleaned = true;
        self.replan();
        true
    }

    /// The Problems note: one texture's line, or a count with every line listed.
    fn set_type_note(&mut self, p: Pending) {
        let items: HashMap<String, &super::TextureItem> = self
            .items
            .iter()
            .map(|i| (i.key.to_lowercase(), i))
            .collect();
        let lines: Vec<String> = p
            .fixed
            .iter()
            .map(|f| {
                let item = items.get(&f.key.to_lowercase());
                let name = item.map_or(f.key.as_str(), |i| i.name.as_str());
                let now = item
                    .and_then(|i| i.job.as_ref())
                    .map(|j| {
                        let (format, tag) = requested_pair(&j.profile);
                        format_label(format, tag)
                    })
                    .unwrap_or_else(|| "the type's".into());
                if f.pinned {
                    format!(
                        "{name}: {}; format set to {now}, the best this type allows.",
                        f.head
                    )
                } else {
                    format!("{name}: {}; format reset to the default ({now}).", f.head)
                }
            })
            .collect();
        let line = match lines.as_slice() {
            [] => return,
            [one] => one.clone(),
            _ => format!(
                "Encoding follows type: {} set to a format their type allows",
                textures(lines.len())
            ),
        };
        self.messages
            .log(super::messages::Severity::Info, line.clone());
        self.encoding_note = Some((line, lines.join("\n")));
        // Note FC3: the note is a Problems row; its Undo is offered while its step is the top one. Note NS12: a fix no
        // user step caused offers none: Ctrl+Z is the way back, and the hold it sets keeps the undo.
        self.encoding_note_step = if p.undo { p.step } else { u64::MAX };
        self.invalidate_views();
    }
}
