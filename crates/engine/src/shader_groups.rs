//! Target endings are tentative until the whole edited set fits. A rejected reading must leave
//! the ordinary split, joins, output names and suffix suggestions intact.
use crate::api::{explicit_shaders, pre_edit_shaders, GroupInputs};
use crate::codes::{Code, Warning};
use crate::discover::{InputFile, InputKind};
use crate::group::{self, TextureSet};
use crate::helper::HelperRole;
use crate::overrides::FileScopes;
use crate::shader::{AutoRule, SetShader, ShaderOrigin, ShaderPick};
use crate::target_file::{Group, Slot, TargetRules};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Groups {
    by_key: HashMap<String, Selection>,
    extras: HashMap<String, Bindings>,
    pub(crate) extra_paths: HashMap<PathBuf, usize>,
    pub(crate) duplicates: BTreeSet<usize>,
    // Includes the loose members of slots that already have a ready-made
    // file. Only a member used by no recipe gets a separate skip.
    pub(crate) ingredients: BTreeMap<usize, Ingredient>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Ingredient {
    Unused,
    Packed,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Selection {
    pub(crate) pick: ShaderPick,
    pub(crate) group: Arc<Group>,
    pub(crate) maps: Bindings,
}

/// A chosen group or the optional maps beside a built-in shader.
#[derive(Debug, PartialEq)]
pub(crate) struct Bindings {
    pub(crate) warnings: Vec<Warning>,
    pub(crate) declared: Arc<[Slot]>,
    pub(crate) extra_members: Vec<usize>,
    slots: Arc<HashMap<PathBuf, usize>>,
    pub(crate) loose: BTreeMap<&'static str, usize>,
    pub(crate) recipes: Vec<usize>,
}

impl Bindings {
    pub(crate) fn slot(&self, f: &InputFile) -> Option<&Slot> {
        self.slots.get(&f.path).map(|&i| &self.declared[i])
    }
}

impl FileScopes {
    pub(crate) fn shader_member(&self, key: &str, path: &std::path::Path) -> bool {
        self.group(key).is_none() && self.extra_index(path).is_none()
    }

    pub(crate) fn extra_index(&self, path: &std::path::Path) -> Option<usize> {
        self.groups.as_ref()?.extra_paths.get(path).copied()
    }

    pub(crate) fn bindings(&self, key: &str) -> Option<&Bindings> {
        self.group(key)
            .map(|s| &s.maps)
            .or_else(|| self.extras(key))
    }

    pub(crate) fn extras(&self, key: &str) -> Option<&Bindings> {
        self.groups.as_ref()?.extras.get(key)
    }

    pub(crate) fn extra_members(&self, key: &str) -> &[usize] {
        self.extras(key).map_or(&[], |b| &b.extra_members)
    }

    pub(crate) fn group(&self, key: &str) -> Option<&Selection> {
        self.groups.as_ref()?.by_key.get(key)
    }
}

type Offers = BTreeMap<String, BTreeMap<usize, Vec<usize>>>;
pub(crate) struct Picks {
    pub(crate) groups: Arc<BTreeMap<String, usize>>,
    extras: BTreeMap<usize, String>,
}

impl Picks {
    pub(crate) fn join_extras(
        &self,
        sets: &mut Vec<TextureSet>,
        files: &[InputFile],
        aliases: &BTreeMap<String, String>,
    ) {
        relocate(sets, files, aliases, &self.extras, None);
    }
}
pub(crate) type Matches = BTreeMap<usize, Ending>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ending {
    Slot(usize),
    From(&'static str, usize),
}

#[derive(Default)]
struct Reading {
    // Index into the ordinary sets for takeover checks, then into `grouped` for companion releases.
    owner: usize,
    // One longest match per group. A bare slot never proposes a join.
    slots: Matches,
    extra: Option<Ending>,
    attached: bool,
    bare: bool,
    new: bool,
    ingredient: bool,
    ignore: bool,
    writers: Vec<usize>,
}

impl TargetRules {
    pub(crate) fn index_groups(&mut self) {
        if self.groups.is_empty() && self.extras.is_empty() {
            return;
        }
        visit!(GroupIndexes, 1);
        let mut endings = BTreeMap::<String, Matches>::new();
        // Index the optional slots last. They never propose a group.
        for (g, slots) in self
            .groups
            .iter()
            .map(|g| &g.slots)
            .chain([&self.extras])
            .enumerate()
        {
            for (slot, s) in slots.iter().enumerate() {
                endings
                    .entry(s.suffix.to_ascii_lowercase())
                    .or_default()
                    .insert(g, Ending::Slot(slot));
                for from in s.ingredients() {
                    endings
                        .entry(from.into())
                        .or_default()
                        .insert(g, Ending::From(from, slot));
                }
            }
        }
        self.endings = endings.into_iter().collect();
    }

    pub fn group(&self, id: &str) -> Option<&Arc<Group>> {
        self.groups.get(*self.group_ids.get(id)?)
    }

    // Endings are ASCII. Compare the borrowed tail even on a mixed-case Windows path.
    fn ending(&self, tail: &[u8]) -> Option<&Matches> {
        let i = self
            .endings
            .binary_search_by(|(key, _)| key.bytes().cmp(tail.iter().map(u8::to_ascii_lowercase)))
            .ok()?;
        Some(&self.endings[i].1)
    }

    fn endings_for<'a>(&'a self, stem: &'a [u8]) -> impl Iterator<Item = &'a Matches> {
        stem.iter().enumerate().skip(1).filter_map(|(at, &b)| {
            if b == b'_' {
                self.ending(&stem[at..])
            } else {
                None
            }
        })
    }

    fn longest(&self, stem: &str, image: bool) -> Matches {
        let mut slots = Matches::new();
        for matches in self.endings_for(stem.as_bytes()) {
            for (&g, &slot) in matches {
                if image || matches!(slot, Ending::Slot(_)) {
                    slots.entry(g).or_insert(slot);
                }
            }
        }
        slots
    }

    fn slot_index(&self, g: usize, slots: &Matches, bare: bool) -> Option<usize> {
        let ending = slots.get(&g).copied().or_else(|| {
            if bare {
                self.ending(b"")?.get(&g).copied()
            } else {
                None
            }
        })?;
        match ending {
            Ending::Slot(n) => Some(n),
            Ending::From(..) => None,
        }
    }

    /// Read a prospective member. Existing cards use the slots recorded by the plan.
    pub fn group_slot(
        &self,
        id: &str,
        stem: &str,
        aliases: &BTreeMap<String, String>,
    ) -> Option<usize> {
        let g = *self.group_ids.get(id)?;
        self.slot_index(g, &self.longest(stem, false), bare_name(stem, aliases))
    }

    /// With no set to disambiguate it, ask each group for its own reading.
    pub fn group_types(&self, stem: &str) -> impl Iterator<Item = crate::config::Subtype> + '_ {
        self.standalone_types(stem, None)
    }

    /// An unfamiliar ending has no built-in meaning of its own. A known ending
    /// or a bare file must agree with the type inferred from the DDS and path.
    pub fn validation_type(
        &self,
        stem: &str,
        builtin: crate::config::Subtype,
    ) -> Option<crate::config::Subtype> {
        let mut types = self.standalone_types(stem, Some(builtin));
        let first = types.next()?;
        types.all(|st| st == first).then_some(first)
    }

    fn standalone_types(
        &self,
        stem: &str,
        builtin: Option<crate::config::Subtype>,
    ) -> impl Iterator<Item = crate::config::Subtype> + '_ {
        let slots = self.longest(stem, false);
        let extra = match slots.get(&self.groups.len()) {
            Some(Ending::Slot(n)) => Some(self.extras[*n].st),
            _ => None,
        };
        let bare = bare_name(stem, &BTreeMap::new());
        let new = new_ending(stem, bare, &slots);
        builtin.filter(|_| !new).into_iter().chain(
            self.groups
                .iter()
                .enumerate()
                .filter_map(move |(g, group)| {
                    Some(group.slots[self.slot_index(g, &slots, bare)?].st)
                })
                .chain(extra),
        )
    }
}

fn bare_name(stem: &str, aliases: &BTreeMap<String, String>) -> bool {
    ordinary_base(
        &group::split_suffix_with(stem, aliases).base,
        stem.as_bytes(),
    )
}

// Conditional companions can be bare without supplying the unknown ending G1 needs.
fn new_ending(stem: &str, bare: bool, slots: &Matches) -> bool {
    bare && !slots.is_empty() && !special(stem.as_bytes())
}

pub(crate) fn builtin_ending(suffix: &str) -> bool {
    let name = format!("x{suffix}");
    special(name.as_bytes()) || !bare_name(&name, &BTreeMap::new())
}

fn special(stem: &[u8]) -> bool {
    group::DETAIL_SPELLINGS
        .into_iter()
        .chain([group::SKIN_WET])
        .any(|tail| {
            let Some(at) = stem.len().checked_sub(tail.len() + 1) else {
                return false;
            };
            at > 0 && stem[at] == b'_' && stem[at + 1..].eq_ignore_ascii_case(tail.as_bytes())
        })
}

fn ordinary_base(key: &str, stem: &[u8]) -> bool {
    let base = key.rsplit('/').next().unwrap_or_default();
    base.as_bytes().eq_ignore_ascii_case(stem)
        || (!stem.is_ascii()
            && std::str::from_utf8(stem).is_ok_and(|name| name.to_lowercase() == base))
}

fn empty(key: &str) -> TextureSet {
    TextureSet {
        key: key.to_owned(),
        members: vec![],
        shares: vec![],
        shared_skin: false,
        suffixes: BTreeSet::new(),
    }
}

/// The same readings serve the initial joins and the edited sets. Only a winning
/// proposal moves members. User edits operate directly on those visible sets.
pub(crate) struct Membership<'a> {
    rules: &'a TargetRules,
    reads: Vec<Reading>,
    chosen: Arc<BTreeMap<String, usize>>,
    // Natural joins can come undone if a required member moves away.
    origins: BTreeMap<usize, String>,
}

impl<'a> Membership<'a> {
    pub(crate) fn start(
        inputs: &GroupInputs<'a>,
        files: &[InputFile],
        sets: &mut Vec<TextureSet>,
        hand: &[Option<HelperRole>],
        typed: &BTreeSet<usize>,
    ) -> Option<Self> {
        let rules = inputs.rules.filter(|r| !r.endings.is_empty())?;
        let req = inputs.req;
        let manual = req.set_shaders.values().any(|s| s.builtin().is_none())
            || req.overrides.iter().any(|o| {
                matches!(o.scope, crate::overrides::Scope::Set(_))
                    && o.value.as_str().is_some_and(|s| rules.group(s).is_some())
            });
        // A known suffix already has a different ordinary base. Without a new
        // ending or a manual pick no group can win. Borrow the name on that path.
        if !manual
            && !sets.iter().any(|s| {
                s.members.iter().any(|&i| {
                    let stem = files[i]
                        .rel
                        .file_stem()
                        .unwrap_or_default()
                        .as_encoded_bytes();
                    !special(stem)
                        && rules.endings_for(stem).next().is_some()
                        && ordinary_base(&s.key, stem)
                })
            })
        {
            visit!(GroupEndings, files.len());
            return None;
        }
        let mut reads: Vec<Reading> = (0..files.len()).map(|_| Reading::default()).collect();
        let mut offers = Offers::new();
        let mut fixed = pre_edit_shaders(req, sets);
        for set in sets.iter() {
            for &i in &set.members {
                let f = &files[i];
                visit!(GroupEndings, 1);
                let r = &mut reads[i];
                r.ignore =
                    inputs.no_set.contains(&f.path) || matches!(hand[i], Some(HelperRole::Raw(_)));
                if r.ignore {
                    continue;
                }
                r.ingredient = !typed.contains(&i) && crate::pack::plan::raw_role(f).is_some();
                let stem = f.rel.file_stem().unwrap_or_default().to_string_lossy();
                r.slots = rules.longest(&stem, f.kind.is_image());
                if !rules.extras.is_empty() {
                    r.extra = r.slots.remove(&rules.groups.len());
                }
                r.bare = ordinary_base(&set.key, stem.as_bytes());
                r.new = new_ending(&stem, r.bare, &r.slots);
                if fixed.contains_key(&set.key) {
                    continue;
                }
                if r.slots.is_empty() {
                    continue;
                }
                let dir = set.key.rsplit_once('/').map_or("", |(dir, _)| dir);
                for (&g, &slot) in &r.slots {
                    let n = match slot {
                        Ending::Slot(n) => rules.groups[g].slots[n].suffix.len(),
                        Ending::From(from, _) => from.len(),
                    };
                    let key = group::join_key(dir, &stem[..stem.len() - n].to_lowercase());
                    if key != set.key {
                        offers.entry(key).or_default().entry(g).or_default().push(i);
                    }
                }
            }
        }
        // A set made solely of new endings can also be picked or renamed.
        if manual || !req.set_shaders.is_empty() || !req.overrides.is_empty() {
            let extra: Vec<_> = offers
                .keys()
                .filter(|k| sets.binary_search_by_key(k, |s| &s.key).is_err())
                .map(|k| empty(k))
                .collect();
            fixed.extend(pre_edit_shaders(req, &extra));
        }
        if files.iter().any(|f| f.kind == InputKind::Dds) {
            let mut writers = HashMap::<String, Vec<usize>>::new();
            for (i, f) in files.iter().enumerate() {
                if f.kind.is_image() && !reads[i].ignore {
                    let mut path = f.output.clone();
                    path.set_file_name(f.rel.file_name().unwrap_or_default());
                    path.set_extension("dds");
                    writers.entry(group::fold(&path)).or_default().push(i);
                }
            }
            for (i, f) in files.iter().enumerate() {
                if f.kind == InputKind::Dds {
                    reads[i].writers = writers.remove(&group::fold(&f.path)).unwrap_or_default();
                }
            }
        }
        let mut this = Self {
            rules,
            reads,
            chosen: Arc::default(),
            origins: BTreeMap::new(),
        };
        let mut moves = BTreeMap::new();
        let mut chosen = BTreeMap::new();
        for (key, shader) in &fixed {
            let SetShader::Group(id) = shader else {
                continue;
            };
            let Some(&g) = rules.group_ids.get(id.as_ref()) else {
                continue;
            };
            chosen.insert(key.clone(), g);
            if let Some(extra) = offers.get(key).and_then(|by_group| by_group.get(&g)) {
                for &i in extra {
                    moves.entry(i).or_insert_with(|| key.clone());
                }
            }
        }
        // Hand picks are settled first. Only remaining maps can take part in
        // an automatic proposal, including as members of their original set.
        if !moves.is_empty() {
            for by_group in offers.values_mut() {
                for extra in by_group.values_mut() {
                    extra.retain(|i| !moves.contains_key(i));
                }
            }
            relocate(
                sets,
                files,
                inputs.registry.alias_table(),
                &moves,
                (!req.set_edits.is_empty()).then_some(&mut this.origins),
            );
        }
        moves.clear();
        this.automatic(sets, &fixed, &offers, &mut moves, &mut chosen);
        this.chosen = Arc::new(chosen);
        relocate(
            sets,
            files,
            inputs.registry.alias_table(),
            &moves,
            (!req.set_edits.is_empty()).then_some(&mut this.origins),
        );
        Some(this)
    }

    // Only after group selection and built-in companion joins. Set edits
    // then move and rename the complete set, including its loose members.
    pub(crate) fn picks(&mut self, sets: &[TextureSet], files: &[InputFile]) -> Arc<Picks> {
        let mut picks = Picks {
            groups: self.chosen.clone(),
            extras: BTreeMap::new(),
        };
        self.attach(sets, files, &mut picks.extras);
        Arc::new(picks)
    }

    fn attach(
        &mut self,
        sets: &[TextureSet],
        files: &[InputFile],
        moves: &mut BTreeMap<usize, String>,
    ) {
        if self.rules.extras.is_empty() {
            return;
        }
        for set in sets.iter() {
            for &i in &set.members {
                let Some(end) = self.reads[i].extra.filter(|_| !self.reads[i].attached) else {
                    continue;
                };
                let stem = files[i]
                    .rel
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                let len = match end {
                    Ending::Slot(n) => self.rules.extras[n].suffix.len(),
                    Ending::From(f, _) => f.len(),
                };
                let dir = set.key.rsplit_once('/').map_or("", |(dir, _)| dir);
                let key = group::join_key(dir, &stem[..stem.len() - len].to_lowercase());
                if !self.contains(&set.key) && !self.contains(&key) {
                    self.reads[i].attached = true;
                    if key != set.key {
                        moves.insert(i, key);
                    }
                }
            }
        }
    }

    fn automatic(
        &mut self,
        sets: &[TextureSet],
        fixed: &BTreeMap<String, SetShader>,
        offers: &Offers,
        moves: &mut BTreeMap<usize, String>,
        chosen: &mut BTreeMap<String, usize>,
    ) {
        for (owner, set) in sets.iter().enumerate() {
            for &i in &set.members {
                self.reads[i].owner = owner;
            }
        }
        // Count all claims before moving anything. Even a candidate which
        // conflicts with a third set cannot break a tie between the first two.
        let mut claims = vec![0u8; self.reads.len()];
        let mut unique = Vec::new();
        for (key, by_group) in offers {
            if fixed.contains_key(key) {
                continue;
            }
            let own = sets
                .binary_search_by(|s| s.key.cmp(key))
                .ok()
                .map_or(&[][..], |p| sets[p].members.as_slice());
            let mut count = 0;
            let mut winner = None;
            for (&g, extra) in by_group {
                if extra.is_empty()
                    || !self.fits(g, own, extra)
                    || !self.takes_whole_sets(sets, extra)
                {
                    continue;
                }
                for &i in own.iter().chain(extra) {
                    claims[i] = claims[i].saturating_add(1);
                }
                count += 1;
                winner = Some((key, g, own, extra));
            }
            if let (1, Some(candidate)) = (count, winner) {
                unique.push(candidate);
            }
        }
        for (key, g, own, extra) in unique {
            if own.iter().chain(extra).any(|&i| claims[i] > 1) {
                continue;
            }
            for &i in extra {
                moves.insert(i, key.clone());
            }
            chosen.insert(key.clone(), g);
        }
    }

    fn takes_whole_sets(&self, sets: &[TextureSet], extra: &[usize]) -> bool {
        // Offers retain the original set and member order, even when a hand
        // pick has taken some files first. No project-wide search per offer.
        extra
            .chunk_by(|&a, &b| self.reads[a].owner == self.reads[b].owner)
            .all(|taken| {
                let donor = &sets[self.reads[taken[0]].owner];
                taken.len() == donor.members.len()
                    || donor.members.iter().all(|&i| {
                        let r = &self.reads[i];
                        r.ignore || r.ingredient || taken.binary_search(&i).is_ok()
                    })
            })
    }
    pub(crate) fn contains(&self, key: &str) -> bool {
        self.chosen.contains_key(key)
    }

    fn slot(&self, g: usize, i: usize) -> Option<usize> {
        let r = &self.reads[i];
        self.rules.slot_index(g, &r.slots, r.bare)
    }

    fn skipped(&self, g: Option<usize>, i: usize, own: &[usize], incoming: &[usize]) -> bool {
        let r = &self.reads[i];
        r.ignore
            || r.writers.iter().any(|&w| {
                (own.contains(&w) || incoming.contains(&w))
                    && g.is_none_or(|g| !self.reads[w].ingredient || self.slot(g, w).is_some())
            })
    }

    fn fits(&self, g: usize, own: &[usize], incoming: &[usize]) -> bool {
        let mut filled = BTreeSet::new();
        let mut ingredients = BTreeSet::new();
        let mut seed = false;
        for &i in own.iter().chain(incoming) {
            if self.skipped(Some(g), i, own, incoming) {
                continue;
            }
            let r = &self.reads[i];
            seed |= r.new && r.slots.contains_key(&g);
            if let Some(&Ending::From(from, _)) = r.slots.get(&g) {
                ingredients.insert(from);
            } else if let Some(n) = self.slot(g, i) {
                filled.insert(n);
            } else if !r.ingredient {
                return false;
            }
        }
        seed && self.rules.groups[g].slots.iter().enumerate().all(|(n, s)| {
            !s.required || filled.contains(&n) || s.ingredients().any(|f| ingredients.contains(f))
        })
    }

    // After an edit, the members the user put together can have unrelated stems.
    // Match those members directly, including sets that only existed after a rename.
    fn edited_choice(&self, members: &[usize], explicit: Option<&SetShader>) -> Option<usize> {
        match explicit {
            Some(SetShader::Builtin(_)) => None,
            Some(SetShader::Group(id)) => self.rules.group_ids.get(id.as_ref()).copied(),
            None => {
                let possible = members
                    .iter()
                    .filter_map(|&i| self.reads[i].new.then_some(&self.reads[i].slots))
                    .flat_map(|slots| slots.keys().copied())
                    .collect::<BTreeSet<_>>();
                let mut fits = possible.into_iter().filter(|&g| self.fits(g, members, &[]));
                let g = fits.next()?;
                fits.next().is_none().then_some(g)
            }
        }
    }

    pub(crate) fn edited(
        &mut self,
        sets: &mut Vec<TextureSet>,
        files: &[InputFile],
        inputs: &GroupInputs,
        edits: crate::sets::Changes,
        grouped: &[TextureSet],
        joined: &[TextureSet],
    ) -> BTreeSet<String> {
        // Only the conditional companion joins are provisional. Explicit moves
        // and helpers still belong to the set the user chose.
        for (owner, s) in grouped.iter().enumerate() {
            for &i in &s.members {
                self.reads[i].owner = owner;
            }
        }
        let mut companions = BTreeMap::new();
        for set in joined {
            for &i in &set.members {
                let r = &self.reads[i];
                let owner = &grouped[r.owner].key;
                if *owner != set.key && !r.ignore && !edits.moved.contains(&i) {
                    companions.insert(i, owner);
                }
            }
        }
        let mut after = std::mem::take(&mut self.chosen);
        let picks = Arc::make_mut(&mut after);
        for (from, to) in edits.renames {
            if let Some(g) = picks.remove(&from) {
                picks.insert(to, g);
            }
        }
        let mut released = BTreeSet::new();
        let mut changed = edits.touched;
        // A release can reinstate a whole set or change an existing one.
        // Each automatic join can be undone at most once.
        while !changed.is_empty() {
            let (choices, _) = explicit_shaders(inputs.req, sets);
            let mut moves = BTreeMap::new();
            for s in sets.iter().filter(|s| changed.contains(&s.key)) {
                let choice = choices.get(&s.key);
                let members = if s.members.iter().any(|i| companions.contains_key(i)) {
                    std::borrow::Cow::Owned(
                        s.members
                            .iter()
                            .copied()
                            .filter(|i| !companions.contains_key(i))
                            .collect::<Vec<_>>(),
                    )
                } else {
                    std::borrow::Cow::Borrowed(s.members.as_slice())
                };
                if let Some(g) = self.edited_choice(&members, choice) {
                    picks.insert(s.key.clone(), g);
                    for &i in &s.members {
                        if let Some(home) = companions.remove(&i) {
                            self.reads[i].attached = false;
                            moves.insert(i, home.clone());
                        }
                    }
                } else if picks.remove(&s.key).is_some() {
                    released.insert(s.key.clone());
                    for &i in &s.members {
                        if !edits.moved.contains(&i) {
                            if let Some(home) = self.origins.remove(&i) {
                                released.insert(home.clone());
                                moves.insert(i, home);
                            }
                        }
                    }
                }
            }
            changed = moves.values().cloned().collect();
            relocate(sets, files, inputs.registry.alias_table(), &moves, None);
        }
        self.chosen = after;
        if !self.rules.extras.is_empty() {
            // An explicit move keeps its destination. A group that no
            // longer fits gives its natural extras back to the set.
            for &i in &edits.moved {
                self.reads[i].attached = true;
            }
            let mut moves = BTreeMap::new();
            self.attach(sets, files, &mut moves);
            relocate(sets, files, inputs.registry.alias_table(), &moves, None);
        }
        released
    }

    pub(crate) fn finish(
        self,
        sets: &mut [TextureSet],
        files: &mut [InputFile],
        explicit: &BTreeMap<String, SetShader>,
        typed: &mut BTreeSet<usize>,
        req: &crate::api::BatchRequest,
    ) -> Option<Arc<Groups>> {
        // A pack's ingredients have different names from its output. Only our
        // own unchanged bytes may yield to those images on a second walk.
        let records = std::cell::LazyCell::new(|| {
            crate::manifest::Manifest::at(&req.output_root)
                .read()
                .unwrap_or_default()
        });
        let previous_pack = |f: &InputFile| {
            f.kind == InputKind::Dds
                && group::fold(&f.path) == group::fold(&f.output)
                && crate::manifest::planned_record(&records, req, &f.path).is_some_and(|r| {
                    r.sources
                        .iter()
                        .any(|s| s.role == Some(crate::config::RawMap::Ingredient))
                        && crate::manifest::sha256_file(&f.path)
                            .is_ok_and(|sha| r.wrote(&f.path, &sha))
                })
        };
        let mut result = Groups::default();
        for set in sets.iter_mut() {
            let selected = self.chosen.get(&set.key).copied();
            let group = selected.map(|g| &self.rules.groups[g]);
            let mut present = BTreeSet::new();
            let mut extra_members = Vec::new();
            let declared = if let Some(group) = group {
                group.slots.clone()
            } else {
                if self.rules.extras.is_empty() {
                    continue;
                }
                for &i in &set.members {
                    if let Some(Ending::Slot(n) | Ending::From(_, n)) =
                        self.reads[i].extra.filter(|_| self.reads[i].attached)
                    {
                        extra_members.push(i);
                        result.extra_paths.insert(files[i].path.clone(), n);
                        present.insert(n);
                    }
                }
                if present.is_empty() {
                    continue;
                }
                self.rules.extras.clone()
            };
            let name = group.map_or("This set", |g| g.name.as_str());
            let mut choice = Bindings {
                declared,
                extra_members,
                slots: Arc::default(),
                loose: BTreeMap::new(),
                recipes: Vec::new(),
                warnings: vec![],
            };
            let mut filled: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for &i in &set.members {
                let r = &self.reads[i];
                if self.skipped(selected, i, &set.members, &[]) {
                    continue;
                }
                let end = if let Some(g) = selected {
                    r.slots
                        .get(&g)
                        .copied()
                        .or_else(|| self.slot(g, i).map(Ending::Slot))
                } else if let Some(end) = r.extra.filter(|_| r.attached) {
                    Some(end)
                } else {
                    continue;
                };
                let f = &mut files[i];
                if let Some(Ending::From(from, _)) = end {
                    result.ingredients.insert(i, Ingredient::Unused);
                    if let Some(prev) = choice.loose.insert(from, i) {
                        result.duplicates.extend([prev, i]);
                        choice.warnings.push(Warning::new(
                            Code::InDuplicate,
                            format!(
                                "{} has two sources for {from}. Move or exclude {} or {}.",
                                name,
                                files[prev].rel.display(),
                                files[i].rel.display()
                            ),
                        ));
                    }
                } else if let Some(Ending::Slot(n)) = end {
                    let slot = &choice.declared[n];
                    if r.ingredient {
                        typed.insert(i);
                    }
                    filled.entry(n).or_default().push(i);
                    Arc::make_mut(&mut choice.slots).insert(f.path.clone(), n);
                    let stem = f.rel.file_stem().unwrap_or_default().to_string_lossy();
                    f.output.set_file_name(format!(
                        "{}{}.dds",
                        &stem[..stem.len() - slot.suffix.len()],
                        slot.suffix
                    ));
                } else if let Some(group) = group.filter(|_| !r.ingredient) {
                    let member = f.rel.file_name().unwrap_or_default().to_string_lossy();
                    choice.warnings.push(
                        Warning::new(
                            Code::ShaderExtraMap,
                            format!(
                                "{} does not use {}. The file is still converted.",
                                name,
                                f.rel.display()
                            ),
                        )
                        .with_data(serde_json::json!({"member":member,"shader":group.id.as_ref()})),
                    );
                }
            }
            // Only present extra slots need checking. Groups also report absent required slots.
            let all = if group.is_some() {
                choice.declared.len()
            } else {
                0
            };
            for i in (0..all).chain(present) {
                let slot = &choice.declared[i];
                let label = if slot.suffix.is_empty() {
                    "the bare file"
                } else {
                    &slot.suffix
                };
                let mut sources: Vec<_> = slot
                    .ingredients()
                    .filter_map(|f| choice.loose.get(f).copied())
                    .collect();
                if !sources.is_empty() {
                    if let Some(ids) = filled.get_mut(&i) {
                        ids.retain(|&id| !previous_pack(&files[id]));
                    }
                    if filled.get(&i).is_none_or(Vec::is_empty) {
                        if sources.iter().all(|i| !result.duplicates.contains(i)) {
                            choice.recipes.push(i);
                            for &source in &sources {
                                result.ingredients.insert(source, Ingredient::Packed);
                            }
                        }
                        continue;
                    }
                    sources.sort_unstable();
                    sources.dedup();
                    let names = sources
                        .iter()
                        .map(|&n| files[n].rel.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join(", ");
                    choice.warnings.push(Warning::new(
                        Code::PackUnusedInput,
                        format!("Using the ready-made {label} file instead of packing {names}."),
                    ));
                }
                match filled.get(&i) {
                    None if slot.required => {
                        let group = group.expect("only group slots are required");
                        choice.warnings.push(
                            Warning::new(
                                Code::ShaderMissingMap,
                                format!(
                                    "{} needs {label}. Add the map or choose another shader.",
                                    group.name
                                ),
                            )
                            .with_data(
                                serde_json::json!({"group_slot":i,"shader":group.id.as_ref()}),
                            ),
                        )
                    }
                    Some(ids) if ids.len() > 1 => {
                        let paths = ids
                            .iter()
                            .map(|&i| files[i].rel.to_string_lossy())
                            .collect::<Vec<_>>()
                            .join(", ");
                        choice.warnings.push(Warning::new(
                            Code::InDuplicate,
                            format!(
                                "{} has more than one file for {label}: {paths}. Move or exclude one.",
                                name
                            ),
                        ));
                        result.duplicates.extend(ids);
                    }
                    _ => {}
                }
            }
            choice
                .recipes
                .sort_unstable_by_key(|&i| &choice.declared[i].suffix);
            let Some(group) = group else {
                result.extras.insert(set.key.clone(), choice);
                continue;
            };
            restore_suffixes(files, set, &choice);
            set.suffixes.extend(choice.recipes.iter().filter_map(|&i| {
                group.slots[i]
                    .suffix
                    .strip_prefix('_')
                    .map(str::to_ascii_lowercase)
            }));
            let provenance = if explicit.contains_key(&set.key) {
                ShaderOrigin::Set
            } else {
                ShaderOrigin::Auto(AutoRule::Group)
            };
            result.by_key.insert(
                set.key.clone(),
                Selection {
                    pick: ShaderPick {
                        shader: SetShader::Group(group.id.clone()),
                        provenance,
                        wanted: None,
                    },
                    group: group.clone(),
                    maps: choice,
                },
            );
        }
        if !result.ingredients.is_empty() {
            for set in sets {
                set.shares.retain(|i| !result.ingredients.contains_key(i));
            }
        }
        (!result.by_key.is_empty() || !result.extras.is_empty()).then(|| Arc::new(result))
    }
}

impl Groups {
    pub(crate) fn slots(&self, key: &str) -> Option<&Arc<HashMap<PathBuf, usize>>> {
        self.by_key
            .get(key)
            .map(|s| &s.maps)
            .or_else(|| self.extras.get(key))
            .map(|b| &b.slots)
    }
}

fn relocate(
    sets: &mut Vec<TextureSet>,
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    moves: &BTreeMap<usize, String>,
    mut origins: Option<&mut BTreeMap<usize, String>>,
) {
    if moves.is_empty() {
        return;
    }
    let mut incoming = BTreeMap::<String, Vec<usize>>::new();
    for (&i, key) in moves {
        incoming.entry(key.clone()).or_default().push(i);
    }
    for s in sets.iter_mut() {
        let old = s.members.len();
        s.members.retain(|i| {
            if !moves.contains_key(i) {
                return true;
            }
            if let Some(origins) = origins.as_deref_mut() {
                origins.insert(*i, s.key.clone());
            }
            false
        });
        if let Some(extra) = incoming.remove(&s.key) {
            s.members.extend(extra);
        } else if old == s.members.len() {
            continue;
        }
        crate::sets::refresh(s, files, aliases);
    }
    sets.retain(|s| !s.members.is_empty());
    for (key, members) in incoming {
        let mut set = empty(&key);
        set.members = members;
        crate::sets::refresh(&mut set, files, aliases);
        sets.push(set);
    }
    sets.sort_by(|a, b| a.key.cmp(&b.key));
}

fn restore_suffixes(files: &[InputFile], set: &mut TextureSet, choice: &Bindings) {
    set.suffixes = set
        .members
        .iter()
        .filter_map(|&i| {
            choice
                .slot(&files[i])?
                .suffix
                .strip_prefix('_')
                .map(str::to_ascii_lowercase)
        })
        .collect();
}

#[cfg(feature = "test-hooks")]
impl TargetRules {
    /// Run just the membership pass over already discovered inputs for the allocation budget.
    pub fn measure_grouping(
        &self,
        req: &crate::api::BatchRequest,
        registry: &crate::presets::PresetRegistry,
        files: &mut [InputFile],
    ) -> usize {
        crate::api::group_files(
            &GroupInputs {
                req,
                target: self.base,
                rules: Some(self),
                registry,
                preset_id: crate::presets::default_preset_for(self.base),
                user_config: None,
                project_config: None,
                scope_root: None,
                no_set: &crate::sets::no_set_paths(files, None, &req.set_edits),
            },
            files,
        )
        .unwrap()
        .sets
        .len()
    }
}
