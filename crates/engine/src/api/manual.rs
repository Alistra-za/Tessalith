//! Independent images. The shared first pass loads each image under the usual memory budget.
//! The only names a manual job can see are its own.
use super::plan::{FailedFile, Plan};
use crate::command_wire::Manual;
use crate::config::Subtype;
use crate::discover::{InputFile, InputKind};
use crate::events::{Reporter, Stage};
use crate::group::{split_suffix_with, SuffixSplit, TextureSet};
use crate::manifest::{planned_record, Manifest};
use crate::overrides::{Scope, SetOverride};
use crate::policy::{self, FileFacts, JobStatus, Need, ResolveCtx, ResolvedJob, SubtypeDecision};
use crate::presets::{PresetRegistry, Provenance};
use crate::suggest::Confidence;
use std::path::{Path, PathBuf};

impl Manual {
    /// Check before opening any input, in the front end and again for a wire request.
    pub fn check(
        self,
        out: Option<&Path>,
        save: bool,
        accept: bool,
        settings: &[SetOverride],
        inputs: &[PathBuf],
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
        if inputs.is_empty() {
            return Err("Give a folder or an image to export".into());
        }
        for input in inputs {
            if !input.exists() {
                return Err(format!("input not found: {}", input.display()));
            }
            if !(input.is_dir()
                || input.is_file()
                    && input.extension().is_some_and(|ext| {
                        crate::discover::is_input_ext(&ext.to_ascii_lowercase().to_string_lossy())
                    }))
            {
                return Err(format!(
                    "Give an image, DDS file or folder: {}",
                    input.display()
                ));
            }
        }
        Ok(())
    }
}

/// An unchanged manual output beside its source can also be a walked DDS.
/// A named file, a link or an input headed for another output stays an input.
pub(super) fn omit_outputs(files: &mut Vec<InputFile>, req: &super::BatchRequest) {
    use crate::publish::{fold_key, hash_reader, link_at, link_count, same_file};
    use std::cell::LazyCell;
    use std::collections::{HashMap, HashSet};

    if !files.iter().any(|f| f.kind == InputKind::Dds) || !req.inputs.iter().any(|p| p.is_dir()) {
        return;
    }
    let records = LazyCell::new(|| Manifest::for_request(req).read().unwrap_or_default());
    // A differently cased walk can find the same Windows file. A folded key
    // only finds candidates. It cannot prove two entries are the same file.
    let folded = LazyCell::new(|| {
        let mut index = HashMap::new();
        for entry in records.values() {
            index
                .entry(fold_key(&entry.output))
                .or_insert_with(Vec::new)
                .push(entry);
        }
        index
    });
    let named: HashSet<_> = req
        .inputs
        .iter()
        .filter(|p| p.is_file())
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .collect();
    files.retain(|f| {
        if f.kind != InputKind::Dds || !matches!(link_at(&f.path), Ok(false)) {
            return true;
        }
        let same = |path: &Path| {
            path == f.path
                || matches!(link_at(path), Ok(false)) && same_file(path, &f.path).unwrap_or(false)
        };
        if !same(&f.output)
            || !named.is_empty()
                && std::fs::canonicalize(&f.path).map_or(true, |p| named.contains(&p))
        {
            return true;
        }
        let entry = planned_record(&records, req, &f.output).or_else(|| {
            if !cfg!(windows) {
                return None;
            }
            let rel = f.output.strip_prefix(&req.output_root).ok()?.to_str()?;
            folded
                .get(&fold_key(rel))?
                .iter()
                .copied()
                .find(|e| same(&req.output_root.join(&e.output)))
        });
        let Some(sha) = entry.and_then(|e| e.output_sha256.as_deref()) else {
            return true;
        };
        let Ok(file) = std::fs::File::open(&f.path) else {
            return true;
        };
        if !matches!(link_count(&file), Ok(1)) {
            return true;
        }
        crate::publish::hashing(&f.path);
        !hash_reader(file).is_ok_and(|now| now == sha)
    });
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
    } else if decision.subtype == Subtype::Cubemap {
        // Keep the name for settings, but never infer a six-file layout from a face tag.
        let single = InputFile {
            path: Default::default(),
            ..f.input.clone()
        };
        let mut job = policy::resolve_decided(
            ctx,
            &FileFacts {
                input: &single,
                ..*f
            },
            decision,
        );
        job.input.clone_from(&f.input.path);
        job
    } else {
        policy::resolve_decided(ctx, f, decision)
    };
    if job.profile.subtype == Subtype::Cubemap {
        let a = f.analysis;
        let layout =
            policy::cube_layout_of(&job.profile, Path::new(""), a.dds_cube, (a.width, a.height));
        crate::cube::plan::plan_single(&mut job, layout, a.width, a.height);
    }
    if let JobStatus::Unresolved { needs, reasons } = &mut job.status {
        let question = if needs.contains(&Need::CubeLayout) {
            Some((
                "Use one cross or strip, or choose another type",
                "subtype",
                "generic_data",
            ))
        } else if needs.contains(&Need::Subtype) {
            Some(("Choose a type", "subtype", "generic_data"))
        } else if needs.contains(&Need::AlphaMeaning) {
            Some(("Choose what alpha means", "alpha.policy", "blend"))
        } else {
            None
        };
        if let Some((why, field, value)) = question {
            let flag = crate::overrides::file_setting(&f.input.game_path, field, value);
            *reasons = vec![format!("{why}, for example {flag}")];
        }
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
                    .is_some_and(|e| e.output_sha256.as_deref() == Some(sha))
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
