//! SID clock, model and quality choices.
use super::*;

/// SID master clock standard — sets the accumulator clock for pitch mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SidClock {
    /// PAL C64 clock (985 248 Hz).
    #[default]
    Pal,
    /// NTSC C64 clock (1 022 727 Hz).
    Ntsc,
}

impl SidClock {
    pub const ALL: [Self; 2] = [Self::Pal, Self::Ntsc];

    /// The chip clock frequency in Hz.
    #[must_use]
    pub fn clock_hz(self) -> f64 {
        match self {
            Self::Pal => 985_248.0,
            Self::Ntsc => 1_022_727.0,
        }
    }

    /// The driver frame rate in Hz (the waveform-sequence clock).
    #[must_use]
    pub fn frame_rate_hz(self) -> f32 {
        match self {
            Self::Pal => 50.0,
            Self::Ntsc => 60.0,
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Pal => "PAL",
            Self::Ntsc => "NTSC",
        }
    }

    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Pal => "pal",
            Self::Ntsc => "ntsc",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Pal => "PAL C64 master clock (985 248 Hz), 50 Hz driver frames.",
            Self::Ntsc => "NTSC C64 master clock (1 022 727 Hz), 60 Hz driver frames.",
        }
    }

    #[must_use]
    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or_default()
    }

    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Pal => 0,
            Self::Ntsc => 1,
        }
    }
}

/// SID chip model — selects the combined-waveform model and DAC curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SidModel {
    /// MOS 6581 (original, strongly non-linear DAC and bus behaviour).
    #[default]
    Mos6581,
    /// MOS 8580 (revised, near-linear DAC, cleaner waveform combining).
    Mos8580,
}

impl SidModel {
    pub const ALL: [Self; 2] = [Self::Mos6581, Self::Mos8580];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Mos6581 => "6581",
            Self::Mos8580 => "8580",
        }
    }

    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Mos6581 => "6581",
            Self::Mos8580 => "8580",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Mos6581 => {
                "MOS 6581 — the original chip: non-linear DAC and gritty combined waveforms."
            }
            Self::Mos8580 => "MOS 8580 — the revision: near-linear DAC, cleaner combining.",
        }
    }

    #[must_use]
    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or_default()
    }

    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Mos6581 => 0,
            Self::Mos8580 => 1,
        }
    }
}

/// Clock-domain conversion quality (plan §2 strategy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SidQuality {
    /// Hybrid: host-rate accumulator with PolyBLEP on pure-waveform and sync
    /// edges; combined-waveform and noise selections auto-escalate to the 4x
    /// oversampled path their step structure needs.
    #[default]
    Fast,
    /// Always 4x oversampled generation with half-band decimation.
    High,
}

impl SidQuality {
    pub const ALL: [Self; 2] = [Self::Fast, Self::High];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Fast => "Fast",
            Self::High => "High",
        }
    }

    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::High => "high",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Fast => {
                "Hybrid — PolyBLEP at host rate; combined/noise auto-oversample. Lowest CPU."
            }
            Self::High => "Always 4x oversampled with half-band decimation — cleanest.",
        }
    }

    #[must_use]
    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or_default()
    }

    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Fast => 0,
            Self::High => 1,
        }
    }
}
