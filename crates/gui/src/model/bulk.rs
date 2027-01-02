//! M6 Track F3a (design `2026-10-13-sdc-m6-f3a-design.md`): the multi-selection, the bulk edit plan and its
//! commands. No egui types.
use super::fields::{
    all_fields, bake_limit_in_range, bc3_pair, cube_idle, effort_field, effort_write,
    encoding_options, field_view, filter_option_lock, format_name, format_option_lock, green_read,
    hidden_reason, is_weighting, landscape_bc1_lock, no_effect_reason, packed_header_lock,
    packed_lock, requested_pair, views_of, weighting_option_lock, weighting_options,
    weighting_value, FieldView, BAKE_LIMIT, BAKE_OFF, BC1_WEIGHTING, BC3_CHOICES, BC3_CUSTOM,
    BC3_SEARCH, CHANNEL_GUARD, EDGE_FIELD, EFFORT_FIELDS, FIELDS, FILTER_FIELD, FILTER_OPTIONS,
    FLOW_FIELDS, GREEN_FORCED, GUARD_A_ALIAS, GUARD_FIELDS, HEADER_OPTIONS, LEVELS_FIELD,
    NOT_VALID, NO_SEARCH, PLAN_WAIT, VARIANCE_BAKE, WEIGHTING,
};
use super::file_tables::{is_bake, resets_by_table, row_value, table_value, RowTables};
use super::items::TextureItem;
use super::labels::{green_name, UNORM_LABEL};
use super::out_size::{floor_text, FloorStop};
use super::panel_groups::{bulk_summary, panel_group, GroupSummary, PanelGroup};
use super::set_groups::GroupTarget;
use super::sets::{
    locked_items, member_game_path_in, output_roots, slot_gives_of, slot_of, writes_own_output,
    SlotCommand, SlotKind, NOTHING, PLAN_AGAIN, SLOT_LOCKED,
};
use super::{AppModel, Dialog, Selection, SetTarget};
use engine::config::{AlphaPolicy, ColorTag, Format, MipFilter, NormalFamily, Subtype};
use engine::policy::ResolvedJob;
use engine::presets::Provenance;
use engine::sets::{fold_id, same_id};
use serde::Deserialize as _;
use serde_json::Value;
use std::collections::HashSet;
use std::fmt::Write as _;

#[cfg(feature = "test-hooks")]
thread_local! {
    static VIEW_LOOKUPS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static TYPE_ASKS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static WORDINGS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static TYPE_REACHES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// F3a D1: every selected key of one kind, the active one included, in the order they were added. It is in effect
/// only while it holds two or more keys and the active entry (`AppModel::selection`) is one of them; otherwise the
/// selection is the single active entry, as before F3a.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MultiSelection {
    pub keys: Vec<String>,
    /// The keys are set keys (else item keys).
    pub sets: bool,
    /// Bumped by every change to the selection, so a cache can key on it instead of comparing the keys.
    pub selection_rev: u64,
}

/// The several selected textures a plain click on one of them ended, until the next click or selection.
pub(crate) struct BeforeClick {
    key: String,
    /// `MultiSelection::selection_rev` right after the click: any later selection makes this stale.
    rev: u64,
    keys: Vec<String>,
    active: Option<String>,
    bulk: BulkState,
}

/// What the bulk panel keeps between frames: a new selection resets it, a plan does not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BulkState {
    /// F3a D3: the map-kind chip over the selected sets; `None` is All.
    pub kind: Option<SlotKind>,
    /// The last apply's result line (F3a D2: skips are reported).
    pub report: Option<String>,
    cache: Option<BulkCache>,
}

/// What `slot_link_rows` read besides the view key: whether a plan is out, and what `PickKey` lists after it.
pub(super) type LinkRowsKey = (bool, u64, Option<u64>, u64, u64, bool);

/// The rows of a slot menu that link to a file: other sets', this set's own.
pub type LinkRows = (Vec<MenuEntry>, Vec<MenuEntry>);

/// `AppModel::panel_cache_inputs`: items, inputs and sets-document revisions, the target, the project revision,
/// whether a plan is in flight, and the revision of the source sizes (Note RJ16).
pub(crate) type PanelInputs = (u64, u64, u64, super::ModeKey, u64, bool, u64);

type CacheInputs = (
    MultiSelection,
    Selection,
    Option<SlotKind>,
    u64,
    u64,
    u64,
    super::ModeKey,
    u64,
    bool,
    u64,
);

/// What `bulk_view` computed and what it was computed from: the multi-selection and active entry, the picked kind,
/// the view-cache revisions (the sets document's too: a slot lock plans nothing) and the target. Equal inputs reuse the result (N=3000 would otherwise serialise 3000
/// profiles a frame).
#[derive(Debug, Clone, PartialEq, Eq)]
struct BulkCache {
    inputs: CacheInputs,
    view: std::sync::Arc<BulkView>,
    computes: usize,
}

/// The groups the bulk panel draws, in panel order: Cubemap and Channels have no bulk rows, and "Where these settings
/// come from" and "Used by" describe one texture.
pub const BULK_GROUPS: [PanelGroup; 5] = [
    PanelGroup::Alpha,
    PanelGroup::Mipmaps,
    PanelGroup::NormalMap,
    PanelGroup::Size,
    PanelGroup::Compression,
];

/// The bulk panel's targets and rows.
#[derive(Debug, PartialEq, Eq)]
pub struct BulkView {
    pub keys: Vec<String>,
    pub rows: Vec<BulkField>,
    /// The kind chips over the selected sets (empty with fewer than two).
    pub chips: Vec<KindChip>,
    /// `reencode_split(keys)`: the DDS files the Re-encode button can take, and the two kinds it leaves out.
    pub reencode: (Vec<String>, Vec<String>, Vec<String>),
    /// The Re-encode row's line on the files it leaves out, and that line's hover, worded once per view.
    pub left_out: (String, String),
    /// `type_card_split`: the selected textures the type card asks about, and the count of typed ones beside them.
    pub undecided: (Vec<String>, usize),
    /// The types every one of those textures is offered (`complex_grass` depends on the texture, so each is asked),
    /// kept with the view so a settled frame asks no texture again; the view's inputs cover the target and the items.
    pub offered_to_all: Vec<Subtype>,
    /// `likely::likely_types` over the textures the type card asks about (Task 11).
    pub likely: Vec<(Subtype, String)>,
    /// The header summaries and marks of the groups the panel draws, in panel order (`bulk_summary`); empty when no
    /// selected texture has a job.
    pub groups: Vec<(PanelGroup, GroupSummary)>,
    /// What the Green row reaches (A3), built here with the rest of the cached view.
    pub green: GreenReach,
    /// Note NS9: each EFFORT_RUNGS entry's hover of the mixed Effort row, built with the view so a frame that draws a
    /// tooltip rebuilds no plan; empty while no row reads mixed formats.
    pub effort_hover: Vec<String>,
    /// Every selected texture a bake writes into, or will once its new type is planned, is a coat normal, which picks
    /// the Variance bake row's help (Note PU).
    pub coats_only: bool,
}

pub const SKIP_NOT_NORMAL: &str = "not a normal map";
pub const SKIP_MSN: &str = "model-space normal (_msn): no green to flip";
pub const SKIP_NO_PLAN: &str = "not planned yet";
/// Said of a texture that left the plan while a dialog named it.
pub const GONE: &str = "no longer in the plan";
pub const SKIP_UNDECIDED: &str = "type not decided yet";
pub const GREEN_NONE: &str = "No selected texture takes green.";
/// Copy settings' green row: no field of `all_fields` or `panel_fields` (TPC-R2), written by `decide` (Note NS8).
const GREEN_FIELD: &str = super::fields::GREEN_FIELD.0;

/// The rows Copy settings can offer: `all_fields`, then green.
fn copy_rows() -> Vec<(&'static str, &'static str)> {
    let mut v = all_fields();
    v.push((GREEN_FIELD, "Green"));
    v
}

/// A3-1, A3-4: what the bulk panel's Green row reaches. Built in `bulk_view()`'s cache, never per frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GreenReach {
    /// A file-defined normal may have its Y in alpha.
    pub custom: bool,
    /// Typed textures in no locked slot whose type reads `channels.green_convention` (`engine::policy::takes_green`),
    /// in order.
    pub takes: Vec<String>,
    /// (reason, count) of the other textures of `keys`, in first-seen order (the `BulkField.skipped` shape).
    pub skipped: Vec<(String, usize)>,
    /// What the export reads every one of `takes` as (`green_read`); `None` when they differ or `takes` is empty.
    pub value: Option<engine::config::GreenConvention>,
    /// The row's label, "Green: OpenGL" (empty when `takes` is).
    pub label: String,
    /// The row's note, "applies to {k} of {n}".
    pub note: String,
    /// The note's hover: the note, then one "locked on {count} of {n}: {reason}" line per skip reason. A texture whose
    /// flip is forced takes the write (LQ13), so its reason has a line of its own.
    pub hover: String,
    /// The wait of a texture left out for its pending type change (`type_wait`); the row stays, off, when none takes it.
    pub wait: Option<&'static str>,
}

/// What texture `k` resolves green to when it takes a green write, or the reason it does not (`green_reach` and Copy
/// settings share it).
fn green_verdict(
    m: &AppModel,
    locked: &std::collections::BTreeMap<String, String>,
    dirty: &HashSet<String>,
    k: &str,
    will_be: Option<Subtype>,
) -> Result<engine::config::GreenConvention, String> {
    // Before the type verdict, which would read the type the texture is leaving (Note PU); a copy that writes the type
    // decides it.
    if will_be.is_none() && !locked.contains_key(k) {
        if let Some(why) = m.type_wait(dirty, k) {
            return Err(why.into());
        }
    }
    let green = green_type_verdict(m, locked, k, will_be)?;
    // What `decide` would refuse is no write to report.
    match m.row_off(k, "channels.green_convention") {
        Some(why) => Err(why),
        None => Ok(green),
    }
}

/// `green_verdict` by the lock and the type, before the table the write goes to.
fn green_type_verdict<'a>(
    m: &AppModel,
    locked: &'a std::collections::BTreeMap<String, String>,
    k: &str,
    will_be: Option<Subtype>,
) -> Result<engine::config::GreenConvention, &'a str> {
    match (locked.get(k), m.item(k)) {
        (Some(why), _) => Err(why.as_str()),
        (None, None) => Err(SKIP_NO_PLAN),
        // Copy settings writes the type in the same step: green reads the type that lands (Note NS8).
        (None, Some(i)) if will_be.is_some() => match will_be {
            Some(st) if st.normal_family() == Some(NormalFamily::ModelSpace) => Err(SKIP_MSN),
            Some(st) if !engine::policy::takes_green(st) => Err(SKIP_NOT_NORMAL),
            _ => Ok(i
                .job
                .as_ref()
                .and_then(|j| j.profile.channels.green_convention)
                .unwrap_or(engine::config::GreenConvention::Directx)),
        },
        (None, Some(i)) if i.waiting => Err(SKIP_UNDECIDED),
        (None, Some(i)) => match i.job.as_ref() {
            None => Err(SKIP_NO_PLAN),
            Some(j) if j.profile.subtype.normal_family() == Some(NormalFamily::ModelSpace) => {
                Err(SKIP_MSN)
            }
            Some(j) if !engine::policy::takes_green(j.profile.subtype) => Err(SKIP_NOT_NORMAL),
            Some(j) => Ok(green_read(&j.profile)),
        },
    }
}

/// A3-1, A3-4: `keys` split by reach: a planned job whose sub-type takes green and that is not waiting for its
/// type (a written DirectX stays in reach). TPC-F-3: a texture filling a locked slot is skipped first, with the lock's
/// reason, as `skip_of` skips it for every other bulk row.
pub fn green_reach(m: &AppModel, keys: &[String]) -> GreenReach {
    let mut r = GreenReach::default();
    let mut values: Vec<engine::config::GreenConvention> = vec![];
    let locked = locked_items(m);
    let dirty = m.dirty_folded();
    for k in keys {
        // Only a texture that has a green to write, before or after the change, keeps the row up.
        let takes = |t: Option<Subtype>| t.is_some_and(engine::policy::takes_green);
        let landed = || m.item(k)?.job.as_ref().map(|j| j.profile.subtype);
        r.wait = r.wait.or_else(|| {
            let waits = m.type_wait(&dirty, k).filter(|_| !locked.contains_key(k));
            waits.filter(|_| takes(landed()) || takes(m.own_type(k)))
        });
        let reason = match green_verdict(m, &locked, &dirty, k, None) {
            Ok(g) => {
                r.takes.push(k.clone());
                r.custom |= landed().is_some_and(Subtype::is_custom);
                if !values.contains(&g) {
                    values.push(g);
                }
                continue;
            }
            Err(reason) => reason,
        };
        match r.skipped.iter_mut().find(|e| e.0 == reason) {
            Some(e) => e.1 += 1,
            None => r.skipped.push((reason, 1)),
        }
    }
    if let [g] = values[..] {
        r.value = Some(g);
    }
    if !r.takes.is_empty() || r.wait.is_some() {
        r.label = match r.takes.is_empty() {
            true => "Green".to_string(),
            false => format!("Green: {}", r.value.map_or("mixed", green_name)),
        };
        r.note = format!("applies to {} of {}", r.takes.len(), keys.len());
        r.hover = if r.skipped.is_empty() {
            r.note.clone()
        } else {
            format!("{}\n{}", r.note, skipped_lines(&r.skipped, keys.len()))
        };
        let job = |k: &&String| m.item(k).and_then(|i| i.job.as_ref());
        let forced = (r.takes.iter().filter_map(|k| job(&k)))
            .filter(|j| j.flip_green_forced)
            .count();
        if forced > 0 {
            let line = format!("\n{GREEN_FORCED} on {forced} of {}", keys.len());
            r.hover.push_str(&line);
        }
    }
    r
}

impl AppModel {
    /// The active entry's key, when it is of the kind asked for.
    fn active_of(&self, sets: bool) -> Option<&str> {
        match (&self.selection, sets) {
            (Selection::Item(k), false) | (Selection::Set(k), true) => Some(k),
            _ => None,
        }
    }

    fn multi_in_effect(&self) -> bool {
        let keys = &self.multi.keys;
        keys.len() >= 2
            && self.active_of(self.multi.sets).is_some_and(|a| {
                // Asked several times a frame: the place it was last found answers without a search.
                let is_active = |k: &String| k == a;
                if keys.get(self.multi_active_at.get()).is_some_and(is_active) {
                    return true;
                }
                #[cfg(feature = "test-hooks")]
                self.bulk_membership_scans
                    .set(self.bulk_membership_scans.get() + 1);
                let found = keys.iter().position(is_active);
                self.multi_active_at.set(found.unwrap_or_default());
                found.is_some()
            })
    }

    fn selected(&self, sets: bool) -> Vec<String> {
        if self.multi_in_effect() && self.multi.sets == sets {
            return self.multi.keys.clone();
        }
        self.active_of(sets)
            .map(|k| vec![k.to_string()])
            .unwrap_or_default()
    }

    /// The selected textures (item keys) in the order they were added; one or none outside a multi-selection.
    pub fn selected_items(&self) -> Vec<String> {
        self.selected(false)
    }

    /// The selected sets (set keys) in the order they were added.
    pub fn selected_sets(&self) -> Vec<String> {
        self.selected(true)
    }

    /// Whether `key` (a set key when `sets`) is selected: a tile's or a pill's highlight.
    pub fn is_selected(&self, key: &str, sets: bool) -> bool {
        if self.multi_in_effect() && self.multi.sets == sets {
            self.multi.keys.iter().any(|k| k == key)
        } else {
            self.active_of(sets) == Some(key)
        }
    }

    /// Two or more textures, or two or more sets, are selected: the centre shows the bulk panel.
    pub fn in_bulk(&self) -> bool {
        self.multi_in_effect()
    }

    pub(super) fn visible_keys(&self) -> Vec<String> {
        self.visible_shared()
            .iter()
            .map(|&i| self.items[i].key.clone())
            .collect()
    }

    /// The first key after `key` in the visible order that still waits for a decision. No wrap; a key the filter
    /// hides never counts.
    pub fn next_undecided_after(&self, key: &str) -> Option<String> {
        let undecided = self.undecided_keys();
        let visible = self.visible_keys();
        let at = visible.iter().position(|k| k == key)?;
        visible
            .into_iter()
            .skip(at + 1)
            .find(|k| undecided.contains(k))
    }

    /// Note DY16 review: what the column shows, tiles then helper rows, in display order (mouse ranges and the
    /// summary's hidden count). Keyboard navigation and Ctrl+A stay on `visible_keys` (tiles only).
    fn shown_keys(&self) -> Vec<String> {
        let mut keys = self.visible_keys();
        // Note FB12: a collapsed Helpers group shows no rows, so a mouse range does not run over them.
        if !self.filter.hide_helpers {
            keys.extend(
                self.visible_helpers_shared()
                    .iter()
                    .map(|&i| self.items[i].key.clone()),
            );
        }
        keys
    }

    /// Keyed sets in filtered display order. Ctrl+A and Shift ranges also skip folded groups (JV6).
    pub(super) fn set_order(&self, skip_folded: bool) -> Vec<String> {
        let mut folded = std::collections::HashSet::new();
        if skip_folded && !self.settings.group_collapsed.is_empty() {
            for group in self.sets_doc.iter().flat_map(|d| d.groups()) {
                if self.group_collapsed(&group.name) {
                    folded.extend(group.sets.iter().map(|id| fold_id(id)));
                }
            }
        }
        let views = super::sets::views(self);
        self.visible_sets()
            .iter()
            .map(|&i| &views[i])
            .filter(|v| !v.key.is_empty())
            .filter(|v| folded.is_empty() || !folded.contains(&fold_id(&v.id)))
            .map(|v| v.key.clone())
            .collect()
    }

    /// F3a D1: a click on texture `key`. Plain selects it alone; Ctrl toggles it; Shift selects the range from the
    /// active texture to it in the displayed order (search and filters applied). Shift with no active texture, or
    /// with the active one hidden, is a plain click.
    /// A texture that is in the plan no more is no click: a click can wait a frame (Note FC8).
    pub fn click_item(&mut self, key: &str, ctrl: bool, shift: bool) {
        if self.item(key).is_none() {
            return;
        }
        let order = self.shown_keys();
        let several = !ctrl && !shift && self.is_selected(key, false) && self.in_bulk();
        let before = several.then(|| {
            (
                self.multi.keys.clone(),
                self.active_of(false).map(str::to_string),
                std::mem::take(&mut self.bulk),
            )
        });
        self.click(key, ctrl, shift, false, &order);
        self.before_click = before.map(|(keys, active, bulk)| BeforeClick {
            key: key.to_string(),
            rev: self.multi.selection_rev,
            keys,
            active,
            bulk,
        });
    }

    /// The second click of a double-click on texture `key`. On one of several selected textures the first click has
    /// ended the selection: it comes back, and the picture is a look over it (Note RH5).
    pub fn double_click_item(&mut self, key: &str) {
        if self.item(key).is_none() {
            return;
        }
        if let Some(b) = self.take_pending_click().filter(|b| b.key == key) {
            self.put_selection(b.keys, b.active, false);
            self.bulk = b.bulk;
        }
        self.expand(key);
    }

    /// The click that ended a selection of several, unless something else was selected since.
    fn take_pending_click(&mut self) -> Option<BeforeClick> {
        let rev = self.multi.selection_rev;
        self.before_click.take().filter(|b| b.rev == rev)
    }

    /// No second click can follow any more: the picture the first one held may go.
    pub(crate) fn end_pending_click(&mut self) {
        self.before_click = None;
    }

    /// Whether a second click on the texture whose picture is open would find it open over several.
    pub(super) fn click_holds_the_picture(&self) -> bool {
        self.before_click.as_ref().is_some_and(|b| {
            b.rev == self.multi.selection_rev && self.expanded.as_ref() == Some(&b.key)
        })
    }

    /// F3a D1: the same over the Sets column, in its display order (search and filters applied, R17).
    pub fn click_set(&mut self, target: impl Into<SetTarget>, ctrl: bool, shift: bool) {
        match target.into() {
            id @ SetTarget::Id(_) => self.go_to_target(id, None),
            SetTarget::Key(key) if super::sets::has_card(self, &key) => {
                if matches!(self.selection, Selection::SetId(_)) {
                    self.go_to_target(SetTarget::Key(key), None);
                } else {
                    let order = self.set_order(shift);
                    self.click(&key, ctrl, shift, true, &order);
                }
            }
            SetTarget::Key(_) => {}
        }
    }

    pub(super) fn click(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        sets: bool,
        order: &[String],
    ) {
        if !sets {
            self.nav.cursor = Some(key.to_string());
        }
        let active = self.active_of(sets).map(str::to_string);
        let range = match (&active, shift) {
            (Some(a), true) => {
                let from = order.iter().position(|k| k == a);
                let to = order.iter().position(|k| k == key);
                from.zip(to)
                    .map(|(x, y)| order[x.min(y)..=x.max(y)].to_vec())
            }
            _ => None,
        };
        if let Some(keys) = range {
            return self.set_selection(keys, active, sets);
        }
        // A plain click, or a modifier click on the other kind: that entry alone.
        let Some(a) = active.filter(|_| ctrl) else {
            return if sets {
                self.select_set(key)
            } else {
                self.select_item(key)
            };
        };
        let mut keys = self.selected(sets);
        let next = match keys.iter().position(|k| k == key) {
            Some(i) => {
                keys.remove(i);
                if a == key {
                    keys.last().cloned()
                } else {
                    Some(a)
                }
            }
            None => {
                keys.push(key.to_string());
                Some(key.to_string())
            }
        };
        self.set_selection(keys, next, sets);
    }

    /// Select `keys` with `active` as the active entry; fewer than two keys is a single selection.
    fn put_selection(&mut self, keys: Vec<String>, active: Option<String>, sets: bool) {
        self.selection = match active {
            Some(k) if sets => Selection::Set(k),
            Some(k) => Selection::Item(k),
            None => Selection::None,
        };
        self.card_item = None;
        self.multi = MultiSelection {
            keys,
            sets,
            selection_rev: self.multi.selection_rev + 1,
        };
        if self.multi.keys.len() < 2 {
            self.multi.keys.clear();
        }
    }

    /// `put_selection` for a new selection: the bulk panel starts over (All, no report).
    pub(super) fn set_selection(&mut self, keys: Vec<String>, active: Option<String>, sets: bool) {
        if sets && keys.len() == 1 && active.as_deref() == keys.first().map(String::as_str) {
            if let Some(key) = active {
                return self.go_to_target(SetTarget::Key(key), None);
            }
        }
        // Note RA2: here, as the columns take the click after this frame's own check for a new selection.
        if !keys.is_empty() {
            self.centre_tab = super::CentreTab::Selection;
        }
        // Note RH5: several selected entries show the bulk panel, until the user asks for a look.
        if keys.len() > 1 && self.expanded.is_some() {
            self.close_picture();
        }
        self.put_selection(keys, active, sets);
        self.new_selections += 1;
        self.bulk = BulkState::default();
    }

    pub(crate) fn select_affected(&mut self, keys: &[String]) {
        let keys: Vec<_> = keys
            .iter()
            .filter(|k| self.item(k).is_some())
            .cloned()
            .collect();
        if let Some(first) = keys.first() {
            self.select_linked_item(first);
            if keys.len() > 1 {
                self.set_selection(keys.clone(), Some(first.clone()), false);
            }
        }
    }

    /// F3a D1 Ctrl+A: every visible texture, or every visible set when a set is the active entry (search and filters
    /// applied; K18). The active entry stays when it is among them; else the first becomes active. With nothing
    /// visible the selection is kept.
    pub fn select_all_visible(&mut self) {
        let sets = matches!(self.selection, Selection::Set(_) | Selection::SetId(_));
        let keys = if sets {
            self.set_order(true)
        } else {
            self.visible_keys()
        };
        // A select-all over nothing never deselects.
        if keys.is_empty() {
            return;
        }
        let active = self
            .active_of(sets)
            .filter(|a| keys.iter().any(|k| k == a))
            .map(str::to_string)
            .or_else(|| keys.first().cloned());
        self.set_selection(keys, active, sets);
    }

    /// F3a D1 Esc.
    pub fn clear_selection(&mut self) {
        self.set_selection(vec![], None, false);
    }

    /// F3a D1: "12 selected", or "12 selected (4 hidden by filter)", for the column of that kind while two or
    /// more are selected there.
    pub fn selection_summary(&self, sets: bool) -> Option<String> {
        if self.multi.sets != sets || !self.in_bulk() {
            return None;
        }
        let keys = &self.multi.keys;
        // Note FB12: a selected helper in a collapsed Helpers group is hidden by the fold, not by a filter.
        let (hidden, in_fold) = if sets {
            // The selected keys are looked up in the visible views in place, so a frame copies none of the thousands
            // of keys the column may hold.
            let views = super::sets::views(self);
            let visible = self.visible_sets();
            let selected: std::collections::HashSet<&str> =
                keys.iter().map(String::as_str).collect();
            let shown: std::collections::HashSet<&str> = visible
                .iter()
                .map(|&i| views[i].key.as_str())
                .filter(|k| selected.contains(k))
                .collect();
            (
                keys.iter().filter(|k| !shown.contains(k.as_str())).count(),
                0,
            )
        } else {
            let shown: std::collections::HashSet<String> = self.shown_keys().into_iter().collect();
            let folded: std::collections::HashSet<String> = if self.filter.hide_helpers {
                self.visible_helpers_shared()
                    .iter()
                    .map(|&i| self.items[i].key.clone())
                    .collect()
            } else {
                Default::default()
            };
            let hidden = keys
                .iter()
                .filter(|k| !shown.contains(*k) && !folded.contains(*k))
                .count();
            (hidden, keys.iter().filter(|k| folded.contains(*k)).count())
        };
        let mut s = format!("{} selected", keys.len());
        match (hidden, in_fold) {
            (0, 0) => {}
            (h, 0) => {
                let _ = write!(s, " ({h} hidden by filter)");
            }
            (0, f) => {
                let _ = write!(s, " ({f} in the collapsed Helpers group)");
            }
            (h, f) => {
                let _ = write!(
                    s,
                    " ({h} hidden by filter, {f} in the collapsed Helpers group)"
                );
            }
        }
        Some(s)
    }

    /// After a plan (F3a D1, design §2.4): keys whose item or set is gone leave the multi-selection, and a gone
    /// active key hands over to the last remaining one. The chip and the report are kept. So is a selection that waits
    /// for the second click of a double-click, without the textures that are gone.
    pub(super) fn prune_selection(&mut self) {
        let pending = self.take_pending_click();
        self.prune_multi();
        self.before_click = pending
            .filter(|b| self.item(&b.key).is_some())
            .map(|mut b| {
                b.rev = self.multi.selection_rev;
                b.keys.retain(|k| self.item(k).is_some());
                b.active = b
                    .active
                    .filter(|a| b.keys.contains(a))
                    .or_else(|| b.keys.last().cloned());
                b
            });
    }

    fn prune_multi(&mut self) {
        if !self.multi_in_effect() {
            self.multi.selection_rev += 1;
            self.multi.keys.clear();
            return;
        }
        let sets = self.multi.sets;
        let live: Vec<String> = {
            let has_card = sets.then(|| super::sets::has_card_fn(self));
            self.multi
                .keys
                .iter()
                .filter(|k| match &has_card {
                    Some(has_card) => has_card(k),
                    None => self.item(k).is_some(),
                })
                .cloned()
                .collect()
        };
        let active = self
            .active_of(sets)
            .filter(|a| live.iter().any(|k| k == a))
            .map(str::to_string)
            .or_else(|| live.last().cloned());
        self.put_selection(live, active, sets);
    }
}

/// Why a texture without a job takes no write.
pub const NO_SETTINGS: &str = "has no settings of its own (packed, skipped or failed)";
const INVALID: &str = "not a valid value for this setting";
const NOT_ALLOWED: &str = "not valid for this map";
/// Notes NF4, NH7: why a copied Texture type defers settings that depend on the new type's format.
const TYPE_COPIED: &str = "Texture type is copied too";
/// Notes NF4, TS5: why Copy settings writes no weighting while the source's or the destination's plan is behind its
/// documents (`AppModel::plan_behind`).
const PLAN_RUNNING: &str = "a plan is still running; copy the weighting again once it finishes";

/// What a bulk edit does to one field.
#[derive(Debug, Clone, PartialEq)]
pub enum BulkOp {
    Set(Value),
    Clear,
}

/// What a bulk edit does to one texture (F3a D5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Write,
    Skip(String),
}

/// The bulk panel's rows, in the single panel's order: the Mipmaps rows, then `FIELDS` (design 3.2).
pub fn panel_fields() -> Vec<(&'static str, &'static str)> {
    let mut v = vec![LEVELS_FIELD, FILTER_FIELD, EDGE_FIELD];
    // Task 6g: the Channel guard row is four tick rows here (R, G, B and A), each over its own field.
    for row in FIELDS {
        if row.0 == CHANNEL_GUARD {
            v.extend(GUARD_FIELDS);
        } else {
            v.push(row);
        }
    }
    v
}

/// A field's row label, or the field id for one no panel lists.
pub fn field_label(field: &str) -> &str {
    // Note JI4: the BC3 Effort row is no field of its own.
    if field == BC3_SEARCH {
        return "Effort";
    }
    if field == GREEN_FIELD {
        return "Green";
    }
    all_fields()
        .into_iter()
        .find(|(f, _)| *f == field)
        .map_or(field, |(_, l)| l)
}

/// The one rule (F3a D2, Note Z2): why a write of `field` skips the texture whose job and view these are, or `None`
/// when it reaches it. `plan_bulk_edit` and `bulk_fields` both call it, so the panel and the apply cannot drift.
/// `op` is `None` for the panel's value-independent counts (locks apply, no value is checked). A Clear is not
/// blocked by a field lock (R6): dropping a stale `[files]` entry is harmless and the only way to remove it. Note PP:
/// what a packed flow decides (`packed_lock`) takes no Clear either: the entry is not stale, it waits for the untick. A
/// texture filling a locked slot (`slot_locked` is its reason, F3a Task 8) takes neither. `facts` are the texture's
/// source facts (`Facts`), which a format write is checked against (Note NC5).
fn skip_of(
    job: Option<&ResolvedJob>,
    view: Option<&FieldView>,
    field: &str,
    op: Option<&BulkOp>,
    slot_locked: Option<&str>,
    target: super::Mode<'_>,
    facts: Option<Facts<'_>>,
) -> Option<String> {
    if let Some(why) = slot_locked {
        return Some(why.into());
    }
    let Some(job) = job else {
        return Some(NO_SETTINGS.into());
    };
    if let Some(why) = hidden_reason(&job.profile, field) {
        return Some(why.into());
    }
    let Some(view) = view else {
        return Some(format!("{field} is not a texture setting"));
    };
    if let Some(why) = packed_lock(job, field) {
        return Some(why.into());
    }
    // Note JI4: a format no encoder search reads skips every Effort field with the Effort row's own reason.
    let no_search = EFFORT_FIELDS.contains(&field) && effort_field(&job.profile).is_none();
    if let Some(lock) = no_search.then_some(NO_SEARCH).or(view.lock) {
        if op != Some(&BulkOp::Clear) {
            return Some(lock.into());
        }
    }
    if let Some(BulkOp::Set(v)) = op {
        // R7: the single-item path writes nothing for a value TOML cannot hold, and the pickers only offer
        // parsable sub-types and filters; an unparsable one is reported, not written.
        let bad = v.is_null()
            || (field == "subtype" && serde_json::from_value::<Subtype>(v.clone()).is_err())
            || (field == FILTER_FIELD.0 && serde_json::from_value::<MipFilter>(v.clone()).is_err())
            || (is_weighting(field)
                && !weighting_options(field)
                    .iter()
                    .any(|o| v.as_str() == Some(o.0)))
            // Note JI4: Custom is shown, never written.
            || (field == BC3_SEARCH && !BC3_CHOICES.iter().any(|c| v.as_str() == Some(c.0)));
        if bad {
            return Some(INVALID.into());
        }
        let no_type = (field == "subtype")
            .then(|| serde_json::from_value::<Subtype>(v.clone()).ok())
            .flatten()
            .and_then(|st| target.lock(st));
        if let Some(why) = no_type {
            return Some(why.into());
        }
        let barred = serde_json::from_value::<MipFilter>(v.clone())
            .ok()
            .filter(|_| field == FILTER_FIELD.0)
            .and_then(|f| filter_option_lock(&job.profile, f));
        if let Some(lock) = barred {
            return Some(lock.into());
        }
        // Notes CP, NF4: Perceptual keeps its old lock (colour without data alpha); Channel weighted is off on 1-bit
        // alpha BC1; the other weightings fit any map their row applies to.
        let weighting = is_weighting(field)
            .then(|| v.as_str())
            .flatten()
            .and_then(|w| weighting_option_lock(target.base, &job.profile, w));
        if let Some(lock) = weighting {
            return Some(lock.into());
        }
        // A format write lands as a (format, tag) pair: one this texture's sub-type does not allow is skipped. A lone
        // tag pairs with the texture's own (explicit or effective) format (DECISIONS AF5); a bare format resolves
        // per texture (`pair_written`, Note NS11).
        let (requested, _) = requested_pair(&job.profile);
        let tag = (field == "color.tag")
            .then(|| serde_json::from_value::<ColorTag>(v.clone()).ok())
            .flatten()
            .map(|t| (requested, t));
        if field == "header" && target.legacy_only() && v == "dx10" {
            return Some(NOT_ALLOWED.into());
        }
        if let Some(why) = (field == "header")
            .then(|| packed_header_lock(job, v))
            .flatten()
        {
            return Some(why.into());
        }
        if let Some(e) = pair_written(job, target, field, v).or(tag) {
            // Note JG: the GUI's list (BC4, R8 or L16 on a grey map).
            if !super::format_rule::allowed(job.profile.subtype, target).contains(&e) {
                return Some(NOT_ALLOWED.into());
            }
            // Note NC5: a format the source cannot take (FMT-BC6H-SOURCE), or BC6H with no facts yet (P5).
            let analysis = facts.map(|f| f.1);
            // Note NR5: a landscape diffuse takes BC1 only where its written alpha is gone; `job` is the projected one.
            if let Some(why) = format_option_lock(
                target.base,
                job.profile.subtype,
                facts.as_ref().map(|f| &f.0),
                analysis.map(|a| a.alpha),
                e.0,
            )
            .or_else(|| landscape_bc1_lock(job, analysis, e.0).map(Into::into))
            {
                return Some(why);
            }
        }
    }
    None
}

/// Note IP3: a write the guard refused inside the batch (`AppModel::batch_refused`) is reported as skipped, not written.
fn refuse_refused(plan: &mut [(String, Change)], refused: &[(String, String)], field: &str) {
    let refused: HashSet<&str> = (refused.iter())
        .filter(|(_, f)| f == field)
        .map(|(k, _)| k.as_str())
        .collect();
    for (k, c) in plan.iter_mut().filter(|(_, c)| *c == Change::Write) {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::RefusalTests);
        if refused.contains(k.as_str()) {
            *c = Change::Skip(NOT_ALLOWED.into());
        }
    }
}

/// A texture's source facts and alpha content, the inputs of `fields::format_option_lock`.
type Facts<'a> = (engine::image::SourceInfo, &'a engine::analyse::Analysis);

/// Texture `k`'s facts, `None` until a plan has read its source (or for a derived job).
fn facts_of<'a>(m: &'a AppModel, k: &str) -> Option<Facts<'a>> {
    let i = m.item(k)?;
    Some((i.source?, i.analysis.as_deref()?))
}

/// The value `tables` give a texture for the row `f`, as the row writes it: a weighting row reads `"perceptual"` from
/// its other field (Notes CP, NF4).
fn own_value(p: &crate::project::ProjectDoc, tables: &RowTables, f: &str) -> Option<Value> {
    if is_weighting(f) && tables.value(p, "encoder.perceptual") == Some(Value::Bool(true)) {
        return Some(Value::from("perceptual"));
    }
    tables.value(p, f)
}

/// The value Copy settings copies of the row `f` from texture `k` (whose job is `job`), or `None` when the row is not
/// offered; the Copy menu, its checklist and the copy all read it. Note NF4: a weighting row needs `k`'s resolved
/// format to show it, and is offered when `k` owns either of its fields, valued as the row reads the resolved profile
/// (so an own `perceptual = false` alone, over an inherited `true`, copies Linear).
pub(crate) fn copy_value(
    p: &crate::project::ProjectDoc,
    job: Option<&ResolvedJob>,
    k: &str,
    f: &str,
) -> Option<Value> {
    if is_bake(f) {
        // Without its job a packed output's key reads as a file name, whose tables are another texture's (Note PU).
        job?;
    }
    if f == "subtype" && job.is_some_and(|j| j.pack.is_some()) {
        // The engine never reads it there, so it says nothing about the texture (Note PU11).
        return None;
    }
    if !is_weighting(f) {
        if matches!(f, "encoder.bc1_alpha" | "alpha.keep_hidden_color") {
            job.filter(|j| hidden_reason(&j.profile, f).is_none())?;
        }
        return row_value(p, job, k, f);
    }
    let job = job.filter(|j| hidden_reason(&j.profile, f).is_none())?;
    let owns = ["encoder.perceptual", f].map(|f| row_value(p, Some(job), k, f).is_some());
    (owns != [false; 2]).then(|| weighting_value(f, &job.profile))
}

/// The pair a format edit `v` carries, when it is a pair (Copy settings carries the source's own).
fn encoding_of(field: &str, v: &Value) -> Option<(Format, ColorTag)> {
    (field == "format")
        .then(|| serde_json::from_value(v.clone()).ok())
        .flatten()
}

/// Note NS11: the pair a format edit `v` writes on the texture of `job`: a pair as it is; a bare format with the
/// texture's own tag where its sub-type allows that, else the format's first allowed pair (`format_rule::pair_for`).
/// A format the sub-type does not list comes back with the own tag, which `skip_of` then refuses.
fn pair_written(
    job: &ResolvedJob,
    target: super::Mode<'_>,
    field: &str,
    v: &Value,
) -> Option<(Format, ColorTag)> {
    encoding_of(field, v).or_else(|| {
        let f = (field == "format")
            .then(|| serde_json::from_value::<Format>(v.clone()).ok())
            .flatten()?;
        let (_, tag) = requested_pair(&job.profile);
        let list = super::format_rule::allowed(job.profile.subtype, target);
        Some(super::format_rule::pair_for(&list, f, tag).unwrap_or((f, tag)))
    })
}

/// The bulk Format row's choices (Note NS11): the formats the type of every texture of `keys` with a job allows
/// (`format_rule::allowed`, their intersection), each named alone, as the row beside it carries the DDS tag. A current
/// format the type does not allow (`NOT_VALID` in the texture's own picker) is no choice here. When they share none (a
/// diffuse with its normal map), every format any of them allows, in first-seen order: a pick then reaches only the
/// textures that allow it (`NOT_ALLOWED`, K of N).
pub fn bulk_encodings(m: &AppModel, keys: &[String]) -> Vec<(Format, String)> {
    let target = m.type_mode();
    let mut l16 = false;
    let lists: Vec<Vec<Format>> = keys
        .iter()
        .filter_map(|k| m.item(k))
        .filter_map(|i| {
            let j = i.job.as_ref()?;
            let mut formats: Vec<Format> = vec![];
            for (f, _) in super::format_rule::allowed(j.profile.subtype, target) {
                if !formats.contains(&f) {
                    formats.push(f);
                }
            }
            if formats.contains(&Format::L16) {
                l16 |= super::fields::offers_l16(&j.profile, i.source.as_ref());
            }
            Some(formats)
        })
        .collect();
    let mut union: Vec<(Format, String)> = vec![];
    for &f in lists.iter().flatten() {
        if f == Format::L16 && !l16 {
            continue;
        }
        if !union.iter().any(|(e, _)| *e == f) {
            union.push((f, format_name(f).to_string()));
        }
    }
    let shared: Vec<_> = union
        .iter()
        .filter(|(e, _)| lists.iter().all(|l| l.contains(e)))
        .cloned()
        .collect();
    if shared.is_empty() {
        union
    } else {
        shared
    }
}

/// Whether a write of the row `field` is judged by the landed type, so it waits while another one is planned. Not the
/// type itself, nor the format and its tag, which the write guard judges by the type written (Note IP3).
fn waits_for_type(field: &str) -> bool {
    !["subtype", "format", "color.tag"].contains(&field)
}

/// Note PU: why the row `field` takes no edit on the texture of `job` now: the other rows are judged by the texture's
/// type, and the plan that shows its new type has not landed (`wait`, its `type_wait`), or (not for a reset, `clear`)
/// `tables` has none of its own to write.
fn table_off(
    m: &AppModel,
    wait: Option<&'static str>,
    job: Option<&ResolvedJob>,
    tables: &RowTables,
    field: &str,
    clear: bool,
) -> Option<String> {
    let wait = wait.filter(|_| waits_for_type(field)).map(String::from);
    wait.or_else(|| {
        let shown = hidden_reason(&job?.profile, field).is_none();
        // A packed output's Texture type has a reason of its own (`fields::PACKED_TYPE`).
        (shown && !clear && field != "subtype")
            .then(|| tables.why(m.project.as_ref()?, field))
            .flatten()
            .map(|w| w.to_string())
    })
}

/// `AppModel::type_change_off` of each key a write `op` of `field` reaches, over one index of the set views.
fn type_change_offs<'a>(
    m: &'a AppModel,
    field: &str,
    op: &BulkOp,
) -> impl Fn(&str) -> Option<String> + 'a {
    let new = match op {
        BulkOp::Set(v) if field == "subtype" => serde_json::from_value::<Subtype>(v.clone())
            .ok()
            .map(|s| m.type_mode().bind(s)),
        _ => None,
    };
    let index = std::cell::OnceCell::new();
    move |k| m.type_change_off(k, new, &|| index.get_or_init(|| m.view_index()).clone())
}

/// F3a D5: what a bulk edit of `field` does to each of `keys`, in order. Pure: the apply writes exactly this.
pub fn plan_bulk_edit(
    m: &AppModel,
    keys: &[String],
    field: &str,
    op: &BulkOp,
) -> Vec<(String, Change)> {
    plan_edit(m, keys, field, op, true)
}

/// `plan_bulk_edit`; `waits` is off for Copy settings, which asks for a pending type change once it knows which textures
/// get the copied type.
fn plan_edit(
    m: &AppModel,
    keys: &[String],
    field: &str,
    op: &BulkOp,
    waits: bool,
) -> Vec<(String, Change)> {
    let locked = locked_items(m);
    let dirty = m.dirty_folded();
    let target = m.type_mode();
    let type_off = type_change_offs(m, field, op);
    keys.iter()
        .map(|k| {
            let job = m.item(k).and_then(|i| i.job.as_ref());
            let view = job.and_then(|j| field_view(target.base, j, field));
            let wait = waits.then(|| m.type_wait(&dirty, k)).flatten();
            let tables = m.row_tables(k);
            let off = table_off(m, wait, job, &tables, field, *op == BulkOp::Clear);
            let change = skip_of(
                job,
                view.as_ref(),
                field,
                Some(op),
                locked.get(k).or(off.as_ref()).map(String::as_str),
                target,
                facts_of(m, k),
            )
            .or_else(|| type_off(k))
            .map_or(Change::Write, Change::Skip);
            (k.clone(), change)
        })
        .collect()
}

/// Note NS9: the rungs the Effort row offers over mixed formats, shared by every format that has them. `ultrafast`
/// (BC7 and BC6H only) is not one.
pub const EFFORT_RUNGS: [&str; 3] = ["fast", "default", "max"];

/// The rung's label ("Fast", "Default", "Max").
pub fn effort_rung_label(rung: &str) -> &'static str {
    super::labels::effort_choice("encoder.effort", rung).map_or("", |c| c.1)
}

/// Note NS9: what a bulk Effort pick of `rung` does to each of `keys`: each texture takes its own format's field
/// (`effort_write`), and one without the rung, without a search or in a locked slot is skipped with its reason.
pub fn plan_bulk_effort(m: &AppModel, keys: &[String], rung: &str) -> Vec<(String, Change)> {
    let locked = locked_items(m);
    let dirty = m.dirty_folded();
    keys.iter()
        .map(|k| {
            let why = match (locked.get(k), m.item(k).and_then(|i| i.job.as_ref())) {
                (Some(lock), _) => Some(lock.clone()),
                (None, None) => Some(NO_SETTINGS.to_string()),
                // The rungs are the format's, which the type gives.
                (None, Some(j)) => match (m.type_wait(&dirty, k), effort_write(&j.profile, rung)) {
                    (Some(wait), _) => Some(wait.to_string()),
                    (None, Ok((field, _))) => m.row_off(k, field),
                    (None, Err(why)) => Some(why),
                },
            };
            (k.clone(), why.map_or(Change::Write, Change::Skip))
        })
        .collect()
}

/// Note NS9: the hover of one rung of the mixed Effort row: "applies to {k} of {n}", then a "locked on" line per skip
/// reason (Note LM11). `bulk_view` builds it once for the cached view.
pub fn effort_rung_hover(m: &AppModel, keys: &[String], rung: &str) -> String {
    let mut skipped: Vec<(String, usize)> = vec![];
    let mut applies = 0;
    for (_, c) in plan_bulk_effort(m, keys, rung) {
        match c {
            Change::Write => applies += 1,
            Change::Skip(r) => match skipped.iter_mut().find(|e| e.0 == r) {
                Some(e) => e.1 += 1,
                None => skipped.push((r, 1)),
            },
        }
    }
    let mut s = format!("applies to {applies} of {}", keys.len());
    if !skipped.is_empty() {
        s.push('\n');
        s.push_str(&skipped_lines(&skipped, keys.len()));
    }
    s
}

/// Note NS9: the Effort report names each format (first seen first): "Effort: BC7: written to 1; BC1: skipped, no
/// Max; RGBA8: skipped, no search setting". A skip reason loses its "{format} has " or "this format has " lead, and a
/// skip count shows only above one.
fn effort_report(m: &AppModel, plan: &[(String, Change)]) -> String {
    // (format name, written, (skip reason, count) in first-seen order)
    type Tally<'a> = (&'a str, usize, Vec<(&'a str, usize)>);
    let mut formats: Vec<Tally> = vec![];
    for (k, c) in plan {
        let name = m
            .item(k)
            .and_then(|i| i.job.as_ref())
            .map_or("No settings", |j| format_name(j.profile.format));
        let n = match formats.iter().position(|f| f.0 == name) {
            Some(n) => n,
            None => {
                formats.push((name, 0, vec![]));
                formats.len() - 1
            }
        };
        match c {
            Change::Write => formats[n].1 += 1,
            Change::Skip(r) => {
                let own = format!("{name} has ");
                let why = r
                    .strip_prefix(own.as_str())
                    .or_else(|| r.strip_prefix("this format has "))
                    .unwrap_or(r);
                match formats[n].2.iter_mut().find(|e| e.0 == why) {
                    Some(e) => e.1 += 1,
                    None => formats[n].2.push((why, 1)),
                }
            }
        }
    }
    let mut parts = vec![];
    for (name, written, skips) in formats {
        let mut s = vec![];
        if written > 0 {
            s.push(format!("written to {written}"));
        }
        for (why, k) in skips {
            s.push(if k > 1 {
                format!("skipped {k}, {why}")
            } else {
                format!("skipped, {why}")
            });
        }
        parts.push(format!("{name}: {}", s.join(", ")));
    }
    format!("Effort: {}", parts.join("; "))
}
/// One row of the bulk panel (F3a D2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BulkField {
    pub field: &'static str,
    pub label: &'static str,
    /// The value every texture the field applies to resolves to; `None` when they differ (mixed) or none applies.
    pub value: Option<Value>,
    /// Textures a write reaches.
    pub applies: usize,
    /// Textures whose own `[files]` entry sets it and that take a reset (the row's reset shows when > 0).
    pub edited: usize,
    /// (reason, count) of the textures a write skips, in first-seen order.
    pub skipped: Vec<(String, usize)>,
    /// The note, with `skipped_text` under it: its tooltip and accessible description, built with the row since every
    /// frame reads it.
    pub hover: String,
    pub total: usize,
    /// Note JI4 (spec 4.6): the Effort row over textures whose formats read different search fields (BC1 and BC3
    /// count as different). Note NS9: it offers `EFFORT_RUNGS` in `option_reach`, and a pick goes through
    /// `AppModel::apply_bulk_effort`, not through `field`.
    pub formats_differ: bool,
    /// E14: the fields whose locks depend on the value (mip filter, the weightings, Format, DDS tag) list every option
    /// they offer here: its label, its exact write value and the textures that write reaches (`Change::Write` of
    /// `plan_bulk_edit`). Empty for every other field.
    pub option_reach: Vec<(String, Value, usize)>,
    /// Note RJ16, on the Resize row: the size floor stops every texture the row applies to, in words (`out_size`).
    pub floor_stop: Option<String>,
}

impl BulkField {
    /// The note column: "— mixed", then "applies to K of N", or, on a value-dependent row, the options grouped by
    /// equal reach ("Box: 4 of 4 · Tent, Mitchell: 1 of 4", two groups at most, then "others vary"); over mixed formats
    /// (`formats_differ`) only "applies to K of N", as each rung's hover gives its own reach.
    pub fn note(&self) -> String {
        if self.formats_differ {
            return format!("applies to {} of {}", self.applies, self.total);
        }
        let mut parts = vec![];
        if self.value.is_none() && self.applies > 0 {
            parts.push("— mixed".to_string());
        }
        if self.option_reach.is_empty() {
            parts.push(format!("applies to {} of {}", self.applies, self.total));
        } else if self.option_reach.iter().all(|o| o.2 == 0) {
            // No option reaches any texture: one plain count, not every option at zero.
            parts.push(format!("applies to 0 of {}", self.total));
        } else {
            let mut groups: Vec<(usize, Vec<&str>)> = vec![];
            for (label, _, k) in &self.option_reach {
                match groups.iter_mut().find(|g| g.0 == *k) {
                    Some(g) => g.1.push(label),
                    None => groups.push((*k, vec![label])),
                }
            }
            // The widest reaches first, so a big group is never folded into "others vary"; ties keep option order.
            groups.sort_by_key(|g| std::cmp::Reverse(g.0));
            parts.extend(
                groups
                    .iter()
                    .take(2)
                    .map(|(k, ls)| format!("{}: {k} of {}", ls.join(", "), self.total)),
            );
            if groups.len() > 2 {
                parts.push("others vary".to_string());
            }
        }
        parts.join(" · ")
    }

    /// The reasons in `hover`: one "locked on M of N: <reason>" line per reason.
    pub fn skipped_text(&self) -> String {
        skipped_lines(&self.skipped, self.total)
    }
}

/// One "locked on {count} of {total}: {reason}" line per skip reason (Note LM11), shared by the rows and the Green row.
fn skipped_lines(skipped: &[(String, usize)], total: usize) -> String {
    skipped
        .iter()
        .map(|(r, n)| format!("locked on {n} of {total}: {r}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The bulk panel's rows over `keys` (F3a D2). `applies` and `skipped` are the value-independent
/// counts; a value-dependent row also lists each option's reach (`option_reach`). One profile serialisation per
/// texture; `AppModel::bulk_view` caches.
pub fn bulk_fields(m: &AppModel, keys: &[String]) -> Vec<BulkField> {
    rows_and_resize_note(m, keys).0
}

/// `bulk_fields`, and why Resize has no effect when every texture the row writes says so (TPC-T7-1), whichever one is
/// active.
fn rows_and_resize_note(m: &AppModel, keys: &[String]) -> (Vec<BulkField>, Option<&'static str>) {
    let fields = panel_fields();
    let mut rows: Vec<BulkField> = fields
        .iter()
        .map(|&(field, label)| BulkField {
            field,
            label,
            value: None,
            applies: 0,
            edited: 0,
            skipped: vec![],
            hover: String::new(),
            total: keys.len(),
            formats_differ: false,
            option_reach: vec![],
            floor_stop: None,
        })
        .collect();
    let mut values: Vec<Vec<Value>> = vec![vec![]; fields.len()];
    let locked = locked_items(m);
    // E14: the value-dependent rows start with every option at no reach; the texture loop counts them.
    for row in &mut rows {
        row.option_reach = option_candidates(m, keys, row.field)
            .into_iter()
            .map(|(l, v)| (l, v, 0))
            .collect();
    }
    // Note JI4: the Effort row edits the field every selected texture's format reads (`effort_field`); a texture in a
    // locked slot, or with no search, does not count. Two or more fields: the formats differ.
    let effort = rows.iter().position(|r| r.field == "encoder.effort");
    if let Some(n) = effort {
        let mut read: Vec<&'static str> = vec![];
        for k in keys.iter().filter(|k| !locked.contains_key(*k)) {
            let f = m
                .item(k)
                .and_then(|i| i.job.as_ref())
                .and_then(|j| effort_field(&j.profile));
            if let Some(f) = f.filter(|f| !read.contains(f)) {
                read.push(f);
            }
        }
        match read.as_slice() {
            [f] => rows[n].field = f,
            [] => {}
            _ => {
                // Note NS9: mixed formats offer the shared rungs; each option's reach is what `apply_bulk_effort` writes.
                let row = &mut rows[n];
                row.formats_differ = true;
                row.option_reach = EFFORT_RUNGS
                    .iter()
                    .map(|&r| {
                        let k = plan_bulk_effort(m, keys, r)
                            .iter()
                            .filter(|(_, c)| *c == Change::Write)
                            .count();
                        (effort_rung_label(r).to_string(), Value::from(r), k)
                    })
                    .collect();
                // "default" is the one rung every format with a search takes, so it gives the value-independent counts.
                for (_, c) in plan_bulk_effort(m, keys, "default") {
                    match c {
                        Change::Write => row.applies += 1,
                        Change::Skip(r) => match row.skipped.iter_mut().find(|e| e.0 == r) {
                            Some(e) => e.1 += 1,
                            None => row.skipped.push((r, 1)),
                        },
                    }
                }
            }
        }
    }
    // Note FB3: while a plan runs, the jobs are the ones from before the last edit; a field the document sets itself
    // is read from the document, so a partial write shows mixed at once.
    // shortcut: a Reset during a plan still shows the old value (the document read has no "unset" to tell it from
    // the jobs'), until the plan lands; upgrade if a Reset-then-read race is ever reported.
    let live = if m.planning.is_some() {
        m.project.as_ref()
    } else {
        None
    };
    let dirty = m.dirty_folded();
    let (mut receives_variance, mut all_off) = (false, true);
    // Note RJ16: what the size floor does to the textures Resize applies to: the first answer, whether another differs
    // from it, and whether one is stopped by no floor.
    let mut floor: Option<(Option<FloorStop>, bool)> = None;
    let mut unstopped = false;
    // The `no_effect_reason` they share, `Some(None)` once they don't.
    let mut idle: Option<Option<&'static str>> = None;
    // A texture of a selection that is all cubemaps, for the rows that change none of their pixels.
    let mut cube = None;
    let mut all_cubes = true;
    let mut show_keep_hidden = false;
    let mut keep_hidden_idle: Option<Option<&'static str>> = None;
    let target = m.type_mode();
    for k in keys {
        let job = m.item(k).and_then(|i| i.job.as_ref());
        cube = job.map(|j| &j.profile).filter(|p| p.subtype.is_cubemap());
        all_cubes &= cube.is_some();
        show_keep_hidden |=
            job.is_some_and(|j| hidden_reason(&j.profile, "alpha.keep_hidden_color").is_none());
        let type_wait = m.type_wait(&dirty, k);
        if type_wait.is_some() {
            // A texture that becomes a receiver shows the rows at once, with the reason they wait. With no type of its
            // own it may become one.
            let own = m.own_type(k).map(|t| t.receives_variance());
            receives_variance |= own == Some(true);
            all_off &= own == Some(false);
        }
        if let Some(j) = job.filter(|j| j.profile.subtype.receives_variance()) {
            receives_variance = true;
            let own = |f| live.and_then(|p| table_value(p, job, k, f));
            let on = own(VARIANCE_BAKE).map_or_else(|| j.profile.bakes_variance(), |v| v == true);
            let limit = own(BAKE_LIMIT).and_then(|v| v.as_f64());
            all_off &= type_wait.is_none()
                && !on
                && bake_limit_in_range(limit.unwrap_or(j.profile.mips.bake_clamp));
        }
        let facts = facts_of(m, k);
        let tables = &m.row_tables(k);
        // One profile serialisation per texture, not one per row.
        let views = job.map_or_else(Vec::new, |j| views_of(&fields, target.base, j));
        for (n, row) in rows.iter_mut().enumerate() {
            if row.formats_differ {
                continue;
            }
            // The Effort row over another field than its own reads that field's view (the BC3 row: `effort_view`).
            let other;
            let view = if row.field == fields[n].0 {
                views.get(n)
            } else {
                other = job.and_then(|j| field_view(target.base, j, row.field));
                other.as_ref()
            };
            let slot = locked.get(k).map(String::as_str);
            let off = table_off(m, type_wait, job, tables, row.field, false);
            let lock = slot.or(off.as_deref());
            for (_, v, reach) in &mut row.option_reach {
                let write = BulkOp::Set(v.clone());
                *reach += usize::from(
                    skip_of(job, view, row.field, Some(&write), lock, target, facts).is_none(),
                );
            }
            // Counted apart from `applies`: a shared table can refuse the pick and leave the reset.
            let own_tables = matches!(tables, RowTables::Own(_));
            if own_tables {
                // A locked row of a loose texture counts for nothing here, as `applies` has it.
                let op = resets_by_table(job, row.field).then_some(&BulkOp::Clear);
                let lock = slot.or(type_wait.filter(|_| waits_for_type(row.field)));
                let off = skip_of(job, view, row.field, op, lock, target, facts);
                let owns = || (m.project.as_ref()).is_some_and(|p| tables.owns(p, row.field));
                row.edited += usize::from(off.is_none() && owns());
            }
            match skip_of(job, view, row.field, None, lock, target, facts) {
                Some(r) => match row.skipped.iter_mut().find(|e| e.0 == r) {
                    Some(e) => e.1 += 1,
                    None => row.skipped.push((r, 1)),
                },
                None => {
                    row.applies += 1;
                    if row.field == "alpha.keep_hidden_color" {
                        let why = job.and_then(|j| no_effect_reason(&j.profile, row.field));
                        keep_hidden_idle =
                            Some(keep_hidden_idle.map_or(why, |same| same.filter(|_| same == why)));
                    }
                    if row.field == "resize" {
                        // The job of a pending edit is the one from before it: no answer yet.
                        let landed = job.filter(|_| !m.plan_behind(&dirty, k));
                        let stop = landed.and_then(|j| m.floor_stop(j));
                        unstopped |= stop.is_none();
                        let first = floor.get_or_insert((stop, false));
                        first.1 |= first.0 != stop;
                        let why = job.and_then(|j| no_effect_reason(&j.profile, "resize"));
                        idle = Some(idle.map_or(why, |same| same.filter(|_| same == why)));
                    }
                    if let Some(v) = view {
                        let own = live.and_then(|p| own_value(p, tables, row.field));
                        row.edited += usize::from(!own_tables && (v.edited || own.is_some()));
                        // Two values already make the row mixed.
                        if values[n].len() > 1 {
                            continue;
                        }
                        // Note NS11: the Format row reads the bare format; the DDS tag row beside it reads the tag.
                        let value = match (row.field, job) {
                            ("format", Some(j)) => live
                                .and_then(|p| tables.value(p, "format"))
                                .unwrap_or_else(|| serde_json::json!(requested_pair(&j.profile).0)),
                            // Note JI4: two different Custom pairs are mixed, so the BC3 row compares the pair.
                            (BC3_SEARCH, Some(j)) if v.value == BC3_CUSTOM => {
                                let (bc1, radius) = bc3_pair(&j.profile);
                                serde_json::json!([BC3_CUSTOM, bc1, radius])
                            }
                            _ => own.unwrap_or_else(|| v.value.clone()),
                        };
                        if !values[n].contains(&value) {
                            values[n].push(value);
                        }
                    }
                }
            }
        }
    }
    for (row, mut vals) in rows.iter_mut().zip(values) {
        row.value = if vals.len() == 1 { vals.pop() } else { None };
        // One shared Custom pair shows as the row's Custom entry.
        if row.field == BC3_SEARCH && row.value.as_ref().is_some_and(|v| v[0] == BC3_CUSTOM) {
            row.value = Some(Value::from(BC3_CUSTOM));
        }
        row.hover = row.note();
        if !row.skipped.is_empty() {
            row.hover.push('\n');
            row.hover.push_str(&row.skipped_text());
        }
        if row.field == "resize" {
            row.floor_stop = match floor {
                None => None,
                Some((stop, false)) => stop.map(floor_text),
                Some(_) if unstopped => None,
                Some(_) => {
                    Some("no effect: the size floor stops it on every applicable texture".into())
                }
            };
            if let Some(why) = &row.floor_stop {
                row.hover = format!("{why}\n{}", row.hover);
            }
        }
        // Note PU: first, since the column cuts the note short.
        let wait = [PLAN_WAIT, PLAN_AGAIN]
            .into_iter()
            .find(|w| row.applies == 0 && row.skipped.iter().any(|s| s.0 == *w));
        if let Some(why) = wait {
            row.hover = format!("{} · {}", why.trim_end_matches('.'), row.hover);
        } else if let Some(why) = keep_hidden_idle
            .flatten()
            .filter(|_| row.field == "alpha.keep_hidden_color")
        {
            row.hover = format!("{why} · {}", row.hover);
        } else if row.field == BAKE_LIMIT && receives_variance && all_off {
            row.hover = format!("{BAKE_OFF} · {}", row.hover);
        } else if let Some(why) = cube
            .filter(|_| all_cubes && row.applies > 0)
            .and_then(|p| cube_idle(p, row.field))
        {
            row.hover = format!("{why} · {}", row.hover);
        }
    }
    // Notes PS4, PU: no bake rows over textures no bake can write; a receiver in a locked slot keeps them.
    if !receives_variance {
        rows.retain(|r| ![VARIANCE_BAKE, BAKE_LIMIT].contains(&r.field));
    }
    if !show_keep_hidden {
        rows.retain(|r| r.field != "alpha.keep_hidden_color");
    }
    (rows, idle.flatten())
}

/// E14: whether the field's locks depend on the value picked (so its row lists each option's reach).
pub fn is_value_dependent(field: &str) -> bool {
    [
        FILTER_FIELD.0,
        WEIGHTING,
        BC1_WEIGHTING,
        "format",
        "color.tag",
        "header",
    ]
    .contains(&field)
}

/// E14: the options of a value-dependent row (label, exact write value), in the order the picker lists them. The
/// Format row's are `bulk_encodings`' bare formats; the tag row's, the tags the engine allows with each selected texture's
/// own format, in first-seen order (a stray current pair is not one a write can make).
fn option_candidates(m: &AppModel, keys: &[String], field: &str) -> Vec<(String, Value)> {
    match field {
        f if f == FILTER_FIELD.0 => FILTER_OPTIONS
            .iter()
            .map(|(f, l)| (l.to_string(), serde_json::json!(f)))
            .collect(),
        f if is_weighting(f) => weighting_options(f)
            .iter()
            .map(|o| (o.1.to_string(), Value::from(o.0)))
            .collect(),
        "format" => bulk_encodings(m, keys)
            .into_iter()
            .map(|(f, l)| (l, serde_json::json!(f)))
            .collect(),
        "header" => HEADER_OPTIONS
            .iter()
            .filter(|(v, _)| *v != "dx10" || !m.type_mode().legacy_only())
            .map(|(v, l)| (l.to_string(), Value::from(*v)))
            .collect(),
        "color.tag" => {
            let target = m.type_mode();
            let mut tags: Vec<ColorTag> = vec![];
            for j in keys
                .iter()
                .filter_map(|k| m.item(k).and_then(|i| i.job.as_ref()))
            {
                let (requested, _) = requested_pair(&j.profile);
                for ((f, t), label) in encoding_options(target.base, &j.profile) {
                    if !target.allows(f) {
                        continue;
                    }
                    let own = f == requested && !label.ends_with(NOT_VALID);
                    if own && t != ColorTag::NotApplicable && !tags.contains(&t) {
                        tags.push(t);
                    }
                }
            }
            tags.into_iter()
                .map(|t| {
                    let label = if t == ColorTag::Srgb {
                        "_SRGB"
                    } else {
                        UNORM_LABEL
                    };
                    (label.to_string(), serde_json::json!(t))
                })
                .collect()
        }
        _ => vec![],
    }
}

/// What the Re-encode row says of the files another one writes (`blocked`) and of those that take no edit (`refused`,
/// each with its reason).
fn left_out_words(blocked: &[String], refused: &[String]) -> (String, String) {
    let n = blocked.len() + refused.len();
    if n == 0 {
        return Default::default();
    }
    #[cfg(feature = "test-hooks")]
    WORDINGS.set(WORDINGS.get() + 1);
    if refused.is_empty() {
        let line = format!("{n} left out: another file already writes them");
        return (line, blocked.join("\n"));
    }
    let twins = blocked
        .iter()
        .map(|b| format!("{b}: another file already writes it"));
    let lines: Vec<_> = twins.chain(refused.iter().cloned()).collect();
    (format!("{n} left out"), lines.join("\n"))
}

/// Backlog L48: how many of `keys` a pick of each of `types` writes, as `plan_bulk_edit` decides it. Two things in a
/// type pick turn on the type: the target's lock on it, and whether a packed recipe follows onto skin albedo or off it.
/// So each texture is asked once for both, however many types there are.
pub fn type_reach(m: &AppModel, keys: &[String], types: &[Subtype]) -> Vec<usize> {
    #[cfg(feature = "test-hooks")]
    TYPE_REACHES.set(TYPE_REACHES.get() + 1);
    let locked = locked_items(m);
    let target = m.type_mode();
    let index = std::cell::OnceCell::new();
    let index = || index.get_or_init(|| m.view_index()).clone();
    // [any other type, skin albedo]
    let mut takes = [0; 2];
    for k in keys {
        let job = m.item(k).and_then(|i| i.job.as_ref());
        let view = job.and_then(|j| field_view(target.base, j, "subtype"));
        let lock = locked.get(k).map(String::as_str);
        if skip_of(job, view.as_ref(), "subtype", None, lock, target, None).is_some() {
            continue;
        }
        for (n, st) in [Subtype::Diffuse, Subtype::SkinAlbedo]
            .into_iter()
            .enumerate()
        {
            takes[n] += usize::from(m.type_change_off(k, Some(st), &index).is_none());
        }
    }
    (types.iter())
        .map(|&st| match target.lock(st) {
            Some(_) => 0,
            None => takes[usize::from(st == Subtype::SkinAlbedo)],
        })
        .collect()
}

/// The members of sets `set_keys` (in that order, then member order) whose slot is `kind`; `None` is every member.
pub fn members_of(m: &AppModel, set_keys: &[String], kind: Option<SlotKind>) -> Vec<String> {
    let views = super::sets::views(m);
    members_in(m, &views_by_key(&views), set_keys, kind)
}

/// The set views by key.
type ByKey<'a> = std::collections::HashMap<&'a str, &'a super::sets::SetView>;

/// `members_of` over `views_by_key` built once by the caller.
fn members_in(
    m: &AppModel,
    by_key: &ByKey<'_>,
    set_keys: &[String],
    kind: Option<SlotKind>,
) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<String> = vec![];
    for s in set_keys {
        let Some(v) = by_key.get(s.as_str()) else {
            continue;
        };
        for k in &v.members {
            let fits = match kind {
                None => true,
                Some(slot) if v.is_group() => {
                    v.slots.get(&slot).and_then(|f| f.item()) == Some(k.as_str())
                }
                Some(_) => m.item(k).and_then(super::sets::slot_of) == kind,
            };
            if fits && seen.insert(k.as_str()) {
                out.push(k.clone());
            }
        }
    }
    out
}

/// The views by key, the first of a key winning as a linear `find` would; callers walk their own key list, so the
/// map's iteration order never reaches an output.
fn views_by_key(views: &[super::sets::SetView]) -> ByKey<'_> {
    #[cfg(feature = "test-hooks")]
    VIEW_LOOKUPS.set(VIEW_LOOKUPS.get() + 1);
    let mut map = std::collections::HashMap::with_capacity(views.len());
    for v in views {
        map.entry(v.key.as_str()).or_insert(v);
    }
    map
}

/// "1 texture", "3 textures".
pub(super) fn textures(n: usize) -> String {
    format!("{n} texture{}", if n == 1 { "" } else { "s" })
}

/// One ticked field of a copy: its id, the value, and the plan over the targets.
type CopyWrite = (String, Value, Vec<(String, Change)>);

/// Why `writes[i]` is skipped on destination `n` (whose job is `job` and facts `facts`) as every other write the copy
/// makes there leaves the job (`projected`), or `None` when it is written.
fn verdict_beside(
    target: super::Mode<'_>,
    writes: &[CopyWrite],
    i: usize,
    n: usize,
    job: &ResolvedJob,
    facts: Option<Facts<'_>>,
) -> Option<String> {
    let (f, v, _) = &writes[i];
    let landed: Vec<(&str, &Value)> = writes
        .iter()
        .enumerate()
        .filter(|(j, w)| *j != i && w.2[n].1 == Change::Write)
        .map(|(_, w)| (w.0.as_str(), &w.1))
        .collect();
    let pj = projected(job, target, &landed, f);
    let view = field_view(target.base, &pj, f);
    let op = BulkOp::Set(v.clone());
    skip_of(Some(&pj), view.as_ref(), f, Some(&op), None, target, facts)
}

/// Note HS8: `job` as the copy's `landed` writes leave it, for judging the field `judged`. Each value is set at its
/// field's path in the serialised profile (a format pair sets `format` and `color.tag`); one the profile cannot hold is
/// left out.
// shortcut: rules are not matched again. A copied sub-type projects only `subtype`, not the preset values it brings, so
// Copy defers BC1/BC3 weighting and 1-bit alpha (`TYPE_COPIED`, Notes NF4, NH7). For the Channel verdict only, a rule's
// 1-bit alpha is taken as off when the copied alpha policy crosses `remove` (Note NP5), so a Channel pick lands inert
// with ENC-BC1-WEIGHTS-IGNORED (Note NF4) where the rule still matches (one not keyed on alpha, or a `remove` the
// rules never saw).
// Upgrade if another lock needs the new type's values, or if inert Channel picks are reported.
fn projected(
    job: &ResolvedJob,
    target: super::Mode<'_>,
    landed: &[(&str, &Value)],
    judged: &str,
) -> ResolvedJob {
    let mut pj = job.clone();
    // Note NH6: project the authored values so an explicit 1-bit-alpha write can replace the layered value.
    pj.profile.format = requested_pair(&job.profile).0;
    pj.profile.format_requested = None;
    // A rule sees alpha through HR1, where only `remove` changes its match. Fields other than Channel keep the rule's
    // value, so the clear never skips a cutout field the settled plan allows (Note NP5).
    let removed = |p: AlphaPolicy| p == AlphaPolicy::Remove;
    let rule_may_drop = judged == BC1_WEIGHTING
        && matches!(
            job.provenance.get("encoder.bc1_alpha"),
            Some(Provenance::Rule(_))
        )
        && landed.iter().any(|&(f, v)| {
            f == "alpha.policy"
                && AlphaPolicy::deserialize(v)
                    .is_ok_and(|a| removed(a) != removed(job.profile.alpha.policy))
        });
    if rule_may_drop {
        pj.profile.encoder.bc1_alpha = false;
    } else if let Some(alpha) = job.bc1_alpha_before_storage {
        pj.profile.encoder.bc1_alpha = alpha;
    }
    for &(field, v) in landed {
        let sets = match pair_written(&pj, target, field, v) {
            Some((f, t)) => vec![
                ("format", serde_json::json!(f)),
                ("color.tag", serde_json::json!(t)),
            ],
            None => vec![(field, v.clone())],
        };
        let Ok(mut doc) = serde_json::to_value(&pj.profile) else {
            continue;
        };
        for (f, v) in sets {
            // A leaf the profile skips while default (`unset_default`) is inserted; `resize*` sit in the root.
            let (parent, leaf) = f.rsplit_once('.').unwrap_or(("", f));
            let ptr = if parent.is_empty() {
                String::new()
            } else {
                format!("/{}", parent.replace('.', "/"))
            };
            if let Some(o) = doc.pointer_mut(&ptr).and_then(Value::as_object_mut) {
                o.insert(leaf.to_string(), v);
            }
        }
        if let Ok(p) = serde_json::from_value(doc) {
            pj.profile = p;
        }
    }
    pj.bc1_alpha_before_storage = engine::policy::resolve_bc3_storage(&mut pj.profile);
    pj
}

/// "Format: written to 9 of 12; locked on 3 of 12: BC1 only".
fn report(label: &str, plan: &[(String, Change)]) -> String {
    report_with(label, plan, "locked on")
}

/// `report` with `skipped` as the word before a reason's count: Copy settings says "skipped on".
pub(super) fn report_with(label: &str, plan: &[(String, Change)], skip_word: &str) -> String {
    let n = plan.len();
    let written = plan.iter().filter(|(_, c)| *c == Change::Write).count();
    let mut skipped: Vec<(&str, usize)> = vec![];
    for (_, c) in plan {
        if let Change::Skip(r) = c {
            match skipped.iter_mut().find(|e| e.0 == r.as_str()) {
                Some(e) => e.1 += 1,
                None => skipped.push((r.as_str(), 1)),
            }
        }
    }
    let mut s = format!("{label}: written to {written} of {n}");
    for (r, k) in skipped {
        let _ = write!(s, "; {skip_word} {k} of {n}: {r}");
    }
    s
}

/// What a report says of the textures `gone` that an open dialog named and the plan no longer has, by up to three names.
fn gone_note(gone: &[&str]) -> Option<String> {
    let names: Vec<&str> = (gone.iter().take(3))
        .map(|k| super::items::key_file_name(k))
        .collect();
    let more = match gone.len().saturating_sub(3) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    let names = names.join(", ");
    (!gone.is_empty()).then(|| format!("{} {GONE}: {names}{more}", gone.len()))
}

/// The keys of `keys` that `keep` accepts and that `current` holds, each once, in the order of `keys`.
fn in_order_once(keys: &[String], current: &[String], keep: impl Fn(&str) -> bool) -> Vec<String> {
    let mut left = Remaining(current.iter().map(String::as_str).collect());
    keys.iter()
        .filter(|k| keep(k) && left.take(k))
        .cloned()
        .collect()
}

/// The keys not yet taken: a key is in the answer once, and only if the selection holds it.
struct Remaining<'a>(std::collections::HashSet<&'a str>);

impl Remaining<'_> {
    /// Takes `key` if it is left. Each call counts as one membership probe for the tests.
    fn take(&mut self, key: &str) -> bool {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::KeyTests);
        self.0.remove(key)
    }
}
impl AppModel {
    pub(super) fn toml_writable(&self) -> bool {
        self.project.as_ref().is_some_and(|p| !p.read_only())
    }

    /// `keys` as the textures the landed plan has and those it does not, whose keys are never looked up (Note PU).
    fn split_gone<'a>(&self, keys: &'a [String]) -> (Vec<String>, Vec<&'a str>) {
        let (here, gone): (Vec<_>, Vec<_>) = keys.iter().partition(|k| self.item(k).is_some());
        (
            here.into_iter().cloned().collect(),
            gone.into_iter().map(String::as_str).collect(),
        )
    }

    /// The selected textures that wait for a type (`subtype_question`: not an alpha or green question, and not the
    /// blocked-type picker), minus those filling a locked slot, in selection order; and how many other selected
    /// textures already have a type (a job and no type question, a locked one too). Read from the selection, not from
    /// Review's run.
    pub fn type_card_split(&self) -> (Vec<String>, usize) {
        let locked = locked_items(self);
        let mut undecided = vec![];
        let mut typed = 0;
        for k in self.selected_items() {
            if self.subtype_question(&k).is_some() {
                // A waiting texture in a locked slot takes no write, and is no typed peer either.
                if !locked.contains_key(&k) {
                    undecided.push(k);
                }
            } else if self.item(&k).is_some_and(|i| i.job.is_some()) {
                typed += 1;
            }
        }
        (undecided, typed)
    }

    /// Whether the picker offers `st` for texture `key` under the target (`complex_grass` only in a grass context).
    pub fn type_offered_to(&self, key: &str, st: Subtype) -> bool {
        self.type_offer()(key, st)
    }

    pub(super) fn type_offer(&self) -> impl Fn(&str, Subtype) -> bool + '_ {
        let target = self.type_mode();
        move |key, st| {
            self.grass_of(key)
                .is_some_and(|grass| target.offered(st, grass))
        }
    }

    /// Whether texture `key` is in a grass context; `None` without a job, which is offered no type.
    fn grass_of(&self, key: &str) -> Option<bool> {
        #[cfg(feature = "test-hooks")]
        TYPE_ASKS.set(TYPE_ASKS.get() + 1);
        let job = self.item(key)?.job.as_ref()?;
        Some(engine::policy::grass_context(job))
    }

    /// The selected textures the bulk type card asks about (Task 10, 3d-R3).
    pub fn selected_undecided(&self) -> Vec<String> {
        self.type_card_split().0
    }

    /// The bulk type card's Apply: write `st` to the textures of `keys` that are still selected, still ask for
    /// a type, are not locked, and are offered `st` under the target, as one step through `apply_bulk_edit`. Everything
    /// is read again here, at click time: nothing is written while the plan is out or `sdc.toml` is read-only.
    pub fn decide_many(&mut self, keys: &[String], st: Subtype) {
        if self.fix_off().is_some() {
            return;
        }
        let eligible = {
            let offered = self.type_offer();
            in_order_once(keys, &self.selected_undecided(), |k| offered(k, st))
        };
        if eligible.is_empty() {
            return;
        }
        self.apply_bulk_edit(&eligible, "subtype", BulkOp::Set(serde_json::json!(st)));
    }

    /// A3-1, A3-2, TPC-R2: write `channels.green_convention = g` (`decide`, so DirectX is written, not cleared) on
    /// every key of `keys` that is still selected and that `green_reach` takes, as one step. Refuses with
    /// `Err(fix_off())` while a plan is pending or `sdc.toml` is read-only; with no key still selected it writes
    /// nothing and reports nothing. The report is "Green: {OpenGL|DirectX} written to {k} of {n}" (n = the keys still
    /// selected), set only when something changed or was skipped; with no texture that takes green it is `GREEN_NONE`.
    pub fn decide_many_green(
        &mut self,
        keys: &[String],
        g: engine::config::GreenConvention,
    ) -> Result<usize, String> {
        if let Some(why) = self.fix_off() {
            return Err(why);
        }
        let kept = in_order_once(keys, &self.bulk_targets(), |_| true);
        if kept.is_empty() {
            return Ok(0);
        }
        let r = green_reach(self, &kept);
        if r.takes.is_empty() {
            self.bulk.report = Some(GREEN_NONE.into());
            return Ok(0);
        }
        let changed = self.batch_edit(&format!("Green for {}", textures(r.takes.len())), |m| {
            for k in &r.takes {
                m.decide(k, super::Answer::Green(g));
            }
        });
        if changed || !r.skipped.is_empty() {
            self.bulk.report = Some(format!(
                "Green: {} written to {} of {}",
                green_name(g),
                r.takes.len(),
                kept.len()
            ));
        }
        Ok(r.takes.len())
    }

    fn note_type_picks(&mut self, plan: &[(String, Change)]) {
        if plan.len() < 2 || self.active_entries().iter().all(|e| e.borrow.is_empty()) {
            return;
        }
        if let Some(batch) = &mut self.batch_once {
            batch.type_picks.extend(
                plan.iter()
                    .filter(|(_, c)| *c == Change::Write)
                    .map(|(k, _)| k.clone()),
            );
        }
    }

    /// F3a D2/D5: write (or clear) `field` on every texture of `keys` it applies to, through the single-texture
    /// path (a Sub-type runs `edit_subtype`), as one step and one plan. The selection is kept.
    pub fn apply_bulk_edit(&mut self, keys: &[String], field: &str, op: BulkOp) {
        if !self.toml_writable() {
            return;
        }
        let plan = plan_bulk_edit(self, keys, field, &op);
        // Note JI4: the bulk panel's one Effort row writes any of these, so its step and report say "Effort" on every
        // format (`field_label` keeps the search fields' own names for Copy settings and the inspector).
        let label = if EFFORT_FIELDS.contains(&field) {
            "Effort"
        } else {
            field_label(field)
        };
        let verb = if op == BulkOp::Clear {
            "Reset"
        } else {
            "Change"
        };
        let mut plan = plan;
        let written = plan.iter().filter(|(_, c)| *c == Change::Write).count();
        let changed = self.batch_edit(&format!("{verb} {label} on {}", textures(written)), |m| {
            if field == "subtype" && matches!(op, BulkOp::Set(_)) {
                m.note_type_picks(&plan);
            }
            for (k, c) in &plan {
                if *c != Change::Write {
                    continue;
                }
                match &op {
                    BulkOp::Set(v) => {
                        // A pick that changes the texture's pair goes through `set_format`, as a single pick does (the
                        // pair and the weighting cleanup); a bare pick of the format it already has stays a plain
                        // write, which an equal value turns into no edit.
                        let write = m.item(k).and_then(|i| i.job.as_ref()).and_then(|j| {
                            let e = pair_written(j, m.type_mode(), field, v)?;
                            (encoding_of(field, v).is_some() || e != requested_pair(&j.profile))
                                .then_some(e)
                        });
                        match write {
                            Some((f, t)) => m.set_format(k, f, t),
                            None => m.set_field(k, field, v.clone()),
                        }
                    }
                    BulkOp::Clear => m.clear_field(k, field),
                }
            }
        });
        refuse_refused(&mut plan, &std::mem::take(&mut self.batch_refused), field);
        // Writes that changed nothing (same values) report nothing; all-skipped plans still say why.
        if changed || written == 0 || plan.iter().any(|(_, c)| matches!(c, Change::Skip(_))) {
            self.bulk.report = Some(report(label, &plan));
        }
    }

    /// Note NS9: write the Effort rung `rung` on every texture of `keys` whose format has it, each in its own field,
    /// as one step "Change Effort on {n} textures".
    pub fn apply_bulk_effort(&mut self, keys: &[String], rung: &str) {
        if !self.toml_writable() {
            return;
        }
        let plan = plan_bulk_effort(self, keys, rung);
        let written = plan.iter().filter(|(_, c)| *c == Change::Write).count();
        let changed = self.batch_edit(&format!("Change Effort on {}", textures(written)), |m| {
            for (k, _) in plan.iter().filter(|(_, c)| *c == Change::Write) {
                let w = m
                    .item(k)
                    .and_then(|i| i.job.as_ref())
                    .and_then(|j| effort_write(&j.profile, rung).ok());
                if let Some((field, v)) = w {
                    m.set_field(k, field, v);
                }
            }
        });
        if changed || written == 0 || plan.iter().any(|(_, c)| matches!(c, Change::Skip(_))) {
            self.bulk.report = Some(effort_report(self, &plan));
        }
    }

    /// F3a D4: the copy checklist for the active texture: every field of `copy_rows` its `[files]` entry sets,
    /// ticked. Nothing opens without another selected texture or a field to copy.
    pub fn open_copy_settings(&mut self) {
        let Selection::Item(from) = self.selection.clone() else {
            return;
        };
        let to: Vec<String> = self
            .selected_items()
            .into_iter()
            .filter(|k| *k != from)
            .collect();
        let Some(p) = self.project.as_ref() else {
            return;
        };
        let source = self.item(&from).and_then(|i| i.job.as_ref());
        let fields: Vec<(String, bool)> = copy_rows()
            .into_iter()
            .filter(|(f, _)| copy_value(p, source, &from, f).is_some())
            .map(|(f, _)| (f.to_string(), true))
            .collect();
        if to.is_empty() || fields.is_empty() {
            return;
        }
        self.dialog = Some(Dialog::CopySettings { from, to, fields });
    }

    /// Turns each Write cell of a field `is_field` accepts into the Skip `verdict_beside` names, judging it beside the
    /// copy's other writes on that texture.
    ///
    /// A texture in a locked slot has no Write cell to judge: `plan_bulk_edit` skips all its cells, and the retry loop
    /// in `apply_copy_settings` keeps its locked filter so it never turns one back into Write. Do not remove that
    /// filter.
    fn rejudge(&self, writes: &mut [CopyWrite], to: &[String], is_field: impl Fn(&str) -> bool) {
        let target = self.type_mode();
        for (n, k) in to.iter().enumerate() {
            let Some(job) = self.item(k).and_then(|i| i.job.as_ref()) else {
                continue;
            };
            for i in 0..writes.len() {
                if !is_field(&writes[i].0) || writes[i].2[n].1 != Change::Write {
                    continue;
                }
                if let Some(why) = verdict_beside(target, writes, i, n, job, facts_of(self, k)) {
                    writes[i].2[n].1 = Change::Skip(why);
                }
            }
        }
    }

    /// The Texture type `[files]` gives texture `k` in the document; never a packed output's (`own_subtype`).
    pub(crate) fn own_type(&self, k: &str) -> Option<Subtype> {
        let job = self.item(k).and_then(|i| i.job.as_ref());
        if job.is_some_and(|j| j.pack.is_some()) {
            return None;
        }
        let st: Subtype =
            serde_json::from_value(table_value(self.project.as_ref()?, job, k, "subtype")?).ok()?;
        Some(if st.is_custom() {
            self.type_mode().bind(st)
        } else {
            st
        })
    }

    /// Why texture `k`'s landed type is not to be used: the document gives it another type of its own, or none any more,
    /// and the plan that shows it is still out, or failed. Never on a packed output, whose recipe decides its type, nor
    /// on a normal with a packed flow, whose file decides it (Note PP).
    /// `dirty` is `dirty_folded()`.
    // shortcut: a type inherited from `[defaults]` or a rule is not compared; upgrade if the GUI ever edits one.
    pub(crate) fn type_wait(&self, dirty: &HashSet<String>, k: &str) -> Option<&'static str> {
        let job = (self.item(k)?.job.as_ref())
            .filter(|j| j.pack.is_none() && super::helpers::packed_flow(j).is_none())?;
        let changed = match self.own_type(k) {
            Some(t) => t != job.profile.subtype,
            None => job.provenance.get("subtype") == Some(&Provenance::ProjectFile),
        };
        if !changed {
            None
        } else if self.plan_failed {
            Some(PLAN_AGAIN)
        } else {
            self.plan_behind(dirty, k).then_some(PLAN_WAIT)
        }
    }

    /// F3a D4: write each of `fields`, valued as in `from`'s `[files]` entry, to every texture of `to` it applies
    /// to, as one step (Note Z5).
    pub fn apply_copy_settings(&mut self, from: &str, to: &[String], fields: &[String]) {
        self.dialog = None;
        if !self.toml_writable() {
            return;
        }
        // Note PU: a plan can land while the dialog is open, and the key of a texture that is gone can read as another's.
        let Some(source) = self.item(from) else {
            self.bulk.report = gone_note(&[from]).map(|n| format!("Copy settings: {n}"));
            return;
        };
        let (kept, gone) = self.split_gone(to);
        let to: &[String] = &kept;
        if let (true, Some(n)) = (to.is_empty(), gone_note(&gone)) {
            self.bulk.report = Some(format!("Copy settings: {n}"));
            return;
        }
        let Some(p) = self.project.as_ref() else {
            return;
        };
        // R13: the format goes with its tag, as a pair (the Format row's value), so `skip_of` checks it against
        // each target's sub-type and the write is `set_format`; the tag is then not copied on its own.
        // A source with a tag but no format of its own copies the tag alone (F3a ledger R15, DECISIONS AF5).
        let from_job = source.job.as_ref();
        let of_source = |f: &str| row_value(p, from_job, from, f);
        let pair = fields.iter().any(|f| f == "format") && of_source("format").is_some();
        let green = fields.iter().any(|f| f == GREEN_FIELD).then(|| {
            let v = copy_value(p, from_job, from, GREEN_FIELD)?;
            serde_json::from_value::<engine::config::GreenConvention>(v).ok()
        });
        let green = green.flatten();
        let mut writes: Vec<CopyWrite> = fields
            .iter()
            .filter(|f| !(pair && *f == "color.tag") && *f != GREEN_FIELD)
            .filter_map(|f| {
                let mut v = copy_value(p, from_job, from, f)?;
                if f == "format" {
                    let tag = of_source("color.tag")
                        .or_else(|| from_job.map(|j| serde_json::json!(j.profile.color.tag)))?;
                    v = serde_json::json!([v, tag]);
                }
                let plan = plan_edit(self, to, f, &BulkOp::Set(v.clone()), false);
                Some((f.clone(), v, plan))
            })
            .collect();
        let locked = locked_items(self);
        // Note NC5: a format the destination's own type allows is judged once more as the copy's other writes leave it
        // (the copied Texture type above all), before the retries below read it as written: one the copied type
        // refuses (BC6H onto an 8-bit sky made a diffuse) is skipped with that reason, not reported as written and then
        // refused by `set_format`.
        self.rejudge(&mut writes, to, |f| f == "format");
        // Note HS8: a skipped field is planned again against the target as the copy's written fields leave it.
        // A pass only flips Skip to Write, never back, so the loop ends. Note NC5: a field still skipped takes the
        // reason of that projection, so a format the copied type would take but the source cannot names the source.
        // A row with no table of its own to write stays skipped (Note PU11), and so does a type whose recipe cannot
        // follow; the bake rows are asked after the loop.
        let type_off: HashSet<&String> = (writes.iter().filter(|w| w.0 == "subtype"))
            .flat_map(|(f, v, _)| {
                let off = type_change_offs(self, f, &BulkOp::Set(v.clone()));
                to.iter().filter(move |k| off(k).is_some())
            })
            .collect();
        let no_table = |k: &String, f: &str| {
            (!is_bake(f) && self.row_off(k, f).is_some())
                || (f == "subtype" && type_off.contains(k))
        };
        let target = self.type_mode();
        loop {
            let mut flipped = false;
            for (n, k) in to.iter().enumerate() {
                let Some(job) = self
                    .item(k)
                    .and_then(|i| i.job.as_ref())
                    .filter(|_| !locked.contains_key(k))
                else {
                    continue;
                };
                let facts = facts_of(self, k);
                for i in 0..writes.len() {
                    // shortcut: BC7 weighting is not planned again (its row value is not a profile value); upgrade
                    // if a copy that changes the format to BC7 should carry it. Note NF4: the BC1/BC3 row is, so a
                    // copied BC1 or BC3 format carries its weighting. `projected` leaves a landed Perceptual pick out
                    // (it lives in `encoder.perceptual`); no field's lock reads that value.
                    let (f, v, plan) = &writes[i];
                    let retry =
                        f != WEIGHTING && matches!(&plan[n].1, Change::Skip(r) if r != INVALID);
                    if !retry || no_table(k, f) {
                        continue;
                    }
                    let landed: Vec<(&str, &Value)> = writes
                        .iter()
                        .filter(|w| w.2[n].1 == Change::Write)
                        .map(|w| (w.0.as_str(), &w.1))
                        .collect();
                    let pj = projected(job, target, &landed, f);
                    let view = field_view(target.base, &pj, f);
                    let op = BulkOp::Set(v.clone());
                    match skip_of(Some(&pj), view.as_ref(), f, Some(&op), None, target, facts) {
                        None => {
                            writes[i].2[n].1 = Change::Write;
                            flipped = true;
                        }
                        Some(why) => writes[i].2[n].1 = Change::Skip(why),
                    }
                }
            }
            if !flipped {
                break;
            }
        }
        // The copied format or policy can hide a setting even when the first plan let it through (NF4, NH6, XB2).
        self.rejudge(&mut writes, to, |f| {
            matches!(
                f,
                BC1_WEIGHTING | "encoder.bc1_alpha" | "alpha.keep_hidden_color"
            )
        });
        // Notes PS4, PU: a copied Texture type can leave a destination that no bake writes, so its own limit and switch
        // stay.
        self.rejudge(&mut writes, to, is_bake);
        // Note PU: a destination whose own type change is still planned takes nothing its type judges, unless this copy
        // decides that type. One with no table of its own to write takes no bake row at all.
        let dirty = self.dirty_folded();
        for (n, k) in to.iter().enumerate() {
            let retyped = (writes.iter()).any(|w| w.0 == "subtype" && w.2[n].1 == Change::Write);
            if locked.contains_key(k) {
                continue;
            }
            for (f, _, plan) in writes.iter_mut().filter(|w| waits_for_type(&w.0)) {
                let wait = (!retyped).then(|| self.type_wait(&dirty, k)).flatten();
                let table = || is_bake(f).then(|| self.row_off(k, f)).flatten();
                let wait = wait.map(String::from);
                let off = wait.or_else(|| (plan[n].1 == Change::Write).then(table).flatten());
                if let Some(why) = off {
                    plan[n].1 = Change::Skip(why);
                }
            }
        }
        // Note PP: so can a copied format take a packed normal's legacy header away.
        self.rejudge(&mut writes, to, |f| f == "header");
        // Both weighting rows read the source's landed profile. BC1 and BC3 also need the destination's landed format;
        // for BC7 the loop above has asked for a type that waits (Notes NF4, TS5).
        let source_behind = self.plan_behind(&dirty, from);
        for (f, _, plan) in writes.iter_mut().filter(|w| is_weighting(&w.0)) {
            for (k, change) in plan {
                if self.plan_failed {
                    *change = Change::Skip(PLAN_AGAIN.into());
                } else if source_behind || (f == BC1_WEIGHTING && self.plan_behind(&dirty, k)) {
                    *change = Change::Skip(PLAN_RUNNING.into());
                }
            }
        }
        // Notes NF4, NH7: a new Texture type brings preset and rule values that make the old format and alpha
        // unreliable for deciding these writes. An inherited `subtype` can have rule values an own pin changes.
        let typed: Vec<_> = to
            .iter()
            .enumerate()
            .map(|(n, k)| {
                let retyped = writes.iter().any(|(f, v, plan)| {
                    f == "subtype"
                        && plan[n].1 == Change::Write
                        && self
                            .own_type(k)
                            .is_none_or(|own| v.as_str() != Some(own.id()))
                });
                let policy = writes
                    .iter()
                    .any(|(f, _, plan)| f == "alpha.policy" && plan[n].1 == Change::Write);
                (retyped, policy)
            })
            .collect();
        for (field, _, plan) in &mut writes {
            let setting = match field.as_str() {
                BC1_WEIGHTING => "weighting",
                "encoder.bc1_alpha" => "1-bit alpha setting",
                "alpha.keep_hidden_color" => "Keep hidden colour setting",
                _ => continue,
            };
            for ((_, c), &(retyped, policy)) in plan.iter_mut().zip(&typed) {
                if !retyped || (field == "alpha.keep_hidden_color" && policy) {
                    continue;
                }
                *c = Change::Skip(format!(
                    "{TYPE_COPIED}; copy the {setting} again once the new type is applied"
                ));
            }
        }
        // Note NS8: green is no field, so TPC-R2's rule holds: it is written by `decide` inside the copy's one step,
        // and refused while a plan runs. A destination is judged on the type the copy writes, else its current one.
        let green_plan: Option<(engine::config::GreenConvention, Vec<(String, Change)>)> = green
            .map(|g| {
                let off = self.fix_off();
                let locked = locked_items(self);
                let plan = to
                    .iter()
                    .enumerate()
                    .map(|(n, k)| {
                        let will_be = writes.iter().find_map(|(f, v, plan)| {
                            (f == "subtype" && plan[n].1 == Change::Write)
                                .then(|| serde_json::from_value::<Subtype>(v.clone()).ok())
                                .flatten()
                        });
                        let c = match (
                            &off,
                            green_verdict(
                                self,
                                &locked,
                                &dirty,
                                k,
                                will_be.map(|st| self.type_mode().bind(st)),
                            ),
                        ) {
                            (Some(why), _) => Change::Skip(why.clone()),
                            (_, Err(why)) => Change::Skip(why),
                            (_, Ok(_)) => Change::Write,
                        };
                        (k.clone(), c)
                    })
                    .collect();
                (g, plan)
            });
        let name = self.item(from).map_or(from.to_string(), |i| i.name.clone());
        self.batch_edit(&format!("Copy settings from {name}"), |m| {
            let entries = |m: &AppModel| -> Vec<_> {
                let p = m.project.as_ref();
                (to.iter().map(|k| p.map(|p| m.row_tables(k).fields(p)))).collect()
            };
            let before = entries(m);
            for (f, v, plan) in writes.iter().filter(|w| !is_weighting(&w.0)) {
                if f == "subtype" {
                    m.note_type_picks(plan);
                }
                for (k, c) in plan {
                    if *c == Change::Write {
                        match encoding_of(f, v) {
                            Some((fmt, t)) => m.set_format(k, fmt, t),
                            None => m.set_field(k, f, v.clone()),
                        }
                    }
                }
            }
            // Note PB6: last, so a weighting knows whether the copy changed what its texture inherits.
            let after = entries(m);
            for (f, v, plan) in writes.iter().filter(|w| is_weighting(&w.0)) {
                for (n, (k, c)) in plan.iter().enumerate() {
                    if *c == Change::Write {
                        m.pick_weighting(k, f, v, before[n] != after[n]);
                    }
                }
            }
            if let Some((g, plan)) = &green_plan {
                for (k, _) in plan.iter().filter(|(_, c)| *c == Change::Write) {
                    m.decide(k, super::Answer::Green(*g));
                }
            }
        });
        let refused = std::mem::take(&mut self.batch_refused);
        for (f, _, plan) in &mut writes {
            refuse_refused(plan, &refused, f);
        }
        let mut lines: Vec<String> = writes
            .iter()
            .map(|(f, _, plan)| report(field_label(f), plan))
            .collect();
        lines.extend(green_plan.map(|(_, plan)| report("Green", &plan)));
        lines.extend(gone_note(&gone));
        self.bulk.report = Some(lines.join("\n"));
    }

    /// What Reset all clears: the selected textures, or every member of the selected sets.
    fn reset_targets(&self) -> Vec<String> {
        let sets = self.selected_sets();
        if sets.is_empty() {
            self.selected_items()
        } else {
            members_of(self, &sets, None)
        }
    }

    /// F3a D4: the confirm before Reset all.
    pub fn ask_reset_all(&mut self) {
        let keys = self.reset_targets();
        if !keys.is_empty() {
            self.dialog = Some(Dialog::ConfirmResetAll(keys));
        }
    }

    /// F3a D4 (Note Z6, R3): remove each texture's `[files]` settings as one step, keeping its `allow` (acknowledged
    /// warnings are decisions, not settings) and what a packed flow decides (Note PP). A `[files]` sub-type is cleared
    /// first through `clear_type_along`, so PBR follow-on members revert as for a single reset.
    pub fn reset_all_settings(&mut self, keys: &[String]) {
        self.dialog = None;
        if !self.toml_writable() {
            return;
        }
        // Note PU: a plan can land while the question is open, and the key of a texture that is gone can read as another's.
        let (present, gone) = self.split_gone(keys);
        let total = present.len();
        // Slot locks apply (field locks do not, R6): a texture filling a locked slot keeps its settings.
        let locked = locked_items(self);
        let mut why: Vec<(&str, usize)> = vec![];
        let mut keys: Vec<&String> = vec![];
        for k in &present {
            // A packed output's `subtype` is no setting: its recipe decides the type.
            let shared = || {
                let tables = self.row_tables(k);
                let keep: &[&str] = match self.packed_job(k) {
                    Some(_) => &["allow", "subtype"],
                    None => &["allow"],
                };
                tables.reset_off(self.project.as_ref()?, keep)
            };
            match locked.get(k).map(String::as_str).or_else(shared) {
                Some(r) => match why.iter_mut().find(|e| e.0 == r) {
                    Some(e) => e.1 += 1,
                    None => why.push((r, 1)),
                },
                None => keys.push(k),
            }
        }
        let label = format!("Reset all settings on {}", textures(keys.len()));
        let changed = self.batch_edit(&label, |m| {
            for k in keys {
                // Note PP: what a packed flow decides is off in the panel, so this reset does not take it unseen.
                let packed = (m.item(k).and_then(|i| i.job.as_ref()))
                    .is_some_and(|j| super::helpers::packed_flow(j).is_some());
                let tables = m.row_tables(k);
                // A type this reset can take away: not a shared table's.
                let typed = (m.project.as_ref())
                    .is_some_and(|p| tables.own_value(p, "subtype").is_some())
                    && m.packed_job(k).is_none();
                if !packed && typed {
                    m.clear_type_along("Reset all settings", k);
                }
                let mark = m.recipe_mark(k);
                m.edit_docs("Reset all settings", None, true, move |p, s| {
                    if let Some(mark) =
                        mark.filter(|_| tables.own_value(p, "packing.recipe").is_some())
                    {
                        s.set_auto_recipe(&mark, false);
                    }
                    let flow = FLOW_FIELDS.into_iter().chain([GUARD_A_ALIAS]);
                    let keep: Vec<&str> = flow.filter(|_| packed).chain(["allow"]).collect();
                    tables.reset_all(p, &keep);
                });
            }
        });
        if changed || !why.is_empty() || !gone.is_empty() {
            let mut s = label;
            for (r, n) in why {
                let _ = write!(s, "; locked on {n} of {total}: {r}");
            }
            if let Some(n) = gone_note(&gone) {
                let _ = write!(s, "; {n}");
            }
            self.bulk.report = Some(s);
        }
    }
}

/// F3a D3: one chip of the kind row over selected sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindChip {
    /// `None` is All.
    pub kind: Option<SlotKind>,
    pub label: String,
    pub members: Vec<String>,
    /// How many of the selected sets have a member of this kind ("applies to K of N sets").
    pub sets_with: usize,
}

/// F3a D3: All, then one chip per slot kind present among the members of `set_keys`, in `SlotKind::ALL` order.
/// Members without a slot (raw packing sources, sub-types without a card) are under All only.
pub fn kind_chips(m: &AppModel, set_keys: &[String]) -> Vec<KindChip> {
    let views = super::sets::views(m);
    chips_in(m, &views_by_key(&views), set_keys)
}

fn chips_in(m: &AppModel, by_key: &ByKey<'_>, set_keys: &[String]) -> Vec<KindChip> {
    let mut seen = std::collections::HashSet::new();
    let mut all: Vec<String> = vec![];
    let mut groups = std::collections::BTreeMap::new();
    let mut by_kind: Vec<(SlotKind, Vec<String>, usize)> =
        SlotKind::ALL.into_iter().map(|k| (k, vec![], 0)).collect();
    for s in set_keys {
        let Some(v) = by_key.get(s.as_str()) else {
            continue;
        };
        if v.is_group() || v.extras.is_some() {
            for (&kind, fill) in &v.slots {
                if !matches!(kind, SlotKind::Group(..) | SlotKind::Extra(_)) {
                    continue;
                }
                let Some(key) = fill.item() else { continue };
                let c = groups.entry(kind).or_insert_with(|| KindChip {
                    kind: Some(kind),
                    label: v.slot_label(kind).into(),
                    members: vec![],
                    sets_with: 0,
                });
                c.members.push(key.into());
                c.sets_with += 1;
            }
        }
        if v.is_group() {
            for key in &v.members {
                if seen.insert(key.as_str()) {
                    all.push(key.clone());
                }
            }
            continue;
        }
        let mut hit = vec![false; by_kind.len()];
        for k in &v.members {
            if !seen.insert(k.as_str()) {
                continue;
            }
            all.push(k.clone());
            if let Some(slot) = m.item(k).and_then(super::sets::slot_of) {
                if let Some(i) = by_kind.iter().position(|e| e.0 == slot) {
                    by_kind[i].1.push(k.clone());
                    hit[i] = true;
                }
            }
        }
        for (i, h) in hit.into_iter().enumerate() {
            by_kind[i].2 += usize::from(h);
        }
    }
    let mut chips = vec![KindChip {
        kind: None,
        label: "All".into(),
        members: all,
        sets_with: set_keys.len(),
    }];
    chips.extend(by_kind.into_iter().filter(|e| !e.1.is_empty()).map(
        |(kind, members, sets_with)| KindChip {
            kind: Some(kind),
            label: kind.label().into(),
            members,
            sets_with,
        },
    ));
    chips.extend(groups.into_values());
    chips
}

/// F3a D4: what a right-click menu entry does. F3b appends its own entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    EditSettings,
    CopyFromActive,
    /// The sets menus' Copy JSON settings from the active set to the other selected sets (the dialog opens).
    CopyJsonFromActive,
    /// The sets menus' Copy JSON settings: the active set's rows go on the session clipboard.
    CopyJsonToClip,
    /// The sets menus' Paste JSON settings: the clipboard's rows to the selected sets (the dialog opens).
    PasteJson,
    ResetAll,
    SelectMembersOfKind(Option<SlotKind>),
    /// F3a Task 8: a Slot commands window command on slot `n` of set `set` (an id), through the same model call.
    Slot {
        set: String,
        n: u8,
        cmd: SlotCommand,
    },
    /// "Path…": the UI opens the Slot commands window on that slot to type it; `run_menu` does nothing.
    SlotPath {
        set: String,
        n: u8,
    },
    /// The "From another set" submenu; its `SlotLink` (or, on slots 9 and 10, `SlotBorrow`) entries follow it in the
    /// list.
    FromAnotherSet,
    /// Note RG7: the "Link to a file in this set" submenu; its `OwnLink` entries follow it in the list.
    FromOwnFiles,
    /// `SlotLink` to a file `set` writes itself.
    OwnLink {
        set: String,
        n: u8,
        item: String,
    },
    /// Note RG6: **Use {path}**: slot `n` of `set` follows the file `offer` names, while the offer still holds.
    UsePath {
        set: String,
        n: u8,
        offer: super::slot_paths::PathHint,
    },
    /// Slot `n` of `set` follows `item` (`SlotCommand::Link`).
    SlotLink {
        set: String,
        n: u8,
        item: String,
    },
    ExtraLock {
        set: String,
        index: usize,
        on: bool,
    },
    SlotLock {
        set: String,
        n: u8,
        on: bool,
    },
    /// Note JD1: move `item` (a file from the set's folder) into the empty skin `_wet` or `_detail_n` slot `kind` of
    /// `set`, typing it for the slot when it is undecided.
    SlotMove {
        set: String,
        kind: SlotKind,
        item: String,
    },
    /// Note JD2: the empty skin `_wet` or `_detail_n` slot of `set` borrows `item` from its set (Share); listed in the
    /// "From another set" submenu, as `SlotLink` is on the game slots.
    SlotBorrow {
        set: String,
        kind: SlotKind,
        item: String,
    },
    /// Drop the `borrow.slot<n>` of a skin `_wet` or `_detail_n` slot (9, 10), which has no slot command to clear it.
    ClearBorrow {
        set: String,
        n: u8,
    },
    /// Note HG: turn the texture set record's fill of slot `n` back on (its `no_fill` key removed).
    RestoreFill {
        set: String,
        n: u8,
    },
    /// Note AN: turn slot `n`'s PGPatcher `lock_<slot>` key of `set` on or off (one undo step).
    PgpLock {
        set: String,
        n: u8,
        on: bool,
    },
    /// F3b D5: open the rename dialog on input aliases or on output names.
    RenameInputs,
    RenameOutputs,
    /// F3b D5: remove the `[inputs]` aliases of the selected textures.
    ClearInputAlias,
    /// Task 5: select the source file of texture `key` in Explorer.
    ShowInExplorer(String),
    /// Note HF1: the selected no-set textures go back to the sets their names make.
    BackToAutomaticSet,
    /// Note HF6: the "Move to group" submenu of the sets' menu; the `ToGroup`, `ToNewGroup` and `ToNoGroup` entries
    /// follow it and the menu draws them inside it.
    MoveToGroup,
    /// The selected sets join the group of this name.
    ToGroup(String),
    /// The UI opens the name dialog; `run_menu` does nothing.
    ToNewGroup,
    /// The selected sets leave their groups.
    ToNoGroup,
    /// Note HF9: export the selected sets only ("Export 3 sets").
    ExportSets,
}

/// The slot menu's PGPatcher lock entry, off and on (Note AN).
pub const PGP_LOCK: &str = "Keep the original texture (PGPatcher won't replace it)";
pub const PGP_UNLOCK: &str = "Let PGPatcher replace the texture";
const NO_PGP_ENTRY: &str =
    "this set writes no PGPatcher entry (a TruePBR set under Community Shaders does)";

/// One entry of a right-click menu; `disabled` is the hover reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    pub action: MenuAction,
    pub label: String,
    pub disabled: Option<String>,
}

impl AppModel {
    /// Why `sdc.toml` takes no edit, while it is read-only.
    pub fn toml_read_only_reason(&self) -> Option<String> {
        self.project
            .as_ref()
            .and_then(|p| p.error())
            .map(|e| format!("sdc.toml is read-only: {e}"))
    }

    /// The textures the bulk panel edits: the selected textures, or the picked chip's members of the selected
    /// sets. A picked kind that has left after a plan is reset to All first, so the chip row and the targets agree.
    /// Empty outside a multi-selection.
    pub fn bulk_targets(&mut self) -> Vec<String> {
        if !self.in_bulk() {
            return vec![];
        }
        let sets = self.selected_sets();
        if sets.len() < 2 {
            return self.selected_items();
        }
        let views = super::sets::views(self);
        self.targets_in(&views_by_key(&views), &sets)
    }

    /// `bulk_targets` of the selected `sets`, two or more.
    fn targets_in(&mut self, by_key: &ByKey<'_>, sets: &[String]) -> Vec<String> {
        let picked = members_in(self, by_key, sets, self.bulk.kind);
        if picked.is_empty() {
            self.bulk.kind = None;
            return members_in(self, by_key, sets, None);
        }
        picked
    }

    fn bulk_cache_inputs(&self) -> CacheInputs {
        (
            self.multi.clone(),
            self.selection.clone(),
            self.bulk.kind,
            self.items_rev,
            self.inputs_rev,
            self.sets_doc.as_ref().map_or(0, |d| d.rev()),
            self.mode_key(),
            // Note FB3: an edit changes the document before the plan lands, and the view reads the document then.
            self.project.as_ref().map_or(0, |p| p.rev()),
            self.planning.is_some(),
            self.sizes_rev(),
        )
    }

    /// `inputs == self.bulk_cache_inputs()`, compared in place: this runs each frame, and the selection can hold
    /// thousands of keys.
    fn bulk_cache_current(&self, inputs: &CacheInputs) -> bool {
        inputs.0 == self.multi
            && inputs.1 == self.selection
            && inputs.2 == self.bulk.kind
            && inputs.3 == self.items_rev
            && inputs.4 == self.inputs_rev
            && inputs.5 == self.sets_doc.as_ref().map_or(0, |d| d.rev())
            && inputs.6 == self.mode_key()
            && inputs.7 == self.project.as_ref().map_or(0, |p| p.rev())
            && inputs.8 == self.planning.is_some()
            && inputs.9 == self.sizes_rev()
    }

    /// The model-wide inputs the single panel's cache reads (`settings_panel::panel_cache`), beside the drawn key: the
    /// same as `bulk_cache_inputs` less the selection, with the target itself so the per-frame compare allocates
    /// nothing. An edit moves `project.rev()` before its plan lands; every job replacement bumps `items_rev`.
    pub(crate) fn panel_cache_inputs(&self) -> PanelInputs {
        (
            self.items_rev,
            self.inputs_rev,
            self.sets_doc.as_ref().map_or(0, |d| d.rev()),
            self.mode_key(),
            self.project.as_ref().map_or(0, |p| p.rev()),
            self.planning.is_some(),
            self.sizes_rev(),
        )
    }

    /// The panel's representative job, which its editors and its header summaries read option labels from: the active
    /// texture's, else the first selected one with a job (design §3.2). The one place both pick it.
    pub(crate) fn bulk_job(&self, keys: &[String]) -> Option<&ResolvedJob> {
        let active = match &self.selection {
            Selection::Item(k) => self.item(k).and_then(|i| i.job.as_ref()),
            _ => None,
        };
        active.or_else(|| {
            keys.iter()
                .find_map(|k| self.item(k).and_then(|i| i.job.as_ref()))
        })
    }

    /// `bulk_targets` and `bulk_fields`, recomputed only when the selection, the kind, the target or the item or
    /// input revisions change.
    pub fn bulk_view(&mut self) -> std::sync::Arc<BulkView> {
        if let Some(c) = &self.bulk.cache {
            if self.bulk_cache_current(&c.inputs) {
                return c.view.clone();
            }
        }
        let sets = self.selected_sets();
        // One lookup for the targets and the chips, and none for a texture selection.
        let views = (sets.len() >= 2).then(|| super::sets::views(self));
        let by_key = views.as_deref().map(|v| views_by_key(v));
        let keys = match &by_key {
            Some(by_key) if self.in_bulk() => self.targets_in(by_key, &sets),
            _ => self.bulk_targets(),
        };
        let (rows, size_no_effect) = rows_and_resize_note(self, &keys);
        let chips = by_key.map_or_else(Vec::new, |k| chips_in(self, &k, &sets));
        let reencode = self.reencode_split(&keys);
        let left_out = left_out_words(&reencode.1, &reencode.2);
        let undecided = self.type_card_split();
        let likely = super::likely::likely_types(self, &undecided.0);
        // A grass context only adds a type (`complex_grass`), so what all are offered is what the least of them is.
        let grass = (undecided.0.iter())
            .try_fold(true, |all, k| Some(self.grass_of(k)? && all))
            .filter(|_| !undecided.0.is_empty());
        let target = self.type_mode();
        let offered_to_all: Vec<Subtype> = grass.map_or_else(Vec::new, |grass| {
            Subtype::ALL
                .into_iter()
                .chain(target.installed.iter().copied())
                .filter(|&s| target.offered(s, grass))
                .collect()
        });
        let job = self.bulk_job(&keys);
        let floor_stop = rows.iter().find_map(|r| r.floor_stop.as_deref());
        let size_no_effect = floor_stop.or(size_no_effect);
        let groups = job.map_or_else(Vec::new, |j| {
            BULK_GROUPS
                .into_iter()
                .filter(|&g| rows.iter().any(|r| panel_group(r.field) == Some(g)))
                .map(|g| {
                    (
                        g,
                        bulk_summary(g, &rows, target.base, &j.profile, size_no_effect),
                    )
                })
                .collect()
        });
        let green = green_reach(self, &keys);
        let effort_hover = if rows.iter().any(|r| r.formats_differ) {
            EFFORT_RUNGS
                .iter()
                .map(|r| effort_rung_hover(self, &keys, r))
                .collect()
        } else {
            vec![]
        };
        let dirty = self.dirty_folded();
        let coats_only = keys
            .iter()
            .flat_map(|k| {
                let landed = self.item(k).and_then(|i| i.job.as_ref());
                let coming = self.type_wait(&dirty, k).and_then(|_| self.own_type(k));
                [landed.map(|j| j.profile.subtype), coming]
            })
            .flatten()
            .filter(|t| t.receives_variance())
            .all(|t| t.info().self_bakes());
        let view = std::sync::Arc::new(BulkView {
            coats_only,
            green,
            effort_hover,
            keys,
            rows,
            chips,
            reencode,
            left_out,
            undecided,
            offered_to_all,
            likely,
            groups,
        });
        // Taken after `bulk_targets`, which can reset a vanished kind.
        let computes = self.bulk.cache.as_ref().map_or(0, |c| c.computes) + 1;
        self.bulk.cache = Some(BulkCache {
            inputs: self.bulk_cache_inputs(),
            view: view.clone(),
            computes,
        });
        view
    }

    /// Set lookups built, textures asked for their offered types and left-out lines worded on this thread (tests).
    #[cfg(feature = "test-hooks")]
    pub fn bulk_counts(&self) -> (u32, u32, u32, u32) {
        (
            VIEW_LOOKUPS.get(),
            TYPE_ASKS.get(),
            WORDINGS.get(),
            TYPE_REACHES.get(),
        )
    }

    /// How many times `bulk_view` has recomputed since the selection last changed (tests).
    pub fn bulk_computes(&self) -> usize {
        self.bulk.cache.as_ref().map_or(0, |c| c.computes)
    }

    /// F3a D4 "Select members of kind": the selected sets' members of `kind` become a texture selection, the first
    /// one active.
    pub fn select_members_of_kind(&mut self, kind: Option<SlotKind>) {
        let keys = members_of(self, &self.selected_sets(), kind);
        let Some(first) = keys.first().cloned() else {
            return;
        };
        self.set_selection(keys, Some(first), false);
    }

    /// F3a D4: a right-click on an unselected texture selects it alone; on a selected one it keeps the selection.
    pub fn right_click_item(&mut self, key: &str) {
        // The key can be gone: a deferred click runs a frame later.
        if self.item(key).is_some() && !self.is_selected(key, false) {
            self.select_item(key);
        }
    }

    pub fn right_click_set(&mut self, target: impl Into<SetTarget>) {
        let target = target.into();
        let selected = match &target {
            SetTarget::Key(key) => self.is_selected(key, true),
            SetTarget::Id(id) => matches!(&self.selection, Selection::SetId(s) if same_id(s, id)),
        };
        if !selected || !self.in_bulk() {
            self.go_to_target(target, None);
        }
    }

    /// A menu's title: "2 textures selected", "3 sets selected".
    pub fn menu_title(&self, sets: bool) -> String {
        let n = self.selected(sets).len();
        let noun = match (sets, n) {
            (true, 1) => "set",
            (true, _) => "sets",
            (false, 1) => "texture",
            (false, _) => "textures",
        };
        format!("{n} {noun} selected")
    }

    /// F3a D4: a tile's menu.
    pub fn item_menu(&self) -> Vec<MenuEntry> {
        let n = self.selected_items().len();
        let locked = self.toml_read_only_reason();
        let active = match &self.selection {
            Selection::Item(k) => Some(k.as_str()),
            _ => None,
        };
        let name = active
            .and_then(|k| self.item(k))
            .map_or(String::new(), |i| i.name.clone());
        let has_fields = active.is_some_and(|k| {
            let job = self.item(k).and_then(|i| i.job.as_ref());
            self.project.as_ref().is_some_and(|p| {
                copy_rows()
                    .iter()
                    .any(|(f, _)| copy_value(p, job, k, f).is_some())
            })
        });
        let copy_off = locked
            .clone()
            .or_else(|| (!has_fields).then(|| format!("{name} has no settings of its own")));
        // Note RJ13: one texture has no other to copy to.
        let copy = (n >= 2).then(|| MenuEntry {
            action: MenuAction::CopyFromActive,
            label: format!("Copy settings from {name} to {} selected…", n - 1),
            disabled: copy_off,
        });
        [MenuEntry {
            action: MenuAction::EditSettings,
            label: format!("Edit settings for {n} selected"),
            disabled: None,
        }]
        .into_iter()
        .chain(copy)
        .chain([MenuEntry {
            action: MenuAction::ResetAll,
            label: format!("Reset all settings for {n} selected…"),
            disabled: locked,
        }])
        .chain(self.rename_entries(false))
        .chain(active.filter(|_| n == 1).map(|k| self.show_entry(k)))
        .chain(
            self.selected_items()
                .iter()
                .any(|k| self.is_no_set(k))
                .then(|| MenuEntry {
                    action: MenuAction::BackToAutomaticSet,
                    label: "Back to its automatic set".into(),
                    disabled: self.sets_read_only_reason(),
                }),
        )
        .collect()
    }

    /// "Show in Explorer" for the source of texture `key`; off, with the reason, when the file is gone.
    fn show_entry(&self, key: &str) -> MenuEntry {
        MenuEntry {
            action: MenuAction::ShowInExplorer(key.to_string()),
            label: "Show in Explorer".into(),
            disabled: self.reveal_problem(key),
        }
    }

    /// F3b D5: the rename entries both menus append. Inputs need `sdc.toml`, Outputs `sdc-project.toml`.
    fn rename_entries(&self, sets: bool) -> Vec<MenuEntry> {
        use super::rename::RenameMode;
        let toml = self.toml_read_only_reason();
        let project = self
            .sets_doc
            .as_ref()
            .and_then(|d| d.error())
            .map(|e| format!("sdc-project.toml is read-only: {e}"));
        let plural = |n: usize, one: &str, many: &str| if n == 1 { one } else { many }.to_string();
        // The key comes from the action list (item 5), which the shortcut sheet shows too.
        let f2 = format!("  {}", crate::ui::actions::keys_text("rename"));
        let inputs_keys = self.rename_keys(RenameMode::Inputs);
        let (ni, no) = (
            inputs_keys.len(),
            self.rename_keys(RenameMode::Outputs).len(),
        );
        let inputs = MenuEntry {
            action: MenuAction::RenameInputs,
            label: format!(
                "{}…{}",
                plural(ni, "Rename input", "Rename inputs"),
                if sets { "" } else { f2.as_str() }
            ),
            disabled: toml
                .clone()
                .or_else(|| self.renaming().map(String::from))
                .or_else(|| (ni == 0).then(|| "nothing to rename".into())),
        };
        // Note HJ1: absent, not greyed, when no selected set is a PGPatcher PBR set. A mixed selection counts only
        // the sets that qualify.
        let outputs = (no > 0).then(|| MenuEntry {
            action: MenuAction::RenameOutputs,
            label: format!(
                "{}{}…",
                plural(no, "Rename output", "Rename outputs"),
                if no < self.selected_set_total() {
                    format!(" ({no})")
                } else {
                    String::new()
                }
            ),
            disabled: project.or_else(|| self.renaming().map(String::from)),
        });
        // Note LJ3: the Sets view renames outputs only; Rename inputs is a Textures-view command.
        let mut v = if sets {
            outputs.into_iter().collect::<Vec<_>>()
        } else {
            [inputs].into_iter().chain(outputs).collect()
        };
        // As `aliased_selection`, over the Inputs keys already built.
        let aliased = self.project.as_ref().map_or(0, |p| {
            inputs_keys
                .iter()
                .filter(|k| p.read_as(k).is_some())
                .count()
        });
        if aliased > 0 {
            v.push(MenuEntry {
                action: MenuAction::ClearInputAlias,
                label: format!("Clear input alias ({aliased})"),
                disabled: toml.or_else(|| self.alias_write_blocked().map(String::from)),
            });
        }
        v
    }

    pub(crate) fn set_export_off(&self) -> Option<String> {
        self.export
            .running
            .is_some()
            .then_some(super::also::EXPORT_RUNNING)
            .or(self.renaming())
            .or_else(|| self.refused_plan())
            .map(String::from)
            .or_else(|| self.toml_read_only_reason())
    }

    /// F3a D4: a pill's menu while two or more sets are selected.
    pub fn set_menu(&self) -> Vec<MenuEntry> {
        let sets = self.selected_sets();
        let n = sets.len();
        let mut v = vec![
            MenuEntry {
                action: MenuAction::EditSettings,
                label: format!("Edit settings for {n} selected"),
                disabled: None,
            },
            self.copy_json_entry(),
            self.copy_clip_entry(),
            self.paste_clip_entry(),
            MenuEntry {
                action: MenuAction::ResetAll,
                label: format!("Reset all settings for {n} selected…"),
                disabled: self.toml_read_only_reason(),
            },
        ];
        v.extend(self.rename_entries(true));
        v.extend(self.group_entries(&self.selected_set_ids()));
        v.push(MenuEntry {
            action: MenuAction::ExportSets,
            label: format!("Export {n} sets"),
            // Note HF10: a scope set under a running export would change what its lists count.
            disabled: self.set_export_off(),
        });
        v.extend(kind_chips(self, &sets).into_iter().map(|c| MenuEntry {
            action: MenuAction::SelectMembersOfKind(c.kind),
            label: format!("{} ({})", c.label, c.members.len()),
            disabled: None,
        }));
        v
    }

    /// Note HF6: "Move to group" and its choices for the sets `ids`: each group (off when every set is in it), a
    /// new one, none. A read-only `sdc-project.toml` disables the lot with the reason.
    pub fn group_entries(&self, ids: &[String]) -> Vec<MenuEntry> {
        let off = self.sets_read_only_reason();
        let entry = |action, label: String, disabled| MenuEntry {
            action,
            label,
            disabled,
        };
        // Built once: the open menu asks every frame, over selections of thousands.
        let groups = self.groups();
        let of: std::collections::HashMap<String, usize> = (groups.iter().enumerate())
            .flat_map(|(i, g)| g.sets.iter().map(move |s| (fold_id(s), i)))
            .collect();
        let at: Vec<Option<usize>> = ids.iter().map(|i| of.get(&fold_id(i)).copied()).collect();
        let in_any = at.iter().any(Option::is_some);
        let mut v = vec![entry(
            MenuAction::MoveToGroup,
            "Move to group".into(),
            off.clone(),
        )];
        v.extend(groups.into_iter().enumerate().map(|(n, g)| {
            let all_in = !at.is_empty() && at.iter().all(|a| *a == Some(n));
            let why = off
                .clone()
                .or(all_in.then(|| "already in this group".to_string()));
            entry(MenuAction::ToGroup(g.name.clone()), g.name, why)
        }));
        v.push(entry(
            MenuAction::ToNewGroup,
            "New group…".into(),
            off.clone(),
        ));
        let none = (!in_any).then(|| "not in a group".to_string());
        v.push(entry(
            MenuAction::ToNoGroup,
            "No group".into(),
            off.or(none),
        ));
        v
    }

    /// Why a slot command on game slot `n` of `v` would be refused (a read-only project file, a pinned slot), or
    /// `None`. The slot menu disables its entries with it, and so do the row's **Unlink** and **Use this file**.
    pub fn slot_command_off(&self, v: &super::sets::SetView, n: u8) -> Option<String> {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::SlotOffAsks);
        self.sets_read_only_reason()
            .or_else(|| v.locks.contains(&n).then(|| SLOT_LOCKED.to_string()))
    }

    /// F3a Task 8: the menu of slot card `kind` of set `set` (an id): the Slot commands window's commands, From
    /// another set (each other set's member of that kind that writes an output), then Lock or Unlock. A locked slot
    /// offers only Unlock.
    pub fn slot_menu(&self, set: &str, kind: SlotKind) -> Vec<MenuEntry> {
        let views = super::sets::views(self);
        let Some(v) = views.iter().find(|v| same_id(&v.id, set)) else {
            return vec![];
        };
        let (mut menu, links) = self.slot_menu_of(v, kind);
        for (head, rows) in [
            (MenuAction::FromAnotherSet, &links.0),
            (MenuAction::FromOwnFiles, &links.1),
        ] {
            if let Some(at) = menu.iter().position(|e| e.action == head) {
                menu.splice(at + 1..at + 1, rows.iter().cloned());
            }
        }
        menu
    }

    /// `slot_menu` for a caller that has the set's view, with the rows that link to a file apart: there can be thousands,
    /// and an open menu asks every frame.
    pub fn slot_menu_of(
        &self,
        v: &super::sets::SetView,
        kind: SlotKind,
    ) -> (Vec<MenuEntry>, std::sync::Arc<LinkRows>) {
        let mut links = std::sync::Arc::default();
        if let SlotKind::Group(..) | SlotKind::Extra(_) = kind {
            if let SlotKind::Extra(index) = kind {
                let mut menu = vec![];
                if let Some(key) = v.slots.get(&kind).and_then(|f| f.item()) {
                    menu.push(self.show_entry(key));
                }
                let locked = v.locked(kind);
                menu.push(MenuEntry {
                    action: MenuAction::ExtraLock {
                        set: v.id.clone(),
                        index,
                        on: !locked,
                    },
                    label: if locked {
                        "Unpin this slot"
                    } else {
                        "Pin this slot (always use this file)"
                    }
                    .into(),
                    disabled: self.sets_read_only_reason(),
                });
                return (menu, links);
            }
            let mut menu = vec![];
            if let Some(key) = v.slots.get(&kind).and_then(|f| f.item()) {
                menu.push(self.show_entry(key));
            } else {
                links = self.slot_link_rows(v, kind);
                menu.push(MenuEntry {
                    action: MenuAction::FromOwnFiles,
                    label: "Move a matching file here".into(),
                    disabled: self.sets_read_only_reason().or_else(|| {
                        links
                            .1
                            .is_empty()
                            .then(|| "No other file has this ending.".into())
                    }),
                });
            }
            menu.push(MenuEntry {
                action: MenuAction::FromAnotherSet,
                label: "Borrow from another set".into(),
                disabled: Some(super::sets::GROUP_SLOTS.into()),
            });
            return (menu, links);
        }
        // The XPMF maps have no PGPatcher slot, so no slot command, borrow or lock.
        let Some(n) = kind.slot_number() else {
            return (vec![], links);
        };
        let views = super::sets::views(self);
        let id = v.id.clone();
        let locked = v.locks.contains(&n);
        let read_only = self.sets_read_only_reason();
        let off = self.slot_command_off(v, n);
        // The skin `_wet` and `_detail_n` (9, 10) are no PGPatcher slot: no slot command or PGPatcher lock. An empty
        // one takes a file from the set's folder or borrows another set's (Note JD), a borrowed one offers Clear (no
        // slot command clears it); then the source file and sdc's pin.
        let game = kind.game_slot().is_some();
        let empty = !v
            .slots
            .get(&kind)
            .is_some_and(super::sets::SlotFill::is_filled);
        let mut menu = if game {
            links = self.slot_link_rows(v, kind);
            self.slot_command_entries(v, &links, kind, n, &off)
        } else if empty && (v.skin || v.shared) {
            self.skin_slot_entries(v, &views, kind, &off)
        } else if matches!(
            v.slots.get(&kind),
            Some(super::sets::SlotFill::Borrowed { .. })
        ) {
            vec![MenuEntry {
                action: MenuAction::ClearBorrow { set: id.clone(), n },
                label: "Clear".into(),
                disabled: off.clone(),
            }]
        } else {
            vec![]
        };
        // Note HG: a record fill the user turned off comes back from here, after Clear (on 9 and 10, after the JD entries).
        if let Some(host) = v.fill_off.get(&n) {
            let at = menu
                .iter()
                .position(|e| {
                    matches!(
                        e.action,
                        MenuAction::Slot {
                            cmd: SlotCommand::Clear,
                            ..
                        }
                    )
                })
                .map_or(menu.len(), |i| i + 1);
            menu.insert(
                at,
                MenuEntry {
                    action: MenuAction::RestoreFill { set: id.clone(), n },
                    label: if host.is_empty() {
                        "Use the record's slot".into()
                    } else {
                        format!("From {host}")
                    },
                    disabled: off,
                },
            );
        }
        // The member that fills this slot has a source file to show.
        let own = v.slots.iter().find(|(k, _)| **k == kind);
        if let Some((_, super::sets::SlotFill::Own { item })) = own {
            menu.push(self.show_entry(item));
        }
        menu.push(MenuEntry {
            action: MenuAction::SlotLock {
                set: id.clone(),
                n,
                on: !locked,
            },
            label: if locked {
                "Unpin this slot"
            } else {
                "Pin this slot (always use this file)"
            }
            .into(),
            disabled: read_only.clone(),
        });
        if !game {
            return (menu, links);
        }
        // Note AN: PGPatcher's own lock keeps the mesh's texture in this slot (slot 5 has none: AN5).
        if let Some(on) =
            crate::pgp::prefix::lock_key(n).map(|_| crate::pgp::prefix::pgp_locked(&v.settings, n))
        {
            menu.push(MenuEntry {
                action: MenuAction::PgpLock {
                    set: id,
                    n,
                    on: !on,
                },
                label: if on { PGP_UNLOCK } else { PGP_LOCK }.into(),
                disabled: read_only.or_else(|| {
                    (!super::sets::is_json_set(v, self.target)).then(|| NO_PGP_ENTRY.into())
                }),
            });
        }
        (menu, links)
    }

    /// Note JD: an empty skin `_wet` or `_detail_n` slot's entries. First each file of the set's folder of that slot's
    /// type, or undecided and named for it (`*_wet`, `*_detail_n`), that is in no set or in a set of its own the user
    /// has not touched: picking it moves it in (`SlotMove`). Then "From another set" and every other set's file of
    /// that type, which the slot borrows (`SlotBorrow`). `off` is why they are off (read-only or pinned).
    fn skin_slot_entries(
        &self,
        v: &super::sets::SetView,
        views: &[super::sets::SetView],
        kind: SlotKind,
        off: &Option<String>,
    ) -> Vec<MenuEntry> {
        let id = v.id.clone();
        fn folder(k: &str) -> &str {
            k.rsplit_once('/').map_or("", |(d, _)| d)
        }
        // A renamed set's id may name another folder, so both it and the files' folders count.
        let here = v.members.iter().map(|k| folder(k)).chain([folder(&id)]);
        let tail = format!("_{}", kind.suffix());
        let toml_off = self.toml_read_only_reason();
        let mut moves = vec![];
        for i in &self.items {
            let typed = slot_of(i) == Some(kind);
            let named = || {
                i.waiting
                    && i.input.file_stem().is_some_and(|s| {
                        let stem = s.to_string_lossy();
                        stem.get(stem.len().saturating_sub(tail.len())..)
                            .is_some_and(|end| end.eq_ignore_ascii_case(&tail))
                    })
            };
            if !(typed || named()) || !here.clone().any(|h| same_id(h, folder(&i.key))) {
                continue;
            }
            let owner = views.iter().find(|o| o.members.iter().any(|k| k == &i.key));
            if owner.is_some_and(|o| same_id(&o.id, &id) || self.is_real_set(o)) {
                continue;
            }
            moves.push(MenuEntry {
                action: MenuAction::SlotMove {
                    set: id.clone(),
                    kind,
                    item: i.key.clone(),
                },
                label: if typed {
                    i.name.clone()
                } else {
                    format!("{} (undecided: make it {})", i.name, kind.label())
                },
                disabled: off
                    .clone()
                    .or_else(|| if typed { None } else { toml_off.clone() }),
            });
        }
        let links: Vec<MenuEntry> = views
            .iter()
            .filter(|o| !o.is_group())
            .flat_map(|o| o.members.iter().map(move |k| (o, k)))
            .filter_map(|(o, k)| {
                let it = self.item(k).filter(|i| slot_of(i) == Some(kind))?;
                if same_id(&o.id, &id) {
                    return None;
                }
                Some(MenuEntry {
                    action: MenuAction::SlotBorrow {
                        set: id.clone(),
                        kind,
                        item: k.clone(),
                    },
                    label: format!("{} — {}", o.id, it.name),
                    disabled: off.clone(),
                })
            })
            .collect();
        moves.push(MenuEntry {
            action: MenuAction::FromAnotherSet,
            label: "From another set".into(),
            disabled: off.clone().or_else(|| {
                links.is_empty().then(|| {
                    format!(
                        "no other set has a map for {}",
                        super::sets::slot_kinds_label(kind, v.slot_names())
                    )
                })
            }),
        });
        moves.extend(links);
        moves
    }

    /// The rows of the menu's two link lists, which link game slot `n` of `v` to a file: other sets', then this set's own.
    /// Kept until something they read changes: an open menu asks each frame, and the rows take a walk over every set's
    /// members and a path for each one listed. The click checks again (`set_slot_command`).
    fn slot_link_rows(&self, v: &super::sets::SetView, kind: SlotKind) -> std::sync::Arc<LinkRows> {
        let key = (
            self.full_plan_pending(),
            self.generation,
            self.project.as_ref().map(crate::project::ProjectDoc::rev),
            self.evidence_rev,
            self.mesh_rev,
            self.plan_failed,
        );
        super::cached(
            self,
            |c| {
                let (id, at, k, rows) = c.slot_link_rows.as_ref()?;
                (*id == v.id && *at == kind && *k == key).then(|| rows.clone())
            },
            |c, rows| c.slot_link_rows = Some((v.id.clone(), kind, key, rows)),
            || {
                if let Some(n) = kind.game_slot() {
                    return std::sync::Arc::new(self.build_slot_link_rows(
                        v,
                        &super::sets::views(self),
                        n,
                    ));
                }
                let mut moves = vec![];
                let owners = self.view_index();
                for i in &self.items {
                    if !matches!(
                        i.kind,
                        super::items::ItemKind::Packed | super::items::ItemKind::Helper
                    ) && v.incoming(self, i) == Some(kind)
                        && !v.members.contains(&i.key)
                        && !owners
                            .of_member(&i.key)
                            .is_some_and(|o| self.is_real_set(o))
                    {
                        moves.push(MenuEntry {
                            label: i.key.clone(),
                            disabled: None,
                            action: MenuAction::SlotMove {
                                set: v.id.clone(),
                                kind,
                                item: i.key.clone(),
                            },
                        });
                    }
                }
                std::sync::Arc::new((vec![], moves))
            },
        )
    }

    fn build_slot_link_rows(
        &self,
        v: &super::sets::SetView,
        views: &[super::sets::SetView],
        n: u8,
    ) -> LinkRows {
        let id = &v.id;
        let members: Vec<(&super::sets::SetView, &String, &TextureItem)> = views
            .iter()
            .filter(|o| !same_id(&o.id, id))
            .filter(|o| !o.is_group())
            .flat_map(|o| o.members.iter().map(move |k| (o, k)))
            .filter_map(|(o, k)| {
                let it = self
                    .item(k)
                    .filter(|i| slot_of(i).and_then(SlotKind::slot_number) == Some(n))?;
                Some((o, k, it))
            })
            .collect();
        // Ruling 3b-F21: a pick stores the path the settled plan writes. While the plan is not settled
        // (`pick_waits`) every row is off with one reason and no member's path is read; else the folders are read once
        // per build (`output_roots`), never once per listed member.
        let own: Vec<&TextureItem> = (v.members.iter())
            .filter_map(|k| self.item(k).filter(|i| writes_own_output(i)))
            .collect();
        let any = !members.is_empty() || !own.is_empty();
        let wait = any.then(|| self.pick_waits_cached()).flatten();
        let roots = (any && wait.is_none()).then(|| output_roots(self));
        // Listed but off when the game would find no file there (no game location, ruling 3b-F6).
        let refused = |o: &super::sets::SetView, it: &TextureItem| match &roots {
            Some(roots) => {
                let key = super::sets::member_output_key(o, it);
                member_game_path_in(self, roots, it, key.as_ref()).err()
            }
            None => wait.map(String::from),
        };
        let links: Vec<MenuEntry> = members
            .into_iter()
            .map(|(o, k, it)| MenuEntry {
                action: MenuAction::SlotLink {
                    set: id.clone(),
                    n,
                    item: k.clone(),
                },
                label: format!("{} — {}", o.id, it.name),
                disabled: refused(o, it),
            })
            .collect();
        let own_links: Vec<MenuEntry> = own
            .into_iter()
            .filter_map(|it| {
                let file = it.job.as_ref()?.output.file_name()?;
                Some(MenuEntry {
                    action: MenuAction::OwnLink {
                        set: id.clone(),
                        n,
                        item: it.key.clone(),
                    },
                    label: file.to_string_lossy().into_owned(),
                    disabled: refused(v, it),
                })
            })
            .collect();
        (links, own_links)
    }

    /// The slot commands of a game slot's menu: From this set, Path…, Clear, and the heads of the two lists in `links`,
    /// From another set and Link to a file in this set (the files this set writes: any kind, in a slot or not, Note RG7).
    /// `off` is why they are off (read-only or pinned).
    fn slot_command_entries(
        &self,
        v: &super::sets::SetView,
        (links, own_links): &LinkRows,
        kind: SlotKind,
        n: u8,
        off: &Option<String>,
    ) -> Vec<MenuEntry> {
        let id = v.id.clone();
        let current = v.settings.get(&format!("slot{n}"));
        let cmd = |cmd| MenuAction::Slot {
            set: id.clone(),
            n,
            cmd,
        };
        let gives = slot_gives_of(self, v, n);
        // Note HC7: on a borrowed slot From this set and Clear both drop the borrow, so both are on.
        let borrowed = v.borrows_slot(n);
        vec![
            MenuEntry {
                action: cmd(SlotCommand::FromSet),
                label: format!("From this set ({gives})"),
                // Note FI11 (D13): a slot the set has no file for says so, not "already".
                disabled: off.clone().or_else(|| {
                    (current.is_none() && !borrowed).then(|| {
                        if gives == NOTHING {
                            "This set has no file for this slot".into()
                        } else {
                            "already from this set".into()
                        }
                    })
                }),
            },
            MenuEntry {
                action: MenuAction::SlotPath { set: id.clone(), n },
                label: "Path…".into(),
                disabled: off.clone(),
            },
            MenuEntry {
                action: cmd(SlotCommand::Clear),
                label: "Clear".into(),
                disabled: off.clone().or_else(|| {
                    (!borrowed && current == Some(&Value::from("")))
                        .then(|| "already cleared".into())
                }),
            },
            MenuEntry {
                action: MenuAction::FromAnotherSet,
                label: "From another set".into(),
                disabled: off.clone().or_else(|| {
                    links.is_empty().then(|| {
                        format!(
                            "no other set has a map for {}",
                            super::sets::slot_kinds_label(kind, v.slot_names())
                        )
                    })
                }),
            },
            MenuEntry {
                action: MenuAction::FromOwnFiles,
                label: "Link to a file in this set".into(),
                disabled: off.clone().or_else(|| {
                    own_links
                        .is_empty()
                        .then(|| "this set writes no file".into())
                }),
            },
        ]
    }

    /// Review E1: the Messages line of a slot picked from another set, written for the menu and the Slot commands
    /// dialog alike. Nothing is logged when `link_slots` did not resolve the new link to a set (no source, or no
    /// view): the line names the set the file comes from.
    fn log_slot_link(&mut self, set: &str, n: u8) {
        let text = super::sets::views(self)
            .iter()
            .find(|v| v.id == set)
            .and_then(|v| {
                let l = v.linked.get(&n)?;
                let from = l.from_short.as_deref()?;
                let file = l.path.rsplit('\\').next().unwrap_or(&l.path);
                let label = v.slot_label(l.row?);
                Some(format!("{label} of {}: {file} (from set {from})", v.short))
            });
        if let Some(t) = text {
            self.messages.log(super::messages::Severity::Info, t);
        }
    }

    /// Run a menu entry; a refused slot command comes back as its reason.
    pub fn run_menu(&mut self, a: MenuAction) -> Option<String> {
        match a {
            MenuAction::EditSettings => {
                self.centre_tab = super::CentreTab::Selection;
                self.collapse();
                self.bulk.kind = None;
            }
            MenuAction::CopyFromActive => self.open_copy_settings(),
            MenuAction::CopyJsonFromActive => self.open_copy_set_json(),
            MenuAction::CopyJsonToClip => self.copy_json_to_clip(),
            MenuAction::PasteJson => self.open_paste_json(),
            MenuAction::ResetAll => self.ask_reset_all(),
            MenuAction::SelectMembersOfKind(k) => self.select_members_of_kind(k),
            MenuAction::Slot { set, n, cmd } => return self.set_slot_command(&set, n, cmd).err(),
            MenuAction::SlotPath { .. } | MenuAction::FromAnotherSet | MenuAction::FromOwnFiles => {
            }
            MenuAction::UsePath { set, n, offer } => {
                if !super::slot_paths::still_offered(self, &set, n, &offer) {
                    return None;
                }
                let item = offer.item;
                return self.run_menu(MenuAction::SlotLink { set, n, item });
            }
            MenuAction::SlotLink { set, n, item } | MenuAction::OwnLink { set, n, item } => {
                // Ruling 3b-F21: the click checks again that the plan is settled and reads the settled path, so a row
                // drawn before an edit stores nothing while that edit plans. Final wave Group 4: re-picking the file
                // the slot already names writes nothing, so it logs nothing either.
                let pushes = self.history.pushes;
                let err = self
                    .set_slot_command(&set, n, SlotCommand::Link(item))
                    .err();
                if err.is_none() && self.history.pushes != pushes {
                    self.log_slot_link(&set, n);
                }
                return err;
            }
            MenuAction::ExtraLock { set, index, on } => {
                return self.set_extra_lock(&set, index, on).err()
            }
            MenuAction::SlotLock { set, n, on } => return self.set_slot_lock(&set, n, on).err(),
            MenuAction::SlotMove { set, kind, item } => {
                return self.move_into_slot(&item, &set, kind).err();
            }
            MenuAction::SlotBorrow { set, kind, item } => {
                return self.borrow_into_slot(&item, &set, kind).err();
            }
            MenuAction::ClearBorrow { set, n } => return self.clear_slot_borrow(&set, n).err(),
            MenuAction::RestoreFill { set, n } => return self.restore_fill(&set, n).err(),
            MenuAction::PgpLock { set, n, on } => return self.set_pgp_lock(&set, n, on).err(),
            MenuAction::RenameInputs => self.open_rename(super::rename::RenameMode::Inputs),
            MenuAction::RenameOutputs => self.open_rename(super::rename::RenameMode::Outputs),
            MenuAction::ClearInputAlias => {
                let keys = self.aliased_selection();
                if !self.clear_input_alias(&keys) {
                    return self.alias_write_blocked().map(String::from);
                }
            }
            MenuAction::ShowInExplorer(key) => return self.reveal_item(&key).err(),
            MenuAction::BackToAutomaticSet => {
                let keys = self.selected_items();
                return self.back_to_automatic_set(&keys).err();
            }
            MenuAction::MoveToGroup | MenuAction::ToNewGroup => {}
            MenuAction::ToGroup(name) => {
                return self
                    .move_to_group(&self.selected_set_ids(), GroupTarget::Existing(name))
                    .err();
            }
            MenuAction::ToNoGroup => {
                return self
                    .move_to_group(&self.selected_set_ids(), GroupTarget::None)
                    .err();
            }
            MenuAction::ExportSets => {
                let keys: std::collections::BTreeSet<String> =
                    self.selected_sets().into_iter().collect();
                let label = format!("Export {} sets", keys.len());
                self.export_sets(keys, label);
            }
        }
        None
    }

    /// A menu pick from a context menu: `run_menu`, with a refusal shown in the status line and Messages (audit
    /// 08f-8: it was dropped).
    pub fn menu_picked(&mut self, a: MenuAction) {
        if let Some(e) = self.run_menu(a) {
            self.status_line.clone_from(&e);
            self.messages.notify(super::messages::Severity::Warning, e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Vec<(String, Change)> {
        let skip = |k: &str, why: &str| (k.to_string(), Change::Skip(why.to_string()));
        vec![
            ("a".to_string(), Change::Write),
            skip("b", "y"),
            skip("c", "x"),
            ("d".to_string(), Change::Write),
            skip("e", "y"),
        ]
    }

    /// Note FB3 (G-C01): the reasons come first-seen first ("y" before "x", not alphabetical), and the word before the counts is the report's own.
    #[test]
    fn the_report_counts_each_reason_once_in_first_seen_order() {
        assert_eq!(
            report("Row", &plan()),
            "Row: written to 2 of 5; locked on 2 of 5: y; locked on 1 of 5: x"
        );
        assert_eq!(report("Row", &[]), "Row: written to 0 of 0");
    }
}
