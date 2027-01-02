//! Values that more than one crate needs: units, MIDI, and the choices and registers of the
//! modules.
//!
//! - A value is checked when it is made. `new` and `try_from` refuse and never adjust; only
//!   `saturating` clamps.
//! - A floating-point value keeps the bits that it was given, also `-0.0`. It has no `Eq` or
//!   `Hash`, so it cannot be a key.
//! - What is saved as it is here has `serde`. The project crate decides how units are saved.
//! - Sound processing, tuning and presentation live elsewhere.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod choice;
pub mod effects;
pub mod eq;
pub mod filter;
pub mod identity;
pub mod midi;
pub mod modulation;
pub mod notes;
pub mod oscillator;
pub mod sampler;
pub mod sid;
pub mod units;

#[cfg(test)]
mod tests;
