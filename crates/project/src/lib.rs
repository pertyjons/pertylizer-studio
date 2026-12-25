//! Canonical authoring data for Core V2, independent of runtime and frontends.
//!
//! The application file service consumes this experimental model. The canonical root
//! integrates identity, graph, timeline, sampling, tuning and editor ownership.
//! The archive module supplies bounded project packaging. Product file handlers
//! and runtime integration remain separate consumers of these authored snapshots.

#[cfg(test)]
extern crate self as perty_project;
#[cfg(test)]
#[path = "../tests/support/note_rack_fixture.rs"]
mod canonical_test_fixture;
#[cfg(test)]
use canonical_test_fixture as canonical_fixture;
#[cfg(test)]
#[path = "../tests/support/sample_map_fixture.rs"]
mod sample_test_fixture;

pub mod archive;
pub mod assets;
pub mod authoring;
pub mod automation;
pub mod choices;
pub mod document;
pub mod editor;
pub mod format;
pub mod graph;
pub mod identity;
pub mod identity_table;
pub mod json;
pub mod mod_grid;
pub mod mod_matrix;
pub mod native;
pub mod note_arpeggiator;
pub mod note_clock;
pub mod note_controls;
pub mod note_generation;
pub mod note_grid;
pub mod note_intervals;
pub mod note_placement_clock;
mod note_random;
pub mod note_script;
mod note_script_math;
pub mod note_shaping;
pub mod note_sources;
pub mod note_transforms;
pub mod notes;
pub mod occurrence;
pub mod parameter_reference;
pub mod patterns;
pub mod sampling;
mod schema;
pub mod script_bindings;
pub mod script_parameters;
pub mod scripts;
pub mod snapshot_storage;
pub mod standalone;
pub mod timeline;
pub mod transport;
pub mod tuning;
pub(crate) mod units_serde;
pub mod values;
pub mod voice_signals;

pub mod pattern_source;
pub mod placement_source;
