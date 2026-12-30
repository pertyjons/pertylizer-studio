//! YIN fundamental pitch and harmonic tuner analyzer (Hz, MIDI note, cents deviation).

use super::{AnalysisError, clean_sample};
use perty_core::{
    midi::MidiNote,
    units::{DeviceSampleRate, Hertz},
};

/// Configuration for [`TunerAnalyzer`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct TunerConfig {
    pub sample_rate: DeviceSampleRate,
    /// Minimum detectable pitch (default `27.5 Hz` = A0).
    pub min_frequency: Hertz,
    /// Maximum detectable pitch (default `4186.0 Hz` = C8).
    pub max_frequency: Hertz,
    /// Concert A4 reference pitch (default `Hertz::A4` = `440.0 Hz`).
    pub reference_a4: Hertz,
    /// YIN CMNDF threshold in `(0.01, 0.5]` (lower = stricter harmonic purity; default `0.15`).
    pub yin_threshold: f32,
    /// Minimum RMS signal gate below which no pitch is reported (default `1e-3` = `-60 dBFS`).
    pub min_rms: f32,
}

impl TunerConfig {
    /// Standard chromatic tuner (`A0..C8`, `A4 = 440 Hz`) at `sample_rate`.
    pub fn default_for(sample_rate: DeviceSampleRate) -> Self {
        Self {
            sample_rate,
            min_frequency: Hertz::new(27.5).unwrap_or(Hertz::ONE),
            max_frequency: Hertz::new(4186.0).unwrap_or(Hertz::A4),
            reference_a4: Hertz::A4,
            yin_threshold: 0.15,
            min_rms: 1e-3,
        }
    }

    fn validate(self) -> Result<Self, AnalysisError> {
        let nyquist = self.sample_rate.as_f32() * 0.5;
        let min_hz = self.min_frequency.as_f32();
        let max_hz = self.max_frequency.as_f32();
        let a4_hz = self.reference_a4.as_f32();
        if min_hz < 16.0 || max_hz <= min_hz || max_hz >= nyquist {
            return Err(AnalysisError::OutOfDomain {
                field: "pitch_range_hz",
            });
        }
        if !(220.0..=880.0).contains(&a4_hz) {
            return Err(AnalysisError::OutOfDomain {
                field: "reference_a4",
            });
        }
        if !self.yin_threshold.is_finite() || !(0.01..=0.5).contains(&self.yin_threshold) {
            return Err(AnalysisError::OutOfDomain {
                field: "yin_threshold",
            });
        }
        if !self.min_rms.is_finite() || self.min_rms < 0.0 {
            return Err(AnalysisError::OutOfDomain { field: "min_rms" });
        }
        Ok(self)
    }
}

/// Detected fundamental pitch with nearest 12-TET MIDI note and cent offset.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct PitchEstimate {
    /// Estimated fundamental frequency.
    pub frequency: Hertz,
    /// Nearest valid MIDI note (`0..=127`).
    pub midi_note: MidiNote,
    /// Deviation from `midi_note` in cents (`[-50.0, +50.0]`).
    pub cents: f32,
    /// Pitch periodicity confidence in `[0.0, 1.0]` (`1.0 - cmndf`).
    pub confidence: f32,
}

impl PitchEstimate {
    /// Human-readable pitch name (e.g. `"A4"`, `"C#3"`).
    #[must_use]
    pub fn note_name(self) -> String {
        const NAMES: [&str; 12] = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        let raw = i32::from(self.midi_note.as_u8());
        let pc = usize::try_from(raw.rem_euclid(12)).unwrap_or(0);
        let octave = raw / 12 - 1;
        format!("{}{octave}", NAMES[pc])
    }
}

/// Streaming YIN fundamental pitch estimator for off-thread tuning and harmonic inspection.
#[derive(Debug, Clone)]
#[must_use]
pub struct TunerAnalyzer {
    config: TunerConfig,
    window_frames: usize,
    max_lag: usize,
    min_lag: usize,
    hop_frames: usize,
    ring: Vec<f32>,
    write_pos: usize,
    filled: usize,
    since_hop: usize,
    ordered: Vec<f32>,
    diff: Vec<f64>,
    cmndf: Vec<f64>,
    estimate: Option<PitchEstimate>,
}

impl TunerAnalyzer {
    /// Construct a YIN tuner analyzer for `config`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn new(config: TunerConfig) -> Result<Self, AnalysisError> {
        let config = config.validate()?;
        let fs = f64::from(config.sample_rate.as_u32());
        let max_lag = ((fs / f64::from(config.min_frequency.as_f32())).ceil() as usize).max(4);
        let min_lag = ((fs / f64::from(config.max_frequency.as_f32())).floor() as usize).max(2);
        // Reserve one extra lag (`max_lag + 1`) so parabolic refinement at `tau == max_lag`
        // always has both neighbors in bounds.
        let window_frames = max_lag
            .checked_mul(2)
            .and_then(|n| n.checked_add(1))
            .ok_or(AnalysisError::InvalidSize {
                field: "min_frequency",
            })?;
        let hop_frames = (window_frames / 4).max(64);
        Ok(Self {
            config,
            window_frames,
            max_lag,
            min_lag,
            hop_frames,
            ring: vec![0.0; window_frames],
            write_pos: 0,
            filled: 0,
            since_hop: 0,
            ordered: vec![0.0; window_frames],
            diff: vec![0.0; max_lag + 2],
            cmndf: vec![0.0; max_lag + 2],
            estimate: None,
        })
    }

    /// Push mono samples and update pitch estimate whenever a hop completes.
    pub fn push_mono(&mut self, samples: &[f32]) {
        let n = self.ring.len();
        for &raw in samples {
            self.ring[self.write_pos] = clean_sample(raw);
            self.write_pos = (self.write_pos + 1) % n;
            self.filled = (self.filled + 1).min(n);
            self.since_hop += 1;
            if self.filled == n && self.since_hop >= self.hop_frames {
                self.since_hop = 0;
                self.evaluate();
            }
        }
    }

    /// Push interleaved stereo samples (`0.5 * (L + R)` mono sum).
    pub fn push_interleaved_stereo(&mut self, samples: &[f32]) {
        let n = self.ring.len();
        let frames = samples.len() / 2;
        for f in 0..frames {
            let mono = 0.5 * (clean_sample(samples[f * 2]) + clean_sample(samples[f * 2 + 1]));
            self.ring[self.write_pos] = mono;
            self.write_pos = (self.write_pos + 1) % n;
            self.filled = (self.filled + 1).min(n);
            self.since_hop += 1;
            if self.filled == n && self.since_hop >= self.hop_frames {
                self.since_hop = 0;
                self.evaluate();
            }
        }
    }

    /// Force an immediate YIN evaluation if the window is full.
    pub fn flush(&mut self) {
        if self.filled == self.window_frames {
            self.evaluate();
        }
    }

    /// Latest detected pitch, or `None` if silent or unpitched.
    pub const fn estimate(&self) -> Option<PitchEstimate> {
        self.estimate
    }

    /// Reset history and clear current pitch lock.
    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.write_pos = 0;
        self.filled = 0;
        self.since_hop = 0;
        self.estimate = None;
    }

    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    fn evaluate(&mut self) {
        let n = self.window_frames;
        let start = self.write_pos;
        let mut energy = 0.0_f64;
        for i in 0..n {
            let s = self.ring[(start + i) % n];
            self.ordered[i] = s;
            energy += f64::from(s) * f64::from(s);
        }
        let rms = (energy / n as f64).sqrt() as f32;
        if rms < self.config.min_rms {
            self.estimate = None;
            return;
        }

        // Step 1 & 2: YIN squared difference + cumulative mean normalized difference (CMNDF)
        // up to `max_lag + 1` so `max_lag` itself can be refined parabolically.
        let w = self.max_lag;
        self.diff[0] = 0.0;
        self.cmndf[0] = 1.0;
        let mut running_sum = 0.0_f64;

        for tau in 1..=(self.max_lag + 1) {
            let mut sum = 0.0_f64;
            for j in 0..w {
                let delta = f64::from(self.ordered[j]) - f64::from(self.ordered[j + tau]);
                sum += delta * delta;
            }
            self.diff[tau] = sum;
            running_sum += sum;
            self.cmndf[tau] = if running_sum > 1e-18 {
                sum * (tau as f64) / running_sum
            } else {
                1.0
            };
        }

        // Step 3: Find first local minimum below threshold in [min_lag, max_lag] (inclusive).
        let threshold = f64::from(self.config.yin_threshold);
        let mut chosen_tau: Option<usize> = None;
        let mut tau = self.min_lag;
        while tau <= self.max_lag {
            if self.cmndf[tau] < threshold {
                while tau < self.max_lag && self.cmndf[tau + 1] < self.cmndf[tau] {
                    tau += 1;
                }
                chosen_tau = Some(tau);
                break;
            }
            tau += 1;
        }

        let Some(best_tau) = chosen_tau else {
            self.estimate = None;
            return;
        };

        // Step 4: Parabolic interpolation on the raw difference function `d(tau)` (YIN Step 5;
        // interpolating CMNDF instead biases the minimum slightly toward smaller lags).
        let refined_tau = if best_tau > 0 && best_tau <= self.max_lag {
            let y0 = self.diff[best_tau - 1];
            let y1 = self.diff[best_tau];
            let y2 = self.diff[best_tau + 1];
            let denom = 2.0 * (y0 - 2.0 * y1 + y2);
            if denom.abs() > 1e-12 {
                let shift = ((y0 - y2) / denom).clamp(-0.5, 0.5);
                best_tau as f64 + shift
            } else {
                best_tau as f64
            }
        } else {
            best_tau as f64
        };

        let freq = (f64::from(self.config.sample_rate.as_u32()) / refined_tau) as f32;
        let Ok(frequency) = Hertz::new(freq) else {
            self.estimate = None;
            return;
        };
        if frequency < self.config.min_frequency || frequency > self.config.max_frequency {
            self.estimate = None;
            return;
        }

        let midi_float = 69.0
            + 12.0
                * (f64::from(frequency.as_f32()) / f64::from(self.config.reference_a4.as_f32()))
                    .log2();
        let rounded = midi_float.round();
        if !rounded.is_finite() || !(0.0..=127.0).contains(&rounded) {
            self.estimate = None;
            return;
        }
        let note_u8 = rounded as u8;
        let Ok(midi_note) = MidiNote::new(note_u8) else {
            self.estimate = None;
            return;
        };
        let cents_raw = ((midi_float - f64::from(note_u8)) * 100.0) as f32;
        if !cents_raw.is_finite() || cents_raw.abs() > 50.001 {
            self.estimate = None;
            return;
        }
        let cents = cents_raw.clamp(-50.0, 50.0);
        let confidence = (1.0 - self.cmndf[best_tau]).clamp(0.0, 1.0) as f32;

        self.estimate = Some(PitchEstimate {
            frequency,
            midi_note,
            cents,
            confidence,
        });
    }
}
