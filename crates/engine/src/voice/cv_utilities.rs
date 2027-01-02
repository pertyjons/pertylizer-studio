//! Sample-accurate CV utility settings and state: Slew Limiter, Sample & Hold,
//! Clock Divider, and Attenuverter.

use crate::controller::BipolarValue;
use crate::quantities::{Gain, Milliseconds, NormalizedValue};
use crate::voice::{StepCount, VoiceNoiseSeed};
pub use perty_core::modulation::{SampleHoldMode, SampleHoldSource, SlewShape};

/// Modulate a slew time in milliseconds by a bipolar CV signal (±2 octaves per unit CV).
#[inline]
#[must_use]
pub(crate) fn slew_time_ms(base_ms: f32, cv: f32) -> f64 {
    let scale = (cv.clamp(-4.0, 4.0) * 2.0).exp2();
    (f64::from(base_ms.max(0.0)) * f64::from(scale)).clamp(0.0, 10_000.0)
}

/// Authored controls for the sample-accurate Slew Limiter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlewLimiterSettings {
    /// Time to rise (ms, 0..=10000).
    pub rise: Milliseconds,
    /// Time to fall (ms, 0..=10000); ignored when `link` is true.
    pub fall: Milliseconds,
    /// When true, fall time tracks rise time.
    pub link: bool,
    /// Linear ramp or analog RC exponential curve.
    pub shape: SlewShape,
}

impl Default for SlewLimiterSettings {
    fn default() -> Self {
        Self {
            rise: Milliseconds::new(20.0).unwrap_or(Milliseconds::ZERO),
            fall: Milliseconds::new(20.0).unwrap_or(Milliseconds::ZERO),
            link: false,
            shape: SlewShape::Exponential,
        }
    }
}

/// Per-instance state for [`SlewLimiterSettings`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SlewLimiterState {
    /// Current slewed output value.
    pub(crate) current: f64,
}

/// Authored controls for the sample-accurate Sample & Hold / Track & Hold.
///
/// In `TrackAndHold` with `SampleHoldSource::Noise`, the output tracks continuous
/// internal bipolar white noise while `trig` is high and holds the last sample when
/// `trig` drops low (matching an analog Track & Hold fed by a noise source).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampleHoldSettings {
    /// Sample external `in` socket or internal deterministic bipolar noise.
    pub source: SampleHoldSource,
    /// Capture on trigger rising edge (`SampleAndHold`) or follow while high (`TrackAndHold`).
    pub mode: SampleHoldMode,
    /// Optional output smoothing time constant in milliseconds (0..=1000).
    pub slew: Milliseconds,
    /// Deterministic PRNG seed for `Noise` mode.
    pub seed: VoiceNoiseSeed,
}

impl Default for SampleHoldSettings {
    fn default() -> Self {
        Self {
            source: SampleHoldSource::Input,
            mode: SampleHoldMode::SampleAndHold,
            slew: Milliseconds::ZERO,
            seed: VoiceNoiseSeed::new(42),
        }
    }
}

/// Per-instance state for [`SampleHoldSettings`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SampleHoldState {
    /// Latest captured value.
    pub(crate) held: f64,
    /// Slewed output value.
    pub(crate) smoothed: f64,
    /// Previous trigger state for rising-edge detection.
    pub(crate) prev_trig: bool,
    /// Initialized SplitMix64 seed preserved across `RESET`.
    pub(crate) initial_seed: u64,
    /// Running SplitMix64 PRNG state.
    pub(crate) rng: u64,
}

impl SampleHoldState {
    /// Create a deterministically seeded state.
    #[must_use]
    pub const fn for_seed(seed: u32) -> Self {
        let initial_seed = (seed as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
        Self {
            held: 0.0,
            smoothed: 0.0,
            prev_trig: false,
            initial_seed,
            rng: initial_seed,
        }
    }

    /// Reset runtime state while keeping the instance's deterministic seed and edge state
    /// (preserving `prev_trig` avoids a spurious edge if trigger is already high on voice steal).
    pub(crate) const fn reset(&mut self) {
        self.held = 0.0;
        self.smoothed = 0.0;
        self.rng = self.initial_seed;
    }

    /// Draw a deterministic bipolar sample in `[-1.0, 1.0]`.
    #[inline]
    pub(crate) fn next_bipolar(&mut self) -> f64 {
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = crate::hash::splitmix64(self.rng);
        // Top 53 bits mapped uniformly to [0, 1), then scaled to [-1, 1].
        let unit = ((z >> 11) as f64) * (1.0 / ((1_u64 << 53) as f64));
        unit * 2.0 - 1.0
    }
}

/// Authored controls for the sample-accurate Clock Divider (divide-only, 1..=32).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClockDividerSettings {
    /// Integer division factor (`1..=32`).
    pub factor: StepCount,
    /// Step phase offset (`0..=31`, reduced modulo `factor`).
    pub phase: StepCount,
    /// Output gate pulse width as a fraction of the divided period (`0.01..=0.99`).
    pub pulse_width: NormalizedValue,
}

impl Default for ClockDividerSettings {
    fn default() -> Self {
        Self {
            factor: StepCount::new(2),
            phase: StepCount::new(0),
            pulse_width: NormalizedValue::new(0.5).unwrap_or(NormalizedValue::FULL),
        }
    }
}

/// Per-instance state for [`ClockDividerSettings`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClockDividerState {
    /// Incoming clock edge counter since last reset.
    pub(crate) count: u32,
    /// Previous clock input high state.
    pub(crate) prev_clock: bool,
    /// Previous reset input high state.
    pub(crate) prev_reset: bool,
    /// Samples elapsed since the previous clock rising edge.
    pub(crate) samples_since_clock: u64,
    /// Most recently measured incoming clock period in samples (`0` until two edges arrive).
    pub(crate) clock_period: u64,
    /// Remaining high samples of the active output gate pulse.
    pub(crate) pulse_remaining: u64,
    /// Pending pulse width deferred by one low gap sample so consecutive pulses never merge.
    pub(crate) pending_pulse: u64,
    /// Whether the very first pulse (before period measurement) is tracking `clock_high`.
    pub(crate) first_pulse: bool,
    /// Whether the previous output sample was high.
    pub(crate) prev_out_high: bool,
    /// Whether at least one clock rising edge has arrived since reset.
    pub(crate) started: bool,
}

impl ClockDividerState {
    /// Reset counters and measured period while preserving input edge states.
    pub(crate) const fn reset_cycle(&mut self) {
        self.count = 0;
        self.samples_since_clock = 0;
        self.clock_period = 0;
        self.pulse_remaining = 0;
        self.pending_pulse = 0;
        self.first_pulse = false;
        self.started = false;
    }
}

/// Authored controls for the stateless CV Attenuverter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttenuverterSettings {
    /// Bipolar scale factor (`-2.0..=2.0`).
    pub scale: Gain,
    /// Constant DC offset added after scaling (`-1.0..=1.0`).
    pub offset: BipolarValue,
    /// When true, clamps output to `[-1.0, 1.0]`.
    pub clamp: bool,
}

impl Default for AttenuverterSettings {
    fn default() -> Self {
        Self {
            scale: Gain::UNITY,
            offset: BipolarValue::ZERO,
            clamp: false,
        }
    }
}
