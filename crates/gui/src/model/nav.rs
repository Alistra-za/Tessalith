//! Keyboard navigation (item 5) and the command palette's search (item 19). The keys themselves are in
//! `ui::actions`; this is what they do to the model.
use super::items::{ItemKind, TextureItem};
use super::preview::SourceState;
use super::sets::SlotKind;
use super::view::Channel;
use super::{AppModel, Selection, ViewKey};
use std::sync::Arc;

#[cfg(feature = "test-hooks")]
thread_local! {
    /// Tests: how many times `item_for_game_path` ran on this thread.
    pub static ITEM_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The palette lists at most this many results.
pub const PALETTE_CAP: usize = 200;

/// What the keyboard and the palette keep between frames.
#[derive(Default)]
pub struct Nav {
    /// Tiles per row in the Textures grid as drawn last frame: Up and Down move by this many. 0: the grid is not on
    /// screen (not drawn yet, or its column is hidden), and Up and Down do nothing.
    pub cols: usize,
    /// The texture the keyboard is on: the one last clicked or moved to. A Shift range keeps the active texture as the
    /// anchor (F3a D1), so its moving end is kept here.
    pub cursor: Option<String>,
    /// A texture or set to scroll into view in its column on the next frame.
    pub reveal_item: Option<String>,
    pub reveal_set: Option<super::SetTarget>,
    /// Review E10: Go to set's slot or file, for the set editor to scroll to and outline when it next draws that set.
    pub reveal_slot: Option<RevealSlot>,
    /// Go to on a texture row: the panel field for the centre to focus (and its group, opened by `panel_forced`).
    pub reveal_field: Option<RevealField>,
    /// The F1 shortcut sheet is open.
    pub sheet: bool,
    /// The Ctrl+K palette, while open.
    pub palette: Option<Palette>,
    /// The textures and sets that match a query, by query and by what the plan and documents were.
    cache: Option<(String, ViewKey, Arc<Vec<Hit>>)>,
}

/// Review E10: what a Problems row's Go to set lands on in the set editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotTarget {
    /// A slot card, filled or empty (SHADER-MISSING-MAP, DERIVE-NO-ALBEDO).
    Slot(SlotKind),
    /// The slot row that holds this item (an item key; SHADER-EXTRA-MAP).
    Item(String),
}

/// Review E10: a Go to set waiting for the set editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevealSlot {
    pub set: super::SetTarget,
    pub target: SlotTarget,
}

/// A Go to waiting for the texture panel: focus `field` of texture `item`. The centre's row takes it (one-shot); one
/// nobody takes is dropped after [`REVEAL_FIELD_PASSES`] passes by `ui::draw_with_scan`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevealField {
    pub item: String,
    pub field: &'static str,
    /// `Context::cumulative_pass_nr` when the request was made.
    pub pass: u64,
}

/// How many passes a [`RevealField`] waits for its row (the Pick-a-role focus request's `FOCUS_PASSES`).
pub const REVEAL_FIELD_PASSES: u64 = 10;

/// The palette's search field and the highlighted result.
#[derive(Debug, Clone, Default)]
pub struct Palette {
    pub query: String,
    /// The search field takes the focus on the frame the palette opens.
    pub focus: bool,
    /// The highlighted result, kept by what it is: the list changes under it as work ends. `None` until an arrow key
    /// when the query is empty (Note FI8) or has none but scattered matches (Note RH2), and once the result is gone.
    pub pick: Option<Pick>,
    /// The query a result was highlighted for, also once that result is gone. A query that had none yet still takes its
    /// first match when an action comes on (Note RH2).
    pub seen: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// A `ui::actions` id.
    Action(&'static str),
    Texture(String),
    Set(String),
}

/// One palette result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// As [`rank`] gives it.
    pub rank: u8,
    /// 0 action, 1 texture, 2 set.
    pub group: u8,
    pub label: String,
    /// Shown dimmed beside the label (a texture's path, an action's keys).
    pub detail: String,
    pub pick: Pick,
}

impl Hit {
    /// The order results are listed in.
    pub fn order(&self) -> (u8, u8, String) {
        (self.rank, self.group, self.label.to_lowercase())
    }
}

/// The [`rank`] of a match by scattered letters: listed, but never picked by itself (Note RH2).
pub const SCATTERED: u8 = 2;

/// How `name` matches `query`, case-insensitively: 0 prefix, 1 in one piece or word by word (`starts_words`),
/// [`SCATTERED`] its letters in order, `None` no match. An empty query matches everything as a prefix.
pub fn rank(query: &str, name: &str) -> Option<u8> {
    let (q, n) = (query.to_lowercase(), name.to_lowercase());
    if n.starts_with(&q) {
        return Some(0);
    }
    if n.contains(&q) || starts_words(&q, &n) {
        return Some(1);
    }
    let mut rest = n.chars();
    q.chars().all(|c| rest.any(|m| m == c)).then_some(SCATTERED)
}

/// Each word of `q` starts a word of `n`, in order: "open pre" and "Open the expanded preview".
fn starts_words(q: &str, n: &str) -> bool {
    let mut words = n.split(|c: char| !c.is_alphanumeric());
    !q.trim().is_empty()
        && q.split_whitespace()
            .all(|w| words.any(|n| n.starts_with(w)))
}

fn sort_cap(hits: &mut Vec<Hit>) {
    hits.sort_by_cached_key(Hit::order);
    hits.truncate(PALETTE_CAP);
}

impl AppModel {
    /// The palette's results for `query`: `actions` (id, label, keys), then textures by name, then sets by name, each
    /// in the order of [`rank`]; at most [`PALETTE_CAP`]. The textures and sets are searched again only
    /// when the query or the plan changed, not every frame.
    pub fn palette_hits(
        &mut self,
        query: &str,
        actions: &[(&'static str, &str, String)],
    ) -> Vec<Hit> {
        let key = self.view_key();
        let stale = !matches!(&self.nav.cache, Some((q, k, _)) if q == query && *k == key);
        if stale {
            let mut found: Vec<Hit> = self
                .items
                .iter()
                .filter_map(|i| {
                    Some(Hit {
                        rank: rank(query, &i.name)?,
                        group: 1,
                        label: i.name.clone(),
                        detail: i.key.clone(),
                        pick: Pick::Texture(i.key.clone()),
                    })
                })
                .collect();
            found.extend(
                super::sets::views(self)
                    .iter()
                    .filter(|v| !v.key.is_empty())
                    .filter_map(|v| {
                        Some(Hit {
                            rank: rank(query, &v.id)?,
                            group: 2,
                            label: v.id.clone(),
                            detail: "set".to_string(),
                            pick: Pick::Set(v.key.clone()),
                        })
                    }),
            );
            sort_cap(&mut found);
            self.nav.cache = Some((query.to_string(), key, Arc::new(found)));
        }
        let mut hits: Vec<Hit> = actions
            .iter()
            .filter_map(|(id, label, keys)| {
                Some(Hit {
                    rank: rank(query, label)?,
                    group: 0,
                    label: label.to_string(),
                    detail: keys.clone(),
                    pick: Pick::Action(id),
                })
            })
            .collect();
        if let Some((_, _, found)) = &self.nav.cache {
            hits.extend(found.iter().cloned());
        }
        sort_cap(&mut hits);
        hits
    }

    /// A texture or set picked in the palette: the same as clicking it, and its column scrolls to it.
    /// The item in the open folder whose game path is `norm` (a mesh's texture path, any case, extension ignored).
    /// shortcut: a linear scan per path, run for the 3D panels' missing paths and Meshes' listed texture paths only when
    /// that list or the items change (`SdcApp::route_3d`); index it if a list grows.
    pub fn item_for_game_path(&self, norm: &str) -> Option<String> {
        #[cfg(feature = "test-hooks")]
        ITEM_LOOKUPS.with(|n| n.set(n.get() + 1));
        fn stem(p: &str) -> &str {
            match p.rfind('.') {
                Some(i) if !p[i..].contains('/') => &p[..i],
                _ => p,
            }
        }
        // A job's game path is already lower case with `/`.
        let norm = norm.replace('\\', "/");
        let want = stem(&norm);
        let job = |i: &&TextureItem| {
            i.job
                .as_ref()
                .is_some_and(|j| stem(&j.game_path).eq_ignore_ascii_case(want))
        };
        // A kept DDS has no job; its output key, under the export folder, is lower case and ends in its game path. The
        // file name is compared first, which allocates nothing.
        let want_low = want.to_ascii_lowercase();
        let prefix = std::cell::LazyCell::new(|| self.plan_prefix());
        let name = |p: &str| p.rfind('/').map_or(0, |i| i + 1);
        let kept = |i: &&TextureItem| {
            let own = stem(&i.job_key);
            if !i.kept_dds() || own[name(own)..] != want_low[name(&want_low)..] {
                return false;
            }
            let key = super::export_key_in(&prefix, &i.job_key);
            let above = stem(&key).strip_suffix(want_low.as_str());
            want_low.starts_with("textures/")
                && above.is_some_and(|a| a.is_empty() || a.ends_with('/'))
        };
        (self.items.iter().find(job))
            .or_else(|| self.items.iter().find(kept))
            .map(|i| i.key.clone())
    }

    pub fn palette_pick(&mut self, pick: &Pick) {
        match pick {
            Pick::Action(_) => {}
            Pick::Texture(k) => {
                // Note FB12: revealing a helper opens a collapsed Helpers group (before the click, whose range
                // order only counts rows that are shown).
                if self.item(k).is_some_and(|i| i.kind == ItemKind::Helper) {
                    self.filter.hide_helpers = false;
                }
                self.click_item(k, false, false);
                self.nav.reveal_item = Some(k.clone());
            }
            Pick::Set(k) => {
                self.click_set(k, false, false);
                self.nav.reveal_set = Some(super::SetTarget::Key(k.clone()));
            }
        }
    }

    /// The texture the keyboard is on while it is still selected, then the active texture.
    fn keyboard_on(&self) -> impl Iterator<Item = &str> {
        let cursor = self
            .nav
            .cursor
            .as_deref()
            .filter(|c| self.is_selected(c, false));
        let active = match &self.selection {
            Selection::Item(k) => Some(k.as_str()),
            _ => None,
        };
        cursor.into_iter().chain(active)
    }

    /// Where the arrow keys start in `order`.
    fn grid_from(&self, order: &[String]) -> Option<usize> {
        self.keyboard_on()
            .find_map(|k| order.iter().position(|o| o == k))
    }

    /// Item 5: an arrow key in the Textures grid. `step` is ±1 (Left, Right) or ± the tiles per row (Up, Down), in the
    /// displayed order (search and filters applied); a move off the grid does nothing. With nothing to start from,
    /// the first texture. `extend` (Shift) selects the range from the active texture, as a Shift-click does (F3a D1).
    pub fn grid_move(&mut self, step: isize, extend: bool) {
        let order = self.visible_keys();
        if order.is_empty() {
            return;
        }
        let to = match self.grid_from(&order) {
            None => 0,
            Some(i) => match i.checked_add_signed(step).filter(|t| *t < order.len()) {
                Some(t) => t,
                None => return,
            },
        };
        let key = order[to].clone();
        // Note DY16 re-review: the range runs over the tiles only, not `click_item`'s tiles-then-helper-rows order.
        self.click(&key, false, extend, false, &order);
        self.nav.cursor = Some(key.clone());
        self.nav.reveal_item = Some(key);
    }

    /// A picture is open over several selected textures (Note RH5).
    pub fn looks_over_several(&self) -> bool {
        self.expanded.is_some() && self.in_bulk()
    }

    /// Left and Right: the tile beside it, or in a look over several textures the picture alone.
    pub fn side_move(&mut self, step: isize) {
        if self.looks_over_several() {
            self.expand_step(step);
        } else {
            self.grid_move(step, false);
        }
    }

    /// Up and Down move by a row of the grid.
    pub fn grid_row_step(&self) -> isize {
        self.nav.cols as isize
    }

    /// The helper rows the column shows, in display order (none while the Helpers group is collapsed).
    fn shown_helper_keys(&self) -> Vec<String> {
        if self.filter.hide_helpers {
            return vec![];
        }
        let rows = self.visible_helpers_shared();
        rows.iter().map(|&i| self.items[i].key.clone()).collect()
    }

    /// Up or Down (Note FM31). From a helper row they walk the helper rows, and Up from the first returns to the last
    /// tile; from a tile, Down past the last grid row enters the first helper row. Anything else is a grid row move.
    pub fn row_move(&mut self, down: bool) {
        let helpers = self.shown_helper_keys();
        let to = match self.grid_from(&helpers) {
            Some(i) if down => helpers.get(i + 1).cloned(),
            Some(0) => self.visible_keys().pop(),
            Some(i) => Some(helpers[i - 1].clone()),
            None => {
                // Only a tile in the last grid row (a partial one included) goes on to the helper rows; one above a
                // gap in a partial last row stays put, as `grid_move` leaves it.
                let (order, cols) = (self.visible_keys(), self.nav.cols);
                let in_last_row = cols > 0
                    && self
                        .grid_from(&order)
                        .is_some_and(|i| i / cols == (order.len() - 1) / cols);
                match helpers.first() {
                    Some(first) if down && in_last_row => Some(first.clone()),
                    _ => {
                        let step = self.grid_row_step();
                        return self.grid_move(if down { step } else { -step }, false);
                    }
                }
            }
        };
        if let Some(key) = to {
            self.click_item(&key, false, false);
            self.nav.cursor = Some(key.clone());
            self.nav.reveal_item = Some(key);
        }
    }

    /// The Up and Down keys work once the Textures column has drawn its grid (it sets `nav.cols`; a hidden or
    /// collapsed column leaves it 0, see `ui::draw_with_scan`).
    pub fn can_step_rows(&self) -> bool {
        self.nav.cols > 0
    }

    /// Enter or Space in the grid: Preview on for the texture the keyboard is on.
    pub fn open_active(&mut self) {
        let on = self.keyboard_on().next().map(str::to_string);
        if let Some(k) = on {
            self.expand(&k);
        }
    }

    /// `[` and `]` on a picture: the previous or next texture in the displayed order.
    pub fn expand_step(&mut self, step: isize) {
        let Some(cur) = self.expanded.clone() else {
            return;
        };
        let order = self.visible_keys();
        let Some(to) = order
            .iter()
            .position(|k| *k == cur)
            .and_then(|i| i.checked_add_signed(step))
            .filter(|t| *t < order.len())
        else {
            return;
        };
        let key = order[to].clone();
        self.expand(&key);
        self.nav.cursor = Some(key.clone());
        self.nav.reveal_item = Some(key);
    }

    /// 1-6 in the expanded preview: the channel buttons in the order they are drawn (their shader ids run 0-5 in
    /// that order).
    pub fn pick_channel(&mut self, n: u32) {
        if let Some(c) = Channel::from_id(n) {
            self.view.channel = c;
        }
    }

    /// The mips of the expanded texture the preview can show: their sizes, the first one previewed and one past the
    /// last. From the encoded result when there is one, else the source; empty before either.
    pub fn preview_mips(&self) -> (Vec<(u32, u32)>, usize, usize) {
        if let Some(o) = self.preview.encoded.shown() {
            let s = &o.result.source;
            return (
                s.dims.clone(),
                s.first_level,
                s.first_level + o.result.levels.len() / usize::from(o.result.faces.max(1)),
            );
        }
        match &self.preview.source {
            SourceState::Ready(s) if !s.levels.is_empty() => (
                s.dims.clone(),
                s.first_level,
                s.first_level + s.levels.len(),
            ),
            _ => (vec![], 0, 0),
        }
    }

    /// PageDown (+1, a smaller mip) and PageUp (-1) in the expanded preview, within the previewed mips. The zoom
    /// follows as the mip slider's does.
    pub fn step_mip(&mut self, step: isize) {
        let (dims, first, end) = self.preview_mips();
        if end <= first || end > dims.len() {
            return;
        }
        let cur = self.view.mip.clamp(first, end - 1);
        let to = (cur as isize + step).clamp(first as isize, end as isize - 1) as usize;
        if to != cur {
            self.view.set_mip(to, dims[cur], dims[to]);
        }
    }
}
