//! Turns the passes of a recorded loop take into one ordinary note edit.
//! A take lives in memory only, and whoever records it keeps it.
mod loop_notes;
mod types;
pub use loop_notes::*;
pub use types::*;
