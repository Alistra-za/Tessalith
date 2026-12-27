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
pub struct PlanPrint(BTreeMap<PathBuf, Vec<Entry>>);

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
        job.shader.as_ref().map(|s| s.shader),
    ))
}

impl PlanPrint {
    /// Of a full plan. A set the run never writes (no set) has no entry, and neither has a raw packing input.
    pub fn of(plan: &Plan) -> PlanPrint {
        let root = &plan.request.output_root;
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
            let key = output.strip_prefix(root).unwrap_or(output).to_path_buf();
            paths.entry(key).or_default().push(Entry { set, what });
        };
        for job in &plan.jobs {
            if matches!(job.status, JobStatus::PackingInput { .. })
                || plan.no_set.contains(&job.input)
            {
                continue;
            }
            put(&job.output, Some(&job.set_key), job_hash(job));
        }
        for f in &plan.failed {
            put(&f.output, f.set.as_deref(), hash_of(&(&f.path, "failed")));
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
        PlanPrint(paths)
    }

    /// The output paths that differ, among the sets `only` (by id hash) keeps.
    fn changed(&self, now: &PlanPrint, only: Option<&BTreeSet<u64>>) -> Vec<String> {
        let kept = |e: &&Entry| only.is_none_or(|o| e.set.is_none_or(|s| o.contains(&s)));
        let entries = |p: &PlanPrint, key: &Path| -> Vec<Entry> {
            p.0.get(key)
                .into_iter()
                .flatten()
                .filter(kept)
                .copied()
                .collect()
        };
        let keys: BTreeSet<&PathBuf> = self.0.keys().chain(now.0.keys()).collect();
        keys.into_iter()
            .filter(|k| entries(self, k) != entries(now, k))
            .map(|k| k.to_string_lossy().replace('\\', "/"))
            .collect()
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
