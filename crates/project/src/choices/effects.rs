//! Effect, granular and spectral choices.
use super::*;

/// Impulse response type (mathematically generated).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ImpulseResponse {
    #[default]
    Plate,
    Room,
    Spring,
    Hall,
}

impl ImpulseResponse {
    pub const ALL: [Self; 4] = [Self::Plate, Self::Room, Self::Spring, Self::Hall];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Plate => "Plate",
            Self::Room => "Room",
            Self::Spring => "Spring",
            Self::Hall => "Hall",
        }
    }

    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Plate => "plate",
            Self::Room => "room",
            Self::Spring => "spring",
            Self::Hall => "hall",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Plate => "Plate reverb — dense, bright, smooth tail with no early reflections.",
            Self::Room => "Small-room ambience — short, natural reflections.",
            Self::Spring => "Spring reverb — boingy, resonant, vintage character.",
            Self::Hall => "Concert-hall reverb — long, lush, spacious decay.",
        }
    }

    #[must_use]
    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or_default()
    }

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|i| *i == self).unwrap_or(0)
    }
}

/// Delay modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum DelayMode {
    #[default]
    Mono,
    Stereo,
    PingPong,
}

impl DelayMode {
    pub const ALL: [Self; 3] = [Self::Mono, Self::Stereo, Self::PingPong];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Mono => "Mono",
            Self::Stereo => "Stereo",
            Self::PingPong => "Ping-Pong",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Mono => "Single delay line summed to both channels.",
            Self::Stereo => "Independent left and right delay times for a wide image.",
            Self::PingPong => "Echoes bounce alternately between left and right.",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Mono => "mono",
            Self::Stereo => "stereo",
            Self::PingPong => "ping_pong",
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|m| m == self).unwrap_or(0)
    }
}

/// Distortion types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum DistortionMode {
    #[default]
    SoftClip,
    HardClip,
    Tube,
    Foldback,
    Bitcrush,
    /// Variable hardness clipping (arctan-based, continuously adjustable).
    /// Algorithm source: <https://github.com/bdejong/musicdsp/blob/master/source/Effects/104-variable-hardness-clipping-function.rst>
    VariableClip,
}

impl DistortionMode {
    pub const ALL: [Self; 6] = [
        Self::SoftClip,
        Self::HardClip,
        Self::Tube,
        Self::Foldback,
        Self::Bitcrush,
        Self::VariableClip,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::SoftClip => "Soft Clip",
            Self::HardClip => "Hard Clip",
            Self::Tube => "Tube",
            Self::Foldback => "Foldback",
            Self::Bitcrush => "Bitcrush",
            Self::VariableClip => "Variable",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::SoftClip => "Smooth tanh-style saturation — warm, gentle overdrive.",
            Self::HardClip => "Abrupt clipping at the ceiling — harsh, buzzy edge.",
            Self::Tube => "Asymmetric tube-style saturation — warm, even-harmonic grit.",
            Self::Foldback => "Folds peaks back on themselves — aggressive, ring-mod-like timbres.",
            Self::Bitcrush => "Reduces bit depth — quantized, lo-fi digital distortion.",
            Self::VariableClip => {
                "Arctan clipping with continuously adjustable hardness — soft to hard via Drive."
            }
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::SoftClip => "soft_clip",
            Self::HardClip => "hard_clip",
            Self::Tube => "tube",
            Self::Foldback => "foldback",
            Self::Bitcrush => "bitcrush",
            Self::VariableClip => "variable_clip",
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|m| m == self).unwrap_or(0)
    }
}

/// Playback mode for reverse/gate reverb.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ReverseGateMode {
    #[default]
    Reverse,
    Gate,
    Stutter,
}

impl ReverseGateMode {
    pub const ALL: [Self; 3] = [Self::Reverse, Self::Gate, Self::Stutter];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Reverse => "Reverse",
            Self::Gate => "Gate",
            Self::Stutter => "Stutter",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Reverse => {
                "Plays the reverb tail backwards — swelling, sucked-in reverse reverb."
            }
            Self::Gate => "Cuts the reverb tail abruptly — the classic gated-reverb snare effect.",
            Self::Stutter => "Re-triggers the captured tail in slices — rhythmic stutter.",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Reverse => "reverse",
            Self::Gate => "gate",
            Self::Stutter => "stutter",
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|m| m == self).unwrap_or(0)
    }
}

/// Trigger mode for reverse/gate reverb.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ReverseGateTrigger {
    #[default]
    Periodic,
    Threshold,
}

impl ReverseGateTrigger {
    pub const ALL: [Self; 2] = [Self::Periodic, Self::Threshold];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Periodic => "Periodic",
            Self::Threshold => "Threshold",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Periodic => "Re-captures the buffer at a fixed time interval.",
            Self::Threshold => "Re-captures when the input level crosses a threshold.",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Periodic => "periodic",
            Self::Threshold => "threshold",
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|m| m == self).unwrap_or(0)
    }
}

/// Grain source waveform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GrainSource {
    #[default]
    Saw,
    Sine,
    Square,
    Triangle,
    Noise,
}

impl GrainSource {
    pub const ALL: [Self; 5] = [
        Self::Saw,
        Self::Sine,
        Self::Square,
        Self::Triangle,
        Self::Noise,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Saw => "Saw",
            Self::Sine => "Sine",
            Self::Square => "Square",
            Self::Triangle => "Triangle",
            Self::Noise => "Noise",
        }
    }

    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Saw => "saw",
            Self::Sine => "sine",
            Self::Square => "square",
            Self::Triangle => "triangle",
            Self::Noise => "noise",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Saw => "Sawtooth grains — bright, with full harmonics.",
            Self::Sine => "Sine grains — pure, smooth tone.",
            Self::Square => "Square grains — hollow, odd-harmonic character.",
            Self::Triangle => "Triangle grains — soft, mellow tone.",
            Self::Noise => "Noise grains — textured, unpitched clouds.",
        }
    }

    #[must_use]
    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or_default()
    }

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
}

/// Grain window envelope shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GrainWindow {
    #[default]
    Hann,
    Gaussian,
    Trapezoid,
}

impl GrainWindow {
    pub const ALL: [Self; 3] = [Self::Hann, Self::Gaussian, Self::Trapezoid];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Hann => "Hann",
            Self::Gaussian => "Gaussian",
            Self::Trapezoid => "Trapezoid",
        }
    }

    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Hann => "hann",
            Self::Gaussian => "gaussian",
            Self::Trapezoid => "trapezoid",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Hann => "Raised-cosine envelope — smooth grains with low artifacts.",
            Self::Gaussian => "Bell-shaped envelope — the smoothest, cleanest grains.",
            Self::Trapezoid => "Flat sustain with short ramps — louder but grittier grains.",
        }
    }

    #[must_use]
    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or_default()
    }

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|w| *w == self).unwrap_or(0)
    }
}

/// FFT size option for phase vocoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FftSizeOption {
    /// 512 samples (low latency, lower quality).
    Fft512,
    /// 1024 samples (balanced).
    #[default]
    Fft1024,
    /// 2048 samples (high quality, higher latency).
    Fft2048,
    /// 4096 samples (highest quality).
    Fft4096,
}

impl FftSizeOption {
    pub const ALL: [Self; 4] = [Self::Fft512, Self::Fft1024, Self::Fft2048, Self::Fft4096];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Fft512 => "512",
            Self::Fft1024 => "1024",
            Self::Fft2048 => "2048",
            Self::Fft4096 => "4096",
        }
    }

    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Fft512 => "512",
            Self::Fft1024 => "1024",
            Self::Fft2048 => "2048",
            Self::Fft4096 => "4096",
        }
    }

    #[must_use]
    pub fn size(self) -> usize {
        match self {
            Self::Fft512 => 512,
            Self::Fft1024 => 1024,
            Self::Fft2048 => 2048,
            Self::Fft4096 => 4096,
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Fft512 => "512-sample FFT — low latency and CPU, coarser frequency resolution.",
            Self::Fft1024 => "1024-sample FFT — a balance of latency and quality.",
            Self::Fft2048 => "2048-sample FFT — finer frequency resolution, higher latency.",
            Self::Fft4096 => "4096-sample FFT — the finest resolution, highest latency and CPU.",
        }
    }

    #[must_use]
    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or_default()
    }

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|f| *f == self).unwrap_or(1)
    }
}

/// Waveshaper curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum WaveshaperCurve {
    #[default]
    SoftClip,
    Asymmetric,
    Fold,
    Chebyshev,
    SineFold,
    Quantize,
}

impl WaveshaperCurve {
    pub const ALL: [Self; 6] = [
        Self::SoftClip,
        Self::Asymmetric,
        Self::Fold,
        Self::Chebyshev,
        Self::SineFold,
        Self::Quantize,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::SoftClip => "Soft Clip",
            Self::Asymmetric => "Asymmetric",
            Self::Fold => "Fold",
            Self::Chebyshev => "Chebyshev",
            Self::SineFold => "Sine Fold",
            Self::Quantize => "Quantize",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::SoftClip => "Smooth saturation — adds warm harmonics without harsh edges.",
            Self::Asymmetric => {
                "Different shaping for the positive and negative halves — even harmonics, tube-like."
            }
            Self::Fold => "Wavefolding — reflects peaks back for complex, bright harmonics.",
            Self::Chebyshev => "Chebyshev polynomial — generates a specific harmonic series.",
            Self::SineFold => "Sine-based folding — smooth, metallic folded timbres.",
            Self::Quantize => {
                "Steps the signal into discrete levels — bitcrush-style digital grit."
            }
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::SoftClip => "soft_clip",
            Self::Asymmetric => "asymmetric",
            Self::Fold => "fold",
            Self::Chebyshev => "chebyshev",
            Self::SineFold => "sine_fold",
            Self::Quantize => "quantize",
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|m| m == self).unwrap_or(0)
    }
}
