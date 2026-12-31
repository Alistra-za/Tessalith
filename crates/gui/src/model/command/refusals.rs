//! What each finisher knows before the run that it will not write, though a set in the run is to have it (Note PX32). What
//! the user left out isn't here, and neither is what only the run can tell.
use super::super::cs_skin_json::OUTSIDE_CS;
use super::super::hair_json::PendingHair;
use super::super::items::TextureItem;
use super::super::pbr_export::{in_table, JsonDependency, PendingJson};
use super::super::sets::{views, SlotKind};
use super::super::xpmf_json::{texture_rel, PendingXpmf, CLASH, NO_EDIDS};
use super::super::AppModel;
use super::check::excluded;
use crate::project::toml_text;
use engine::codes::Code;
use engine::command_wire::Issue;
use engine::outcome::{FileKind, Omission};
use engine::pack::plan::refused_name;
use engine::publish::path_key;
use engine::sets::{same_id, set_id};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The model, and which outputs are there once the run has ended well: on the disk now, or written by it.
pub(super) struct Foreseen<'a> {
    pub(super) m: &'a AppModel,
    pub(super) ready: &'a dyn Fn(&Path) -> bool,
    outputs: OnceCell<HashMap<String, &'a TextureItem>>,
    /// The first item of each output whose packed file is refused.
    refused: OnceCell<HashMap<&'a Path, &'a TextureItem>>,
}

impl<'a> Foreseen<'a> {
    pub(super) fn new(m: &'a AppModel, ready: &'a dyn Fn(&Path) -> bool) -> Self {
        let outputs = OnceCell::new();
        let refused = OnceCell::new();
        Foreseen {
            m,
            ready,
            outputs,
            refused,
        }
    }

    /// The texture that writes `output`, a file of the PBR folder or the Vanilla one.
    fn writer(&self, output: &Path) -> Option<&'a TextureItem> {
        let all = self.outputs.get_or_init(|| {
            let m = self.m;
            let folders = (m.also_runs()).then(|| {
                (
                    m.output_root(),
                    m.also_folders(),
                    m.vanilla_places(&views(m)),
                )
            });
            let jobs = m.items.iter().filter_map(|i| Some((i, i.job.as_ref()?)));
            let files = jobs.flat_map(|(i, job)| {
                let vanilla = folders
                    .as_ref()
                    .and_then(|(root, [_, vanilla, _], places)| {
                        Some(vanilla.join(texture_rel(root, job, Some(places))?))
                    });
                let all = [Some(path_key(&job.output)), vanilla.map(|p| path_key(&p))];
                all.into_iter().flatten().map(move |key| (key, i))
            });
            files.collect()
        });
        all.get(&path_key(output)).copied()
    }

    /// set lacks what, because output isn't on the disk and the run leaves its set out. slot: where set names it.
    fn left_out(&self, set: &str, what: &str, output: &Path, slot: &str) -> Issue {
        let name = output.file_name().unwrap_or_default().to_string_lossy();
        let writer = self.writer(output).and_then(|i| i.set_key.as_deref());
        let owner = writer.map_or("its set".into(), |k| set_id(&self.m.sets_root(), k));
        let why = format!("{name} of {owner} isn't there, and this export leaves {owner} out");
        let toml = format!(
            "take {owner} into the export (the [[groups]] table that names it has excluded = true), or, {}",
            in_table(set, slot)
        );
        of_set(set, what, &why, format!("In sdc-project.toml, {toml}"))
    }

    /// The PGPatcher entries that name a file no run makes, and the borrowed copies of one. A broken link is
    /// `pbr_export::broken_links`'.
    pub(super) fn pgpatcher(&self, p: &PendingJson) -> Vec<Issue> {
        const ENTRY: &str = "the PGPatcher entry";
        // A path alone is the same texture as one with a link (Note RG3), so taking out the link's line mends nothing.
        let slot = |d: &JsonDependency| {
            match d.command {
            Some(n) => format!(
                "remove or change slot{n}, together with its line in [sets.slot_links] if it has one"
            ),
            None => "take the slot out of [sets.borrow]".into(),
        }
        };
        let in_run = p.entries.iter();
        let in_run = in_run.filter(|(id, _, e)| !e.section && !p.outside.contains(id));
        let entries = in_run.filter_map(|(id, deps, _)| {
            deps.iter().filter(|d| d.broken.is_none()).find_map(|d| {
                // As the writer: a recipe of a set outside the run leaves an earlier export's file to take.
                let writer = self.writer(&d.output);
                if d.refused && writer.is_none_or(|i| self.m.item_in_run(i)) {
                    return Some(self.refused_pack(id, ENTRY, &d.output));
                }
                if !(self.ready)(&d.output) {
                    return Some(self.left_out(id, ENTRY, &d.output, &slot(d)));
                }
                let copy = d.slot_file.as_deref().filter(|f| !(self.ready)(f))?;
                Some(Self::no_copy(id, ENTRY, &d.output, copy, &slot(d)))
            })
        });
        let copies = p.copies.iter().filter(|(from, ..)| !(self.ready)(from));
        let copies = copies.map(|(from, _, _, set)| {
            self.left_out(
                set,
                "a borrowed copy",
                from,
                "take the slot out of [sets.borrow]",
            )
        });
        entries.chain(copies).collect()
    }

    /// The game reads `output` at `copy`, where no run writes: its source lies outside every `textures` folder. `slot`: where
    /// `set` names it.
    fn no_copy(set: &str, what: &str, output: &Path, copy: &Path, slot: &str) -> Issue {
        let (output, copy) = (output.display(), copy.display());
        let why = format!("the game reads {copy}, which isn't there; the export writes {output}");
        let toml = in_table(set, slot);
        let fix = format!("In sdc-project.toml, {toml}; or put the texture at {copy} too");
        of_set(set, what, &why, fix)
    }
    /// A packed file whose recipe the plan refuses. Note PY7: two of them can have one `[files]` key, which is made of the
    /// real folder of the set's diffuse (else of the first map) and the set's name.
    fn refused_pack(&self, set: &str, what: &str, output: &Path) -> Issue {
        let all = self.refused.get_or_init(|| {
            let mut all = HashMap::new();
            for i in &self.m.items {
                super::super::pbr_export::key_look();
                let job = i.job.as_ref().filter(|j| refused_name(j).is_some());
                if let Some(job) = job {
                    all.entry(job.output.as_path()).or_insert(i);
                }
            }
            all
        });
        let item = all.get(output).copied();
        let warning = item.and_then(|i| i.warnings.first());
        let why = warning.map_or("its packed file is refused", |w| w.message.as_str());
        let owner = item.and_then(|i| i.set_key.as_deref());
        let owner = owner.map_or_else(|| set.to_string(), |k| set_id(&self.m.sets_root(), k));
        if warning.is_none_or(|w| w.code != Code::InDuplicate) {
            // Taken out with `remove`, a map would make a set of its own, whose packed file has the same key.
            const FIX: &str = "In [project] of sdc-project.toml, name the source that doesn't fit in no_set, or give all \
                               of them one aspect ratio";
            return of_set(set, what, why, FIX.into());
        }
        let views = views(self.m);
        let diffuse = views.iter().find(|v| same_id(&v.id, &owner));
        let diffuse = diffuse.and_then(|v| v.slots.get(&SlotKind::Diffuse)?.item());
        let namer = diffuse.or(item.map(|i| i.key.as_str())).unwrap_or_default();
        let ext = namer.rsplit_once('.').map_or("png", |(_, e)| e);
        let (table, other) = (toml_text(namer), toml_text(&format!("{owner}_2.{ext}")));
        let id = toml_text(&format!("{owner}_2"));
        let fix = format!(
            "In {}, read {namer} under another file name, for example [inputs.{table}] with as = {other}, and give \
             the set that name wherever sdc-project.toml has its id: {id}", self.m.config_name()
        );
        of_set(set, what, why, fix)
    }

    pub(super) fn xpmf(&self, p: &PendingXpmf) -> Vec<Issue> {
        let one = |(set, texture): (&str, PathBuf)| {
            let slot = "name another texture in [sets.xpmf]";
            self.left_out(set, what(FileKind::Xpmf), &texture, slot)
        };
        let clash = |(name, sets): (&String, &Vec<String>)| {
            let (all, each) = (sets.join(" and "), sets.join(", "));
            let out = excluded(self.m, sets);
            Issue {
                sets: sets.clone(),
                text: format!("The XPMF profile {name} is that of {all}, so it is not written{out}"),
                fix: format!(
                    "In sdc-project.toml, remove [sets.xpmf] from all of {each} but one; the file is named after the \
                     set"
                ),
            }
        };
        let clashes = p.clashes.iter().map(clash);
        p.unready(self.ready).map(one).chain(clashes).collect()
    }

    pub(super) fn hair(&self, p: &PendingHair) -> Vec<Issue> {
        let one = |(o, flow): (Omission, &Path)| {
            let key = toml_text(self.writer(flow).map_or("", |i| &i.key));
            let toml = format!(
                "name the flow map {key} in remove, or give it a path of ASCII letters: in {}, [inputs.{key}] \
                 with as = \"<path>\"", self.m.config_name()
            );
            let fix = format!("In sdc-project.toml, {}", in_table(&o.set, toml));
            of_set(&o.set, what(o.kind), &o.why, fix)
        };
        p.refusals().map(one).collect()
    }
}

fn what(kind: FileKind) -> &'static str {
    match kind {
        FileKind::PgPatcher => "the PGPatcher entry",
        FileKind::CsPbr => "a Community Shaders PBR file",
        FileKind::ComplexMaterial => "the complex material JSON",
        FileKind::Xpmf => "the XPMF profile",
        FileKind::CsSkin => "the CS skin JSON",
        FileKind::Hair => "the hair JSON",
        FileKind::Copy => "a borrowed copy",
        FileKind::Dds => "a texture",
    }
}

fn of_set(set: &str, what: &str, why: &str, fix: String) -> Issue {
    Issue {
        sets: vec![set.to_string()],
        text: format!("{set}: {what} is not written: {why}"),
        fix,
    }
}

/// The issue of a writer's own refusal. None for a clash, which `check` tells with every set it is between, and for a skin
/// value, which is a block of the window.
pub(super) fn refusal(o: &Omission) -> Option<Issue> {
    let toml = match o.kind {
        _ if !o.failure => return None,
        FileKind::PgPatcher => "set statics = \"always\" or \"never\" in [sets.cs_txst]",
        FileKind::ComplexMaterial => {
            "set export = false in [sets.cm], or give the set a complex _m in the export folder"
        }
        // `Foreseen::xpmf` tells it.
        FileKind::Xpmf if o.why.contains(CLASH) => return None,
        FileKind::Xpmf if o.why == NO_EDIDS => {
            "set editorIds in [sets.xpmf], or edids in [sets.cs_mato]"
        }
        FileKind::Xpmf => "correct [sets.xpmf] or remove it; only a landscape set has a profile",
        FileKind::CsSkin if o.why.contains(OUTSIDE_CS) => return None,
        FileKind::CsSkin => {
            "give the diffuse a path of its own in the export folder: rename, match1 or [sets.txst]"
        }
        FileKind::CsPbr | FileKind::Hair | FileKind::Copy | FileKind::Dds => return None,
    };
    let fix = format!("In sdc-project.toml, {}", in_table(&o.set, toml));
    Some(of_set(&o.set, what(o.kind), &o.why, fix))
}
