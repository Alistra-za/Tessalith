//! Engine API (spec §2, §5.9, §8): `Engine::plan(BatchRequest) -> Plan`, then `Engine::run(Plan, events, cancel)`.
//!
//! `plan` runs Discover → Group → Load → Analyse → Resolve and reports every decision; nothing is written. Its
//! Load/Analyse work is admitted against `--mem-budget` just like conversion.
//! `run` applies `--on-existing`, then converts the ready files on a rayon pool of `jobs` threads, admitting them
//! by estimated memory against `--mem-budget`. Files that are unresolved, blocked or in error are reported and
//! never converted: the engine does not guess (spec §8, DECISIONS "never auto-decide").

mod budget;
mod current;
mod error;
mod grouping;
mod manual;
mod plan;
mod plan_sets;
mod planning;
mod prepare;
mod request;
mod run;
mod settings;

pub use crate::ev_scope::{EvScope, Property, PropertyGroup, PropertyGroups};
pub(crate) use budget::{grown_bytes, job_dims};
pub(crate) use current::{
    claim_spec, currency, currency_of, due_check, encode_current, ev_covers, older_encode_tags,
    read_verdict, record_age, scoped, source_identity, Currency, Judged, Ownership, Presence,
    RecordAge,
};
pub(crate) use error::lock;
pub use error::{CancelToken, EngineError};
pub use grouping::match_shaders;
pub(crate) use grouping::{
    drop_typed_roles, explicit_shaders, group_files, hand_role, is_typed, join_members,
    pre_edit_shaders, predict_suffixes, reencodes, set_is_pbr, skin_fuzz, untyped_fuzz_map,
    waiting_images, GroupInputs, BV2_REASON,
};
pub(crate) use plan::SKIPPED_EXISTING;
pub use plan::{
    BatchSummary, Checked, FailedFile, KeptInput, KeptTwins, Plan, Preflight, SkippedFile, Stopped,
    CHECKED_IN_PLACE, CHECKED_IN_PLACE_FAILED,
};
#[cfg(feature = "test-hooks")]
pub use planning::key_path_forms;
pub use planning::unmatched_key_line;
pub(crate) use prepare::Prepared;
pub use request::{
    BatchRequest, FolderGuard, LowDetailMode, OnExisting, OverwriteScope, PlanProgress,
    PreviewVerdict, SharedRoughness,
};
pub(crate) use run::{
    cleanup_after_failure, kept_note, not_written_events, refuse_plan_only, report_not_written,
    unresolved_code, write_conflict,
};
pub use run::{progress_every, progress_point, progress_written};
pub(crate) use settings::{check_file_overrides, has_open_choice, refuse_project_files};
pub use settings::{chosen_preset, project_root, usable_preset, Engine};
#[cfg(feature = "test-hooks")]
pub use settings::{file_value_checks, up_front_checks};

#[cfg(test)]
mod test_support {
    use super::{BatchRequest, Engine, OverwriteScope};
    use crate::config::Target;
    use std::path::Path;

    pub(super) fn preview_fixture() -> (tempfile::TempDir, Engine, BatchRequest) {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        std::fs::create_dir(&input).unwrap();
        let mut req = BatchRequest::new(vec![input.clone()], dir.path().join("out"), Target::Cs);
        for name in ["a", "b", "c", "unassigned"] {
            image::RgbImage::from_fn(32, 32, |x, y| {
                image::Rgb([(x * 7) as u8, (y * 5) as u8, 90])
            })
            .save(input.join(format!("{name}.png")))
            .unwrap();
            req.overrides.push(
                crate::overrides::parse_set(&format!("file:**/{name}.png.subtype=diffuse"))
                    .unwrap(),
            );
        }
        req.set_edits.push(crate::sets::SetEdit::NoSet {
            file: "unassigned.png".into(),
        });
        (dir, Engine::new().unwrap(), req)
    }

    /// `Approved` of `(path_key(output), (output, sha256_hex(bytes)))` pairs.
    pub(super) fn approved(pairs: &[(&Path, &[u8])]) -> OverwriteScope {
        OverwriteScope::Approved(
            pairs
                .iter()
                .map(|(p, b)| {
                    (
                        crate::publish::path_key(p),
                        (p.to_path_buf(), crate::publish::sha256_hex(b)),
                    )
                })
                .collect(),
        )
    }

    pub(super) struct OnEvent<F>(pub(super) F);

    impl<F: Fn(&crate::events::EngineEvent) + Send + Sync> crate::events::EventSink for OnEvent<F> {
        fn emit(&self, event: &crate::events::EngineEvent) {
            self.0(event);
        }
    }
}
