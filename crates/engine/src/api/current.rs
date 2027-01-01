//! Output ownership and claims, currency previews, and recorded encoder and profile targets.

use super::budget::thread_pool;
use super::error::{CancelToken, EngineError};
use super::plan::Plan;
use super::request::{BatchRequest, OnExisting, OverwriteScope, PreviewVerdict};
use super::settings::Engine;
use crate::config::*;
use crate::encode::{route_at, unsigned_route_at, Bc7Route};
use crate::manifest::{
    bc6h_max_older, encode_version, output_key, planned_record, profile_sha256, recorded_route,
    recorded_sources, sha256_file, tag_name, Bc6hMaxNames, EncoderVersions, Manifest,
    ManifestEntry, RecordedRoute, SourceRef, BC1_ENCODE_ID,
};
use crate::pack;
use crate::policy::*;
use crate::profile::{self, Stage as Timing};
use crate::publish::{observe, NotWrittenReason, Observation};
use serde::Deserialize;
use serde_json::Value;
#[cfg(test)]
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What a listed source (`manifest::recorded_sources`) is compared by: its hash and its bake, derive and fill identity.
pub(crate) fn source_identity(r: &SourceRef) -> [Option<&str>; 4] {
    [
        Some(&r.sha256),
        r.bake.as_deref(),
        r.derive.as_deref(),
        r.fill.as_deref(),
    ]
}

/// Whether `e` records `job`'s files as they are now, the listed ones in record order; those are hashed only when the
/// input matches. False when one cannot be hashed.
fn sources_unchanged(e: &ManifestEntry, job: &ResolvedJob) -> bool {
    let input = {
        let _span = profile::span(Timing::CurrencyHash);
        sha256_file(&job.input)
    };
    let same = |now: Vec<SourceRef>| {
        (now.iter().map(source_identity)).eq(e.sources.iter().map(source_identity))
    };
    input.is_ok_and(|h| h == e.source_sha256 && recorded_sources(job, &h).is_ok_and(same))
}

/// A packed job's sources fill the same roles, inverted the same way, as the record's (DECISIONS N7). A schema-1
/// record has no roles, so it never matches and the output re-encodes once. Ordinary jobs always match.
fn pack_roles_match(e: &ManifestEntry, job: &ResolvedJob) -> bool {
    match &job.pack {
        None => true,
        Some(pk) => e
            .sources
            .iter()
            .filter(|r| r.bake.is_none())
            .map(|r| (r.role, r.invert))
            .eq(pk
                .sources
                .iter()
                .map(|s| (Some(s.role), pack::invert_of(pk, &s.path)))),
    }
}

/// Whether the record's encode version equals the type's version now. A record without one (written by a 1.x
/// engine) is a known, stale baseline: it is never current.
pub(crate) fn encode_current(e: &ManifestEntry, now: &str) -> bool {
    e.encode_version.as_deref() == Some(now)
}

/// Whether what `e` records of its encode (`rec` is its `encoders`, `fixes` the reading of its `bc7e_fixes`, for BC7 only)
/// is older than today's for an output of profile `p`: the encode version, the encoder tags that apply to the format, `bc1_model`
/// and `rdo` (Note JA2).
pub(crate) fn older_encode_tags(
    e: &ManifestEntry,
    rec: &EncoderVersions,
    fixes: Option<RecordedRoute>,
    p: &Profile,
    encoders: &EncoderVersions,
) -> bool {
    // The rgbcx patches change the BC1 colour block (BC1, BC3) and the BC4 blocks (BC3 alpha, BC4, BC5), so other
    // formats ignore the tag.
    let format = p.format;
    let rgbcx = matches!(
        format,
        Format::Bc1 | Format::Bc3 | Format::Bc4 | Format::Bc5
    );
    // Note NL4: encoder tags are compared by name, the part before any `@sha256:`.
    fn name(tag: &Option<String>) -> Option<&str> {
        tag.as_deref().map(tag_name)
    }
    !encode_current(e, encode_version(p.subtype))
        || (&rec.bc7enc_rdo, &rec.ispctc) != (&encoders.bc7enc_rdo, &encoders.ispctc)
        || name(&rec.bc7e_patch) != name(&encoders.bc7e_patch)
        // The ISPC compiler builds only the bc7e (BC7) and ISPC TC (BC6H) objects, so other formats ignore the tag
        // (Note LU2).
        || (matches!(format, Format::Bc6hUf16 | Format::Bc7) && rec.ispc != encoders.ispc)
        || (rgbcx && name(&rec.rgbcx_patch) != name(&encoders.rgbcx_patch))
        // The bc7e kernel changes only BC7 bytes, so other formats ignore `bc7e_fixes` (Note LR, NL4).
        || fixes == Some(RecordedRoute::Older)
        || (matches!(format, Format::Bc1 | Format::Bc3)
            && e.bc1_model.as_deref() != Some(BC1_ENCODE_ID))
        || e.rdo.as_deref() != crate::rdo::lambda(p).map(|_| crate::rdo::RDO_ENCODE_ID)
}

/// Whether `req`'s `--ev` scope covers the output of `job` recorded by `e`: the `ev` argument of [`currency`]. Only
/// `OnExisting::IfChanged` reads the scope (Note JA). `mips` reads the record's `validation.levels`, the written
/// file's header mip count (`ValidationSummary::levels`); a record without it is in scope. `rdo` uses both the job
/// and the recorded RDO identity.
pub(crate) fn ev_covers(req: &BatchRequest, e: &ManifestEntry, job: &ResolvedJob) -> bool {
    let levels = e
        .raw
        .get("validation")
        .and_then(|v| v.get("levels"))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());
    let recorded = crate::ev_scope::Recorded {
        levels,
        rdo: e.rdo.is_some(),
    };
    req.on_existing == OnExisting::IfChanged && req.ev.covers(&job.profile, recorded)
}

/// An `if-changed` verdict on an existing output with a manifest record (Note JA).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Currency {
    /// Nothing that decides the bytes changed: the output is up to date.
    Current,
    /// Kept although an older encode version wrote it (`older_encode`, and the run's `--ev` scope leaves it out) or
    /// it was encoded at a higher quality target than the job asks (`lower_target`).
    Kept {
        older_encode: bool,
        lower_target: bool,
    },
    /// Encode it again.
    Stale,
}

#[cfg(test)]
thread_local! {
    static READY_EXISTENCE_CHECKS: Cell<usize> = const { Cell::new(0) };
    // Outputs whose metadata query at the verdict fails on this thread, whatever is there (FS-C10 tests).
    static READY_STAT_DENIED: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether a recorded output is still the file Tessalith wrote (Note LY). Both keep the one observation made to decide
/// it, so the write that follows starts from it; a file that is not ours also keeps why, in the not-written list's
/// words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ownership {
    Ours {
        observed: Observation,
    },
    NotOurs {
        observed: Observation,
        reason: NotWrittenReason,
    },
}

/// Read and hash `output` once: ours only when its bytes hash to the record's `output_sha256` (Note LY). A record
/// without the hash (P1: written before it) is not ours once its stamp has moved or when it has none, and neither is
/// an unreadable file. `appeared`: classification found the path absent, so a file there now appeared meanwhile.
fn owned(e: &ManifestEntry, output: &Path, appeared: bool) -> Ownership {
    owned_as(e, observe(output), appeared)
}

/// [`owned`] of a file that was read already.
fn owned_as(e: &ManifestEntry, observed: Observation, appeared: bool) -> Ownership {
    let reason = match (&observed, e.output_sha256.as_deref()) {
        (Observation::Present { sha256 }, Some(recorded)) if sha256 == recorded => {
            return Ownership::Ours { observed };
        }
        (Observation::Unreadable(err), _) => NotWrittenReason::Unreadable(err.clone()),
        (Observation::Absent, _) => NotWrittenReason::AppearedDuringExport,
        _ if appeared => NotWrittenReason::AppearedDuringExport,
        // FS-C2: nothing in the record can show these bytes are Tessalith's, and nothing shows they changed.
        _ if e.output_sha256.is_none() && e.output_stamp.is_none() => NotWrittenReason::Unproven,
        _ => NotWrittenReason::Changed,
    };
    Ownership::NotOurs { observed, reason }
}

/// Not ours because the metadata of a recorded output could not be read: only `NotFound` means absent (Note LY).
fn unreadable(err: &std::io::Error) -> Ownership {
    let err = err.to_string();
    Ownership::NotOurs {
        observed: Observation::Unreadable(err.clone()),
        reason: NotWrittenReason::Unreadable(err),
    }
}

/// What classification found at a recorded output's path, from its one metadata call (Note LY).
#[derive(Debug)]
pub(super) enum Look {
    /// Absent (`NotFound`), or gone before it could be read. A file there by the verdict is judged then.
    Absent,
    /// There and not read: its stamp matches the record's, or a folder is there (an error at the write, spec C4).
    Unread,
    /// There with a moved, missing or unusable stamp, or with metadata that could not be read: judged once.
    Judged(Ownership),
}

/// One ready job as classification leaves it: its output key, the `if-changed` verdict of its record, and what was
/// found at a recorded output (`None` without a record, or once cancelled).
type Classified<'a> = (
    &'a ResolvedJob,
    String,
    Option<&'a ManifestEntry>,
    Option<Currency>,
    Option<Look>,
);

/// Look at recorded outputs in parallel, preserving plan order for the final existence check and reporting. Each
/// recorded output gets one metadata call (`look_at`). One whose stamp differs from its record's (or whose record has
/// none) is read and hashed once, under every mode, to decide whether it is still Tessalith's (`Ownership`, Note LY);
/// an untouched one, or a folder there, is not read. `encoders` and `bc6h` are today's names, built once per run.
pub(super) fn classify_ready_jobs<'a>(
    run_call: Option<u32>,
    plan: &'a Plan,
    existing: &'a BTreeMap<String, ManifestEntry>,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
    pool: &rayon::ThreadPool,
    cancel: &CancelToken,
) -> Vec<Classified<'a>> {
    use rayon::prelude::*;
    let req = &plan.request;
    let ready: Vec<_> = plan.ready_jobs().collect();
    pool.install(|| {
        ready
            .into_par_iter()
            .map(|job| {
                let key = output_key(&req.output_root, &job.output);
                let _job = req
                    .profile
                    .as_ref()
                    .zip(run_call)
                    .map(|(r, call)| r.enter_job(call, &key));
                let _span = profile::span(Timing::Currency);
                let mut look = None;
                let entry = planned_record(existing, req, &job.output);
                let recorded = entry.map(|e| {
                    if cancel.is_cancelled() {
                        return Currency::Stale;
                    }
                    let (seen, currency) = look_at(e, plan.judged_as(job, e), req, encoders, bc6h);
                    look = Some(seen);
                    currency
                });
                (job, key, entry, recorded, look)
            })
            .collect()
    })
}

/// One recorded output's look and `if-changed` verdict, from one metadata call (spec C5). `e` is the output's own
/// record, which its file is checked against; `judged` (`Plan::judged_as`) decides the currency.
fn look_at(
    e: &ManifestEntry,
    judged: (&ManifestEntry, &ResolvedJob),
    req: &BatchRequest,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
) -> (Look, Currency) {
    let (record, job) = judged;
    let m = match std::fs::metadata(&job.output) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (Look::Absent, Currency::Stale)
        }
        Err(err) => return (Look::Judged(unreadable(&err)), Currency::Stale),
    };
    // A folder at the output is an error at the write, never a listed refusal (spec C4, FS-C3), so it is not judged.
    if m.is_dir() {
        return (Look::Unread, Currency::Stale);
    }
    // A file without a usable timestamp is there all the same, and its record cannot vouch for it.
    let stamp = SourceStamp::of_metadata(&m);
    if stamp.is_none() || stamp != e.output_stamp {
        // `currency` is `Stale` for a moved stamp too (Note Y1), so it is not asked.
        return match owned(e, &job.output, false) {
            Ownership::NotOurs {
                observed: Observation::Absent,
                ..
            } => (Look::Absent, Currency::Stale),
            judged => (Look::Judged(judged), Currency::Stale),
        };
    }
    (
        Look::Unread,
        stamp_matched(record, job, req, encoders, bc6h),
    )
}

/// The `if-changed` verdict of a recorded output whose stamp matches its record's (`Stale` under the other modes); the
/// caller has made the stamp check, so `currency` does not stat the file again.
fn stamp_matched(
    e: &ManifestEntry,
    job: &ResolvedJob,
    req: &BatchRequest,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
) -> Currency {
    if req.on_existing == OnExisting::IfChanged {
        let ev = ev_covers(req, e, job);
        currency_of(e, job, encoders, bc6h, ev, None, || {
            sources_unchanged(e, job)
        })
    } else {
        Currency::Stale
    }
}

// Recheck at the verdict: the output can appear or disappear after parallel currency classification. Only `NotFound`
// means absent (Note LY).
fn ready_output_exists(output: &Path) -> std::io::Result<Option<std::fs::Metadata>> {
    #[cfg(test)]
    {
        READY_EXISTENCE_CHECKS.set(READY_EXISTENCE_CHECKS.get() + 1);
        if READY_STAT_DENIED.with_borrow(|denied| denied.iter().any(|p| p == output)) {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
    }
    match std::fs::metadata(output) {
        Ok(m) => Ok(Some(m)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// What the verdict's own look found at a ready output's path (Note LY).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    Absent,
    Present,
    /// Metadata that could not be read, on a path without a record: an existing output to the verdict, but never
    /// replaced, even under `overwrite`; it is published no-clobber, so a file really there is kept and listed.
    Unknown,
}

/// A ready output at its verdict: what is there, its record's `if-changed` verdict, and the ownership that weighs.
type AtVerdict = (Presence, Option<Currency>, Option<Ownership>);

/// A ready output at its verdict, from one metadata call. A recorded output whose metadata cannot be read now is not
/// ours, and an unrecorded one is `Unknown`. A folder is never judged (FS-C3), whatever classification found or
/// whether it has a record: it is stale, so it is written and the write fails. A file
/// classification found absent is judged now from that metadata, by classification's rules, as having appeared
/// (review C1). Otherwise classification's judgement and `recorded` (its currency) stand.
pub(super) fn at_verdict(
    job: &ResolvedJob,
    req: &BatchRequest,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
    entry: Option<&ManifestEntry>,
    recorded: Option<Currency>,
    look: Option<Look>,
) -> AtVerdict {
    match (ready_output_exists(&job.output), look) {
        (Ok(None), _) => (Presence::Absent, recorded, None),
        (Err(err), _) if recorded.is_some() => {
            (Presence::Present, recorded, Some(unreadable(&err)))
        }
        (Err(_), _) => (Presence::Unknown, recorded, None),
        // Written, recorded or not, so the write fails (spec C4, FS-C3).
        (Ok(Some(m)), _) if m.is_dir() => (Presence::Present, Some(Currency::Stale), None),
        (Ok(Some(m)), Some(Look::Absent)) => match entry {
            Some(e) => appeared(&m, e, job, req, encoders, bc6h),
            None => (Presence::Present, recorded, None),
        },
        (Ok(Some(_)), Some(Look::Judged(judged))) => (Presence::Present, recorded, Some(judged)),
        (Ok(Some(_)), _) => (Presence::Present, recorded, None),
    }
}

/// A recorded output's file, absent at classification and there by its verdict, judged from the verdict's metadata
/// `m`. P1, as at classification: a record without the hash vouches for a file whose size and mtime still match its
/// stamp (one moved away and back), and its currency decides. Any other file is read and hashed once.
fn appeared(
    m: &std::fs::Metadata,
    e: &ManifestEntry,
    job: &ResolvedJob,
    req: &BatchRequest,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
) -> AtVerdict {
    let stamp = SourceStamp::of_metadata(m);
    if e.output_sha256.is_none() && stamp.is_some() && stamp == e.output_stamp {
        let currency = stamp_matched(e, job, req, encoders, bc6h);
        return (Presence::Present, Some(currency), None);
    }
    match owned(e, &job.output, true) {
        Ownership::NotOurs {
            observed: Observation::Absent,
            ..
        } => (Presence::Absent, Some(Currency::Stale), None),
        judged => (Presence::Present, Some(Currency::Stale), Some(judged)),
    }
}

/// The owned form of a job's `publish::Claim`, with the observation its write starts from (spec §3.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ClaimSpec {
    recorded_sha256: Option<String>,
    legacy_stamp: Option<SourceStamp>,
    approved_sha256: Option<String>,
    any: bool,
    pub(crate) no_clobber: bool,
    pub(crate) first: Option<Observation>,
}

impl ClaimSpec {
    pub(crate) fn claim(&self) -> crate::publish::Claim<'_> {
        crate::publish::Claim {
            recorded_sha256: self.recorded_sha256.as_deref(),
            legacy_stamp: self.legacy_stamp,
            approved_sha256: self.approved_sha256.as_deref(),
            accept: None,
            any: self.any,
            no_clobber: self.no_clobber,
        }
    }
}

/// What a ready output's verdict saw, from which its job finishes its claim at its start (`claim_spec`, FS-C14): its
/// record, what was at its path, the ownership classification judged, whether any file present is ours (the mode is
/// `overwrite`, or the scope is `Foreign`), and the hash the scope approved for it.
pub(super) struct ClaimInput<'a> {
    pub(super) entry: Option<&'a ManifestEntry>,
    pub(super) presence: Presence,
    pub(super) ownership: Option<Ownership>,
    pub(super) overwrite: bool,
    pub(super) approved: Option<&'a str>,
}

impl ClaimInput<'_> {
    /// Whether the write is an ordinary new file under `if-changed`, the only one a copy may stand for (Note RE): the
    /// other modes ask for an encode, and an approval names a file that was there.
    pub(super) fn creates(&self, req: &BatchRequest) -> bool {
        req.on_existing == OnExisting::IfChanged
            && self.presence == Presence::Absent
            && self.approved.is_none()
    }
}

/// The claim of a ready output the verdict writes, and its first observation (spec §3.2, C4). The first observation
/// is `Absent` for an output absent at the verdict, else the one classification made to judge it, else `observe_now`
/// (an output classification did not read: same stamp with its source changed, unrecorded under `overwrite`, or one
/// whose metadata could not be read without a record), which the run calls at the start of the job, on the pool
/// (FS-C14). The record vouches by its hash, or by its stamp only when it has no hash (P1). `overwrite` makes any file
/// present at the verdict ours. `approved` is carried whatever the verdict was, and at publication it alone decides
/// (Note LY). FS-C10: an output whose metadata or bytes could not be read is in an unknown state and gets neither the
/// record nor `any`; its claim is `no_clobber`, so it never selects the replacing writer, and a file found there, equal
/// bytes included, is kept. FS-C86: it keeps its approval, which can then only refuse: an approved path the worker
/// observes absent is refused (FS-C82), not created.
pub(crate) fn claim_spec(
    entry: Option<&ManifestEntry>,
    presence: Presence,
    ownership: Option<Ownership>,
    overwrite: bool,
    approved: Option<&str>,
    observe_now: impl FnOnce() -> Observation,
) -> ClaimSpec {
    let first = match (presence, ownership) {
        (Presence::Absent, _) => Observation::Absent,
        (_, Some(Ownership::Ours { observed } | Ownership::NotOurs { observed, .. })) => observed,
        _ => observe_now(),
    };
    let known = presence != Presence::Unknown && !matches!(first, Observation::Unreadable(_));
    let entry = entry.filter(|_| known);
    ClaimSpec {
        recorded_sha256: entry.and_then(|e| e.output_sha256.clone()),
        legacy_stamp: entry
            .filter(|e| e.output_sha256.is_none())
            .and_then(|e| e.output_stamp),
        approved_sha256: approved.map(str::to_owned),
        any: known && overwrite && presence == Presence::Present,
        no_clobber: !known,
        first: Some(first),
    }
}

/// `Overwrite` writes and `Skip` keeps whatever exists. Under `IfChanged` and `Reencode` an existing output is kept
/// when it has no record (`UnknownExisting`) or is not ours (`ChangedExisting`, Note LY); otherwise its currency
/// decides.
pub(super) fn ready_verdict(
    policy: OnExisting,
    exists: bool,
    recorded: Option<Currency>,
    ownership: Option<&Ownership>,
) -> PreviewVerdict {
    match (policy, recorded) {
        _ if !exists => PreviewVerdict::WillWrite,
        (OnExisting::Overwrite, _) => PreviewVerdict::WillWrite,
        (OnExisting::Skip, _) => PreviewVerdict::OnExistingSkip,
        (_, None) => PreviewVerdict::UnknownExisting,
        _ if matches!(ownership, Some(Ownership::NotOurs { .. })) => {
            PreviewVerdict::ChangedExisting
        }
        (_, Some(Currency::Stale)) => PreviewVerdict::WillWrite,
        (_, Some(Currency::Current)) => PreviewVerdict::Current,
        (
            _,
            Some(Currency::Kept {
                older_encode,
                lower_target,
            }),
        ) => PreviewVerdict::Kept {
            older_encode,
            lower_target,
        },
    }
}

/// The request's `OverwriteScope` as it bears on one ready output (Note LY): `foreign` makes every file observed there
/// ours, and `approved` is the hash approved for it. Empty under `Overwrite` and `Skip`, which ignore the scope.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Scoped<'a> {
    pub(crate) foreign: bool,
    pub(crate) approved: Option<&'a str>,
}

/// `output`'s part of `req.overwrite`. Under `Approved` its `publish::path_key` is built to look it up, once per ready
/// output and only then.
pub(crate) fn scoped<'a>(req: &'a BatchRequest, output: &Path) -> Scoped<'a> {
    if !matches!(
        req.on_existing,
        OnExisting::IfChanged | OnExisting::Reencode
    ) {
        return Scoped::default();
    }
    match &req.overwrite {
        OverwriteScope::None => Scoped::default(),
        OverwriteScope::Foreign => Scoped {
            foreign: true,
            approved: None,
        },
        OverwriteScope::Approved(map) if map.is_empty() => Scoped::default(),
        OverwriteScope::Approved(map) => Scoped {
            foreign: false,
            // FS-C18: the folded key finds the approval, the exact path decides it.
            approved: map
                .get(&crate::publish::path_key(output))
                .filter(|(path, _)| path == output)
                .map(|(_, sha256)| sha256.as_str()),
        },
    }
}

/// A file kept as not Tessalith's (`UnknownExisting`, `ChangedExisting`) is written when the scope covers it; the
/// write's claim then decides (an approval of another hash refuses it there). One in an unknown state, or unreadable,
/// stays kept (FS-C10), as its write would refuse it.
pub(super) fn scope_verdict(
    verdict: PreviewVerdict,
    scope: Scoped,
    presence: Presence,
    ownership: Option<&Ownership>,
) -> PreviewVerdict {
    let unreadable = matches!(
        ownership,
        Some(Ownership::NotOurs {
            observed: Observation::Unreadable(_),
            ..
        })
    );
    let covered =
        (scope.foreign || scope.approved.is_some()) && presence == Presence::Present && !unreadable;
    match verdict {
        PreviewVerdict::UnknownExisting | PreviewVerdict::ChangedExisting if covered => {
            PreviewVerdict::WillWrite
        }
        verdict => verdict,
    }
}

/// The preview's view of an approval (FS-C19): a write the scope approved is `ChangedSinceApproved` when the hash
/// classification already took of the file differs from the approved one, `WillWrite` when it matches, and
/// `WillWriteIfUnchanged` when it took none (the preview adds no read). The run decides at publication regardless.
fn preview_approval(
    verdict: PreviewVerdict,
    scope: Scoped,
    presence: Presence,
    ownership: Option<&Ownership>,
) -> PreviewVerdict {
    let (PreviewVerdict::WillWrite, Some(approved), Presence::Present) =
        (verdict, scope.approved, presence)
    else {
        return verdict;
    };
    match ownership {
        Some(Ownership::Ours { observed } | Ownership::NotOurs { observed, .. }) => {
            match observed {
                Observation::Present { sha256 } if sha256 == approved => verdict,
                Observation::Present { .. } => PreviewVerdict::ChangedSinceApproved,
                _ => verdict,
            }
        }
        None => PreviewVerdict::WillWriteIfUnchanged,
    }
}

/// The verdict on what is at `output`, the request's overwrite scope included, as a preview tells it.
fn preview_verdict(
    req: &BatchRequest,
    output: &Path,
    presence: Presence,
    recorded: Option<Currency>,
    ownership: Option<&Ownership>,
) -> PreviewVerdict {
    let exists = presence != Presence::Absent;
    let verdict = ready_verdict(req.on_existing, exists, recorded, ownership);
    let scope = scoped(req, output);
    let verdict = scope_verdict(verdict, scope, presence, ownership);
    preview_approval(verdict, scope, presence, ownership)
}

/// The record of a current output that the run reads and checks in place: it says the file was never validated, and it is
/// no Also copy's.
pub(crate) fn due_check<'a>(
    req: &BatchRequest,
    record: Option<&'a ManifestEntry>,
) -> Option<&'a ManifestEntry> {
    let asked = req.validate && req.on_existing == OnExisting::IfChanged;
    record.filter(|e| {
        asked && e.raw["validation"]["skipped"] == true && e.raw["copied_from"].is_null()
    })
}

/// A ready job as the run would judge it now. `ownership` says why a recorded output is not Tessalith's.
pub(crate) struct Judged<'a> {
    pub(crate) job: &'a ResolvedJob,
    key: String,
    pub(crate) record: Option<&'a ManifestEntry>,
    pub(crate) verdict: PreviewVerdict,
    pub(crate) ownership: Option<Ownership>,
}

/// Note PX: the verdict on a destination that was read and is due a write: the rules of a ready job whose record is stale.
/// `entry` is its record; `stamp` and `observed` are what was seen at `output`.
pub(crate) fn read_verdict(
    req: &BatchRequest,
    output: &Path,
    entry: Option<&ManifestEntry>,
    stamp: Option<SourceStamp>,
    observed: Observation,
) -> (PreviewVerdict, Option<Ownership>) {
    let presence = match observed {
        Observation::Absent => Presence::Absent,
        _ => Presence::Present,
    };
    // P1: a record without a hash vouches by its stamp.
    let vouched =
        |e: &ManifestEntry| e.output_sha256.is_none() && stamp.is_some() && e.output_stamp == stamp;
    let ownership = entry
        .filter(|e| !vouched(e))
        .map(|e| owned_as(e, observed, false));
    let recorded = entry.map(|_| Currency::Stale);
    let verdict = preview_verdict(req, output, presence, recorded, ownership.as_ref());
    (verdict, ownership)
}

/// The if-changed rule (spec §8, carry 13; Note JA, the owner: re-encode when the image changed, not when only our
/// encoder did; a different encoder type, weighting or a higher quality target re-encodes, a lower one does not).
///
/// - Not comparable, so `Stale` whatever `ev` says: no encoders, no preset, a newer schema, or no or an empty
///   encode version (a 1.x record, Note DM).
/// - `Stale`: another output stamp (Note Y1), a failed or missing validation (ruling O2), other sources or pack
///   roles, or another source SHA-256.
/// - The encode version: another `encode_version` for the sub-type, another encoder tag name (Note NL4: the part
///   before any `@sha256:`; the rgbcx patch only for BC1/BC3/BC4/BC5; on BC7 a `bc7e_fixes` of no known kernel
///   revision, [`RecordedRoute::Older`]), a BC1/BC3 `bc1_model` other than [`BC1_ENCODE_ID`], or a recorded `rdo` different from
///   the job's expected ID or absence of an ID (Note LP). With `ev` (the run's `--ev` scope covers the output)
///   `Stale`, else kept (`older_encode`). `encoders.bc7e_fixes` is not read: the expected route is the job's.
/// - The profile is authenticated with its recorded tokens when the hashes differ. Only comparable quality targets
///   can be kept. A target rise is stale and a drop sets `lower_target`.
/// - A BC7 record's route that differs from the job's at the recorded effort (`route_at`) is `Stale` (Note NL4), and so
///   is a name no route has. The one exception is the route 3.5.0 gave a job that takes the signed estimate now: the
///   same target by an older kernel, so it sets `older_encode` (Note PC4).
/// - Legacy BC7 and BC6H routes set `older_encode` (Note NK3), including equal-hash Fast records. The old radius-10
///   interpretation of `max` also applies at equal hashes (Note LI4).
/// - A BC6H record written at Max whose `bc6h_max` is older than `bc6h`, today's route names ([`bc6h_max_older`]), sets
///   `older_encode` (Note NN5); other records never read the field.
///
/// Neither flag gives `Current`. The record's `isa` is irrelevant to currency.
pub(crate) fn currency(
    e: &ManifestEntry,
    job: &ResolvedJob,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
    ev: bool,
) -> Currency {
    // Note Y1: metadata only, and before any hashing.
    if e.output_stamp.is_none() || SourceStamp::of(&job.output) != e.output_stamp {
        return Currency::Stale;
    }
    currency_of(e, job, encoders, bc6h, ev, None, || {
        sources_unchanged(e, job)
    })
}

/// [`currency`] without a look at the output: `classify_ready_jobs` never asks about one that is no longer ours (Note
/// LY), and a copy compares its bytes (Note RE). `profile_sha256` is the hash of the job's profile where the caller has
/// it, and `sources` tells whether the record's sources are the job's.
pub(crate) fn currency_of(
    e: &ManifestEntry,
    job: &ResolvedJob,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
    ev: bool,
    profile_sha256: Option<&str>,
    sources: impl FnOnce() -> bool,
) -> Currency {
    let Some(rec) = e.encoders.as_ref() else {
        return Currency::Stale;
    };
    if e.is_newer_schema()
        || e.preset.is_none()
        || e.encode_version.as_deref().is_none_or(str::is_empty)
    {
        return Currency::Stale;
    }
    let passed = e
        .raw
        .get("validation")
        .and_then(|v| v.get("passed"))
        .and_then(Value::as_bool)
        == Some(true);
    if !(passed && sources() && pack_roles_match(e, job) && pack_identity_matches(e, job)) {
        return Currency::Stale;
    }
    let format = job.profile.format;
    let fixes = (format == Format::Bc7).then(|| recorded_route(rec.bc7e_fixes.as_deref()));
    let older_encode = older_encode_tags(e, rec, fixes, &job.profile, encoders);
    if older_encode && ev {
        return Currency::Stale;
    }
    let Some(targets) = profile_targets(e, &job.profile, profile_sha256) else {
        return Currency::Stale;
    };
    // Note NL4 (A1-C17): one comparison, at the effort the record was written at, so a pure effort drop keeps a
    // weighted output as a lower target, while a shader pick, terrain path or route-table change is stale even when
    // the effort dropped too.
    let mut unsigned = false;
    match fixes {
        None | Some(RecordedRoute::Older) => {}
        Some(RecordedRoute::Invalid) => return Currency::Stale,
        Some(RecordedRoute::Is(was)) => {
            let now = route_at(job, targets.recorded_effort);
            // Note PC4: what the job would have recorded before the signed estimate is the same target, encoded by an
            // older kernel.
            unsigned = now == Bc7Route::PdmSigned
                && was == unsigned_route_at(job, targets.recorded_effort);
            if was != now && !unsigned {
                return Currency::Stale;
            }
        }
    }
    // Note NN5: the Max BC6H route tag, read at the effort the record was written at.
    let bc6h_older = format == Format::Bc6hUf16
        && targets.recorded_effort == Effort::Max
        && bc6h_max_older(rec.bc6h_max.as_deref(), bc6h);
    let older_encode = older_encode || unsigned || targets.older_route || bc6h_older;
    let lower_target = targets.lower_target;
    if older_encode && ev {
        return Currency::Stale;
    }
    if older_encode || lower_target {
        Currency::Kept {
            older_encode,
            lower_target,
        }
    } else {
        Currency::Current
    }
}

struct ProfileTargets {
    older_route: bool,
    lower_target: bool,
    /// The effort the record was written at: the job's own at equal profile hashes, else the authenticated one.
    recorded_effort: Effort,
}

/// A comparable profile with no target rise. Matching hashes avoid reading the stored Profile.
/// `sha256` is `p`'s hash where the caller has it.
fn profile_targets(e: &ManifestEntry, p: &Profile, sha256: Option<&str>) -> Option<ProfileTargets> {
    let recorded = e.raw.get("profile");
    if recorded
        .and_then(|v| v.get("subtype"))
        .and_then(Value::as_str)
        .is_some_and(|id| id != p.subtype.id())
    {
        return None;
    }
    if p.subtype.is_custom() || recorded.is_some_and(|v| v.get("type_sha256").is_some()) {
        let def = p.subtype.definition()?;
        let recorded = e.raw.get("profile")?;
        if recorded.get("subtype")?.as_str()? != def.id
            || recorded.get("type_sha256")?.as_str()? != def.sha256
        {
            return None;
        }
    }

    let now = match sha256 {
        Some(known) => std::borrow::Cow::Borrowed(known),
        None => std::borrow::Cow::Owned(profile_sha256(p).ok()?),
    };
    let f = p.format;
    let new = &p.encoder;
    if now == e.profile_sha256 {
        if new.bc45_search_radius == SearchRadius::Max
            && radius_rank(f, SearchRadius::Max).is_some()
            && old_max(e)
        {
            return None;
        }
        return Some(ProfileTargets {
            older_route: new.effort == Effort::Fast && legacy_fast(e, f),
            lower_target: false,
            recorded_effort: new.effort,
        });
    }

    let raw = e.raw.get("profile")?;
    let encoder = raw.get("encoder")?;
    let effort = encoder.get("effort")?.as_str()?;
    let radius = encoder.get("bc45_search_radius")?.as_str()?;
    let mut was = Profile::deserialize(raw).ok()?;
    if !authenticated_profile(&was, effort, radius, &e.profile_sha256) {
        return None;
    }
    let old_effort = was.encoder.effort;
    let old_radius = was.encoder.bc45_search_radius;
    let old_search = was.encoder.bc1_search;
    was.encoder.effort = new.effort;
    was.encoder.bc45_search_radius = new.bc45_search_radius;
    was.encoder.bc1_search = new.bc1_search;
    if profile_sha256(&was).ok()? != now {
        return None;
    }

    use std::cmp::Ordering::{Greater, Less};
    let moves = [
        effort_rank(f, new.effort).cmp(&effort_rank(f, old_effort)),
        radius_rank(f, new.bc45_search_radius).cmp(&recorded_radius_rank(e, f, old_radius, radius)),
        search_rank(f, new.bc1_search).cmp(&search_rank(f, old_search)),
    ];
    if moves.contains(&Greater) {
        return None;
    }
    let older_route = match (f, effort) {
        (Format::Bc7 | Format::Bc6hUf16, "veryfast")
        | (Format::Bc7, "slowest")
        | (Format::Bc6hUf16, "veryslow") => true,
        (_, "fast") => legacy_fast(e, f),
        _ => false,
    };
    Some(ProfileTargets {
        older_route,
        lower_target: moves.contains(&Less),
        recorded_effort: old_effort,
    })
}

fn authenticated_profile(p: &Profile, effort: &str, radius: &str, hash: &str) -> bool {
    let effort_member = match effort {
        "veryfast" | "basic" => Some("fast"),
        "veryslow" | "slowest" => Some("default"),
        // No released writer emitted `slow`.
        "slow" => return false,
        _ => None,
    };
    let Ok(mut json) = crate::manifest::profile_json(p) else {
        return false;
    };
    if effort_member.is_some_and(|canonical| {
        restore_profile_token(&mut json, "effort", canonical, effort).is_none()
    }) || (radius == "slowest"
        && restore_profile_token(&mut json, "bc45_search_radius", "default", radius).is_none())
    {
        return false;
    }
    crate::publish::sha256_hex(json.as_bytes()) == hash
}

/// The serialized Profile has unique member names. Require one whole-member match so the
/// hash cannot authenticate a shape that omits or duplicates the field.
fn restore_profile_token(json: &mut String, key: &str, canonical: &str, token: &str) -> Option<()> {
    let member = format!(r#""{key}":"{canonical}""#);
    let mut positions = json.match_indices(&member);
    let (start, _) = positions.next()?;
    if positions.next().is_some() {
        return None;
    }
    let end = start + member.len();
    json.replace_range(
        end - canonical.len() - 2..end,
        &serde_json::to_string(token).ok()?,
    );
    Some(())
}

/// Note NK3: through 3.3.x, `fast` selected BC7 L2 or BC6H L1.
/// shortcut: gap builds labelled 3.4.0 can still emit those routes. Add a build marker if
/// one of those builds is known to have reached users.
const FAST_WAS_LEGACY_THROUGH: [u32; 3] = [3, 3, u32::MAX];

fn legacy_fast(e: &ManifestEntry, f: Format) -> bool {
    matches!(f, Format::Bc7 | Format::Bc6hUf16)
        && record_age(&e.engine_version, FAST_WAS_LEGACY_THROUGH) != RecordAge::New
}

/// Note LI4: through engine 3.0.0, `bc45_search_radius = "max"` selected radius 10.
/// shortcut: 3.0.1 builds from before Note LI also wrote `max` for radius 10. Add a build
/// marker if one of those builds is known to have reached users.
const MAX_WAS_SLOWEST_THROUGH: [u32; 3] = [3, 0, 0];

/// Where a record's `engine_version` places it against a last version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordAge {
    // At most the last version.
    Old,
    // Above it.
    New,
    // Missing, not a string, or not `X.Y.Z`: the manifest reader stores the first two as "".
    Unknown,
}

/// The age of engine version `v` (`X.Y.Z`, a `-pre` or `+build` suffix ignored) against `last`.
pub(crate) fn record_age(v: &str, last: [u32; 3]) -> RecordAge {
    let core = v.split(['-', '+']).next().unwrap_or_default();
    let mut parts = core.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(a), Some(b), Some(c), None) => {
            let (Ok(a), Ok(b), Ok(c)) = (a.parse(), b.parse(), c.parse()) else {
                return RecordAge::Unknown;
            };
            if [a, b, c] <= last {
                RecordAge::Old
            } else {
                RecordAge::New
            }
        }
        _ => RecordAge::Unknown,
    }
}

fn recorded_radius_rank(
    e: &ManifestEntry,
    f: Format,
    radius: SearchRadius,
    token: &str,
) -> Option<u8> {
    radius_rank(f, radius).map(|rank| {
        if token == "slowest" || (radius == SearchRadius::Max && old_max(e)) {
            2
        } else {
            rank
        }
    })
}

/// Whether the record was written by engine 3.0.0 or older, or by one that cannot be dated. It checks the age only;
/// the callers check that the radius is `max`.
fn old_max(e: &ManifestEntry) -> bool {
    record_age(&e.engine_version, MAX_WAS_SLOWEST_THROUGH) != RecordAge::New
}

/// The four Effort variants are declared in increasing target order.
fn effort_rank(f: Format, effort: Effort) -> Option<u8> {
    matches!(f, Format::Bc7 | Format::Bc6hUf16).then_some(effort as u8)
}

/// Rank 2 is reserved for historic standalone radius-10 records.
fn radius_rank(f: Format, r: SearchRadius) -> Option<u8> {
    matches!(f, Format::Bc3 | Format::Bc4 | Format::Bc5).then_some(match r {
        SearchRadius::Fast => 0,
        SearchRadius::Default => 1,
        SearchRadius::Max => 3,
    })
}

/// The BC1 search depth of format `f` (BC1, BC3's colour): `fast` below `default`; `None` elsewhere.
fn search_rank(f: Format, s: Bc1Search) -> Option<u8> {
    matches!(f, Format::Bc1 | Format::Bc3).then_some(match s {
        Bc1Search::Fast => 0,
        Bc1Search::Default => 1,
    })
}

/// Whether a packed job's recorded `pack.*` provenance entries equal the ones it resolves now: the same keys, and
/// each label's pick (inversion and channel, not the source's file name: the source hash covers its bytes) equals
/// the recorded one. Pass two can select the same profile after pass one's source-channel choice changed, so the
/// profile hash alone does not identify the pack. A job without `pack`, and a record that holds no `pack.*` key
/// (written before the labels existed), have nothing to compare and return true (Note NW5).
///
/// A label is never parsed: `source:1-a.png:R` is an inverted `a.png` or a plain `1-a.png`. The job's labels are made
/// again with the names the record has for the same sources, which `currency_of` has matched one to one in order.
fn pack_identity_matches(entry: &ManifestEntry, job: &ResolvedJob) -> bool {
    let Some(pk) = &job.pack else {
        return true;
    };
    let Some(recorded) = entry.raw["provenance"].as_object() else {
        return true;
    };
    let count = recorded.keys().filter(|k| k.starts_with("pack.")).count();
    if count == 0 {
        return true;
    }
    let recorded_path = |path: &Path| {
        let i = pk.sources.iter().position(|s| s.path == path)?;
        let mut sources = entry.sources.iter().filter(|r| r.bake.is_none());
        sources.nth(i).map(|r| PathBuf::from(&r.path))
    };
    let mut expected = 0;
    let same = ["r", "g", "b", "a"]
        .iter()
        .zip(&pk.channels)
        .all(|(ch, c)| {
            let mut c = c.clone();
            if let pack::ChannelSource::Source { path, .. } = &mut c {
                if let Some(p) = recorded_path(path) {
                    *path = p;
                }
            }
            let Some(label) = c.provenance(pk.gray) else {
                return true;
            };
            expected += 1;
            recorded.get(&format!("pack.{ch}")).and_then(Value::as_str)
                == Some(label.to_string().as_str())
        });
    same && expected == count
}

impl Engine {
    /// Predict each scoped, ready output under the plan's existing-output policy, without writing or compacting
    /// the manifest. Cancellation discards the whole preview.
    pub fn currency_preview(
        &self,
        plan: &Plan,
        cancel: &CancelToken,
    ) -> Result<BTreeMap<String, PreviewVerdict>, EngineError> {
        if cancel.is_cancelled() {
            return Err(EngineError::Fatal("currency preview cancelled".into()));
        }
        let manifest = Manifest::for_request(&plan.request);
        let existing = manifest.read().map_err(|e| {
            EngineError::Fatal(format!("manifest {}: {e}", manifest.path().display()))
        })?;
        self.judge_ready(plan, &existing, cancel, |j| (j.key, j.verdict))
    }

    /// [`Engine::currency_preview`] by the records in `existing`: `each` of the ready jobs in plan order, with what its
    /// verdict comes from.
    pub(crate) fn judge_ready<'a, T, C: FromIterator<T>>(
        &self,
        plan: &'a Plan,
        existing: &'a BTreeMap<String, ManifestEntry>,
        cancel: &CancelToken,
        each: impl Fn(Judged<'a>) -> T,
    ) -> Result<C, EngineError> {
        let req = &plan.request;
        let pool = thread_pool(req.jobs)?;
        let encoders = EncoderVersions::current(Bc7Route::Std);
        let bc6h = Bc6hMaxNames::current();
        let judged = classify_ready_jobs(None, plan, existing, &encoders, &bc6h, &pool, cancel)
            .into_iter()
            .take_while(|_| !cancel.is_cancelled())
            .map(|(job, key, record, recorded, look)| {
                let (presence, recorded, ownership) =
                    at_verdict(job, req, &encoders, &bc6h, record, recorded, look);
                let verdict =
                    preview_verdict(req, &job.output, presence, recorded, ownership.as_ref());
                each(Judged {
                    job,
                    key,
                    record,
                    verdict,
                    ownership,
                })
            })
            .collect();
        if cancel.is_cancelled() {
            return Err(EngineError::Fatal("currency preview cancelled".into()));
        }
        Ok(judged)
    }
}

#[cfg(test)]
mod encode_tests;

#[cfg(test)]
mod ownership_tests;
