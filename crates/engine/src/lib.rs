//! sdc engine: configuration, policy, pipeline, DDS I/O, validation, events.
// Lib tests include fixtures shared with the integration tests, which name the crate `engine`.
#[cfg(test)]
extern crate self as engine;
pub mod also;
pub mod analyse;
pub mod analysis_store;
pub mod api;
pub mod bake;
pub mod checks;
pub mod codes;
pub mod config;
pub(crate) mod coverage;
pub mod cube;
pub use texcore::dds;
pub use texcore::decode;
pub mod derive;
pub mod dilate;
pub mod discover;
pub mod edge_evidence;
pub mod encode;
pub mod ev_scope;
pub mod events;
pub mod filter;
pub mod grass;
pub mod group;
pub mod helper;
pub use texcore::image;
#[cfg(test)]
mod kaiser_timing;
pub use texcore::load;
pub mod manifest;
pub(crate) mod migrate;
#[cfg(test)]
mod mip_compare;
#[cfg(test)]
mod mip_corpus;
#[cfg(test)]
mod mip_metrics;
#[cfg(test)]
mod mip_quality;
#[cfg(test)]
mod mip_render;
pub mod mips;
pub mod ops;
pub mod overrides;
pub mod pack;
pub(crate) mod pipeline;
pub mod policy;
pub mod presets;
pub mod profile;
#[cfg(test)]
mod profile_fixture;
pub mod publish;
pub mod quantize;
pub mod rdo;
pub mod reports;
pub mod resize;
pub mod schemas;
pub mod session;
pub mod sets;
pub mod shader;
pub mod skeleton;
pub mod suggest;
pub(crate) mod sysmem;
pub mod validate;
