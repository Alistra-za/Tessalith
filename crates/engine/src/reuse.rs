//! Note RE: an output that only got a new name is copied from the file the same encode wrote under another name.
use crate::api::{currency_of, same_sources, BatchRequest, Currency};
use crate::manifest::{profile_sha256, Bc6hMaxNames, EncoderVersions, ManifestEntry, SourceRef};
use crate::policy::ResolvedJob;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// The records of one output root that can stand for a new output, by source and profile hash.
pub struct Donors<'a> {
    req: &'a BatchRequest,
    encoders: &'a EncoderVersions,
    bc6h: &'a Bc6hMaxNames,
    records: HashMap<(&'a str, &'a str), Vec<&'a ManifestEntry>>,
}

/// An old file whose bytes are the ones its record names.
pub(crate) struct Donor<'a> {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub record: &'a ManifestEntry,
}

impl<'a> Donors<'a> {
    /// `replaced` holds the output keys whose files this run writes again: reading one could make its write fail, and
    /// whether it is read before or after would be chance.
    pub(crate) fn index(
        req: &'a BatchRequest,
        encoders: &'a EncoderVersions,
        bc6h: &'a Bc6hMaxNames,
        existing: impl Iterator<Item = &'a ManifestEntry>,
        replaced: &HashSet<String>,
    ) -> Self {
        visit!(DonorBuilds, 1);
        let mut records: HashMap<_, Vec<_>> = HashMap::new();
        for e in existing {
            // An Also copy (`copied_from`) follows its PBR twin and says nothing of an encode of this folder's own.
            if e.output_sha256.is_some()
                && e.copied_from.is_none()
                && !(!replaced.is_empty() && replaced.contains(&e.output.to_lowercase()))
            {
                let key = (e.source_sha256.as_str(), e.profile_sha256.as_str());
                records.entry(key).or_default().push(e);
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
    /// current, and its bytes are the recorded ones. `sources` and `source_sha256` are what the job's own record will
    /// say. `validated`: this run validates `job`, so a record nobody validated does not count. Every failure is `None`.
    pub(crate) fn find(
        &self,
        job: &ResolvedJob,
        validated: bool,
        source_sha256: &str,
        sources: &[SourceRef],
    ) -> Option<Donor<'a>> {
        if self.records.is_empty() {
            return None;
        }
        let profile = profile_sha256(&job.profile).ok()?;
        let records = self.records.get(&(source_sha256, profile.as_str()))?;
        records.iter().find_map(|e| {
            let current = currency_of(
                e,
                job,
                self.encoders,
                self.bc6h,
                true,
                // The bytes are compared below, so the file's date does not matter.
                || true,
                || same_sources(e, source_sha256, sources),
            );
            if current != Currency::Current || validated && e.raw["validation"]["skipped"] == true {
                return None;
            }
            // An output outside the output root is recorded by its whole path, which `join` keeps.
            let path = self.req.output_root.join(&e.output);
            let root = self.req.export_root.as_ref();
            let root = root.unwrap_or(&self.req.output_root);
            let bytes = crate::publish::read_recorded(root, &path, e.output_sha256.as_deref()?)?;
            Some(Donor {
                path,
                bytes,
                record: e,
            })
        })
    }
}
