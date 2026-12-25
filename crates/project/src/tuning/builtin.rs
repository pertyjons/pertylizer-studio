//! Authored builtin definitions; prepared frequency tables remain derived data.
use super::*;

/// Built-in authored tuning presets owned by `perty_project`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TuningPreset {
    /// Standard 12-tone equal temperament (A4 = 440 Hz).
    #[default]
    EqualTemperament,
    /// Just intonation with pure integer ratios.
    JustIntonation,
    /// Pythagorean tuning based on stacked 3:2 fifths.
    Pythagorean,
    /// 19-tone equal temperament.
    ET19,
    /// 31-tone equal temperament.
    ET31,
}

impl TuningPreset {
    /// All built-in tuning presets in canonical order.
    pub const ALL: [Self; 5] = [
        Self::EqualTemperament,
        Self::JustIntonation,
        Self::Pythagorean,
        Self::ET19,
        Self::ET31,
    ];

    /// Display name for the preset.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::EqualTemperament => "12-TET",
            Self::JustIntonation => "Just Intonation",
            Self::Pythagorean => "Pythagorean",
            Self::ET19 => "19-TET",
            Self::ET31 => "31-TET",
        }
    }

    /// Stable machine identifier for the preset.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::EqualTemperament => "equal_temperament",
            Self::JustIntonation => "just_intonation",
            Self::Pythagorean => "pythagorean",
            Self::ET19 => "et19",
            Self::ET31 => "et31",
        }
    }

    /// Look up a preset by its stable machine identifier.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "equal_temperament" => Some(Self::EqualTemperament),
            "just_intonation" => Some(Self::JustIntonation),
            "pythagorean" => Some(Self::Pythagorean),
            "et19" => Some(Self::ET19),
            "et31" => Some(Self::ET31),
            _ => None,
        }
    }

    /// Look up a preset by its index in [`Self::ALL`].
    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// Index of this preset in [`Self::ALL`].
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::EqualTemperament => 0,
            Self::JustIntonation => 1,
            Self::Pythagorean => 2,
            Self::ET19 => 3,
            Self::ET31 => 4,
        }
    }
}

impl TuningDefinition {
    /// Construct a shared builtin as ordinary canonical scale/mapping data.
    /// The caller owns identity allocation. This neither changes the default
    /// project writer nor imports a prepared V1 frequency table.
    pub fn from_builtin(
        preset: TuningPreset,
        id: TuningId,
        mapping: KeyboardMappingId,
    ) -> Result<Self, TuningError> {
        let (scale, origin) = match preset {
            TuningPreset::EqualTemperament | TuningPreset::ET19 | TuningPreset::ET31 => {
                let count: u16 = match preset {
                    TuningPreset::ET19 => 19,
                    TuningPreset::ET31 => 31,
                    _ => 12,
                };
                let mut degrees = Vec::with_capacity(usize::from(count));
                for step in 0..count {
                    let cents = Cents::new(f32::from(step) * 1200.0 / f32::from(count))
                        .map_err(|_| TuningError::NonFiniteCents)?;
                    degrees.push(ScaleInterval::Cents {
                        value: ScaleCents::try_from(cents)?,
                    });
                }
                (
                    ScaleDefinition::new(
                        ScaleInterval::Cents {
                            value: ScaleCents::try_from(Cents::OCTAVE)?,
                        },
                        degrees,
                    )?,
                    i32::from(MidiNote::A4.as_u8()),
                )
            }
            TuningPreset::JustIntonation | TuningPreset::Pythagorean => {
                // Constant source representations are checked before becoming
                // domain intervals, just like other authored ratio input.
                let ratios = match preset {
                    TuningPreset::JustIntonation => JUST_RATIOS,
                    _ => PYTHAGOREAN_RATIOS,
                };
                let mut degrees = Vec::with_capacity(ratios.len());
                for (numerator, denominator) in ratios {
                    degrees.push(ScaleInterval::Ratio {
                        numerator: NonZeroU32::new(numerator)
                            .ok_or(TuningError::InvalidDegreeOrder)?,
                        denominator: NonZeroU32::new(denominator)
                            .ok_or(TuningError::InvalidDegreeOrder)?,
                    });
                }
                (
                    ScaleDefinition::new(
                        ScaleInterval::Ratio {
                            numerator: NonZeroU32::new(2).ok_or(TuningError::InvalidPeriod)?,
                            denominator: NonZeroU32::MIN,
                        },
                        degrees,
                    )?,
                    0,
                )
            }
        };
        let mut keys = [ScaleDegree::new(0); 128];
        for (key, degree) in (0_i32..128).zip(&mut keys) {
            *degree = ScaleDegree::new(key - origin);
        }
        Self::new(
            id,
            preset.name().into(),
            scale,
            KeyboardMapping::new(mapping, keys),
            MidiNote::A4,
            ReferenceFrequency::try_from(Hertz::A4)?,
            None,
        )
    }
}

const JUST_RATIOS: [(u32, u32); 12] = [
    (1, 1),
    (16, 15),
    (9, 8),
    (6, 5),
    (5, 4),
    (4, 3),
    (45, 32),
    (3, 2),
    (8, 5),
    (5, 3),
    (9, 5),
    (15, 8),
];
const PYTHAGOREAN_RATIOS: [(u32, u32); 12] = [
    (1, 1),
    (256, 243),
    (9, 8),
    (32, 27),
    (81, 64),
    (4, 3),
    (729, 512),
    (3, 2),
    (128, 81),
    (27, 16),
    (16, 9),
    (243, 128),
];
