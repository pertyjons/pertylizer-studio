//! Deterministic, RT-safe SplitMix64 hashing for the YAMS real-time VM.

/// Golden-ratio odd constant — the SplitMix64 increment.
const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// SplitMix64 finalizer: a deterministic 64-bit mix. Pure arithmetic, RT-safe,
/// reproducible for a given seed.
#[must_use]
pub fn splitmix64(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(SPLITMIX_GAMMA);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Deterministic pseudo-random value in `[0, 1)` from a 64-bit seed
/// ([`splitmix64`] reduced to a unit float).
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn splitmix64_unit(seed: u64) -> f32 {
    // Top 24 bits → [0, 1); 2^24 = 16_777_216 (exactly representable in f32).
    ((splitmix64(seed) >> 40) as f32) / 16_777_216.0
}

#[cfg(test)]
mod tests;
