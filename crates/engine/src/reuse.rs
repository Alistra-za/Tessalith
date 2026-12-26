//! Note RE: an output that only got a new name is copied from the file the same encode wrote under another name.
use crate::api::{
    currency_of, encode_current, source_identity, BatchRequest, CancelToken, Currency,
};
use crate::config::CubeLayout;
use crate::cube::CubeJob;
use crate::manifest::{encode_version, Bc6hMaxNames, EncoderVersions, ManifestEntry, SourceRef};
use crate::policy::ResolvedJob;
use crate::validate::always_validated;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Bound::{Excluded, Unbounded};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// The records of one output root that can stand for a new output, by their sources and profile hash.
pub struct Donors<'a> {
    req: &'a BatchRequest,
    encoders: &'a EncoderVersions,
    bc6h: &'a Bc6hMaxNames,
    records: HashMap<Key<'a>, Mutex<Bucket<'a>>>,
}

/// The source's hash, the profile's, and the listed sources: files that share a first source, as cubes with one first face,
/// don't look at each other's records.
type Key<'a> = (&'a str, &'a str, Listed<'a>);

/// Listed sources, compared by their identities.
struct Listed<'a>(&'a [SourceRef]);

impl Listed<'_> {
    fn ids(&self) -> impl Iterator<Item = [Option<&str>; 4]> {
        self.0.iter().map(source_identity)
    }
}

impl PartialEq for Listed<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.ids().eq(other.ids())
    }
}

impl Eq for Listed<'_> {}

impl Hash for Listed<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.ids().for_each(|id| id.hash(state));
    }
}

/// Records of equal sources and profile by output, less those whose file this run found missing or changed.
type Bucket<'a> = BTreeMap<&'a str, &'a ManifestEntry>;

/// An old file whose bytes are the ones its record names.
pub(crate) struct Donor<'a> {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub record: &'a ManifestEntry,
}

/// Whether `record` is of a cube that 3.6 or earlier cut from a cross it took for one by its proportions. It judged the
/// unused cells by other values, so an encode of `job` can refuse that picture (Notes RE8, RM3).
pub(crate) fn is_unchecked_cross(job: &ResolvedJob, record: &ManifestEntry) -> bool {
    let cross = |cube: &CubeJob| matches!(cube.layout, CubeLayout::Hcross | CubeLayout::Vcross);
    job.profile.cubemap.layout.is_none()
        && job.cube.as_ref().is_some_and(cross)
        && record.is_through_3_6()
}

impl<'a> Donors<'a> {
    /// `replaced` holds the recorded paths, folded, of the files this run writes again: reading one could make its write fail, and
    /// whether it is read before or after would be chance.
    pub(crate) fn index(
        req: &'a BatchRequest,
        encoders: &'a EncoderVersions,
        bc6h: &'a Bc6hMaxNames,
        existing: impl Iterator<Item = &'a ManifestEntry>,
        replaced: &HashSet<String>,
    ) -> Self {
        visit!(DonorBuilds, 1);
        let validates =
            |e: &ManifestEntry| req.validate || e.subtype().is_some_and(always_validated);
        // One of another encode version is never current (`currency_of`), so no lookup needs to see it.
        let encodes_so = |e: &ManifestEntry| {
            (e.subtype()).is_some_and(|st| encode_current(e, encode_version(st)))
        };
        let mut records: HashMap<Key, Mutex<Bucket>> = HashMap::new();
        for e in existing {
            // An Also copy (`copied_from`) follows its PBR twin and says nothing of an encode of this folder's own.
            // The stamp has the length `find` needs before it reads.
            if e.output_sha256.is_some()
                && e.output_stamp.is_some()
                && e.copied_from.is_none()
                && encodes_so(e)
                && !(e.raw["validation"]["skipped"] == true && validates(e))
                && !(!replaced.is_empty() && replaced.contains(&e.output.to_lowercase()))
            {
                let key = (&*e.source_sha256, &*e.profile_sha256, Listed(&e.sources));
                let bucket = records.entry(key).or_default().get_mut();
                bucket
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(&e.output, e);
            }
        }
        Donors {
            req,
            encoders,
            bc6h,
            records,
        }
    }

    /// The first old file, by record order, that holds what an encode of `job` would write: its record would make `job`
    /// current, and its bytes are the recorded ones. The hashes and `sources` are what the job's own record will say.
    /// Every failure is `None`, and a file that failed is not tried again in this run.
    pub(crate) fn find(
        &self,
        job: &ResolvedJob,
        profile_sha256: &str,
        source_sha256: &str,
        sources: &[SourceRef],
        cancel: &CancelToken,
    ) -> Option<Donor<'a>> {
        let key = (source_sha256, profile_sha256, Listed(sources));
        let bucket = self.records.get(&key)?;
        let lock = || bucket.lock().unwrap_or_else(PoisonError::into_inner);
        let mut after = Unbounded;
        while !cancel.is_cancelled() {
            // Other workers take failed files out meanwhile, so the next one is looked up, not iterated to.
            let (&output, &record) = lock().range::<str, _>((after, Unbounded)).next()?;
            visit!(DonorVisits, 1);
            after = Excluded(output);
            let current = currency_of(
                record,
                job,
                self.encoders,
                self.bc6h,
                true,
                Some(profile_sha256),
                // The key holds them.
                || true,
            );
            if current != Currency::Current || is_unchecked_cross(job, record) {
                continue;
            }
            // An output outside the output root is recorded by its whole path, which `join` keeps.
            let path = self.req.output_root.join(output);
            if let Some(bytes) = self.read(&path, record) {
                return Some(Donor {
                    path,
                    bytes,
                    record,
                });
            }
            lock().remove(output);
        }
        None
    }

    fn read(&self, path: &Path, record: &ManifestEntry) -> Option<Vec<u8>> {
        let root = self.req.export_root.as_ref();
        let root = root.unwrap_or(&self.req.output_root);
        let size = record.output_stamp?.size;
        crate::publish::read_recorded(root, path, size, record.output_sha256.as_deref()?)
    }
}

#[cfg(all(test, feature = "test-hooks"))]
mod tests {
    use super::*;
    use crate::api::Engine;
    use crate::config::Target;
    use crate::events::{Reporter, VecSink};
    use crate::manifest::{profile_sha256, sha256_file, Manifest};
    use crate::policy::AcceptSuggestions;
    use crate::visits::{self, Row};
    use std::sync::Arc;

    const N: usize = 10_000;

    /// One exported texture: its request, its job, and `N` records like its own under other names, `keep` of which name
    /// the real file and the rest none.
    fn equal_textures(
        dir: &Path,
        validate: bool,
        keep: usize,
    ) -> (BatchRequest, ResolvedJob, Vec<ManifestEntry>) {
        let input = dir.join("in");
        std::fs::create_dir_all(&input).unwrap();
        image::RgbImage::from_pixel(8, 8, image::Rgb([128, 128, 255]))
            .save(input.join("head_n.png"))
            .unwrap();
        let mut req = BatchRequest::new(vec![input], dir.join("out"), Target::Cs);
        req.accept = AcceptSuggestions::High;
        let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
        let rep = Reporter::new(Arc::new(VecSink::default()), "t");
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        let job = plan.jobs[0].clone();
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        let manifest = Manifest::at(&req.output_root).read().unwrap();
        let own = manifest.into_values().next().unwrap();
        let records = (0..N).map(|i| ManifestEntry {
            output: match i >= N - keep {
                true => own.output.clone(),
                false => format!("bake_{i:05}_n.dds"),
            },
            ..own.clone()
        });
        let records = records.collect();
        req.validate = validate;
        (req, job, records)
    }

    /// `N` jobs that each look for an old file: how many found one, and the records looked at.
    fn lookups(
        req: &BatchRequest,
        job: &ResolvedJob,
        records: &[ManifestEntry],
        cancel: &CancelToken,
    ) -> (usize, u64) {
        let enc = EncoderVersions::current(crate::encode::route(job));
        let bc6h = Bc6hMaxNames::current();
        let donors = Donors::index(req, &enc, &bc6h, records.iter(), &HashSet::new());
        let sha = sha256_file(&job.input).unwrap();
        let profile = profile_sha256(&job.profile).unwrap();
        visits::reset();
        let found = (0..N)
            .filter(|_| donors.find(job, &profile, &sha, &[], cancel).is_some())
            .count();
        (found, visits::get(Row::DonorVisits))
    }

    #[test]
    fn the_records_looked_at_stay_in_proportion_to_the_jobs() {
        let d = tempfile::tempdir().unwrap();
        for (what, validate, keep, found) in [
            ("nobody validated them", true, 0, 0),
            ("all old files deleted", false, 0, 0),
            ("one old file left", false, 1, N),
        ] {
            let dir = d.path().join(what);
            let (req, job, records) = equal_textures(&dir, validate, keep);
            let (got, looked) = lookups(&req, &job, &records, &CancelToken::default());
            assert_eq!(got, found, "{what}");
            assert!(
                looked <= 2 * N as u64,
                "{what}: {looked} looks for {N} jobs"
            );
        }
    }

    /// Records of one profile and one first source that differ in a later source, as cubes with one first face do: each job
    /// looks at the record with its own list alone and gets that one's file. Those an older version wrote aren't looked at.
    #[test]
    fn files_that_share_a_first_source_look_at_their_own_records_alone() {
        const FILES: usize = 50;
        let d = tempfile::tempdir().unwrap();
        let (req, job, mut records) = equal_textures(d.path(), false, 0);
        records.truncate(FILES);
        let face = SourceRef::of(&job.input).unwrap();
        let list = |i: usize| {
            let sha256 = format!("{i:064}");
            let own = SourceRef {
                sha256,
                ..face.clone()
            };
            vec![face.clone(), own]
        };
        for (i, r) in records.iter_mut().enumerate() {
            let (file, bytes) = (req.output_root.join(&r.output), format!("file {i:03}"));
            std::fs::write(&file, &bytes).unwrap();
            r.output_sha256 = Some(sha256_file(&file).unwrap());
            r.output_stamp.as_mut().unwrap().size = bytes.len() as u64;
            r.sources = list(i);
        }
        let enc = EncoderVersions::current(crate::encode::route(&job));
        let bc6h = Bc6hMaxNames::current();
        let sha = sha256_file(&job.input).unwrap();
        let profile = profile_sha256(&job.profile).unwrap();
        // The file found for each list, and the records looked at for it.
        let looks = |records: &[ManifestEntry]| -> Vec<(Option<String>, u64)> {
            let donors = Donors::index(&req, &enc, &bc6h, records.iter(), &HashSet::new());
            let cancel = CancelToken::default();
            let look = |i| {
                visits::reset();
                let donor = donors.find(&job, &profile, &sha, &list(i), &cancel);
                let text = donor.map(|d| String::from_utf8(d.bytes).unwrap());
                (text, visits::get(Row::DonorVisits))
            };
            (0..FILES).map(look).collect()
        };
        let own = |i| (Some(format!("file {i:03}")), 1);
        assert_eq!(looks(&records), (0..FILES).map(own).collect::<Vec<_>>());
        for r in &mut records {
            r.encode_version = Some("3.4.0".into());
        }
        assert_eq!(looks(&records), vec![(None, 0); FILES], "older records");
    }

    #[test]
    fn a_cancelled_run_looks_no_further() {
        let d = tempfile::tempdir().unwrap();
        let (req, job, records) = equal_textures(d.path(), false, 1);
        let cancel = CancelToken::default();
        cancel.cancel();
        assert_eq!(lookups(&req, &job, &records, &cancel), (0, 0));
    }
}
