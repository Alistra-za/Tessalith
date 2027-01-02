//! Note DY17: the helper panel's edits. Each writes one `helper.*` selector of the helper file's own `[files]` entry in
//! `sdc.toml` as one undo step, then plans again; a read-only `sdc.toml` takes none (`AppModel::edit`). Note HN: it
//! also holds the read-only dock mapping (which chip and channel a fill lands on).
use super::sets::{SetView, SlotKind, Tails};
use super::shared_alpha::{input_matches, InputMatch};
use super::AppModel;
use crate::project::ProjectDoc;
use engine::config::{RawMap, Target};
use engine::helper::report::HelperReport;
use engine::helper::{FillTarget, HelperRead, HelperRole};
use engine::helper::{FILLS_FIELD, INVERT_FIELD, READ_FIELD, ROLE_FIELD};
use engine::policy::ResolvedJob;
use engine::shader::Shader;
use serde_json::{json, Value};
use std::path::Path;

/// The role whose file is packed into the set's normal (Note PP).
pub const HAIR_FLOW: HelperRole = HelperRole::Raw(RawMap::HairFlow);

/// The flow file packed into the job's normal (Note PP); `None` for every other job, a hand-picked Hair normal + flow
/// included.
pub fn packed_flow(job: &ResolvedJob) -> Option<&Path> {
    let fill = job.fill.as_ref().filter(|f| f.two_channel())?;
    Some(&fill.source.path)
}

/// Whether the set's shader pick is Hair.
pub(super) fn is_hair(v: &SetView) -> bool {
    v.shader.as_ref().is_some_and(|p| p.shader == Shader::Hair)
}

/// The set's base name that a fill target with no output is filed under.
pub fn set_base(h: &HelperReport) -> String {
    Path::new(&h.set_key)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// A fill as the user reads it, the same on the badge, the panel and the Textures row: the chip and channel it
/// writes ("RMAOS R", "CNR alpha", "D alpha"). Note HP.
pub fn fill_text(t: FillTarget) -> String {
    use engine::helper::AlphaTarget as A;
    match t {
        FillTarget::Alpha(a) => {
            let chip = match a {
                A::Diffuse => "D",
                A::N => "N",
                A::F => "F",
                A::S => "S",
                A::Cnr => "CNR",
            };
            format!("{chip} alpha")
        }
        FillTarget::NormalFlow => format!("N {}", fill_channel(t)),
        FillTarget::Packed { suffix, .. } => {
            format!("{} {}", suffix.to_uppercase(), fill_channel(t))
        }
    }
}

/// The file a fill target lands in: the stem of the planned output that ends in the target's suffix (so it matches
/// the `Show …` button), else the outputs' (or the set's) base name plus the suffix when the target did not land.
pub fn target_file(h: &HelperReport, t: FillTarget, tails: Tails) -> String {
    use engine::helper::AlphaTarget as A;
    let suffix = match t {
        FillTarget::Alpha(A::Diffuse) => None,
        FillTarget::Alpha(A::N) | FillTarget::NormalFlow => Some("n"),
        FillTarget::Alpha(A::F) => Some("f"),
        FillTarget::Alpha(A::S) => Some("s"),
        FillTarget::Alpha(A::Cnr) => Some("cnr"),
        FillTarget::Packed { suffix, .. } => Some(suffix),
    };
    let stems = || h.outputs.iter().filter_map(|o| o.file_stem()?.to_str());
    let named = suffix
        .map(|s| format!("_{s}"))
        .and_then(|tail| stems().find_map(|s| s.strip_suffix(tail.as_str())));
    // A target with no output (or the colour one, which has no suffix) takes any output's base name, so a renamed
    // set reads `steel` beside the rows that read `steel_rmaos R`.
    let any = || {
        stems().next().map(|s| {
            // Planned output stems are already canonical: no aliases to read.
            let tail = super::sets::member_tail(s, tails, &std::collections::BTreeMap::new()).len();
            &s[..s.len() - tail]
        })
    };
    let base = set_base(h);
    let base = named.or_else(any).unwrap_or(&base);
    match suffix {
        Some(s) => format!("{base}_{s}"),
        None => base.to_string(),
    }
}

/// Note HN: the slot chip a fill target lands on. A `_m` target has no chip (CD8).
pub fn fill_slot(t: FillTarget) -> Option<SlotKind> {
    use engine::helper::AlphaTarget as A;
    match t {
        FillTarget::Alpha(A::Diffuse) => Some(SlotKind::Diffuse),
        FillTarget::Alpha(A::N) | FillTarget::NormalFlow => Some(SlotKind::Normal),
        FillTarget::Alpha(A::F) => Some(SlotKind::Fuzz),
        FillTarget::Alpha(A::S) => Some(SlotKind::Subsurface),
        FillTarget::Alpha(A::Cnr) => Some(SlotKind::Coat),
        FillTarget::Packed { suffix, .. } => match suffix {
            "rmaos" | "rfaos" => Some(SlotKind::Rmaos),
            "p" => Some(SlotKind::Height),
            _ => None,
        },
    }
}

/// The channel a fill target writes: `alpha`, `blue + alpha` or `R`/`G`/`B`/`A`.
pub fn fill_channel(t: FillTarget) -> &'static str {
    match t {
        FillTarget::Alpha(_) => "alpha",
        FillTarget::NormalFlow => "blue + alpha",
        FillTarget::Packed { channel, .. } => {
            debug_assert!(channel < 4, "a packed channel is 0..=3, got {channel}");
            // the clamp keeps a release build from indexing past A
            ["R", "G", "B", "A"][usize::from(channel.min(3))]
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DockTarget {
    Helper(FillTarget),
    File(&'static str, &'static str),
}

impl DockTarget {
    pub fn text(self) -> String {
        match self {
            Self::Helper(t) => fill_text(t),
            Self::File(name, lanes) => format!("{name} {lanes}"),
        }
    }
}

/// One source on a slot chip. A packed vector uses one badge for both components.
#[derive(Debug, Clone, PartialEq)]
pub struct Docked {
    /// The helper's item key.
    pub helper: String,
    pub slot: SlotKind,
    pub channel: &'static str,
    /// The fill itself, for its wording (`fill_text`).
    pub target: DockTarget,
}

/// The helpers of the set's members, one entry per reported fill that lands on a chip.
pub fn docked(model: &AppModel, v: &SetView) -> Vec<Docked> {
    use super::sets::SlotFill;
    use engine::pack::ChannelSource;
    let mut entries: Vec<_> = v
        .members
        .iter()
        .filter_map(|k| Some((k, model.item(k)?.helper.as_ref()?)))
        .flat_map(|(k, h)| {
            h.fills.iter().filter_map(move |&t| {
                Some(Docked {
                    helper: k.clone(),
                    slot: fill_slot(t)?,
                    channel: fill_channel(t),
                    target: DockTarget::Helper(t),
                })
            })
        })
        .collect();
    for (&slot, fill) in &v.slots {
        if slot.shader_map() {
            continue;
        }
        let SlotFill::Own { item } = fill else {
            continue;
        };
        let Some(pack) = model
            .item(item)
            .and_then(|i| i.job.as_ref()?.displayed_pack())
        else {
            continue;
        };
        let Some(def) = pack.kind.subtype().definition() else {
            continue;
        };
        for (i, ch) in pack.channels.iter().enumerate() {
            let ChannelSource::Source { path, .. } = ch else {
                continue;
            };
            let same = |c: &ChannelSource| matches!(c,ChannelSource::Source{path:p,..} if p==path);
            if pack.channels[..i].iter().any(same) {
                continue;
            }
            let Some(key) = v.members.iter().find(|k| {
                model
                    .item(k)
                    .is_some_and(|m| m.kind != super::items::ItemKind::Packed && m.input == *path)
            }) else {
                continue;
            };
            let mask = pack
                .channels
                .iter()
                .enumerate()
                .fold(0, |bits, (j, c)| bits | (usize::from(same(c)) << j));
            let channel = [
                "", "R", "G", "RG", "B", "RB", "GB", "RGB", "A", "RA", "GA", "RGA", "BA", "RBA",
                "GBA", "RGBA",
            ][mask];
            entries.push(Docked {
                helper: key.clone(),
                slot,
                channel,
                target: DockTarget::File(&def.name, channel),
            });
        }
    }
    entries
}

impl AppModel {
    /// The tails of the set a helper report belongs to (`SetView::tails`), `Plain` when the set is not listed.
    pub fn helper_tails(&self, h: &HelperReport) -> Tails {
        #[cfg(feature = "test-hooks")]
        super::count_identity_work();
        super::sets::views(self)
            .iter()
            .find(|s| s.key == h.set_key)
            .map_or(Tails::Plain, |s| s.tails())
    }

    /// Note PP: whether a normal of the set `set_key` can take a flow: a Hair set on Community Shaders.
    pub fn takes_hair_flow(&self, set_key: &str) -> bool {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::HairFlowAsks);
        self.target == Target::Cs
            && super::sets::views(self)
                .iter()
                .find(|v| v.key == set_key)
                .is_some_and(is_hair)
    }

    /// Note DY18b: a helper's current list. A hand-set list is its `sdc.toml` `helper.fills`, so a target that did not
    /// land is not lost, read under the name of the output its own set packs (Note PY5); otherwise the engine's reported
    /// fills.
    pub fn current_fills(&self, key: &str, h: &HelperReport) -> Vec<FillTarget> {
        let hand = self
            .project
            .as_ref()
            .and_then(|p| p.effective_value(key, FILLS_FIELD))
            .and_then(|v| engine::helper::fills_value(&v));
        // A pick made before a failed plan may be the helper's first hand-set list (TW6).
        let Some(stored) = hand.filter(|_| self.plan_failed || h.fills_hand_set) else {
            return h.fills.clone();
        };
        let packs = h.options.iter().find_map(|t| match t {
            FillTarget::Packed {
                suffix: s @ ("rmaos" | "rfaos"),
                ..
            } => Some(*s),
            _ => None,
        });
        let mut fills = Vec::with_capacity(stored.len());
        for t in stored {
            let t = packs.map_or(t, |s| t.named_for(s));
            if !fills.contains(&t) {
                fills.push(t);
            }
        }
        fills
    }

    fn helper_edit(&mut self, label: &str, key: &str, field: &'static str, v: Option<Value>) {
        let off = match v {
            Some(_) => self.row_off(key, field),
            None => self.clear_off(key, field),
        };
        if let Some(why) = off {
            return self.refuse(key, field, &why);
        }
        let tables = self.row_tables(key);
        self.edit(label, move |p| match v {
            Some(v) => tables.set(p, field, &v),
            None => tables.reset(p, field, &[]),
        });
    }

    /// `None` clears `helper.role` (the role guessed from the name again). Note PP: a hair flow and the other roles
    /// share no target, so a change to or from it clears `helper.fills` in the same step, in every table of this file
    /// alone.
    pub fn set_helper_role(&mut self, key: &str, role: Option<HelperRole>) {
        let off = match role {
            Some(_) => self.row_off(key, ROLE_FIELD),
            None => self.clear_off(key, ROLE_FIELD),
        };
        if let Some(why) = off {
            return self.refuse(key, ROLE_FIELD, &why);
        }
        let k = key.to_string();
        let row = self.row_tables(key);
        // The engine applies every table that names the file in key order: the last one with the field decides.
        let tables = |p: &ProjectDoc, k: &str| {
            let mut t = p.matching_file_keys(k);
            t.sort();
            t
        };
        let mut own = (self.project.as_ref()).map_or_else(Vec::new, |p| tables(p, key));
        // For a landed input each matching table names at least that file. A missing
        // or virtual key also needs the distinction between no match and one match.
        if self
            .item(key)
            .is_some_and(|i| i.kind != super::ItemKind::Packed)
        {
            own.retain(|t| self.alone(t));
        } else {
            let inputs = input_matches(self);
            own.retain(|t| {
                matches!(
                    inputs.get(&t.to_lowercase()),
                    Some(InputMatch::Full(_) | InputMatch::Stem | InputMatch::Packed)
                )
            });
        }
        self.edit("Helper role", move |p| {
            let is_flow = |p: &ProjectDoc| {
                let mut roles = tables(p, &k).into_iter().rev();
                let role = roles.find_map(|t| p.file_value(&t, ROLE_FIELD));
                role == Some(json!(HAIR_FLOW.id()))
            };
            let was_flow = is_flow(p);
            match role {
                Some(r) => row.set(p, ROLE_FIELD, &json!(r.id())),
                None => row.reset(p, ROLE_FIELD, &[]),
            }
            if was_flow == is_flow(p) {
                return;
            }
            for t in &own {
                if let Some(v) = p.file_value(t, FILLS_FIELD) {
                    p.clear_exact_file_value(t, FILLS_FIELD, &v);
                }
            }
        });
    }

    /// `None` clears `helper.fills` (the suggestion again); `Some(vec![])` writes `[]` (not used).
    pub fn set_helper_fills(&mut self, key: &str, fills: Option<Vec<FillTarget>>) {
        let Some(list) = fills else {
            return self.helper_edit("Helper fills", key, FILLS_FIELD, None);
        };
        if let Some(why) = self.row_off(key, FILLS_FIELD) {
            return self.refuse(key, FILLS_FIELD, &why);
        }
        let tables = self.row_tables(key);
        self.write_helper_fills("Helper fills", Some(key), vec![(key, tables, list)]);
    }

    /// `None` clears `helper.read` (R, or the recipe's luma).
    pub fn set_helper_read(&mut self, key: &str, read: Option<HelperRead>) {
        let v = read.map(|r| json!(r.id()));
        self.helper_edit("Helper read from", key, READ_FIELD, v);
    }

    /// `false` clears `helper.invert`, or is written where a table that another texture shares would still turn it on.
    pub fn set_helper_invert(&mut self, key: &str, on: bool) {
        let shared = (self.project.as_ref())
            .and_then(|p| self.row_tables(key).shared_value(p, INVERT_FIELD));
        let write = on || shared == Some(json!(true));
        self.helper_edit("Helper invert", key, INVERT_FIELD, write.then(|| json!(on)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::helper::AlphaTarget as A;

    #[test]
    fn fill_text_names_the_chip_and_channel() {
        let p = |suffix, channel| FillTarget::Packed { suffix, channel };
        for (t, want) in [
            (p("rmaos", 0), "RMAOS R"),
            (p("rfaos", 3), "RFAOS A"),
            (p("m", 1), "M G"),
            (p("p", 0), "P R"),
            (FillTarget::Alpha(A::Cnr), "CNR alpha"),
            (FillTarget::Alpha(A::Diffuse), "D alpha"),
            (FillTarget::Alpha(A::N), "N alpha"),
        ] {
            assert_eq!(fill_text(t), want, "{t:?}");
        }
    }
}
