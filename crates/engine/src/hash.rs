//! Deterministic, RT-safe hashing and seeded RNG for audio-thread randomness.

/// Golden-ratio odd constant — the SplitMix64 increment.
const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// SplitMix64 finalizer: a deterministic 64-bit mix. Pure arithmetic, RT-safe,
/// reproducible for a given seed.
#[must_use]
pub(crate) fn splitmix64(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(SPLITMIX_GAMMA);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Deterministic pseudo-random value in `[0, 1)` from a 64-bit seed.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub(crate) fn splitmix64_unit(seed: u64) -> f32 {
    // Top 24 bits -> [0, 1); 2^24 = 16_777_216 (every 24-bit integer fits exactly in f32).
    let top24 = (splitmix64(seed) >> 40) as u32;
    (f64::from(top24) as f32) / 16_777_216.0
}

/// Small deterministic stateful generator for audio-rate noise.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RtRng {
    state: u64,
}

impl RtRng {
    pub(crate) const DEFAULT_SEED: u64 = 0xA076_1D64_78BD_642F;

    pub(crate) const fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 { Self::DEFAULT_SEED } else { seed },
        }
    }

    pub(crate) fn next_unit(&mut self) -> f32 {
        self.state = splitmix64(self.state);
        splitmix64_unit(self.state)
    }

    pub(crate) fn next_bipolar(&mut self) -> f32 {
        self.next_unit() * 2.0 - 1.0
    }
}

impl Default for RtRng {
    fn default() -> Self {
        Self::new(Self::DEFAULT_SEED)
    }
}
