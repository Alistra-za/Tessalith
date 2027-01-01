//! The Sets column's search box, filter pills and shader filter (layout v2, owner addition R17). Filters only hide:
//! nothing here touches the selection, the multi-selection or a document (Review Focus 5). Ctrl+A and Shift-click
//! ranges on sets follow the visible sets, as they do on textures (K18).
use super::sets::{self, SetView};
use super::{bottom, cm_json, AppModel, ViewKey};
use engine::sets::fold_id;
use engine::shader::SetShader;
use std::collections::HashSet;
use std::sync::Arc;

/// Every part of the filter; they combine with AND, as the Textures filter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetsFilter {
    pub search: String,
    pub attention: bool,
    pub ready: bool,
    pub no_json: bool,
    pub shader: Option<SetShader>,
}

/// One part of the filter, to switch on for a count (Note HP, SC5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Attention,
    Ready,
    NoJson,
    Shader(SetShader),
}

/// A copy of `f` with `p` switched on: the filter a click on that part leaves (the parts combine with AND). No set is
/// ready and not ready, so each of the two switches the other off (Note RJ11).
pub fn with_part(f: &SetsFilter, p: Part) -> SetsFilter {
    let mut f = f.clone();
    match p {
        Part::Attention => (f.attention, f.ready) = (true, false),
        Part::Ready => (f.attention, f.ready) = (false, true),
        Part::NoJson => f.no_json = true,
        Part::Shader(s) => f.shader = Some(s),
    }
    f
}

/// What each pill shows: the keyed sets the list would show with that pill switched on (Note HP, SC5; K20: a
/// created set with no key counts toward none).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SetCounts {
    pub attention: usize,
    pub ready: usize,
    pub no_json: usize,
}

/// The cached list and counts, by what they were built from (K17: Ready reads `problems()`, which can change while
/// the views key does not).
#[derive(Default)]
pub(crate) struct SetsFilterCache {
    list: Option<(ListKey, Arc<Vec<usize>>)>,
    counts: Option<(CountsKey, SetsFilter, SetCounts)>,
    cm: Option<CmExports>,
}

/// The document entries cm_exporting read, and the folded ids of the sets that export, from them.
type CmExports = (
    Arc<Vec<crate::sets_doc::SetEntry>>,
    Arc<std::collections::HashSet<String>>,
);

#[derive(Clone)]
struct CountsKey {
    views: ViewKey,
    problems: Arc<Vec<bottom::Problem>>,
}

impl PartialEq for CountsKey {
    fn eq(&self, o: &Self) -> bool {
        self.views == o.views && Arc::ptr_eq(&self.problems, &o.problems)
    }
}

/// The inputs of a count, read once.
struct CountBase {
    views: Arc<Vec<SetView>>,
    flagged: Arc<bottom::Flagged>,
}

#[derive(PartialEq)]
struct ListKey {
    of: CountsKey,
    filter: SetsFilter,
    new_sets: Vec<String>,
}

/// Whether the set writes a JSON: a complex-material export (A8), or a PBR Landscape set's CS records or PGPatcher
/// entry, or a PGPatcher JSON set; never an Advanced skin set.
pub fn writes_json(m: &AppModel, v: &SetView) -> bool {
    let entries = m.sets_doc.as_ref().map(|d| d.entries()).unwrap_or_default();
    writes_json_in(m, &cm_json::exporting_ids(&entries), v)
}

fn writes_json_in(
    m: &AppModel,
    exporting: &std::collections::HashSet<String>,
    v: &SetView,
) -> bool {
    exporting.contains(&engine::sets::fold_id(&v.id))
        || if sets::is_pbr_landscape(v) {
            m.cs_records_written(v) || m.pgp_written(v)
        } else if v.skin {
            false
        } else {
            sets::is_json_set(v, m.target)
        }
}

impl AppModel {
    fn sets_counts_key(&self) -> CountsKey {
        CountsKey {
            views: self.view_key(),
            problems: bottom::problems(self),
        }
    }

    /// The indices into `sets::views` the column shows, in display order. Built again only when the filter, the
    /// views or the problems changed.
    pub fn visible_sets(&self) -> Arc<Vec<usize>> {
        // Every input first: `problems` and `set_ready` borrow the view cache, never while this cache is borrowed.
        let views = sets::views(self);
        let key = ListKey {
            of: self.sets_counts_key(),
            filter: self.sets_filter.clone(),
            new_sets: self.new_sets_shown().to_vec(),
        };
        if let Some((k, l)) = &self.sets_filter_cache.borrow().list {
            if *k == key {
                return l.clone();
            }
        }
        let flagged = bottom::flagged(self);
        let f = &self.sets_filter;
        let q = fold_id(f.search.trim());
        let exporting = f.no_json.then(|| self.cm_exporting());
        let new: HashSet<String> = key.new_sets.iter().map(|id| fold_id(id)).collect();
        let list: Arc<Vec<usize>> = Arc::new(if !self.sets_filter_active() {
            (0..views.len()).collect()
        } else {
            views
                .iter()
                .enumerate()
                .filter(|(_, v)| {
                    // A created set with no key passes only an empty filter, and a set created under this filter
                    // stays shown until the filter changes (Note FC13, CD16).
                    (!new.is_empty() && new.contains(&fold_id(&v.id)))
                        || self.passes(f, v, &flagged, exporting.as_deref(), &q)
                })
                .map(|(n, _)| n)
                .collect()
        });
        self.sets_filter_cache.borrow_mut().list = Some((key, list.clone()));
        list
    }

    /// The one per-set test: a keyed set that matches the search, the three pills and the shader of `f`. `q` is the
    /// folded, trimmed search. The list and every count use it, so a count is what its click shows (Note HP, SC5).
    fn passes(
        &self,
        f: &SetsFilter,
        v: &SetView,
        flagged: &bottom::Flagged,
        exporting: Option<&std::collections::HashSet<String>>,
        q: &str,
    ) -> bool {
        !v.key.is_empty()
            && (q.is_empty() || engine::sets::fold_id(&v.id).contains(q))
            && (!f.attention || !bottom::set_ready_in(flagged, v))
            && (!f.ready || bottom::set_ready_in(flagged, v))
            && exporting.is_none_or(|e| !writes_json_in(self, e, v))
            && f.shader
                .as_ref()
                .is_none_or(|s| v.shader.as_ref().is_some_and(|p| p.shader == *s))
    }

    /// The folded ids of the sets whose first matching set entry (one without a CM block included) exports, kept for the document entries it was read
    /// from (`SetsDoc::entries` hands out the same `Arc` until the document changes or another one is open).
    fn cm_exporting(&self) -> Arc<std::collections::HashSet<String>> {
        let entries = self
            .sets_doc
            .as_ref()
            .map(|d| d.entries())
            .unwrap_or_default();
        if let Some((e, ids)) = &self.sets_filter_cache.borrow().cm {
            if Arc::ptr_eq(e, &entries) {
                return ids.clone();
            }
        }
        let ids = Arc::new(cm_json::exporting_ids(&entries));
        self.sets_filter_cache.borrow_mut().cm = Some((entries, ids.clone()));
        ids
    }

    /// What every count reads, built once per call that makes several (Note HP).
    fn count_base(&self) -> CountBase {
        CountBase {
            views: sets::views(self),
            flagged: bottom::flagged(self),
        }
    }

    /// How many sets the list would show with `p` switched on.
    fn count_with(&self, base: &CountBase, p: Part) -> usize {
        let f = with_part(&self.sets_filter, p);
        let q = engine::sets::fold_id(f.search.trim());
        let exporting = f.no_json.then(|| self.cm_exporting());
        base.views
            .iter()
            .filter(|v| self.passes(&f, v, &base.flagged, exporting.as_deref(), &q))
            .count()
    }

    /// The pill counts, cached by the views, the problems and the whole filter.
    pub fn set_counts(&self) -> SetCounts {
        let key = self.sets_counts_key();
        if let Some((k, f, c)) = &self.sets_filter_cache.borrow().counts {
            if *k == key && *f == self.sets_filter {
                return *c;
            }
        }
        let base = self.count_base();
        let c = SetCounts {
            attention: self.count_with(&base, Part::Attention),
            ready: self.count_with(&base, Part::Ready),
            no_json: self.count_with(&base, Part::NoJson),
        };
        self.sets_filter_cache.borrow_mut().counts = Some((key, self.sets_filter.clone(), c));
        c
    }

    /// How many sets the list shows when shader `s` is picked. Uncached: only the open shader popup asks.
    pub fn sets_with_shader(&self, s: SetShader) -> usize {
        self.count_with(&self.count_base(), Part::Shader(s))
    }

    /// `sets_with_shader` for each of `shaders`, in one pass over the views: a pick differs from the filter now on
    /// only in its shader (`with_part`), so each set is tested against the search and the pills once.
    pub fn sets_with_shaders(&self, shaders: &[SetShader]) -> Vec<usize> {
        let base = self.count_base();
        let f = SetsFilter {
            shader: None,
            ..self.sets_filter.clone()
        };
        let q = engine::sets::fold_id(f.search.trim());
        let exporting = f.no_json.then(|| self.cm_exporting());
        let mut counts = vec![0; shaders.len()];
        let positions = self.has_shader_groups().then(|| {
            shaders
                .iter()
                .enumerate()
                .map(|(i, s)| (s, i))
                .collect::<std::collections::HashMap<_, _>>()
        });
        for v in base
            .views
            .iter()
            .filter(|v| self.passes(&f, v, &base.flagged, exporting.as_deref(), &q))
        {
            let Some(own) = v.shader.as_ref().map(|p| &p.shader) else {
                continue;
            };
            if let Some(positions) = &positions {
                if let Some(&i) = positions.get(own) {
                    counts[i] += 1;
                }
                continue;
            }
            for (n, s) in shaders.iter().enumerate() {
                counts[n] += usize::from(s == own);
            }
        }
        counts
    }

    /// Any pill, the shader or search text is on.
    pub fn sets_filter_active(&self) -> bool {
        let f = &self.sets_filter;
        // Separators only fold to nothing, so they filter nothing (Note NW9); no `fold_id`, this runs every frame.
        f.attention
            || f.ready
            || f.no_json
            || f.shader.is_some()
            || !f.search.trim().trim_matches(['/', '\\']).is_empty()
    }

    /// Note FC13 (CD16): remember a set created while the filter is on; it stays shown until the filter changes.
    pub(super) fn note_new_set(&mut self, id: &str) {
        if !self.sets_filter_active() {
            return;
        }
        match &mut self.new_sets {
            Some((f, ids)) if *f == self.sets_filter => ids.push(id.to_string()),
            n => *n = Some((self.sets_filter.clone(), vec![id.to_string()])),
        }
    }

    /// The ids of sets created under the filter now on (empty once the filter has changed).
    pub fn new_sets_shown(&self) -> &[String] {
        match &self.new_sets {
            Some((f, ids)) if *f == self.sets_filter && self.sets_filter_active() => ids,
            _ => &[],
        }
    }

    /// Note FC13 (CD13): the id of the one selected set when the filter hides it ("Go to set" leaves the filter on).
    pub fn selected_set_hidden_by_filter(&self) -> Option<String> {
        let active = self.resolved_selection();
        self.hidden_set_index(&self.visible_sets())
            .map(|i| active.views[i].id.clone())
    }

    pub(crate) fn hidden_set_index(&self, visible: &[usize]) -> Option<usize> {
        if self.in_bulk()
            || !matches!(
                self.selection,
                super::Selection::Set(_) | super::Selection::SetId(_)
            )
        {
            return None;
        }
        self.resolved_selection()
            .index
            .filter(|i| visible.binary_search(i).is_err())
    }

    /// "Clear filter": the pills, the shader and the search.
    pub fn clear_sets_filter(&mut self) {
        self.sets_filter = SetsFilter::default();
    }
}

/// Task 5: how many set cards have been laid out, for the virtualisation pin.
#[cfg(feature = "test-hooks")]
pub fn set_cards_drawn(m: &AppModel) -> u64 {
    m.set_cards_drawn.get()
}
