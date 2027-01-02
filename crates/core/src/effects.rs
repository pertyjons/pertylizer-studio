//! Choices of the effects.

use crate::choice::choice;

choice! {
    /// Delay modes.
    DelayMode {
        #[default]
        Mono = "Mono", "Single delay line summed to both channels.";
        Stereo = "Stereo", "Independent left and right delay times for a wide image.";
        PingPong = "Ping-Pong", "Echoes bounce alternately between left and right.";
    }
}

choice! {
    /// Distortion types.
    DistortionMode {
        #[default]
        SoftClip = "Soft Clip", "Smooth tanh-style saturation — warm, gentle overdrive.";
        HardClip = "Hard Clip", "Abrupt clipping at the ceiling — harsh, buzzy edge.";
        Tube = "Tube", "Asymmetric tube-style saturation — warm, even-harmonic grit.";
        Foldback = "Foldback", "Folds peaks back on themselves — aggressive, ring-mod-like timbres.";
        Bitcrush = "Bitcrush", "Reduces bit depth — quantized, lo-fi digital distortion.";
        /// Algorithm source: <https://github.com/bdejong/musicdsp/blob/master/source/Effects/104-variable-hardness-clipping-function.rst>
        VariableClip = "Variable", "Arctan clipping with continuously adjustable hardness — soft to hard via Drive.";
    }
}

choice! {
    /// Waveshaper curves.
    WaveshaperCurve {
        #[default]
        SoftClip = "Soft Clip", "Smooth saturation — adds warm harmonics without harsh edges.";
        Asymmetric = "Asymmetric", "Different shaping for the positive and negative halves — even harmonics, tube-like.";
        Fold = "Fold", "Wavefolding — reflects peaks back for complex, bright harmonics.";
        Chebyshev = "Chebyshev", "Chebyshev polynomial — generates a specific harmonic series.";
        SineFold = "Sine Fold", "Sine-based folding — smooth, metallic folded timbres.";
        Quantize = "Quantize", "Steps the signal into discrete levels — bitcrush-style digital grit.";
    }
}

choice! {
    /// Impulse response type (mathematically generated).
    ImpulseResponse {
        #[default]
        Plate = "Plate", "Plate reverb — dense, bright, smooth tail with no early reflections.";
        Room = "Room", "Small-room ambience — short, natural reflections.";
        Spring = "Spring", "Spring reverb — boingy, resonant, vintage character.";
        Hall = "Hall", "Concert-hall reverb — long, lush, spacious decay.";
    }
}

choice! {
    /// Playback mode for reverse/gate reverb.
    ReverseGateMode {
        #[default]
        Reverse = "Reverse", "Plays the reverb tail backwards — swelling, sucked-in reverse reverb.";
        Gate = "Gate", "Cuts the reverb tail abruptly — the classic gated-reverb snare effect.";
        Stutter = "Stutter", "Re-triggers the captured tail in slices — rhythmic stutter.";
    }
}

choice! {
    /// Trigger mode for reverse/gate reverb.
    ReverseGateTrigger {
        #[default]
        Periodic = "Periodic", "Re-captures the buffer at a fixed time interval.";
        Threshold = "Threshold", "Re-captures when the input level crosses a threshold.";
    }
}

choice! {
    /// Frequency shifter sideband mode.
    FrequencyShifterMode {
        #[default]
        Up = "Up", "Applies the signed frequency shift to both channels.";
        Down = "Down", "Applies the inverted frequency shift to both channels.";
        Stereo = "Stereo", "Applies opposite frequency shifts to left and right for stereo movement.";
    }
}

choice! {
    /// FFT size of the spectral effects.
    FftSizeOption {
        Fft512 = "512", "512-sample FFT — low latency and CPU, coarser frequency resolution.";
        #[default]
        Fft1024 = "1024", "1024-sample FFT — a balance of latency and quality.";
        Fft2048 = "2048", "2048-sample FFT — finer frequency resolution, higher latency.";
        Fft4096 = "4096", "4096-sample FFT — the finest resolution, highest latency and CPU.";
    }
}

impl FftSizeOption {
    /// The window in samples.
    #[must_use]
    pub const fn size(self) -> usize {
        match self {
            Self::Fft512 => 512,
            Self::Fft1024 => 1024,
            Self::Fft2048 => 2048,
            Self::Fft4096 => 4096,
        }
    }
}

choice! {
    /// Filter shape of a parametric equalizer band.
    EqShape {
        LowCut12 = "Low Cut 12", "12 dB/oct high-pass filter — rolls off low-end rumble.";
        LowCut24 = "Low Cut 24", "24 dB/oct steep high-pass filter — tight sub-bass roll-off.";
        LowShelf = "Low Shelf", "Boosts or cuts frequencies below the corner.";
        #[default]
        Bell = "Bell", "Peaking bell — boosts or cuts around the center frequency.";
        Notch = "Notch", "Narrow band-reject cut around the center frequency.";
        HighShelf = "High Shelf", "Boosts or cuts frequencies above the corner.";
        HighCut12 = "High Cut 12", "12 dB/oct low-pass filter — smooth top-end roll-off.";
        HighCut24 = "High Cut 24", "24 dB/oct steep low-pass filter — sharp high-frequency cut.";
    }
}

choice! {
    /// Detector law for dynamics processors.
    CompressorDetector {
        #[default]
        Peak = "Peak", "Tracks instantaneous peaks — fast, punchy transient control.";
        Rms = "RMS", "Tracks average energy over a 10 ms window — smoother leveling.";
    }
}

choice! {
    /// Channel routing mode for audio utility.
    ChannelMode {
        #[default]
        Stereo = "Stereo", "Passes left and right channels independently.";
        Mono = "Mono", "Sums left and right equally to both channels.";
        Left = "Left", "Copies the left channel to both outputs.";
        Right = "Right", "Copies the right channel to both outputs.";
    }
}
