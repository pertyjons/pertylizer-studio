//! Choices and registers of the SID oscillator.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{choice::choice, units::NormalizedValue};

choice! {
    /// SID master clock standard — sets the accumulator clock for pitch mapping.
    SidClock {
        #[default]
        Pal = "PAL", "PAL C64 master clock (985 248 Hz), 50 Hz driver frames.";
        Ntsc = "NTSC", "NTSC C64 master clock (1 022 727 Hz), 60 Hz driver frames.";
    }
}

choice! {
    /// SID chip model — selects the combined-waveform model and DAC curve.
    SidModel {
        #[default]
        Mos6581 = "6581", "MOS 6581 — the original chip: non-linear DAC and gritty combined waveforms.";
        Mos8580 = "8580", "MOS 8580 — the revision: near-linear DAC, cleaner combining.";
    }
}

choice! {
    /// Clock-domain conversion quality.
    SidQuality {
        #[default]
        Fast = "Fast", "Hybrid — PolyBLEP at host rate; combined/noise auto-oversample. Lowest CPU.";
        High = "High", "Always 4x oversampled with half-band decimation — cleanest.";
    }
}

impl SidClock {
    /// The chip clock in Hz.
    #[must_use]
    pub const fn clock_hz(self) -> f64 {
        match self {
            Self::Pal => 985_248.0,
            Self::Ntsc => 1_022_727.0,
        }
    }

    /// How many steps of a sequence the driver plays each second.
    #[must_use]
    pub const fn frame_rate_hz(self) -> f32 {
        match self {
            Self::Pal => 50.0,
            Self::Ntsc => 60.0,
        }
    }
}

/// A value outside the range of its SID register.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("SID register value outside its supported range")]
pub struct SidRegisterRange;

macro_rules! register {
    ($(#[$meta:meta])* $Name:ident($raw:ident as $wire:literal), $get:ident, $min:literal..=$max:literal, $default:literal) => {
        $(#[$meta])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(try_from = $wire, into = $wire)]
        #[must_use]
        pub struct $Name($raw);

        impl $Name {
            /// The value of a new oscillator.
            pub const DEFAULT: Self = Self($default);
            /// The largest value.
            pub const MAX: Self = Self($max);

            /// The value of the register.
            #[must_use]
            pub const fn $get(self) -> $raw {
                self.0
            }
        }

        impl Default for $Name {
            fn default() -> Self {
                Self::DEFAULT
            }
        }

        impl TryFrom<$raw> for $Name {
            type Error = SidRegisterRange;

            fn try_from(value: $raw) -> Result<Self, Self::Error> {
                if ($min..=$max).contains(&value) {
                    Ok(Self(value))
                } else {
                    Err(SidRegisterRange)
                }
            }
        }

        impl From<$Name> for $raw {
            fn from(value: $Name) -> Self {
                value.0
            }
        }
    };
}

register!(
    /// The frequency of the oscillator.
    SidFrequencyRegister(u32 as "u32"), as_u32, 0..=0xFFFF, 0
);
register!(
    /// The pulse width of the oscillator.
    SidPulseWidthRegister(u32 as "u32"), as_u32, 0..=0xFFF, 2048
);
register!(
    /// The number of steps in the sequence. Zero turns it off.
    SidSequenceLength(u8 as "u8"), as_u8, 0..=16, 0
);
register!(
    /// The number of driver frames for each step.
    SidSequenceRate(u8 as "u8"), as_u8, 1..=16, 1
);
register!(
    /// The waveforms of one step, one bit each.
    SidWaveformMask(u8 as "u8"), as_u8, 0..=15, 0
);
register!(
    /// The steps that set their own frequency, one bit each.
    SidFrequencyMask(u32 as "u32"), as_u32, 0..=0xFFFF, 0
);
register!(
    /// The first state of the 23-bit noise register, which must not be zero.
    SidSeed(u32 as "u32"), as_u32, 1..=0x7F_FFFF, 0x7F_FFFF
);

impl SidPulseWidthRegister {
    /// The register as a part of its largest value.
    pub fn as_normalized(self) -> NormalizedValue {
        NormalizedValue::saturating(self.0 as f32 / Self::MAX.0 as f32)
    }

    /// The nearest register step.
    pub fn from_normalized(value: NormalizedValue) -> Self {
        Self((value.as_f32() * Self::MAX.0 as f32).round() as u32)
    }
}
