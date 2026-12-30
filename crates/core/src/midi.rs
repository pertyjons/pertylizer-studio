//! MIDI identity and velocity types.
//!
//! Per ADR-0025, [`MidiNote`] is a keyboard key identity, never a frequency:
//! converting a key to a frequency requires an active tuning table.

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::units::UnitError;

/// A MIDI note / key number in `0..=127`.
///
/// Identifies a keyboard position without assuming twelve-tone equal
/// temperament or any reference pitch (ADR-0025).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
#[must_use]
pub struct MidiNote(u8);

impl MidiNote {
    /// Lowest MIDI note (`0`).
    pub const MIN: Self = Self(0);

    /// Lowest key on an 88-key piano (`21`, A0 in standard naming).
    pub const A0: Self = Self(21);

    /// Middle C (`60`, C4 in standard naming).
    pub const C4: Self = Self(60);

    /// Concert A key (`69`, A4 in standard naming).
    pub const A4: Self = Self(69);

    /// Highest key on an 88-key piano (`108`, C8 in standard naming).
    pub const C8: Self = Self(108);

    /// Highest MIDI note (`127`).
    pub const MAX: Self = Self(127);

    /// Construct a MIDI note number in `0..=127`.
    ///
    /// Refuses values above `127`.
    pub const fn new(note: u8) -> Result<Self, UnitError> {
        if note > Self::MAX.0 {
            return Err(UnitError::OutOfRangeU8 {
                unit: "MidiNote",
                value: note,
                min: Self::MIN.0,
                max: Self::MAX.0,
            });
        }
        Ok(Self(note))
    }

    /// Return the raw 7-bit note number (`0..=127`).
    pub const fn as_u8(self) -> u8 {
        self.0
    }

    /// Return the note number as a `0..=127` table index (for 128-entry tuning tables).
    pub const fn as_index(self) -> usize {
        self.0 as usize
    }

    /// Return the 12-step key class (`note % 12`, in `0..=11`).
    pub const fn pitch_class(self) -> u8 {
        self.0 % 12
    }

    /// Return the MIDI octave number (`(note / 12) - 1`, in `-1..=9`, where `60` is octave `4`).
    pub const fn octave(self) -> i8 {
        // `self.0 <= 127` so `self.0 / 12` is in `0..=10`, which always fits in `i8`.
        (self.0 / 12) as i8 - 1
    }
}

impl TryFrom<u8> for MidiNote {
    type Error = UnitError;

    fn try_from(note: u8) -> Result<Self, Self::Error> {
        Self::new(note)
    }
}

impl From<MidiNote> for u8 {
    fn from(note: MidiNote) -> Self {
        note.0
    }
}

impl fmt::Display for MidiNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "note {}", self.0)
    }
}

/// A 1-based MIDI channel number in `1..=16`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
#[must_use]
pub struct MidiChannel(u8);

impl MidiChannel {
    /// Lowest MIDI channel (`1`).
    pub const MIN: Self = Self(1);

    /// Channel 1 (standard default channel).
    pub const CH1: Self = Self(1);

    /// Channel 10 (General MIDI percussion channel).
    pub const DRUMS: Self = Self(10);

    /// Highest MIDI channel (`16`).
    pub const MAX: Self = Self(16);

    /// Construct a 1-based MIDI channel in `1..=16`.
    ///
    /// Refuses `0` and values above `16`.
    pub const fn new(channel: u8) -> Result<Self, UnitError> {
        if channel < Self::MIN.0 || channel > Self::MAX.0 {
            return Err(UnitError::OutOfRangeU8 {
                unit: "MidiChannel",
                value: channel,
                min: Self::MIN.0,
                max: Self::MAX.0,
            });
        }
        Ok(Self(channel))
    }

    /// Construct a MIDI channel from a 0-based MIDI wire nibble (`0..=15`).
    ///
    /// Maps `0..=15` to channels `1..=16` and refuses values above `15`.
    pub const fn from_zero_based(index: u8) -> Result<Self, UnitError> {
        if index > 15 {
            return Err(UnitError::OutOfRangeU8 {
                unit: "MidiChannel",
                value: index,
                min: 0,
                max: 15,
            });
        }
        Ok(Self(index + 1))
    }

    /// Return the 1-based channel number (`1..=16`).
    pub const fn as_u8(self) -> u8 {
        self.0
    }

    /// Return the 0-based channel index (`0..=15`) for indexing 16-channel arrays.
    pub const fn as_index(self) -> usize {
        (self.0 - 1) as usize
    }
}

impl TryFrom<u8> for MidiChannel {
    type Error = UnitError;

    fn try_from(channel: u8) -> Result<Self, Self::Error> {
        Self::new(channel)
    }
}

impl From<MidiChannel> for u8 {
    fn from(channel: MidiChannel) -> Self {
        channel.0
    }
}

impl fmt::Display for MidiChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Ch {}", self.0)
    }
}

/// A standard 7-bit MIDI continuous-controller number in `0..=127`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
#[must_use]
pub struct MidiCcNumber(u8);

impl MidiCcNumber {
    /// Lowest MIDI CC number (`0`).
    pub const MIN: Self = Self(0);

    /// Modulation wheel (`CC 1`).
    pub const MOD_WHEEL: Self = Self(1);

    /// Highest MIDI CC number (`127`).
    pub const MAX: Self = Self(127);

    /// Construct a MIDI continuous-controller number in `0..=127`.
    ///
    /// Refuses values above `127`.
    pub const fn new(cc: u8) -> Result<Self, UnitError> {
        if cc > Self::MAX.0 {
            return Err(UnitError::OutOfRangeU8 {
                unit: "MidiCcNumber",
                value: cc,
                min: Self::MIN.0,
                max: Self::MAX.0,
            });
        }
        Ok(Self(cc))
    }

    /// Return the raw 7-bit CC number (`0..=127`).
    pub const fn as_u8(self) -> u8 {
        self.0
    }

    /// Return the CC number as a `0..=127` table index.
    pub const fn as_index(self) -> usize {
        self.0 as usize
    }
}

impl TryFrom<u8> for MidiCcNumber {
    type Error = UnitError;

    fn try_from(cc: u8) -> Result<Self, Self::Error> {
        Self::new(cc)
    }
}

impl From<MidiCcNumber> for u8 {
    fn from(cc: MidiCcNumber) -> Self {
        cc.0
    }
}

impl fmt::Display for MidiCcNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CC {}", self.0)
    }
}

/// A normalized note strike velocity in `[0.0, 1.0]` (`f32`, finite).
///
/// [`Self::new`] refuses values outside `[0.0, 1.0]` and non-finite floats.
/// [`Self::saturating`] provides the documented saturating policy for
/// real-time parameter paths where out-of-range inputs cannot fail.
///
/// # Equality and ordering
///
/// - [`PartialEq`] and [`PartialOrd`] use IEEE-754 numeric comparison
///   (`-0.0 == +0.0`); because non-finite values cannot be constructed,
///   `partial_cmp` always returns `Some`.
/// - [`Self::total_cmp`] provides IEEE-754 total ordering (`-0.0 < +0.0`) for
///   deterministic sorting.
/// - In-range values keep their exact bit pattern, including `-0.0`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct Velocity(f32);

impl Velocity {
    /// Silent strike (`0.0`).
    pub const SILENT: Self = Self(0.0);

    /// Full-force strike (`1.0`).
    pub const FULL: Self = Self(1.0);

    /// Construct a normalized velocity in `[0.0, 1.0]`.
    ///
    /// Refuses non-finite values and values outside `[0.0, 1.0]`. Preserves
    /// the sign of `-0.0`.
    pub fn new(velocity: f32) -> Result<Self, UnitError> {
        if !velocity.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "Velocity",
                value: velocity,
            });
        }
        if !(0.0..=1.0).contains(&velocity) {
            return Err(UnitError::OutsideRange {
                unit: "Velocity",
                value: velocity,
                min: 0.0,
                max: 1.0,
            });
        }
        Ok(Self(velocity))
    }

    /// Construct a velocity using documented saturation for real-time
    /// audio and parameter paths.
    ///
    /// - `NaN` maps to [`Self::SILENT`] (`0.0`).
    /// - Values `< 0.0` (including `-inf`) saturate to [`Self::SILENT`] (`0.0`).
    /// - Values `> 1.0` (including `+inf`) saturate to [`Self::FULL`] (`1.0`).
    /// - In-range values (including `-0.0`) are preserved exactly.
    pub fn saturating(velocity: f32) -> Self {
        if velocity.is_nan() || velocity < 0.0 {
            Self::SILENT
        } else if velocity > 1.0 {
            Self::FULL
        } else {
            Self(velocity)
        }
    }

    /// Construct a normalized velocity from a 7-bit MIDI velocity byte (`0..=127`)
    /// using `f32::from(midi_velocity) / 127.0`.
    ///
    /// Refuses values above `127`.
    pub fn from_midi_u7(midi_velocity: u8) -> Result<Self, UnitError> {
        if midi_velocity > 127 {
            return Err(UnitError::OutOfRangeU8 {
                unit: "Velocity",
                value: midi_velocity,
                min: 0,
                max: 127,
            });
        }
        Ok(Self(f32::from(midi_velocity) / 127.0))
    }

    /// Return the underlying normalized velocity in `[0.0, 1.0]`.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// IEEE-754 total ordering (`-0.0 < +0.0`), suitable for deterministic sorting.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl TryFrom<f32> for Velocity {
    type Error = UnitError;

    fn try_from(velocity: f32) -> Result<Self, Self::Error> {
        Self::new(velocity)
    }
}

impl fmt::Display for Velocity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A key range that ends below its first key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a key range must not end below its first key")]
pub struct InvertedKeyRange;

/// A range of keys. Both ends belong to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "KeyRangeFields")]
#[must_use]
pub struct KeyRange {
    low: MidiNote,
    high: MidiNote,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyRangeFields {
    low: MidiNote,
    high: MidiNote,
}

impl TryFrom<KeyRangeFields> for KeyRange {
    type Error = InvertedKeyRange;

    fn try_from(value: KeyRangeFields) -> Result<Self, Self::Error> {
        Self::new(value.low, value.high)
    }
}

impl KeyRange {
    /// Every key.
    pub const FULL: Self = Self {
        low: MidiNote::MIN,
        high: MidiNote::MAX,
    };

    /// The keys from `low` to `high`.
    pub const fn new(low: MidiNote, high: MidiNote) -> Result<Self, InvertedKeyRange> {
        if high.0 < low.0 {
            return Err(InvertedKeyRange);
        }
        Ok(Self { low, high })
    }

    /// The first key.
    pub const fn low(self) -> MidiNote {
        self.low
    }

    /// The last key.
    pub const fn high(self) -> MidiNote {
        self.high
    }

    /// Whether the range has this key.
    #[must_use]
    pub const fn holds(self, key: MidiNote) -> bool {
        key.0 >= self.low.0 && key.0 <= self.high.0
    }
}
