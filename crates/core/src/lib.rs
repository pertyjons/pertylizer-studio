//! Shared unit, identity, and count vocabulary for Pertylizer Core V2.
//!
//! Authorized by `ADR-0104` and Stage 0 of the V2 native catalogue completion
//! plan, this crate is the **unit layer** shared by `perty_engine`,
//! `perty_project`, and downstream V2 tooling.
//!
//! # Unit Domain Rules
//!
//! Every type in this crate follows seven invariants:
//!
//! 1. **Checked construction.** Every fallible type constructs through `new`
//!    and `TryFrom`, returning [`UnitError`] naming both the rejecting type and
//!    the exact rejected value. Saturation exists only where it is documented
//!    domain behavior — [`NormalizedValue::saturating`],
//!    [`BipolarValue::saturating`], and [`Velocity::saturating`] — and never
//!    inside `new`.
//! 2. **No unchecked public constructors.** No `new_unchecked` constructor is
//!    exposed outside the crate, and no invariant rests on `debug_assert!`.
//! 3. **Exact value preservation.** Floating-point types store the exact bit
//!    pattern accepted at construction, including the sign of `-0.0`.
//!    Zero-sign canonicalization belongs to `perty_project`'s format layer,
//!    never to the unit layer.
//! 4. **Documented equality and total ordering.** Floating-point types
//!    implement `PartialEq` and `PartialOrd` with IEEE-754 numeric comparison
//!    (`-0.0 == +0.0`, never `NaN`) and expose `total_cmp` (`-0.0 < +0.0`) for
//!    deterministic sorting. Floating-point types deliberately omit `Eq`,
//!    `Ord`, and `Hash` so they cannot be used as identities or map keys.
//! 5. **Contract-driven width and arithmetic.** Width follows the V2 contract
//!    (`Bpm` uses `f64` with ADR-0049's finite-period check; `DeviceSampleRate`
//!    uses `u32`; `SampleCount` uses `usize`). Only pure, domain-preserving
//!    unit conversions and checked/saturating arithmetic live here; no
//!    operation can fabricate a non-finite or out-of-domain value.
//! 6. **Boundary purity.** This crate contains no `serde`, no DSP kernels, no
//!    catalogue choice enums, no V1 vocabulary, no tuning tables or 12-TET
//!    note-to-frequency conversions (`ADR-0025`), and no `unsafe` code.
//! 7. **Minimal dependency closure.** `thiserror` is the sole normal
//!    dependency, keeping the crate inside the EVD-0016 system-library-free
//!    closure.
//!
//! # Included Types
//!
//! | Type | Representation | Domain |
//! |---|---|---|
//! | [`Hertz`] | `f32` | Finite, signed |
//! | [`Seconds`] | `f32` | Finite, `>= 0.0` |
//! | [`Milliseconds`] | `f32` | Finite, `>= 0.0` |
//! | [`Gain`] | `f32` | Finite, signed |
//! | [`Decibels`] | `f32` | Finite, signed |
//! | [`Cents`] | `f32` | Finite, signed |
//! | [`Semitones`] | `f32` | Finite, signed |
//! | [`Ratio`] | `f32` | Finite, `> 0.0` |
//! | [`NormalizedValue`] | `f32` | Finite, `[0.0, 1.0]` (`new` + `saturating`) |
//! | [`BipolarValue`] | `f32` | Finite, `[-1.0, 1.0]` (`new` + `saturating`) |
//! | [`SampleRate`] | `f32` | Finite, `> 0.0` |
//! | [`DeviceSampleRate`] | `u32` | `> 0` (`MAX_SUPPORTED = 192_000`) |
//! | [`Bpm`] | `f64` | Finite, `> 0.0`, finite `60.0 / bpm` period |
//! | [`MidiNote`] | `u8` | `0..=127` |
//! | [`MidiChannel`] | `u8` | `1..=16` |
//! | [`MidiCcNumber`] | `u8` | `0..=127` |
//! | [`Velocity`] | `f32` | Finite, `[0.0, 1.0]` (`new` + `saturating`) |
//! | [`SampleCount`] | `usize` | `0..=usize::MAX` |

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod amplitude;
mod error;
mod frequency;
mod midi;
mod normalized;
mod pitch;
mod samples;
mod time;

pub use amplitude::{Decibels, Gain, Ratio};
pub use error::UnitError;
pub use frequency::{DeviceSampleRate, Hertz, SampleRate};
pub use midi::{MidiCcNumber, MidiChannel, MidiNote, Velocity};
pub use normalized::{BipolarValue, NormalizedValue};
pub use pitch::{Cents, Semitones};
pub use samples::SampleCount;
pub use time::{Bpm, Milliseconds, Seconds};

#[cfg(test)]
mod tests;
