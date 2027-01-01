//! Grey maps keep BC4, R8 or L16 UNORM in pickers, bulk and Copy settings, write guards and
//! settle cleanup. The CLI accepts the engine's full list (Notes JG, VW).
use engine::config::{stores_two_channels, Category, ColorTag, Format, Subtype, Target};

/// The (format, tag) pairs the GUI offers and keeps for `st` under `target`: the engine's list, narrowed to BC4, R8
/// or L16 UNORM for a grey map. Empty where the sub-type is unavailable (nothing is written).
pub fn allowed<'a>(st: Subtype, target: impl Into<super::Mode<'a>>) -> Vec<(Format, ColorTag)> {
    let grey = st.category() == Category::Grayscale;
    let all = target.into().encodings(st);
    if !grey {
        return all;
    }
    all.into_iter()
        .filter(|&(f, t)| {
            matches!(f, Format::Bc4 | Format::R8 | Format::L16) && t == ColorTag::Unorm
        })
        .collect()
}

/// The best compressed formats first (owner, 2026-11-15: "resolve to the best compressed version for that map type,
/// usually bc7"); the rest follow in the engine's list order.
const BEST: [Format; 5] = [
    Format::Bc7,
    Format::Bc5,
    Format::Bc4,
    Format::Bc3,
    Format::Bc1,
];

/// The pair a pick of format `f` lands on (Notes HI11, NS11): `(f, cur_tag)` where `list` has it, else `f`'s first
/// listed pair; `None` when `list` has no `f`. The one rule for `best`, the texture panel's Format choices, the
/// Presets Format combo and the bulk Format row.
pub fn pair_for(
    list: &[(Format, ColorTag)],
    f: Format,
    cur_tag: ColorTag,
) -> Option<(Format, ColorTag)> {
    list.iter()
        .copied()
        .find(|&p| p == (f, cur_tag))
        .or_else(|| list.iter().copied().find(|p| p.0 == f))
}

/// The pair a disallowed `cur` takes when no layer gives `st` an allowed one (Note JG3): the best compressed format
/// `allowed` lists, with `cur`'s tag where that format allows it, else the format's first allowed tag. `None` when
/// nothing is allowed (the sub-type is unavailable under `target`).
pub fn best(st: Subtype, target: Target, cur: (Format, ColorTag)) -> Option<(Format, ColorTag)> {
    best_in(&allowed(st, target), cur)
}

pub(super) fn best_in(
    list: &[(Format, ColorTag)],
    cur: (Format, ColorTag),
) -> Option<(Format, ColorTag)> {
    let f = BEST
        .into_iter()
        .find(|f| list.iter().any(|(x, _)| x == f))
        .or_else(|| list.first().map(|p| p.0))?;
    pair_for(list, f, cur.1)
}

/// `alone_in_its_table`'s last answer: the items and `sdc.toml` revisions, the item, the answer.
pub(super) type TableAnswer = ((u64, u64), String, bool);

/// Note NZ1: whether a pick of BC5 or RG8 on one texture also makes it a `pbr_normal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retype {
    /// It does not: the texture's own type decides what is listed and written.
    No,
    /// It did by the last plan, which the documents have left behind: the choice is off, with this reason.
    Wait(&'static str),
    Yes,
}

impl Retype {
    /// Why an open list shows format `f` off.
    pub fn off(self, f: Format) -> Option<&'static str> {
        match self {
            Retype::Wait(why) if stores_two_channels(f) => Some(why),
            _ => None,
        }
    }
}

impl super::AppModel {
    /// The one rule the open Format lists and the write guard ask. The type is written only to a table that names
    /// this input alone (`shared_alpha::safe_subtype_write`), or a second texture would change type too. An open
    /// list asks on every frame, so that answer is kept while the items and the document stay the same.
    pub fn retype_for(&self, item: &str) -> Retype {
        let reads = self.item(item).is_some_and(|i| {
            i.job.as_ref().is_some_and(|j| {
                super::fields::retypes_for_two_channels(j, i.analysis.as_ref().map(|a| a.alpha))
            })
        });
        if !reads || !self.alone_in_its_table(item) {
            return Retype::No;
        }
        // Another texture's edit can end the offer (its set's shader, a borrow), and only the full plan judges that.
        if self.plan_wait() || self.full_plan_pending() {
            return Retype::Wait(super::fields::PLAN_WAIT);
        }
        // The jobs are then those of the plan before the failed one.
        if self.plan_failed {
            return Retype::Wait(super::sets::PLAN_AGAIN);
        }
        Retype::Yes
    }

    fn alone_in_its_table(&self, item: &str) -> bool {
        let Some(doc) = self.project.as_ref().map(crate::project::ProjectDoc::rev) else {
            return false;
        };
        let revs = (self.items_rev(), doc);
        if let Some((r, k, safe)) = &*self.retype_cache.borrow() {
            if *r == revs && k == item {
                return *safe;
            }
        }
        let safe = super::shared_alpha::safe_subtype_write(self)(item);
        *self.retype_cache.borrow_mut() = Some((revs, item.to_string(), safe));
        safe
    }

    /// Note NZ1: whether writing format `f` on `item` alone also makes it a `pbr_normal`. Never in a batch (bulk, Copy
    /// settings, the settle cleanup).
    pub(super) fn format_retypes(&self, item: &str, f: Format) -> bool {
        if self.batch || !stores_two_channels(f) {
            return false;
        }
        // A type the document took since the last plan is not the job's, which the rule reads.
        let retyped = self
            .project
            .as_ref()
            .and_then(|d| d.effective_value(item, "subtype"))
            .is_some_and(|v| v != serde_json::json!(Subtype::Normal));
        !retyped && self.retype_for(item) == Retype::Yes
    }

    /// The write guard (Note JG2): false when writing `field` = `value` on `item` would leave a (format, tag) pair its
    /// sub-type does not allow. A bare format pairs with the texture's current tag and a lone tag with its current
    /// format (DECISIONS AF5); the bulk check resolves a bare format per texture with `pair_for` (Note NS11), which can pick another tag than this guard's pairing. The sub-type is the document's when it names one, so a sub-type
    /// written earlier in the same batch (Copy settings) counts before its plan lands. Note NC5: a format the source
    /// cannot take (`fields::format_option_lock`, FMT-BC6H-SOURCE) is refused too, judged on that sub-type. Ruling
    /// R-T5a: a texture with no plan has no facts and no landed target, so only P5 applies to it: where its document
    /// names a type the rule covers under either target, BC6H is refused; every other write passes, as it always has.
    /// Note PP: a legacy header is refused on a packed normal whose format has none; a batch has judged it with the
    /// format it writes beside it, which the landed job does not know. Other fields pass.
    pub(super) fn format_write_ok(
        &self,
        item: &str,
        field: &str,
        value: &serde_json::Value,
    ) -> bool {
        if field == "header" {
            if self.type_mode().legacy_only() && value == "dx10" {
                return false;
            }
            let job = self.item(item).and_then(|i| i.job.as_ref());
            return self.batch
                || job.is_none_or(|j| super::fields::packed_header_lock(j, value).is_none());
        }
        if field != "format" && field != "color.tag" {
            return true;
        }
        // Note PP: the type a packed flow gives the normal wins over its entry's.
        let packed = (self.item(item).and_then(|i| i.job.as_ref()))
            .is_some_and(|j| super::helpers::packed_flow(j).is_some());
        let own = (!packed).then(|| self.own_subtype(item)).flatten();
        let own = own.and_then(|v| serde_json::from_value::<Subtype>(v).ok());
        let Some((i, job)) = self.item(item).and_then(|i| Some((i, i.job.as_ref()?))) else {
            // No plan: the format written, a pair's or a bare one, against the rule with no facts (P5).
            let format = serde_json::from_value::<(Format, ColorTag)>(value.clone())
                .map(|e| e.0)
                .or_else(|_| serde_json::from_value::<Format>(value.clone()));
            if field == "format" && format.as_ref().is_ok_and(|f| !self.type_mode().allows(*f)) {
                return false;
            }
            return match (own, format) {
                (Some(st), Ok(f)) if field == "format" => ![Target::Cs, Target::Vanilla]
                    .into_iter()
                    .any(|t| super::fields::format_option_lock(t, st, None, None, f).is_some()),
                _ => true,
            };
        };
        let p = &job.profile;
        // A `pbr_normal` the landed plan does not know yet: whether it would be on Keep is not judged, so one texture
        // takes no two-channel format until it lands. A batch leaves that to validation.
        let new_normal = own == Some(Subtype::PbrNormal)
            && p.subtype != Subtype::PbrNormal
            && p.subtype.category() == Category::Normal;
        let (requested, tag) = super::fields::requested_pair(p);
        let pair = match field {
            "format" => serde_json::from_value::<(Format, ColorTag)>(value.clone())
                .ok()
                .or_else(|| {
                    serde_json::from_value::<Format>(value.clone())
                        .ok()
                        .map(|f| (f, tag))
                }),
            _ => serde_json::from_value::<ColorTag>(value.clone())
                .ok()
                .map(|t| (requested, t)),
        };
        let st = if field == "format" && pair.is_some_and(|e| self.format_retypes(item, e.0)) {
            Subtype::PbrNormal
        } else {
            own.unwrap_or(p.subtype)
        };
        // Note IP3: the picker's rule, for this one texture (its Keep base, its set's shader). A batch (bulk, Copy
        // settings) and the presets leave both to validation.
        let hidden = !self.batch
            && field == "format"
            && pair.is_some_and(|e| {
                super::fields::hides_format(job, e.0) || (new_normal && stores_two_channels(e.0))
            });
        let target = self.type_target();
        pair.is_none_or(|e| {
            !hidden
                && allowed(st, self.type_mode()).contains(&e)
                && super::fields::format_option_lock(
                    target,
                    st,
                    i.source.as_ref(),
                    i.analysis.as_ref().map(|a| a.alpha),
                    e.0,
                )
                .is_none()
                && super::fields::landscape_bc1_lock(job, i.analysis.as_deref(), e.0).is_none()
        })
    }
}

/// The Presets tab's write guard (Note JG2): false when writing `field` = `value` in `st`'s scope would leave a pair
/// `st` does not allow under the preset's target. A lone tag pairs with the resolved format of that scope: the type's
/// row, or its branch for the suffix `branch`.
pub(crate) fn preset_write_ok(
    pm: &super::presets::PresetsModel,
    st: Subtype,
    branch: Option<&str>,
    field: &str,
    value: &serde_json::Value,
) -> bool {
    let format = || {
        let row = pm.row(st)?;
        let profile = match branch {
            Some(s) => &row.branches.iter().find(|b| b.suffix == s)?.profile,
            None => &row.profile,
        };
        Some(profile.as_ref().ok()?.format)
    };
    let pair = match field {
        "format" => serde_json::from_value::<(Format, ColorTag)>(value.clone()).ok(),
        "color.tag" => serde_json::from_value::<ColorTag>(value.clone())
            .ok()
            .and_then(|t| Some((format()?, t))),
        _ => return true,
    };
    pair.is_none_or(|e| allowed(st, pm.target).contains(&e))
}

/// Note JG4: fix an editable preset draft whose sub-type row resolves to a pair `allowed` does not list: the draft's
/// own format and tag are dropped, then, when the base still gives a disallowed pair, `best` is set. The lines it
/// wrote, or `None`. A type whose own format or tag can't be used is left to the user (Note PV).
// shortcut: suffix branch rows are not fixed here (their combo and setter are guarded); upgrade if a user preset's
// branch gives a grey type another format.
pub(crate) fn fix_preset(pm: &mut super::presets::PresetsModel) -> Option<String> {
    use super::fields::format_label;
    if pm.draft.as_ref().is_none_or(|d| d.read_only) {
        return None;
    }
    let bad = |pm: &super::presets::PresetsModel, st: Subtype| {
        let p = pm.row(st)?.profile.as_ref().ok()?;
        let e = (p.format, p.color.tag);
        let list = allowed(st, pm.target);
        (!list.is_empty() && !list.contains(&e)).then_some(e)
    };
    let mut lines = vec![];
    for st in Subtype::ALL {
        let Some(old) = bad(pm, st) else { continue };
        let own = ["subtypes", st.id()];
        if pm.is_unusable(&[&own[..], &["format"]].concat())
            || pm.is_unusable(&[&own[..], &["color", "tag"]].concat())
        {
            continue;
        }
        if pm.field(st, "format").is_some() || pm.field(st, "color.tag").is_some() {
            // Dropping the format drops its tag too (`drop_field`).
            pm.clear_field(st, "format");
        }
        if let Some(still) = bad(pm, st) {
            if let Some((f, t)) = best(st, pm.target, still) {
                pm.set_field(st, "format", serde_json::json!([f, t]));
            }
        }
        let now = pm
            .row(st)
            .and_then(|r| r.profile.as_ref().ok())
            .map_or_else(String::new, |p| format_label(p.format, p.color.tag));
        lines.push(format!(
            "{}: {} is not valid for this type; format set to {now}.",
            super::labels::subtype_name(st),
            format_label(old.0, old.1)
        ));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}
