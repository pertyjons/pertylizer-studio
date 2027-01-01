//! The terminating voice's output policy (`SOUND-INV-037`).

/// Limiting applied after a voice's master gain and constant-power pan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum OutputLimiting {
    /// V1's enabled soft knee, with its fixed -0.3 dB threshold.
    SoftKnee,
    /// V1's disabled-limiter behavior: hard clamp to -1 through 1.
    HardClamp,
    /// Explicit float-headroom policy: preserve values beyond full scale.
    Unbounded,
}

/// 24-bit quantization scale (`2^23` full-scale steps).
const DITHER_24BIT_SCALE: f64 = 8_388_608.0;
const DITHER_24BIT_INV_SCALE: f64 = 1.0 / DITHER_24BIT_SCALE;

/// What every source can move in the output of a voice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceOutputSettings {
    /// The level of both sides.
    pub level: crate::quantities::Gain,
    /// Constant-power pan.
    pub pan: crate::controller::BipolarValue,
    /// A muted voice is silent.
    pub mute: bool,
}

/// Per-channel error-feedback state for per-voice 24-bit first-order noise-shaped
/// quantization (`H(z) = 1 - z^-1`, deterministic without additive RNG dither noise;
/// matches V1 `StereoOutput`'s `dither` switch placement before downstream velocity,
/// voice-sum, and mixer float32 stages).
///
/// Audited under `tests/render_loop_purity.rs` (`REGION`): allocation-free,
/// lock-free, I/O-free, and panic-free on the audio thread.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[must_use]
pub struct VoiceOutputState {
    pub(crate) gains: [crate::dsp::Glide; 2],
    pub(crate) dither_error: [f32; 2],
}

impl VoiceOutputState {
    /// Whether no rounding error waits for the next frame.
    #[must_use]
    pub fn is_clear(&self) -> bool {
        self.dither_error == [0.0; 2]
    }

    /// Apply deterministic first-order error-feedback noise-shaped 24-bit quantization
    /// (`H(z) = 1 - z^-1`, no additive RNG noise).
    ///
    /// Computed in `f64` so full-range `[-1, 1]` samples quantize accurately on the
    /// `2^-23` grid. Non-finite inputs reset the channel error and pass through
    /// unchanged so error feedback cannot latch `NaN` or infinity.
    #[inline]
    #[must_use]
    pub fn quantize_24bit(&mut self, channel: usize, sample: f32) -> f32 {
        let Some(error) = self.dither_error.get_mut(channel) else {
            return sample;
        };
        if !sample.is_finite() {
            *error = 0.0;
            return sample;
        }
        let dithered = f64::from(sample) * DITHER_24BIT_SCALE + f64::from(*error);
        let quantized = dithered.round();
        *error = (dithered - quantized) as f32;
        (quantized * DITHER_24BIT_INV_SCALE) as f32
    }
}
