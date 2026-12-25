//! Native fixed-resolution wavetable banks with interpolation in phase and position.
use super::PitchGlideState;
use crate::quantities::{Gain, Hertz, NormalizedValue, PitchCents, Seconds, Semitones};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveBank {
    Basic,
    Harmonics,
    Pwm,
    Formant,
    Digital,
    Warm,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WavetableSettings {
    pub bank: WaveBank,
    pub position: NormalizedValue,
    pub detune: PitchCents,
    pub octave: Semitones,
    pub level: Gain,
    pub glide_time: Seconds,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WavetableState {
    pub(crate) pitch: Hertz,
    pub(crate) phase: crate::dsp::Phase,
    pub(crate) phase_sub: f32,
    pub(crate) glide: PitchGlideState,
}
impl Default for WavetableState {
    fn default() -> Self {
        Self {
            pitch: Hertz::A4,
            phase: crate::dsp::Phase::ZERO,
            phase_sub: 0.0,
            glide: Default::default(),
        }
    }
}

const LENGTH: usize = 512;
const WAVES: usize = 5;
pub(crate) const SAMPLES: usize = WAVES * LENGTH;

#[path = "wavetable_bank.rs"]
mod bank;
pub(crate) use bank::prepare;

pub(crate) fn read(tables: &[f32], phase: f32, position: f32) -> f32 {
    if tables.len() != SAMPLES {
        return 0.0;
    }
    let position = position.clamp(0.0, 1.0) * (WAVES - 1) as f32;
    let wave = (position as usize).min(WAVES - 1);
    let at = phase * LENGTH as f32;
    let index = (at as usize) % LENGTH;
    let lookup = |wave: usize| {
        let a = tables[wave * LENGTH + index];
        let b = tables[wave * LENGTH + (index + 1) % LENGTH];
        a + (b - a) * at.fract()
    };
    let a = lookup(wave);
    a + (lookup((wave + 1).min(WAVES - 1)) - a) * position.fract()
}
