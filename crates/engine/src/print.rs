//! Note SQ: what the plan on screen would write or refuse, per output path, to compare with the plan the export runs.
use crate::api::{CancelToken, EngineError, Plan};
use crate::codes::Code;
use crate::policy::{JobStatus, ResolvedJob};
use serde::Serialize;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::Hasher;
use std::path::{Path, PathBuf};

/// Hashes of one process's run of the program only: never stored.
#[derive(Debug, Default)]
pub struct PlanPrint {
    /// By output path below the chosen export folder, so a layout that moves the files below it is a difference and
    /// another place of the whole folder is not.
    paths: BTreeMap<PathBuf, Vec<Entry>>,
    /// The output root below the chosen export folder.
    layout: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Entry {
    /// Of the set's id, which no output root is part of; `None` for a file in no set of the plan.
    set: Option<u64>,
    what: u64,
}

struct Hashed(DefaultHasher);

impl std::io::Write for Hashed {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn hash_of(value: &impl Serialize) -> u64 {
    let mut h = Hashed(DefaultHasher::new());
    // What can't be written out as JSON hashes as the part that was.
    let _ = serde_json::to_writer(&mut h, value);
    h.0.finish()
}

fn id_hash(id: &str) -> u64 {
    hash_of(&id)
}

/// What of a job decides the file it writes, or why it writes none: not its warnings, suggestions or provenance.
fn job_hash(job: &ResolvedJob) -> u64 {
    #[cfg(feature = "test-hooks")]
    crate::visits::add(crate::visits::Row::PrintedJobs, 1);
    hash_of(&(
        (&job.input, &job.game_path, &job.status, &job.profile),
        (&job.source, &job.pack, &job.bake, &job.cube, &job.fill),
        job.shader.as_ref().map(|s| &s.shader),
    ))
}

impl PlanPrint {
    /// Of a full plan. A set the run never writes (no set) has no entry, and neither has a raw packing input.
    pub fn of(plan: &Plan) -> PlanPrint {
        let root = &plan.request.output_root;
        let chosen = plan.request.export_root.as_ref().unwrap_or(root);
        let mut paths: BTreeMap<PathBuf, Vec<Entry>> = BTreeMap::new();
        // Each set's id is folded once, not once a job.
        let mut sets: HashMap<String, u64> = HashMap::new();
        let mut put = |output: &Path, set: Option<&str>, what: u64| {
            if set.is_some_and(|s| plan.no_set_sets.contains(s)) {
                return;
            }
            let set = set.map(|s| match sets.get(s) {
                Some(hash) => *hash,
                None => {
                    let hash = id_hash(&crate::sets::set_id(root, s));
                    sets.insert(s.to_string(), hash);
                    hash
                }
            });
            let key = output.strip_prefix(chosen).unwrap_or(output).to_path_buf();
            paths.entry(key).or_default().push(Entry { set, what });
        };
        // The window's plan refuses no source (Note PX53), so a refusal is no difference from it.
        let (jobs, refusals) = match &plan.unrefused {
            Some((jobs, refusals)) => (jobs, refusals.clone()),
            None => (&plan.jobs, 0..0),
        };
        for job in jobs {
            // The set decides what the run writes, not the input: a shared no-set map can stand for it (Note HH4).
            if matches!(job.status, JobStatus::PackingInput { .. }) {
                continue;
            }
            put(&job.output, Some(&job.set_key), job_hash(job));
        }
        for (i, f) in plan.failed.iter().enumerate() {
            if !refusals.contains(&i) {
                put(&f.output, f.set.as_deref(), hash_of(&(&f.path, "failed")));
            }
        }
        for s in plan
            .skipped
            .iter()
            .filter(|s| s.code == Some(Code::InDuplicate))
        {
            put(
                &s.output,
                s.set.as_deref(),
                hash_of(&(&s.path, "duplicate")),
            );
        }
        for list in paths.values_mut() {
            list.sort_unstable();
        }
        PlanPrint {
            paths,
            layout: root
                .strip_prefix(chosen)
                .unwrap_or(Path::new(""))
                .to_path_buf(),
        }
    }

    /// The output paths that differ, among the sets `only` (by id hash) keeps.
    fn changed(&self, now: &PlanPrint, only: Option<&BTreeSet<u64>>) -> Vec<String> {
        // A layout change is a difference of its own: every output's record lies under the output root, whatever its
        // path says. `only` can't narrow it, as the set keys name that root too.
        let moved = self.layout != now.layout;
        let kept = |e: &&Entry| only.is_none_or(|o| e.set.is_none_or(|s| o.contains(&s)));
        let same = |a: &[Entry], b: &[Entry]| {
            let a = a.iter().filter(kept);
            !moved && a.eq(b.iter().filter(kept))
        };
        let gone_or_other = self
            .paths
            .iter()
            .filter(|(k, v)| !same(v, now.paths.get(*k).map_or(&[], Vec::as_slice)));
        let new = now
            .paths
            .iter()
            .filter(|(k, v)| !self.paths.contains_key(*k) && !same(&[], v));
        let mut out: Vec<String> = gone_or_other
            .chain(new)
            .map(|(k, _)| k.to_string_lossy().replace('\\', "/"))
            .collect();
        out.sort_unstable();
        out
    }
}

impl Plan {
    /// Refuses the run when this plan would not write what the request's `shown` plan did. Must come before the first
    /// write. A cancelled plan saw only part of its folder and writes nothing anyway.
    pub(crate) fn check_shown(&self, cancel: &CancelToken) -> Result<(), EngineError> {
        let Some(shown) = &self.request.shown else {
            return Ok(());
        };
        if cancel.is_cancelled() || !self.cancelled.is_empty() {
            return Ok(());
        }
        let root = &self.request.output_root;
        let only = self.request.write_only.as_ref().map(|sets| {
            (sets.iter())
                .map(|k| id_hash(&crate::sets::set_id(root, k)))
                .collect()
        });
        let changed = shown.changed(&PlanPrint::of(self), only.as_ref());
        if changed.is_empty() {
            Ok(())
        } else {
            Err(EngineError::PlanChanged(changed))
        }
    }
}
