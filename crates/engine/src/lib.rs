//! sdc engine: configuration, policy, pipeline, DDS I/O, validation, events.
// Lib tests include fixtures shared with the integration tests, which name the crate `engine`.
#[cfg(test)]
extern crate self as engine;
/// Counts `$n` visits of a planner lookup (`visits::Row`) for the tests; nothing without `test-hooks`.
macro_rules! visit {
    ($row:ident, $n:expr) => {
        #[cfg(feature = "test-hooks")]
        $crate::visits::add($crate::visits::Row::$row, $n as u64);
    };
}
pub mod also;
pub mod analyse;
pub mod analysis_store;
pub mod api;
pub mod bake;
pub mod checks;
mod closer;
pub mod codes;
pub mod command_wire;
pub mod config;
pub mod config_clean;
pub(crate) mod coverage;
pub mod cube;
pub use texcore::dds;
pub mod dds_report;
pub use texcore::decode;
pub mod derive;
pub mod dilate;
pub mod discover;
mod dual_vector;
pub mod edge_evidence;
pub mod encode;
pub mod ev_scope;
pub mod events;
pub mod filter;
pub mod grass;
pub mod group;
pub mod helper;
pub mod inventory;
mod shader_groups;
pub use texcore::image;
pub use texcore::load;
pub mod manifest;
pub(crate) mod migrate;
#[cfg(test)]
mod mip_compare;
pub mod mip_edit;
#[cfg(test)]
mod mip_metrics;
#[cfg(test)]
mod mip_quality;
#[cfg(test)]
mod mip_render;
pub mod mips;
pub mod nearest;
pub mod nif_wire;
pub mod ops;
pub mod outcome;
pub mod overrides;
pub mod pack;
pub(crate) mod pipeline;
pub mod policy;
pub mod presets;
pub mod print;
pub mod profile;
#[cfg(test)]
mod profile_fixture;
pub mod publish;
pub mod quantize;
pub mod rdo;
pub mod reports;
pub mod resize;
pub(crate) mod reuse;
pub mod schemas;
pub mod session;
pub mod sets;
pub mod shader;
pub mod skeleton;
pub mod sources;
pub mod suggest;
pub(crate) mod sysmem;
pub mod target_file;
#[cfg(test)]
mod test_support;
pub mod type_file;
#[cfg(test)]
mod type_info_tests;
pub mod unmade;
pub mod validate;
#[doc(hidden)]
pub mod visits;
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub mod worker_boundary;
