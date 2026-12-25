//! Triggered time-domain oscilloscope analyzer with sub-sample zero-crossing alignment.

use super::{AnalysisError, DisplayGain, TriggerLevel, clean_sample};
use perty_core::DeviceSampleRate;

/// Edge trigger mode for locking periodic waveforms on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub enum TriggerMode {
    /// Do not wait for a trigger crossing; display the newest `window_frames` samples.
    FreeRun,
    /// Lock on a rising crossing past the configured threshold.
    RisingEdge(TriggerLevel),
    /// Lock on a falling crossing past the configured threshold.
    FallingEdge(TriggerLevel),
}

impl Default for TriggerMode {
    fn default() -> Self {
        Self::RisingEdge(TriggerLevel::ZERO)
    }
}

/// Configuration for [`OscilloscopeAnalyzer`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct OscilloscopeConfig {
    pub sample_rate: DeviceSampleRate,
    /// Number of output frames displayed in each captured window (`>= 2`).
    pub window_frames: usize,
    /// Trigger selection.
    pub trigger: TriggerMode,
    /// Trigger arming hysteresis in `[0.0, 0.5]`.
    pub hysteresis: f32,
    /// Display amplitude multiplier (`> 0.0`), never alters audio.
    pub gain: DisplayGain,
    /// Start paused (matches persisted `initially_frozen`).
    pub initially_frozen: bool,
}

impl OscilloscopeConfig {
    /// Default 20 ms rising zero-crossing oscilloscope at `sample_rate`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn default_for(sample_rate: DeviceSampleRate) -> Self {
        let window_frames = ((f64::from(sample_rate.as_u32()) * 0.02).round() as usize).max(64);
        Self {
            sample_rate,
            window_frames,
            trigger: TriggerMode::default(),
            hysteresis: 0.01,
            gain: DisplayGain::UNITY,
            initially_frozen: false,
        }
    }

    fn validate(self) -> Result<Self, AnalysisError> {
        if self.window_frames < 2 || self.window_frames > 131_072 {
            return Err(AnalysisError::InvalidSize {
                field: "window_frames",
            });
        }
        if !self.hysteresis.is_finite() || !(0.0..=0.5).contains(&self.hysteresis) {
            return Err(AnalysisError::OutOfDomain {
                field: "hysteresis",
            });
        }
        Ok(self)
    }
}

/// Captured, trigger-aligned oscilloscope frame ready for display or inspection.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct OscilloscopeFrame {
    pub sample_rate: DeviceSampleRate,
    /// Display gain already applied to `left` and `right` samples.
    pub gain: DisplayGain,
    /// Left (or mono) display-gained samples.
    pub left: Vec<f32>,
    /// Optional right channel display-gained samples when fed stereo input.
    pub right: Option<Vec<f32>>,
    /// Whether a trigger edge was found inside the search region.
    pub triggered: bool,
    /// Fractional sample offset `[0.0, 1.0)` interpolated at the trigger crossing.
    pub sub_sample_offset: f32,
    /// Whether capture is currently frozen.
    pub frozen: bool,
}

/// Streaming triggered oscilloscope consuming mono or stereo tap frames off the audio thread.
#[derive(Debug, Clone)]
#[must_use]
pub struct OscilloscopeAnalyzer {
    config: OscilloscopeConfig,
    ring_l: Vec<f32>,
    ring_r: Vec<f32>,
    has_stereo: bool,
    write_pos: usize,
    filled: usize,
    frozen: bool,
    last_frame: OscilloscopeFrame,
}

impl OscilloscopeAnalyzer {
    /// Prepare an oscilloscope analyzer with preallocated history ring.
    pub fn new(config: OscilloscopeConfig) -> Result<Self, AnalysisError> {
        let config = config.validate()?;
        // Hold 2× window + 2 guard samples so we can search a full window for a trigger
        // and still emit a complete `window_frames` trace with sub-sample interpolation.
        let ring_len = config
            .window_frames
            .checked_mul(2)
            .and_then(|n| n.checked_add(4))
            .ok_or(AnalysisError::InvalidSize {
                field: "window_frames",
            })?;
        let empty = OscilloscopeFrame {
            sample_rate: config.sample_rate,
            gain: config.gain,
            left: vec![0.0; config.window_frames],
            right: None,
            triggered: false,
            sub_sample_offset: 0.0,
            frozen: config.initially_frozen,
        };
        Ok(Self {
            frozen: config.initially_frozen,
            config,
            ring_l: vec![0.0; ring_len],
            ring_r: vec![0.0; ring_len],
            has_stereo: false,
            write_pos: 0,
            filled: 0,
            last_frame: empty,
        })
    }

    /// Freeze or resume capture without losing the current displayed frame.
    pub fn set_frozen(&mut self, frozen: bool) {
        self.frozen = frozen;
        self.last_frame.frozen = frozen;
    }

    /// Whether the oscilloscope is currently frozen.
    #[must_use]
    pub const fn is_frozen(&self) -> bool {
        self.frozen
    }

    /// Update the trigger mode dynamically.
    pub fn set_trigger(&mut self, trigger: TriggerMode) {
        self.config.trigger = trigger;
    }

    /// Update the display gain multiplier dynamically.
    pub fn set_gain(&mut self, gain: DisplayGain) {
        self.config.gain = gain;
    }

    /// Push mono samples from a tap read.
    pub fn push_mono(&mut self, samples: &[f32]) {
        if self.frozen || samples.is_empty() {
            return;
        }
        let len = self.ring_l.len();
        for &raw in samples {
            let s = clean_sample(raw);
            self.ring_l[self.write_pos] = s;
            self.ring_r[self.write_pos] = s;
            self.write_pos = (self.write_pos + 1) % len;
            self.filled = (self.filled + 1).min(len);
        }
        self.has_stereo = false;
        self.rebuild_frame();
    }

    /// Push interleaved stereo `[L0, R0, L1, R1, ...]` samples from a tap read.
    pub fn push_interleaved_stereo(&mut self, samples: &[f32]) {
        if self.frozen || samples.len() < 2 {
            return;
        }
        let len = self.ring_l.len();
        let frames = samples.len() / 2;
        for f in 0..frames {
            self.ring_l[self.write_pos] = clean_sample(samples[f * 2]);
            self.ring_r[self.write_pos] = clean_sample(samples[f * 2 + 1]);
            self.write_pos = (self.write_pos + 1) % len;
            self.filled = (self.filled + 1).min(len);
        }
        self.has_stereo = true;
        self.rebuild_frame();
    }

    /// Latest captured oscilloscope frame.
    pub fn frame(&self) -> &OscilloscopeFrame {
        &self.last_frame
    }

    /// Reset internal ring buffers to silence.
    pub fn reset(&mut self) {
        self.ring_l.fill(0.0);
        self.ring_r.fill(0.0);
        self.write_pos = 0;
        self.filled = 0;
        self.last_frame.left.fill(0.0);
        if let Some(right) = self.last_frame.right.as_mut() {
            right.fill(0.0);
        }
        self.last_frame.triggered = false;
        self.last_frame.sub_sample_offset = 0.0;
    }

    #[inline]
    fn read_ring(ring: &[f32], oldest: usize, offset: usize) -> f32 {
        ring[(oldest + offset) % ring.len()]
    }

    fn rebuild_frame(&mut self) {
        let win = self.config.window_frames;
        let len = self.ring_l.len();
        let min_required = match self.config.trigger {
            TriggerMode::FreeRun => win,
            TriggerMode::RisingEdge(_) | TriggerMode::FallingEdge(_) => win + 1,
        };
        if self.filled < min_required {
            return;
        }
        let oldest = (self.write_pos + len - self.filled) % len;
        let available = self.filled;
        let gain = self.config.gain.as_f32();

        let (start_idx, frac, triggered) = match self.config.trigger {
            TriggerMode::FreeRun => (available - win, 0.0, false),
            TriggerMode::RisingEdge(level) => {
                let max_start = available - win - 1;
                self.find_trigger(oldest, max_start, level.as_f32(), true)
            }
            TriggerMode::FallingEdge(level) => {
                let max_start = available - win - 1;
                self.find_trigger(oldest, max_start, level.as_f32(), false)
            }
        };

        self.last_frame.left.resize(win, 0.0);
        let interp = |ring: &[f32], idx: usize, frac: f32| -> f32 {
            let a = Self::read_ring(ring, oldest, idx);
            let b = if idx + 1 < available {
                Self::read_ring(ring, oldest, idx + 1)
            } else {
                a
            };
            (a + (b - a) * frac) * gain
        };

        for i in 0..win {
            self.last_frame.left[i] = interp(&self.ring_l, start_idx + i, frac);
        }
        if self.has_stereo {
            let right = self.last_frame.right.get_or_insert_with(|| vec![0.0; win]);
            right.resize(win, 0.0);
            for i in 0..win {
                right[i] = interp(&self.ring_r, start_idx + i, frac);
            }
        } else {
            self.last_frame.right = None;
        }
        self.last_frame.gain = self.config.gain;
        self.last_frame.triggered = triggered;
        self.last_frame.sub_sample_offset = frac;
        self.last_frame.frozen = self.frozen;
    }

    fn find_trigger(
        &self,
        oldest: usize,
        max_start: usize,
        threshold: f32,
        rising: bool,
    ) -> (usize, f32, bool) {
        let hyst = self.config.hysteresis;
        let mut armed = false;
        let mut best: Option<(usize, f32)> = None;

        for idx in 0..=max_start {
            let s0 = Self::read_ring(&self.ring_l, oldest, idx);
            let s1 = Self::read_ring(&self.ring_l, oldest, idx + 1);
            if rising {
                if s0 <= threshold - hyst {
                    armed = true;
                }
                if armed && s0 < threshold && s1 >= threshold {
                    let denom = s1 - s0;
                    let frac = if denom > 1e-12 {
                        ((threshold - s0) / denom).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    best = Some((idx, frac));
                    armed = false;
                }
            } else {
                if s0 >= threshold + hyst {
                    armed = true;
                }
                if armed && s0 > threshold && s1 <= threshold {
                    let denom = s0 - s1;
                    let frac = if denom > 1e-12 {
                        ((s0 - threshold) / denom).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    best = Some((idx, frac));
                    armed = false;
                }
            }
        }

        match best {
            Some((idx, frac)) => (idx, frac, true),
            None => (self.filled - self.config.window_frames, 0.0, false),
        }
    }
}
