//! Filter modes and models.
use super::*;

/// Filter types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum FilterMode {
    #[default]
    Lowpass,
    Highpass,
    Bandpass,
    Notch,
    Peak,
    LowShelf,
    HighShelf,
}

impl FilterMode {
    pub const ALL: [Self; 7] = [
        Self::Lowpass,
        Self::Highpass,
        Self::Bandpass,
        Self::Notch,
        Self::Peak,
        Self::LowShelf,
        Self::HighShelf,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Lowpass => "Lowpass",
            Self::Highpass => "Highpass",
            Self::Bandpass => "Bandpass",
            Self::Notch => "Notch",
            Self::Peak => "Peak",
            Self::LowShelf => "Low Shelf",
            Self::HighShelf => "High Shelf",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Lowpass => {
                "Passes frequencies below cutoff and attenuates above — removes brightness."
            }
            Self::Highpass => {
                "Passes frequencies above cutoff and attenuates below — removes body and rumble."
            }
            Self::Bandpass => {
                "Passes a band around cutoff, attenuating both sides — narrow and nasal."
            }
            Self::Notch => {
                "Attenuates a narrow band at cutoff, passing the rest — removes one frequency."
            }
            Self::Peak => "Boosts or cuts a band around cutoff — a resonant bell EQ.",
            Self::LowShelf => "Boosts or cuts everything below cutoff — a bass tilt.",
            Self::HighShelf => "Boosts or cuts everything above cutoff — a treble tilt.",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Lowpass => "lowpass",
            Self::Highpass => "highpass",
            Self::Bandpass => "bandpass",
            Self::Notch => "notch",
            Self::Peak => "peak",
            Self::LowShelf => "low_shelf",
            Self::HighShelf => "high_shelf",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "lowpass" | "lp" => Some(Self::Lowpass),
            "highpass" | "hp" => Some(Self::Highpass),
            "bandpass" | "bp" => Some(Self::Bandpass),
            "notch" => Some(Self::Notch),
            "peak" => Some(Self::Peak),
            "low_shelf" => Some(Self::LowShelf),
            "high_shelf" => Some(Self::HighShelf),
            _ => None,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|m| m == self).unwrap_or(0)
    }
}

/// Filter character model.
///
/// Selects the analog filter algorithm used for processing.
/// Standard uses the existing SVF, while Fluid/Screamer/Acid
/// provide distinct analog character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FilterModel {
    #[default]
    Standard,
    Fluid,
    Screamer,
    Acid,
    /// Karlsen fast ladder filter with constant Q.
    /// Algorithm source: <https://github.com/bdejong/musicdsp/blob/master/source/Filters/240-karlsen-fast-ladder.rst>
    Karlsen,
}

impl FilterModel {
    pub const ALL: [Self; 5] = [
        Self::Standard,
        Self::Fluid,
        Self::Screamer,
        Self::Acid,
        Self::Karlsen,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Fluid => "Fluid",
            Self::Screamer => "Screamer",
            Self::Acid => "Acid",
            Self::Karlsen => "Karlsen",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Standard => "Clean state-variable filter — neutral, transparent character.",
            Self::Fluid => "Morphing SVF — crossfades LP→BP→HP→Notch via the Morph control.",
            Self::Screamer => "Aggressive, overdriven voicing — screaming resonance.",
            Self::Acid => "TB-303-style ladder voicing — squelchy, acid resonance.",
            Self::Karlsen => {
                "Karlsen fast ladder with constant Q — warm, self-oscillating ladder tone."
            }
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Fluid => "fluid",
            Self::Screamer => "screamer",
            Self::Acid => "acid",
            Self::Karlsen => "karlsen",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "standard" => Some(Self::Standard),
            "fluid" => Some(Self::Fluid),
            "screamer" => Some(Self::Screamer),
            "acid" => Some(Self::Acid),
            "karlsen" => Some(Self::Karlsen),
            _ => None,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|m| m == self).unwrap_or(0)
    }
}
