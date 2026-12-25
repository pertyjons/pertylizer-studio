//! Deterministic noise colours for voice-scoped generators.
use crate::dsp::NoiseState;
use crate::quantities::Gain;

use super::VoiceNoiseSeed;

/// Spectral colour or clocked generator selected by the patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoiseColor {
    White,
    Pink,
    Brown,
    Blue,
    Violet,
    Lfsr,
    Chip,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseSettings {
    pub color: NoiseColor,
    pub level: Gain,
    pub seed: VoiceNoiseSeed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorNoiseState {
    seed: VoiceNoiseSeed,
    random: NoiseState,
    octaves: [f32; 8],
    counter: u32,
    brown: f32,
    previous: f32,
    register: u32,
    clock: f64,
}

impl ColorNoiseState {
    pub(crate) fn new(seed: VoiceNoiseSeed) -> Self {
        Self {
            seed,
            random: NoiseState::new(seed.as_u32()),
            octaves: [0.0; 8],
            counter: 0,
            brown: 0.0,
            previous: 0.0,
            register: (seed.as_u32() & 0x7f_ffff).max(1),
            clock: 0.0,
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new(self.seed);
    }

    pub(crate) fn brown_coeffs(rate: f32) -> (f32, f32) {
        // Scale the leaky-integrator pole and input gain relative to 48 kHz
        // so the -3 dB corner frequency and steady-state RMS stay constant across sample rates.
        let pole = 0.995_f32.powf(48_000.0 / rate.max(1.0));
        let gain = 0.08 * ((1.0 - pole * pole) / (1.0 - 0.995 * 0.995)).sqrt();
        (pole, gain)
    }

    pub(crate) fn sample(
        &mut self,
        color: NoiseColor,
        rate: f32,
        brown_pole: f32,
        brown_gain: f32,
    ) -> f32 {
        let white = self.random.next_bipolar();
        match color {
            NoiseColor::White => white,
            NoiseColor::Pink | NoiseColor::Blue => {
                self.counter = self.counter.wrapping_add(1);
                if let Some(band) = self.octaves.get_mut(self.counter.trailing_zeros() as usize) {
                    *band = self.random.next_bipolar();
                }
                let mut sum = white;
                for band in self.octaves {
                    sum += band;
                }
                let pink = sum / 9.0;
                let difference = pink - self.previous;
                self.previous = pink;
                if color == NoiseColor::Pink {
                    pink
                } else {
                    difference * 0.5
                }
            }
            NoiseColor::Brown => {
                self.brown = (self.brown * brown_pole + white * brown_gain).clamp(-1.0, 1.0);
                self.brown
            }
            NoiseColor::Violet => {
                let difference = white - self.previous;
                self.previous = white;
                difference * 0.5
            }
            NoiseColor::Lfsr | NoiseColor::Chip => {
                let chip = color == NoiseColor::Chip;
                self.clock += (if chip { 11_025.0 } else { 6_000.0 } / f64::from(rate)).min(1.0);
                if self.clock >= 1.0 {
                    self.clock -= 1.0;
                    let tap = if chip { 5 } else { 1 };
                    self.register &= if chip { 0x7f_ffff } else { 0x7fff };
                    let bit = (self.register ^ (self.register >> tap)) & 1;
                    let width = if chip { 23 } else { 15 };
                    self.register = (self.register >> 1) | (bit << (width - 1));
                    self.register = self.register.max(1);
                }
                if chip {
                    f32::from(self.register.to_le_bytes()[0]) / 127.5 - 1.0
                } else if self.register & 1 == 0 {
                    -1.0
                } else {
                    1.0
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
