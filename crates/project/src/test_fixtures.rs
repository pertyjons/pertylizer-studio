//! Canonical documents and arithmetic guards shared by the workspace's tests.
//!
//! Compiled for this crate's own unit tests and for sibling crates that enable
//! `test-fixtures` as a development dependency. Never enabled by a normal edge.
#[path = "../tests/support/note_rack_fixture.rs"]
pub mod canonical_fixture;
#[path = "../tests/support/denormal.rs"]
pub mod denormal;
#[path = "../tests/support/module_cases.rs"]
pub mod module_cases;
#[path = "../tests/support/sample_map_fixture.rs"]
pub mod sample_map_fixture;

pub use module_cases::native_configurations;
