//! The prepared tuning a plan resolves a key through.
//!
//! [ADR-0025](../../docs/decisions/ADR-0025-tuning-representation-and-ownership.md) selects
//! a pre-tuning event contract: a note names a key, and what frequency that key is belongs
//! here. `SOUND-INV-021` states what this must do.
//!
//! # Why this is a table rather than a formula
//!
//! Equal temperament is a formula; an authored scale definition is not, and the point of the
//! decision is that V2 renders whichever the project selects. A table is also what makes the
//! lookup real-time legal — one index, no transcendental, no branch.
//!
//! # Total by construction, and what that does and does not buy
//!
//! `SOUND-INV-021` requires a prepared tuning to answer for every key in `0..=127`, because a
//! node that cannot resolve one has no safe answer on the audio thread — it can neither
//! allocate a diagnostic nor choose a frequency. [`TuningTable`] holds `[Hertz; 128]`, so
//! totality is **structural**: there is always an answer.
//!
//! What preparation adds is that every answer is **usable** — finite and strictly positive.
//! Authored scale definitions belong to `perty_project::tuning`, which keeps Scala/KBM text
//! but does not parse it;
//! this module owns the V2 128-note table, validation, digest, and real-time resolution.

use crate::quantities::{Hertz, MidiNote};
use thiserror::Error;

/// A prepared tuning that refused to be built.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum TuningError {
    /// One key resolves to a frequency the renderer cannot use.
    #[error("{key} resolves to {frequency} Hz, which is not a usable frequency")]
    KeyNotUsable {
        /// The key whose entry was refused.
        key: MidiNote,
        /// What it resolved to.
        frequency: f32,
    },
}

/// A 128-key frequency lookup table mapping MIDI keys `0..=127` to [`Hertz`].
///
/// Engine-owned counterpart of the built-in keyboard tables; authored scale definitions
/// and Scala/KBM provenance live in `perty_project::tuning`.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct TuningTable {
    frequencies: [Hertz; 128],
    name: &'static str,
}

impl TuningTable {
    /// Standard 12-tone equal temperament (A4 = 440 Hz).
    pub fn equal_temperament() -> Self {
        Self::equal_temperament_n(12, "12-TET")
    }

    /// 12-note just intonation relative to C with A4 = 440 Hz.
    pub fn just_intonation() -> Self {
        let ratios: [f32; 12] = [
            1.0,
            16.0 / 15.0,
            9.0 / 8.0,
            6.0 / 5.0,
            5.0 / 4.0,
            4.0 / 3.0,
            45.0 / 32.0,
            3.0 / 2.0,
            8.0 / 5.0,
            5.0 / 3.0,
            9.0 / 5.0,
            15.0 / 8.0,
        ];
        Self::from_ratios(&ratios, "Just Intonation")
    }

    /// 12-note Pythagorean tuning based on pure 3:2 fifths with A4 = 440 Hz.
    pub fn pythagorean() -> Self {
        let fifth_indices: [(i32, usize); 12] = [
            (0, 0),
            (-5, 1),
            (2, 2),
            (-3, 3),
            (4, 4),
            (-1, 5),
            (6, 6),
            (1, 7),
            (-4, 8),
            (3, 9),
            (-2, 10),
            (5, 11),
        ];

        let mut ratios = [0.0_f32; 12];
        for &(fifth_count, pitch_class) in &fifth_indices {
            let raw = (3.0_f32 / 2.0).powi(fifth_count);
            let normalized = if raw >= 1.0 {
                raw / 2.0_f32.powi(raw.log2().floor() as i32)
            } else {
                raw * 2.0_f32.powi((-raw.log2()).ceil() as i32)
            };
            ratios[pitch_class] = normalized;
        }
        Self::from_ratios(&ratios, "Pythagorean")
    }

    /// 19-tone equal temperament (A4 = 440 Hz).
    pub fn equal_temperament_19() -> Self {
        Self::equal_temperament_n(19, "19-TET")
    }

    /// 31-tone equal temperament (A4 = 440 Hz).
    pub fn equal_temperament_31() -> Self {
        Self::equal_temperament_n(31, "31-TET")
    }

    /// Look up the frequency for a MIDI note.
    #[inline]
    pub const fn note_to_freq(&self, note: MidiNote) -> Hertz {
        self.frequencies[note.as_index()]
    }

    /// Human-readable name of this table.
    #[inline]
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    fn from_ratios(ratios: &[f32; 12], name: &'static str) -> Self {
        let c4_freq = 440.0 / ratios[9];
        let mut frequencies = [Hertz::ZERO; 128];
        for i in 0..128_u8 {
            let pitch_class = usize::from(i % 12);
            let octave = i32::from(i / 12) - 5;
            let freq = c4_freq * ratios[pitch_class] * 2.0_f32.powi(octave);
            frequencies[usize::from(i)] = Hertz::new(freq).unwrap_or(Hertz::ZERO);
        }
        Self { frequencies, name }
    }

    fn equal_temperament_n(divisions: u16, name: &'static str) -> Self {
        let mut frequencies = [Hertz::ZERO; 128];
        let n = f32::from(divisions);
        for i in 0..128_u8 {
            let freq = 440.0 * 2.0_f32.powf((f32::from(i) - 69.0) / n);
            frequencies[usize::from(i)] = Hertz::new(freq).unwrap_or(Hertz::ZERO);
        }
        Self { frequencies, name }
    }
}

impl Default for TuningTable {
    fn default() -> Self {
        Self::equal_temperament()
    }
}

/// A digest of a prepared tuning's content.
///
/// `SOUND-INV-021` requires derivation to be deterministic and to carry a digest, so that two
/// preparations of one definition are the same table and a report can say so. Computed over the
/// bit patterns of all 128 frequencies, so two tables agree exactly or not at all — a
/// tolerance here would make two audibly different scales report as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct TuningDigest(u64);

impl TuningDigest {
    /// The raw digest.
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for TuningDigest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "tuning {:016x}", self.0)
    }
}

/// The immutable key-to-frequency mapping one execution scope resolves through.
///
/// Shared rather than copied: `SOUND-INV-021` requires every node of one scope to reference the
/// same one, so a scope cannot resolve two keys two ways.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreparedTuning {
    frequencies: [Hertz; 128],
    digest: TuningDigest,
}

impl PreparedTuning {
    /// Prepare a [`TuningTable`], refusing any key whose frequency is unusable.
    ///
    /// Runs off the audio thread. Every later resolution is an index, which is what makes the
    /// refusal worth doing here: this is the last place a diagnostic can be produced.
    pub fn prepare(table: &TuningTable) -> Result<Self, TuningError> {
        Self::from_frequencies(table.frequencies)
    }

    /// Validate a complete off-thread derived keyboard table and compute its digest.
    /// This carries no persisted representation or claim about authored mapping completeness.
    /// # Errors
    /// Refuses any non-finite, zero, negative, or otherwise unusable frequency.
    pub fn from_frequencies(values: [Hertz; 128]) -> Result<Self, TuningError> {
        let mut frequencies = [Hertz::ZERO; 128];
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for index in 0..128_u8 {
            let key = MidiNote::new(index).unwrap_or(MidiNote::MIN);
            let hz = values[usize::from(index)].as_f32();
            if !hz.is_finite() || hz <= 0.0 {
                return Err(TuningError::KeyNotUsable { key, frequency: hz });
            }
            frequencies[key.as_index()] =
                Hertz::new(hz).map_err(|_| TuningError::KeyNotUsable { key, frequency: hz })?;
            // FNV-1a over the bit pattern. Deterministic, allocation-free, and it needs no
            // dependency — `sha2` is a dev-dependency here and a digest that only exists in
            // test builds is not one the report can carry.
            for byte in hz.to_bits().to_le_bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        Ok(Self {
            frequencies,
            digest: TuningDigest(hash),
        })
    }

    /// Standard twelve-tone equal temperament, for a plan that selects no tuning.
    ///
    /// Not a default in the sense of a fallback: a plan states which tuning it uses, and this
    /// is the one nearly every project states. It is built through `prepare` like any other, so
    /// it carries a real digest rather than a special case.
    pub fn equal_temperament() -> Result<Self, TuningError> {
        Self::prepare(&TuningTable::equal_temperament())
    }

    /// The frequency a key resolves to.
    ///
    /// **Real-time legal**: one bounds-free index into a fixed array, because `MidiNote` is
    /// `0..=127` by construction and the array is 128 long. There is no failure to report and
    /// so no `Result` to unwrap on the audio thread.
    pub const fn frequency_of(&self, key: MidiNote) -> Hertz {
        self.frequencies[key.as_index()]
    }

    /// What this table is, for the resource report and for comparing two preparations.
    pub const fn digest(&self) -> TuningDigest {
        self.digest
    }

    /// The bytes one prepared table occupies.
    ///
    /// Charged **once** to a plan's immutable prepared total however many nodes reference it,
    /// which is what makes a second scale visible in the report as something other than a
    /// second node.
    #[must_use]
    pub const fn prepared_bytes() -> u64 {
        size_of::<Self>() as u64
    }
}
