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
    pub(crate) duplicates: BTreeSet<usize>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Selection {
    pub(crate) pick: ShaderPick,
    pub(crate) warnings: Vec<Warning>,
    pub(crate) group: Arc<Group>,
    slots: Arc<HashMap<PathBuf, usize>>,
}

impl Selection {
    pub(crate) fn slot(&self, f: &InputFile) -> Option<&Slot> {
        self.slots.get(&f.path).map(|&i| &self.group.slots[i])
    }
}

impl FileScopes {
    pub(crate) fn group(&self, key: &str) -> Option<&Selection> {
        self.groups.as_ref()?.by_key.get(key)
    }
}

type Matches = BTreeMap<usize, usize>;

#[derive(Default)]
struct Reading {
    // One longest match per group. A bare slot never proposes a join.
    slots: Matches,
    bare: bool,
    new: bool,
    ingredient: bool,
    ignore: bool,
    writers: Vec<usize>,
}

impl TargetRules {
    pub(crate) fn index_groups(&mut self) {
        if self.groups.is_empty() {
            return;
        }
        visit!(GroupIndexes, 1);
        let mut endings = BTreeMap::<String, Matches>::new();
        for (g, group) in self.groups.iter().enumerate() {
            for (slot, s) in group.slots.iter().enumerate() {
                endings
                    .entry(s.suffix.to_ascii_lowercase())
                    .or_default()
                    .insert(g, slot);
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

    fn longest(&self, stem: &str) -> Matches {
        let mut slots = Matches::new();
        for matches in self.endings_for(stem.as_bytes()) {
            for (&g, &slot) in matches {
                slots.entry(g).or_insert(slot);
            }
        }
        slots
    }

    fn slot_index(&self, g: usize, slots: &Matches, bare: bool) -> Option<usize> {
        slots.get(&g).copied().or_else(|| {
            if bare {
                self.ending(b"")?.get(&g).copied()
            } else {
                None
            }
        })
    }

    /// Read a prospective member. Existing cards use the slots recorded by the plan.
    pub fn group_slot(
        &self,
        id: &str,
        stem: &str,
        aliases: &BTreeMap<String, String>,
    ) -> Option<usize> {
        let g = *self.group_ids.get(id)?;
        self.slot_index(g, &self.longest(stem), bare_name(stem, aliases))
    }

    /// With no set to disambiguate it, ask each group for its own reading.
    pub fn group_types(&self, stem: &str) -> impl Iterator<Item = crate::config::Subtype> + '_ {
        let slots = self.longest(stem);
        let bare = bare_name(stem, &BTreeMap::new());
        self.groups
            .iter()
            .enumerate()
            .filter_map(move |(g, group)| Some(group.slots[self.slot_index(g, &slots, bare)?].st))
    }
}

fn bare_name(stem: &str, aliases: &BTreeMap<String, String>) -> bool {
    group::split_suffix_with(stem, aliases).base.len() == stem.len() && !special(stem.as_bytes())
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
            && std::str::from_utf8(stem)
                .is_ok_and(|name| name.chars().flat_map(char::to_lowercase).eq(base.chars())))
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
    chosen: BTreeMap<String, usize>,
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
        let rules = inputs.rules.filter(|r| !r.groups.is_empty())?;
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
                    ordinary_base(&s.key, stem)
                        && !special(stem)
                        && rules.endings_for(stem).next().is_some()
                })
            })
        {
            visit!(GroupEndings, files.len());
            return None;
        }
        let mut reads: Vec<Reading> = (0..files.len()).map(|_| Reading::default()).collect();
        let mut offers = BTreeMap::<String, BTreeMap<usize, Vec<usize>>>::new();
        let mut fixed = pre_edit_shaders(req, sets);
        let mut origins = BTreeMap::new();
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
                r.slots = rules.longest(&stem);
                r.bare = ordinary_base(&set.key, stem.as_bytes())
                    && group::cut_tail(&stem, "wet").is_none();
                r.new = r.bare && !special(stem.as_bytes()) && !r.slots.is_empty();
                if fixed.contains_key(&set.key) {
                    continue;
                }
                if r.slots.is_empty() {
                    continue;
                }
                let dir = set.key.rsplit_once('/').map_or("", |(dir, _)| dir);
                for (&g, &slot) in &r.slots {
                    let n = rules.groups[g].slots[slot].suffix.len();
                    let key = group::join_key(dir, &stem[..stem.len() - n].to_lowercase());
                    if key != set.key {
                        offers.entry(key).or_default().entry(g).or_default().push(i);
                        if !req.set_edits.is_empty() {
                            origins.entry(i).or_insert_with(|| set.key.clone());
                        }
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
            chosen: BTreeMap::new(),
            origins,
        };
        let mut moves = BTreeMap::new();
        // A hand pick gets first choice of its own endings. Two different
        // stems can otherwise offer the same file (rock_detail_p).
        for (key, shader) in &fixed {
            let SetShader::Group(id) = shader else {
                continue;
            };
            let Some(&g) = rules.group_ids.get(id.as_ref()) else {
                continue;
            };
            this.chosen.insert(key.clone(), g);
            if let Some(extra) = offers.get(key).and_then(|by_group| by_group.get(&g)) {
                for &i in extra {
                    moves.entry(i).or_insert_with(|| key.clone());
                }
            }
        }
        for (key, by_group) in offers {
            if fixed.contains_key(&key) {
                continue;
            }
            let own = sets
                .binary_search_by(|s| s.key.cmp(&key))
                .ok()
                .map_or(&[][..], |p| sets[p].members.as_slice());
            if own.iter().any(|i| moves.contains_key(i)) {
                continue;
            }
            let mut fits = by_group.iter().filter(|(g, extra)| {
                extra.iter().all(|i| !moves.contains_key(i)) && this.fits(**g, own, extra)
            });
            let Some((&g, extra)) = fits.next() else {
                continue;
            };
            if fits.next().is_some() {
                continue;
            }
            for &i in extra {
                moves.insert(i, key.clone());
            }
            this.chosen.insert(key, g);
        }
        this.origins.retain(|i, _| moves.contains_key(i));
        relocate(sets, files, inputs.registry.alias_table(), moves);
        Some(this)
    }

    pub(crate) fn contains(&self, key: &str) -> bool {
        self.chosen.contains_key(key)
    }

    fn slot(&self, g: usize, i: usize) -> Option<usize> {
        let r = &self.reads[i];
        self.rules.slot_index(g, &r.slots, r.bare)
    }

    fn skipped(&self, g: usize, i: usize, own: &[usize], incoming: &[usize]) -> bool {
        let r = &self.reads[i];
        r.ignore
            || r.writers.iter().any(|&w| {
                (own.contains(&w) || incoming.contains(&w))
                    && (!self.reads[w].ingredient || self.slot(g, w).is_some())
            })
    }

    fn fits(&self, g: usize, own: &[usize], incoming: &[usize]) -> bool {
        let mut filled = BTreeSet::new();
        let mut seed = false;
        for &i in own.iter().chain(incoming) {
            if self.skipped(g, i, own, incoming) {
                continue;
            }
            let r = &self.reads[i];
            if let Some(n) = self.slot(g, i) {
                filled.insert(n);
                seed |= r.new && r.slots.contains_key(&g);
            } else if !r.ingredient {
                return false;
            }
        }
        seed && self.rules.groups[g]
            .slots
            .iter()
            .enumerate()
            .all(|(n, s)| !s.required || filled.contains(&n))
    }

    // After an edit, the members the user put together can have unrelated stems.
    // Match those members directly, including sets that only existed after a rename.
    fn edited_choice(&self, set: &TextureSet, explicit: Option<&SetShader>) -> Option<usize> {
        match explicit {
            Some(SetShader::Builtin(_)) => None,
            Some(SetShader::Group(id)) => self.rules.group_ids.get(id.as_ref()).copied(),
            None => {
                let possible = set
                    .members
                    .iter()
                    .filter_map(|&i| self.reads[i].new.then_some(&self.reads[i].slots))
                    .flat_map(|slots| slots.keys().copied())
                    .collect::<BTreeSet<_>>();
                let mut fits = possible
                    .into_iter()
                    .filter(|&g| self.fits(g, &set.members, &[]));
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
        edits: &crate::sets::Changes,
    ) -> BTreeSet<String> {
        let (choices, _) = explicit_shaders(inputs.req, sets);
        let mut moves = BTreeMap::new();
        let mut released = BTreeSet::new();
        for (from, to) in &edits.renames {
            if let Some(g) = self.chosen.remove(from) {
                self.chosen.insert(to.clone(), g);
            }
        }
        for set in sets.iter() {
            if !edits.touched.contains(&set.key) {
                continue;
            }
            if let Some(g) = self.edited_choice(set, choices.get(&set.key)) {
                self.chosen.insert(set.key.clone(), g);
            } else if self.chosen.remove(&set.key).is_some() {
                released.insert(set.key.clone());
                for i in &set.members {
                    if let Some(key) = self.origins.get(i).filter(|_| !edits.moved.contains(i)) {
                        moves.insert(*i, key.clone());
                        released.insert(key.clone());
                    }
                }
            }
        }
        relocate(sets, files, inputs.registry.alias_table(), moves);
        released
    }

    pub(crate) fn finish(
        self,
        sets: &mut [TextureSet],
        files: &mut [InputFile],
        explicit: &BTreeMap<String, SetShader>,
        typed: &mut BTreeSet<usize>,
    ) -> Option<Arc<Groups>> {
        let mut result = Groups::default();
        for set in sets {
            let Some(&g) = self.chosen.get(&set.key) else {
                continue;
            };
            let provenance = if explicit.contains_key(&set.key) {
                ShaderOrigin::Set
            } else {
                ShaderOrigin::Auto(AutoRule::Group)
            };
            let group = &self.rules.groups[g];
            let mut choice = Selection {
                pick: ShaderPick {
                    shader: SetShader::Group(group.id.clone()),
                    provenance,
                    wanted: None,
                },
                group: group.clone(),
                slots: Arc::default(),
                warnings: vec![],
            };
            let mut filled: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for &i in &set.members {
                if self.skipped(g, i, &set.members, &[]) {
                    continue;
                }
                let r = &self.reads[i];
                let f = &mut files[i];
                if let Some(n) = self.slot(g, i) {
                    let slot = &group.slots[n];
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
                } else if !r.ingredient {
                    let member = f.rel.file_name().unwrap_or_default().to_string_lossy();
                    choice.warnings.push(
                        Warning::new(
                            Code::ShaderExtraMap,
                            format!(
                                "{} does not use {}. The file is still converted.",
                                group.name,
                                f.rel.display()
                            ),
                        )
                        .with_data(serde_json::json!({"member":member,"shader":group.id.as_ref()})),
                    );
                }
            }
            for (i, slot) in group.slots.iter().enumerate() {
                let label = if slot.suffix.is_empty() {
                    "the bare file"
                } else {
                    &slot.suffix
                };
                match filled.get(&i) {
                    None if slot.required => choice.warnings.push(
                        Warning::new(
                            Code::ShaderMissingMap,
                            format!(
                                "{} needs {label}. Add the map or choose another shader.",
                                group.name
                            ),
                        )
                        .with_data(serde_json::json!({"group_slot":i,"shader":group.id.as_ref()})),
                    ),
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
                                group.name
                            ),
                        ));
                        result.duplicates.extend(ids);
                    }
                    _ => {}
                }
            }
            restore_suffixes(files, set, &choice);
            result.by_key.insert(set.key.clone(), choice);
        }
        (!result.by_key.is_empty()).then(|| Arc::new(result))
    }
}

impl Groups {
    pub(crate) fn slots(&self, key: &str) -> Option<&Arc<HashMap<PathBuf, usize>>> {
        Some(&self.by_key.get(key)?.slots)
    }
}

fn relocate(
    sets: &mut Vec<TextureSet>,
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    moves: BTreeMap<usize, String>,
) {
    if moves.is_empty() {
        return;
    }
    let mut incoming = BTreeMap::<String, Vec<usize>>::new();
    for (&i, key) in &moves {
        incoming.entry(key.clone()).or_default().push(i);
    }
    for s in sets.iter_mut() {
        let old = s.members.len();
        s.members.retain(|i| !moves.contains_key(i));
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

fn restore_suffixes(files: &[InputFile], set: &mut TextureSet, choice: &Selection) {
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
