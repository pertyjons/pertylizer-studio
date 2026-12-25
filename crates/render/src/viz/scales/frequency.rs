//! Logarithmic frequency axis.
use super::*;

/// Logarithmic frequency scale (`20 Hz..20 kHz` standard) with decade/musical ticks.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct LogFrequencyScale {
    pub(super) min_hz: f64,
    pub(super) max_hz: f64,
    pub(super) log_min: f64,
    pub(super) log_max: f64,
}

impl LogFrequencyScale {
    /// Standard audible spectrum range (`20 Hz..20 kHz`).
    pub fn audio_default() -> Self {
        Self {
            min_hz: 20.0,
            max_hz: 20_000.0,
            log_min: 20.0_f64.ln(),
            log_max: 20_000.0_f64.ln(),
        }
    }

    /// Construct a logarithmic frequency scale with strictly positive `min_hz < max_hz`.
    pub fn new(min_hz: f64, max_hz: f64) -> Result<Self, VizError> {
        if !min_hz.is_finite() || !max_hz.is_finite() || min_hz <= 0.0 || max_hz <= 0.0 {
            return Err(VizError::NonPositiveLogBound);
        }
        if min_hz >= max_hz {
            return Err(VizError::InvalidBounds {
                field: "frequency_hz",
            });
        }
        Ok(Self {
            min_hz,
            max_hz,
            log_min: min_hz.ln(),
            log_max: max_hz.ln(),
        })
    }

    pub const fn min_hz(self) -> f64 {
        self.min_hz
    }

    pub const fn max_hz(self) -> f64 {
        self.max_hz
    }

    /// Map frequency in Hz to normalized `[0.0, 1.0]` position.
    #[must_use]
    pub fn hz_to_norm(self, hz: f64) -> f32 {
        if !hz.is_finite() || hz <= self.min_hz {
            return 0.0;
        }
        if hz >= self.max_hz {
            return 1.0;
        }
        ((hz.ln() - self.log_min) / (self.log_max - self.log_min)).clamp(0.0, 1.0) as f32
    }

    /// Map normalized `[0.0, 1.0]` position back to Hz.
    #[must_use]
    pub fn norm_to_hz(self, norm: f32) -> f64 {
        let n = f64::from(norm.clamp(0.0, 1.0));
        (self.log_min + n * (self.log_max - self.log_min)).exp()
    }

    /// Standard decade + 2/5 sub-decade audio frequency ticks.
    #[must_use]
    pub fn ticks(self) -> Vec<AxisTick> {
        const CANDIDATES: &[(f64, bool, &str)] = &[
            (20.0, true, "20 Hz"),
            (30.0, false, ""),
            (40.0, false, ""),
            (50.0, true, "50"),
            (60.0, false, ""),
            (80.0, false, ""),
            (100.0, true, "100"),
            (200.0, true, "200"),
            (300.0, false, ""),
            (500.0, true, "500"),
            (1_000.0, true, "1 kHz"),
            (2_000.0, true, "2k"),
            (3_000.0, false, ""),
            (5_000.0, true, "5k"),
            (10_000.0, true, "10 kHz"),
            (20_000.0, true, "20k"),
        ];
        let mut out = Vec::new();
        for &(hz, major, label) in CANDIDATES {
            if hz >= self.min_hz && hz <= self.max_hz {
                out.push(AxisTick {
                    norm: self.hz_to_norm(hz),
                    major,
                    label: label.to_owned(),
                });
            }
        }
        out
    }

    /// Format a hover readout string including nearest musical pitch (e.g. `"440.0 Hz (A4)"`).
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn format_readout(self, norm: f32) -> String {
        let hz = self.norm_to_hz(norm);
        let freq_str = if hz >= 1_000.0 {
            format!("{:.2} kHz", hz / 1_000.0)
        } else {
            format!("{hz:.1} Hz")
        };
        if (16.0..=16_000.0).contains(&hz) {
            let midi = (69.0 + 12.0 * (hz / 440.0).log2()).round() as i32;
            const NAMES: [&str; 12] = [
                "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
            ];
            let pc = usize::try_from(midi.rem_euclid(12)).unwrap_or(0);
            let oct = midi.div_euclid(12) - 1;
            format!("{freq_str} ({}{oct})", NAMES[pc])
        } else {
            freq_str
        }
    }
}
