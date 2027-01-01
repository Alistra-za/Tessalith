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
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Groups {
    by_key: HashMap<String, Selection>,
    protected: HashSet<String>,
    pub(crate) duplicates: BTreeSet<usize>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Selection {
    pub(crate) pick: ShaderPick,
    pub(crate) warnings: Vec<Warning>,
    pub(crate) group: Arc<Group>,
    slots: HashMap<PathBuf, usize>,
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

struct Reading {
    key: String,
    end: String,
    new: bool,
    ingredient: bool,
    ignore: bool,
}

impl TargetRules {
    // Keep the same reading of endings for planning, standalone validation and the window.
    pub(crate) fn index_groups(&mut self) {
        if self.groups.is_empty() {
            return;
        }
        visit!(GroupIndexes, 1);
        for (g, group) in self.groups.iter().enumerate() {
            for (slot, s) in group.slots.iter().enumerate() {
                self.endings
                    .entry(s.suffix.to_ascii_lowercase())
                    .or_default()
                    .insert(g, slot);
            }
        }
    }

    pub fn group(&self, id: &str) -> Option<&Arc<Group>> {
        self.groups.get(*self.group_ids.get(id)?)
    }
    fn cut(&self, lower: &str) -> Option<usize> {
        lower
            .match_indices('_')
            .map(|(i, _)| i)
            .find(|&i| i > 0 && self.endings.contains_key(&lower[i..]))
    }
    fn slots_for(
        &self,
        stem: &str,
        aliases: &BTreeMap<String, String>,
    ) -> Option<&BTreeMap<usize, usize>> {
        if self.groups.is_empty() {
            return None;
        }
        let lower = stem.to_ascii_lowercase();
        if let Some(at) = self.cut(&lower) {
            return self.endings.get(&lower[at..]);
        }
        // A built-in ending which no group mentions is not a bare file.
        if group::split_suffix_with(stem, aliases).base.len() != stem.len()
            || group::split_detail(stem).is_some()
            || lower.ends_with("_wet")
        {
            return None;
        }
        self.endings.get("")
    }

    pub fn group_slot(
        &self,
        id: &str,
        stem: &str,
        aliases: &BTreeMap<String, String>,
    ) -> Option<usize> {
        self.slots_for(stem, aliases)?
            .get(self.group_ids.get(id)?)
            .copied()
    }

    /// All readings of the longest matching slot, in file order.
    pub fn group_types(&self, stem: &str) -> impl Iterator<Item = crate::config::Subtype> + '_ {
        self.slots_for(stem, &BTreeMap::new())
            .into_iter()
            .flatten()
            .map(|(&g, &i)| self.groups[g].slots[i].st)
    }

    fn read(&self, f: &InputFile, ordinary: &str, aliases: &BTreeMap<String, String>) -> Reading {
        visit!(GroupEndings, 1);
        let stem = f.rel.file_stem().unwrap_or_default().to_string_lossy();
        let lower = stem.to_ascii_lowercase();
        let split = group::split_suffix_with(&stem, aliases);
        let detail = group::split_detail(&stem);
        let known = split.base.len() != stem.len() || detail.is_some() || lower.ends_with("_wet");
        // The first matching underscore leaves the longest ending. A slot cannot consume the whole stem.
        let cut = self.cut(&lower);
        let (key, end) = if let Some(at) = cut {
            let dir = f.output.parent().map(group::fold).unwrap_or_default();
            (
                group::join_key(&dir, &stem[..at].to_lowercase()),
                lower[at..].to_owned(),
            )
        } else {
            // The ordinary grouper may already have joined _detail or _detailnorm.
            let base_len = detail
                .filter(|d| ordinary.rsplit('/').next() == Some(&d.base.to_lowercase()))
                .map_or(split.base.len(), |d| d.base.len());
            (ordinary.to_owned(), lower[base_len..].to_owned())
        };
        Reading {
            key,
            end,
            new: cut.is_some() && !known,
            ingredient: false,
            ignore: false,
        }
    }

    fn slot(&self, g: usize, r: &Reading) -> Option<usize> {
        if r.ignore {
            return None;
        }
        self.endings.get(&r.end)?.get(&g).copied()
    }

    fn fits(&self, g: usize, members: &[usize], reads: &[Reading]) -> bool {
        let mut filled = BTreeSet::new();
        for &i in members {
            let r = &reads[i];
            if let Some(slot) = self.slot(g, r) {
                filled.insert(slot);
            } else if !r.ignore && !r.ingredient {
                return false;
            }
        }
        self.groups[g]
            .slots
            .iter()
            .enumerate()
            .all(|(i, s)| !s.required || filled.contains(&i))
    }

    fn choose(
        &self,
        set: &TextureSet,
        explicit: Option<&SetShader>,
        reads: &[Reading],
    ) -> Option<(usize, ShaderOrigin)> {
        match explicit {
            Some(SetShader::Builtin(_)) => None,
            Some(SetShader::Group(id)) => {
                Some((*self.group_ids.get(id.as_ref())?, ShaderOrigin::Set))
            }
            None => {
                let seed = set
                    .members
                    .iter()
                    .map(|&i| &reads[i])
                    .find(|r| r.new && !r.ignore)?;
                let mut matches = self
                    .endings
                    .get(&seed.end)?
                    .keys()
                    .copied()
                    .filter(|&g| self.fits(g, &set.members, reads));
                let g = matches.next()?;
                matches
                    .next()
                    .is_none()
                    .then_some((g, ShaderOrigin::Auto(AutoRule::Group)))
            }
        }
    }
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

impl Groups {
    pub(crate) fn protected(&self, key: &str) -> bool {
        self.protected.contains(key)
    }

    pub(crate) fn select(
        inputs: &GroupInputs,
        files: &mut [InputFile],
        sets: &mut Vec<TextureSet>,
        hand: &[Option<HelperRole>],
        typed: &BTreeSet<usize>,
    ) -> Option<Arc<Self>> {
        let rules = inputs.rules.filter(|r| !r.groups.is_empty())?;
        let req = inputs.req;
        let aliases = inputs.registry.alias_table();
        let index = rules;
        let mut original = vec![""; files.len()];
        for s in sets.iter() {
            for &i in &s.members {
                original[i] = &s.key;
            }
        }
        let fixed = pre_edit_shaders(req, sets);
        // A declared slot keeps the input stem even when an exporter name like _normalgl
        // would normally write _n. Its own earlier output must not fill a second slot.
        let mut outputs = HashSet::new();
        let mut proposed = BTreeMap::new();
        let mut reads = Vec::with_capacity(files.len());
        for (i, f) in files.iter().enumerate() {
            let mut r = index.read(f, original[i], aliases);
            if r.key != original[i] && fixed.contains_key(original[i]) {
                original[i].clone_into(&mut r.key);
                r.new = false;
            }
            r.ingredient = !typed.contains(&i) && crate::pack::plan::raw_role(f).is_some();
            r.ignore = matches!(hand[i], Some(HelperRole::Raw(_)));
            if f.kind.is_image() && !r.ignore {
                let name = f.rel.with_extension("dds");
                let destination = f
                    .output
                    .with_file_name(name.file_name().unwrap_or_default());
                outputs.insert(group::fold(&destination));
            }
            proposed
                .entry(r.key.clone())
                .or_insert_with(|| empty(&r.key))
                .members
                .push(i);
            reads.push(r);
        }
        for (f, r) in files.iter().zip(&mut reads) {
            if f.kind == InputKind::Dds && outputs.contains(&group::fold(&f.path)) {
                r.ignore = true;
            }
        }
        // A move can complete a group or disqualify it. Test the projected membership before
        // changing any of the automatic sets used by the ordinary planner.
        let mut trial: Vec<_> = proposed.into_values().collect();
        crate::sets::apply_set_edits(
            &mut trial,
            files,
            inputs.scope_root,
            &req.output_root,
            aliases,
            &req.set_edits,
        );
        let (choices, _) = explicit_shaders(req, &trial);
        let mut result = Self::default();
        let mut selected = HashSet::new();
        let mut claims = BTreeMap::new();
        for set in trial {
            let Some((g, provenance)) = index.choose(&set, choices.get(&set.key), &reads) else {
                continue;
            };
            let group = &rules.groups[g];
            let mut choice = Selection {
                pick: ShaderPick {
                    shader: SetShader::Group(group.id.clone()),
                    provenance,
                    wanted: None,
                },
                group: group.clone(),
                slots: HashMap::new(),
                warnings: vec![],
            };
            let mut filled: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for &i in &set.members {
                let r = &reads[i];
                // A hand pick can lack a map, but it cannot claim another group's extension.
                if r.new
                    && r.key != original[i]
                    && r.key == set.key
                    && !index.endings[&r.end].contains_key(&g)
                {
                    continue;
                }
                let f = &mut files[i];
                selected.insert(i);
                result.protected.insert(r.key.clone());
                let before = claims.entry(r.key.clone()).or_insert_with(|| empty(&r.key));
                before.members.push(i);
                if let Some(n) = index.slot(g, r) {
                    let slot = &group.slots[n];
                    filled.entry(n).or_default().push(i);
                    choice.slots.insert(f.path.clone(), n);
                    if !slot.suffix.is_empty() {
                        before.suffixes.insert(r.end[1..].to_owned());
                    }
                    let stem = f.rel.file_stem().unwrap_or_default().to_string_lossy();
                    f.output.set_file_name(format!(
                        "{}{}.dds",
                        &stem[..stem.len() - r.end.len()],
                        slot.suffix
                    ));
                } else if !r.ignore && !r.ingredient {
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
            result.by_key.insert(set.key, choice);
        }
        if result.by_key.is_empty() {
            return None;
        }
        let mut kept = BTreeMap::new();
        for mut s in sets.drain(..) {
            let len = s.members.len();
            s.members.retain(|i| !selected.contains(i));
            if s.members.is_empty() {
                continue;
            }
            if len != s.members.len() {
                s.suffixes = s
                    .members
                    .iter()
                    .filter_map(|&i| {
                        let stem = files[i].rel.file_stem()?.to_string_lossy();
                        group::member_split(&stem, &s, aliases).suffix
                    })
                    .collect();
            }
            kept.insert(s.key.clone(), s);
        }
        for (key, mut set) in claims {
            if let Some(other) = kept.remove(&key) {
                set.members.extend(other.members);
                set.suffixes.extend(other.suffixes);
            }
            set.members.sort_unstable();
            kept.insert(key, set);
        }
        *sets = kept.into_values().collect();
        Some(Arc::new(result))
    }
}

pub(crate) fn restore_suffixes(files: &[InputFile], set: &mut TextureSet, choice: &Selection) {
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
