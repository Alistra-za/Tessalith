//! The Textures column's filters, sort order and tile size (item 8, DECISIONS AG4 and AG46-AG55), and the cached list
//! of what it shows.
use super::bottom::item_warned;
use super::items::{ItemKind, ItemStatus, TextureItem};
use super::AppModel;
use std::collections::HashSet;
use std::sync::Arc;

/// Set membership filter: the combo that offers the "On its own" pill's filter too (Note RH7).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SetFilter {
    #[default]
    Any,
    In,
    NotIn,
}

impl SetFilter {
    pub const ALL: [SetFilter; 3] = [SetFilter::Any, SetFilter::In, SetFilter::NotIn];
    /// The `gui.toml` name.
    pub fn name(self) -> &'static str {
        match self {
            SetFilter::Any => "any",
            SetFilter::In => "in",
            SetFilter::NotIn => "not-in",
        }
    }
    pub fn from_name(n: &str) -> Option<SetFilter> {
        Self::ALL.into_iter().find(|s| s.name() == n)
    }
    pub fn label(self) -> &'static str {
        match self {
            SetFilter::Any => "Any",
            SetFilter::In => "In a set",
            SetFilter::NotIn => "On its own",
        }
    }
}

/// Every filter of the column; they combine with AND, and with the search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub needs_decision: bool,
    pub warnings: bool,
    pub failed: bool,
    pub not_in_set: bool,
    /// A sub-type id (`Subtype::id`) or a format id (`Format::id`); `None` is Any.
    pub subtype: Option<String>,
    pub format: Option<String>,
    pub set: SetFilter,
    /// Note FB12: the Helpers group is collapsed (default false: open). Not a filter: it hides no count and
    /// `filters_active` / `clear_filters` ignore it. It lives here because layout persistence already saves it.
    pub hide_helpers: bool,
}

/// The sort order (AG4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Status,
}

impl SortKey {
    pub const ALL: [SortKey; 3] = [SortKey::Name, SortKey::Size, SortKey::Status];
    pub fn name(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Size => "size",
            SortKey::Status => "status",
        }
    }
    pub fn from_name(n: &str) -> Option<SortKey> {
        Self::ALL.into_iter().find(|s| s.name() == n)
    }
    pub fn label(self) -> &'static str {
        match self {
            SortKey::Name => "Name",
            SortKey::Size => "Source size",
            SortKey::Status => "Status",
        }
    }
}

/// What the column remembers besides its filters: the sort and the tile size (points).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColumnPrefs {
    pub sort: SortKey,
    pub tile: f32,
}

impl ColumnPrefs {
    pub const TILE_RANGE: (f32, f32) = (64.0, 192.0);
    pub const TILE_DEFAULT: f32 = 96.0;
    /// The thumbnail's long side in pixels (`session::THUMB_MAX`, AV2).
    pub const THUMB_PX: f32 = engine::session::THUMB_MAX as f32;

    /// Note FC13 (AV2): the largest tile the buttons step to. Past it the thumbnail is drawn bigger than its pixels,
    /// so it is 128 points at 100 % and `128 / pixels_per_point` on a scaled screen, never below the default tile.
    /// A saved size above it loads as it is (`TILE_RANGE`) and the Larger button is off.
    pub fn tile_cap(pixels_per_point: f32) -> f32 {
        (Self::THUMB_PX / pixels_per_point.max(0.1))
            .floor()
            .clamp(Self::TILE_DEFAULT, Self::TILE_RANGE.1)
    }
}

impl Default for ColumnPrefs {
    fn default() -> Self {
        ColumnPrefs {
            sort: SortKey::Name,
            tile: Self::TILE_DEFAULT,
        }
    }
}

/// The values the combos list: only those in the folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilterOptions {
    pub subtypes: Vec<String>,
    pub formats: Vec<String>,
}

/// What each filter pill would show, over all items (A6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FilterCounts {
    pub needs_decision: usize,
    pub warnings: usize,
    pub failed: usize,
    pub not_in_set: usize,
}

/// The cached option lists and index list, by what they were built from.
#[derive(Default)]
pub(crate) struct TextureViewCache {
    options: Option<(u64, Arc<FilterOptions>)>,
    /// The tiles and the helper rows, built together in one pass (one build per change).
    list: Option<(ListKey, Lists)>,
    counts: Option<((u64, u64, u64), FilterCounts)>,
    /// `AppModel::packed_into_index`, by the items revision and the project root.
    packed_into: Option<((u64, std::path::PathBuf), Arc<PackedInto>)>,
    #[cfg(feature = "test-hooks")]
    builds: u64,
}

/// A source's item key to the keys of the packed outputs whose sources hold it (sorted, once each).
pub(crate) type PackedInto = std::collections::HashMap<String, Vec<String>>;

/// The tile indices and the helper-row indices.
type Lists = (Arc<Vec<usize>>, Arc<Vec<usize>>);

#[derive(PartialEq)]
struct ListKey {
    items: u64,
    /// Note HF1: the sets document, which says what is in no set.
    doc: u64,
    /// Note HF10: the export scope, which `item_in_run` reads.
    scope: u64,
    filter: Filter,
    search: String,
    sort: SortKey,
}

/// Note HF1: a packed output of a set whose files are all in no set is listed by no filter and counted by no pill (an
/// excluded or out-of-scope set's packed outputs are, as its raw maps are).
fn listable(i: &TextureItem, no_set_sets: &HashSet<String>) -> bool {
    !(i.kind == ItemKind::Packed
        && i.set_key
            .as_deref()
            .is_some_and(|k| no_set_sets.contains(k)))
}

// The pills' counts and lists share these; `run` is `item_in_run`, which allocates, so the cheap check goes first.
fn undecided(i: &TextureItem, run: impl FnOnce() -> bool) -> bool {
    i.status == ItemStatus::NeedsDecision && run()
}

fn warned(m: &AppModel, i: &TextureItem, run: impl FnOnce() -> bool) -> bool {
    item_warned(m, i) && run()
}

fn failed(i: &TextureItem) -> bool {
    matches!(i.status, ItemStatus::Failed(_) | ItemStatus::Error(_))
}

/// "On its own": alone in a one-file set, or in no set, whatever its own set holds (Note HF1).
fn on_its_own(m: &AppModel, multi: &HashSet<&str>, i: &TextureItem) -> bool {
    !i.set_key.as_deref().is_some_and(|k| multi.contains(k)) || m.is_no_set(&i.key)
}

/// Lower is shown first: errors, warnings, undecided, ok (AG4). Warnings and questions count where the pills count them
/// (Note HF3).
fn status_rank(m: &AppModel, i: &TextureItem) -> u8 {
    if matches!(i.status, ItemStatus::Failed(_) | ItemStatus::Error(_)) {
        0
    } else if !m.item_in_run(i) {
        3
    } else if item_warned(m, i) {
        1
    } else if i.status == ItemStatus::NeedsDecision {
        2
    } else {
        3
    }
}

/// The source's size in bytes: the job's stamp, or a skipped DDS's own; 0 when neither was taken.
fn source_size(i: &TextureItem) -> u64 {
    i.job
        .as_ref()
        .and_then(|j| j.source)
        .or(i.stamp)
        .map_or(0, |s| s.size)
}

impl AppModel {
    /// Which packed outputs each source feeds, built once per items revision (a helper row asks for it on every frame
    /// a screen reader reads, a tile on every hover) instead of a scan of every output per ask.
    pub(crate) fn packed_into_index(&self) -> Arc<PackedInto> {
        let Some(root) = self.root.as_deref() else {
            return Arc::default();
        };
        let rev = self.items_rev();
        if let Some(((r, p), index)) = &self.texture_cache.borrow().packed_into {
            if *r == rev && p == root {
                return index.clone();
            }
        }
        let mut index = PackedInto::new();
        for out in self.items.iter().filter(|o| o.kind == ItemKind::Packed) {
            let Some(pack) = out.job.as_ref().and_then(|j| j.pack.as_ref()) else {
                continue;
            };
            for s in &pack.sources {
                index
                    .entry(super::items::key_of(root, &s.path))
                    .or_default()
                    .push(out.job_key.clone());
            }
        }
        for outs in index.values_mut() {
            outs.sort();
            outs.dedup();
        }
        let index = Arc::new(index);
        self.texture_cache.borrow_mut().packed_into =
            Some(((rev, root.to_path_buf()), index.clone()));
        index
    }

    /// The sets document's revision (0 without one): what is in no set changes with it.
    pub(super) fn doc_rev(&self) -> u64 {
        self.sets_doc
            .as_ref()
            .map_or(0, crate::sets_doc::SetsDoc::rev)
    }

    /// The sets of more than one member, by key (the rule of "in a set").
    fn multi_sets(&self) -> HashSet<&str> {
        self.sets
            .iter()
            .filter(|s| s.members.len() > 1)
            .map(|s| s.key.as_str())
            .collect()
    }

    /// The sub-types and formats of the folder's textures, for the combos. Cached by the items revision.
    pub fn filter_options(&self) -> Arc<FilterOptions> {
        let mut c = self.texture_cache.borrow_mut();
        if let Some((rev, o)) = &c.options {
            if *rev == self.items_rev() {
                return o.clone();
            }
        }
        let mut subtypes = std::collections::BTreeSet::new();
        let mut formats = std::collections::BTreeSet::new();
        for p in self
            .items
            .iter()
            .filter_map(|i| i.job.as_ref())
            .map(|j| &j.profile)
        {
            subtypes.insert(p.subtype.id());
            formats.insert(p.format.id());
        }
        let o = Arc::new(FilterOptions {
            subtypes: subtypes.into_iter().map(str::to_owned).collect(),
            formats: formats.into_iter().map(str::to_owned).collect(),
        });
        c.options = Some((self.items_rev(), o.clone()));
        o
    }

    /// The pill counts over all items, cached by the items revision.
    pub fn filter_counts(&self) -> FilterCounts {
        // Note HF10: `item_in_run` reads the export scope, so the key holds `scope_rev`.
        let rev = (self.items_rev(), self.doc_rev(), self.scope_rev);
        if let Some((r, c)) = self.texture_cache.borrow().counts {
            if r == rev {
                return c;
            }
        }
        let mut c = FilterCounts {
            not_in_set: self.not_in_set_count(),
            ..FilterCounts::default()
        };
        let no_set_sets = self.no_set_sets();
        for i in self.items.iter().filter(|i| listable(i, &no_set_sets)) {
            // Note HF1: a no-set texture's undecided state and warnings count for nothing.
            let run = self.item_in_run(i);
            c.needs_decision += usize::from(undecided(i, || run));
            c.warnings += usize::from(warned(self, i, || run));
            c.failed += usize::from(failed(i));
        }
        self.texture_cache.borrow_mut().counts = Some((rev, c));
        c
    }

    /// How many times the index list was built (tests: once per change, not per frame).
    #[cfg(feature = "test-hooks")]
    pub fn visible_builds(&self) -> u64 {
        self.texture_cache.borrow().builds
    }

    /// The indices into `items` the column shows, sorted. Built again only when the filters, the search, the sort or
    /// the items changed.
    pub fn visible_shared(&self) -> Arc<Vec<usize>> {
        self.visible_lists().0
    }

    /// Note DY16: the helper rows the column shows under the tiles: the tiles' filters and search, by set key then
    /// file name (Note FB12: whether the group is collapsed is the column's business). Built with the tiles (same key, one build).
    pub fn visible_helpers_shared(&self) -> Arc<Vec<usize>> {
        self.visible_lists().1
    }

    fn visible_lists(&self) -> Lists {
        let key = ListKey {
            items: self.items_rev(),
            doc: self.doc_rev(),
            scope: self.scope_rev,
            filter: self.filter.clone(),
            search: self.search.clone(),
            sort: self.prefs.sort,
        };
        let mut c = self.texture_cache.borrow_mut();
        if let Some((k, l)) = &c.list {
            if *k == key {
                return l.clone();
            }
        }
        let (tiles, mut helpers): (Vec<usize>, Vec<usize>) = self
            .build_visible()
            .into_iter()
            .partition(|&n| self.items[n].kind != ItemKind::Helper);
        helpers.sort_by(|&a, &b| {
            let (a, b) = (&self.items[a], &self.items[b]);
            (&a.set_key, &a.name).cmp(&(&b.set_key, &b.name))
        });
        let (tiles, helpers) = (Arc::new(tiles), Arc::new(helpers));
        #[cfg(feature = "test-hooks")]
        {
            c.builds += 1;
        }
        c.list = Some((key, (tiles.clone(), helpers.clone())));
        (tiles, helpers)
    }

    fn build_visible(&self) -> Vec<usize> {
        let q = self.search.to_lowercase();
        let f = &self.filter;
        let multi = self.multi_sets();
        let no_set_sets = self.no_set_sets();
        let mut out: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                let profile = i.job.as_ref().map(|j| &j.profile);
                (q.is_empty() || i.key.to_lowercase().contains(&q))
                    && listable(i, &no_set_sets)
                    && (!f.needs_decision || undecided(i, || self.item_in_run(i)))
                    && (!f.warnings || warned(self, i, || self.item_in_run(i)))
                    && (!f.failed || failed(i))
                    && (!f.not_in_set || on_its_own(self, &multi, i))
                    && match f.set {
                        SetFilter::Any => true,
                        SetFilter::In => !on_its_own(self, &multi, i),
                        SetFilter::NotIn => on_its_own(self, &multi, i),
                    }
                    && f.subtype
                        .as_ref()
                        .is_none_or(|s| profile.is_some_and(|p| p.subtype.id() == *s))
                    && f.format
                        .as_ref()
                        .is_none_or(|s| profile.is_some_and(|p| p.format.id() == *s))
            })
            .map(|(n, _)| n)
            .collect();
        // `items` is already in name order (the key's, folder then file), and the sort is stable: that is the tiebreak.
        match self.prefs.sort {
            SortKey::Name => {}
            SortKey::Size => out.sort_by_key(|&n| std::cmp::Reverse(source_size(&self.items[n]))),
            SortKey::Status => out.sort_by_cached_key(|&n| status_rank(self, &self.items[n])),
        }
        out
    }

    pub fn visible_items(&self) -> Vec<usize> {
        self.visible_shared().to_vec()
    }

    /// How many textures and helpers the filters and the search hide.
    pub fn hidden_by_filters(&self) -> usize {
        let (t, h) = self.visible_lists();
        self.items.len() - t.len() - h.len()
    }

    /// Any toggle, combo or search text is on.
    pub fn filters_active(&self) -> bool {
        let f = Filter {
            hide_helpers: false,
            ..self.filter.clone()
        };
        f != Filter::default() || !self.search.is_empty()
    }

    /// "Clear filters": the toggles, the combos and the search; not the sort or the tile size.
    pub fn clear_filters(&mut self) {
        self.filter = Filter {
            hide_helpers: self.filter.hide_helpers,
            ..Filter::default()
        };
        self.search.clear();
    }

    /// How many textures the "On its own" filter would show: alone in a one-file set, or in no set.
    pub fn not_in_set_count(&self) -> usize {
        let multi = self.multi_sets();
        let no_set_sets = self.no_set_sets();
        self.items
            .iter()
            .filter(|i| listable(i, &no_set_sets) && on_its_own(self, &multi, i))
            .count()
    }
}
