//! Independent images. The shared first pass loads each image under the usual memory budget.
//! The only names a manual job can see are its own.
use super::plan::{FailedFile, Plan};
use crate::command_wire::Manual;
use crate::config::Subtype;
use crate::discover::InputFile;
use crate::events::{Reporter, Stage};
use crate::group::{split_suffix_with, SuffixSplit, TextureSet};
use crate::manifest::{planned_record, slash, Manifest};
use crate::overrides::{Scope, SetOverride};
use crate::policy::{self, FileFacts, JobStatus, Need, ResolveCtx, ResolvedJob, SubtypeDecision};
use crate::presets::{PresetRegistry, Provenance};
use crate::suggest::Confidence;
use std::path::Path;

impl Manual {
    /// Check before opening any input, in the front end and again for a wire request.
    pub fn check(
        self,
        out: Option<&Path>,
        save: bool,
        accept: bool,
        settings: &[SetOverride],
    ) -> Result<(), String> {
        if out.is_none() {
            return Err("--manual needs an output folder with -o".into());
        }
        if save {
            return Err("--save needs a project and cannot be used with --manual".into());
        }
        if accept {
            return Err("--manual needs explicit settings instead of --accept-questions".into());
        }
        for o in settings {
            if matches!(o.scope, Scope::Set(_))
                || crate::helper::FIELDS.contains(&o.field.as_str())
                || o.field == "resize_relative_to" && o.value != "self"
            {
                return Err(format!(
                    "--manual handles each image alone. Remove --set {}.",
                    o.field
                ));
            }
        }
        if self.ignore_suffixes
            && !settings
                .iter()
                .any(|o| o.field == "subtype" && matches!(o.scope, Scope::All | Scope::File(_)))
        {
            return Err("--ignore-suffixes needs a type. Use --set subtype=diffuse or give each file a type such as diffuse, normal or generic_data.".into());
        }
        Ok(())
    }
}

/// Keep the spelling on disk. The game path supplies the number of components to keep.
pub(super) fn layout(files: &mut [InputFile], root: &Path) {
    for f in files {
        let keep = Path::new(&f.game_path).components().count();
        let abs = std::path::absolute(&f.path).unwrap_or_else(|_| f.path.clone());
        let mut parts = abs.components();
        for _ in keep..parts.clone().count() {
            parts.next();
        }
        f.output = root.join(parts.as_path()).with_extension("dds");
    }
}

/// Empty context for the policy of each image. A member index schedules one load.
pub(super) fn inputs(count: usize) -> TextureSet {
    TextureSet {
        key: String::new(),
        members: (0..count).collect(),
        suffixes: Default::default(),
        shared_skin: false,
        shares: vec![],
    }
}

pub(super) fn split(mode: Manual, f: &InputFile, registry: &PresetRegistry) -> SuffixSplit {
    if mode.ignore_suffixes {
        return SuffixSplit {
            base: String::new(),
            suffix: None,
            alias: None,
        };
    }
    split_suffix_with(
        &f.rel.file_stem().unwrap_or_default().to_string_lossy(),
        registry.alias_table(),
    )
}

pub(super) fn resolve(mode: Manual, ctx: &ResolveCtx, f: &FileFacts) -> ResolvedJob {
    let explicit = policy::subtype_override(ctx, f.input);
    let raw = !mode.ignore_suffixes && crate::pack::plan::raw_role(f.input).is_some();
    let suggestions = if mode.ignore_suffixes || raw {
        vec![]
    } else {
        policy::name_suggestions(ctx, f, true)
    };
    let (st, source) = if let Some(st) = explicit {
        (Some(st), Provenance::User)
    } else if raw {
        (Some(Subtype::GenericData), Provenance::Suggestion)
    } else {
        (
            suggestions
                .first()
                .filter(|s| s.confidence == Confidence::High)
                .map(|s| s.subtype),
            Provenance::Suggestion,
        )
    };
    let decision = SubtypeDecision {
        subtype: st.unwrap_or(Subtype::GenericData),
        provenance: source,
        decided: st.is_some(),
        suggestions,
        waits: false,
    };
    let mut job = if mode.ignore_suffixes {
        // Evaluate file scopes on the real paths first. Keep their precedence over subtype and global flags.
        let overrides: Vec<_> = ctx
            .overrides
            .iter()
            .filter_map(|o| {
                let Scope::File(glob) = &o.scope else {
                    return Some(o.clone());
                };
                policy::glob_match_input(glob, f.input).then(|| SetOverride {
                    scope: Scope::File("*".into()),
                    ..o.clone()
                })
            })
            .collect();
        let neutral = InputFile {
            path: Default::default(),
            rel: "a.png".into(),
            output: "a.dds".into(),
            game_path: String::new(),
            kind: f.input.kind,
            real_rel: None,
        };
        let mut job = policy::resolve_decided(
            &ResolveCtx {
                overrides: &overrides,
                ..*ctx
            },
            &FileFacts {
                input: &neutral,
                ..*f
            },
            decision,
        );
        // Keep the neutral game path. Both the BC7 encoder and its currency check read it.
        job.input.clone_from(&f.input.path);
        job.output.clone_from(&f.input.output);
        job
    } else {
        policy::resolve_decided(ctx, f, decision)
    };
    if let JobStatus::Unresolved { needs, reasons } = &mut job.status {
        let mut path = String::new();
        for c in slash(&f.input.rel).chars() {
            match c {
                '[' | ']' | '{' | '}' | '*' | '?' | '=' => path.extend(['[', c, ']']),
                _ => path.push(c),
            }
        }
        let arg = |value: &str| {
            let setting = format!("file:{path}.{value}");
            if setting.contains(|c: char| !c.is_alphanumeric() && !"/:._=-".contains(c)) {
                format!("--set \"{setting}\"")
            } else {
                format!("--set {setting}")
            }
        };
        if needs.contains(&Need::Subtype) {
            *reasons = vec![format!(
                "Choose a type, for example {}",
                arg("subtype=generic_data")
            )];
        } else if needs.contains(&Need::AlphaMeaning) {
            *reasons = vec![format!(
                "Choose what alpha means, for example {}",
                arg("alpha.policy=blend")
            )];
        }
    }
    if job.profile.subtype == Subtype::Cubemap {
        let a = f.analysis;
        let layout =
            policy::cube_layout_of(&job.profile, Path::new(""), a.dds_cube, (a.width, a.height));
        crate::cube::plan::plan_single(&mut job, layout, a.width, a.height);
    }
    job
}

/// A destination that is itself an input is still protected, even with --overwrite-foreign.
pub(super) fn finish(plan: &mut Plan, rep: &Reporter) {
    let req = &plan.request;
    let records =
        std::cell::LazyCell::new(|| Manifest::for_request(req).read().unwrap_or_default());
    plan.jobs.retain(|job| {
        if job.status == JobStatus::Ready {
            let ours = |sha: &str| {
                planned_record(&records, req, &job.output)
                    .is_some_and(|e| e.wrote(&job.output, sha))
            };
            if let Some(error) = plan.sources.refuses(&job.output, ours) {
                plan.failed.push(FailedFile {
                    path: job.input.clone(),
                    output: job.output.clone(),
                    stage: Stage::Write,
                    error,
                    set: None,
                });
                return false;
            }
        }
        super::plan_sets::emit_job(req, rep, job);
        true
    });
}
