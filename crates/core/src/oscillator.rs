//! Choices of the sound sources.

use crate::choice::choice;

choice! {
    /// Oscillator waveform types.
    Waveform {
        #[default]
        Sine = "Sine", "Pure fundamental with no harmonics — smooth and hollow.";
        Triangle = "Triangle", "Odd harmonics rolling off steeply — soft and slightly hollow.";
        Sawtooth = "Sawtooth", "Every harmonic present — bright and buzzy, the classic analog lead/bass wave.";
        Square = "Square", "Odd harmonics only — hollow and woody (a 50% pulse).";
        Pulse = "Pulse", "Rectangular wave with adjustable pulse width — thin and nasal.";
        DsfSaw = "DSF Saw", "Discrete-summation saw with a controllable harmonic count — band-limited and smooth.";
    }
}

choice! {
    /// Sub-oscillator waveform types.
    SubOscWaveform {
        #[default]
        Sine = "Sine", "Pure sine — a smooth, clean fundamental for deep bass.";
        Triangle = "Triangle", "Triangle — soft and rounded, with gentle odd harmonics.";
        Sawtooth = "Saw", "Sawtooth — bright, with the full harmonic series.";
        Square = "Square", "Square wave — punchy, with full odd harmonics.";
        Pulse25 = "Pulse 25%", "25% pulse — a hollow, reedy character.";
        DsfSaw = "DSF Saw", "DSF saw — bright like a sawtooth but band-limited (alias-free).";
    }
}

choice! {
    /// Sub-oscillator octave offset.
    SubOscOctave {
        #[default]
        MinusOne = "-1 Oct", "One octave below the main oscillator.";
        MinusTwo = "-2 Oct", "Two octaves below the main oscillator.";
    }
}

impl SubOscOctave {
    /// What the frequency is divided by.
    #[must_use]
    pub const fn divisor(self) -> f32 {
        match self {
            Self::MinusOne => 2.0,
            Self::MinusTwo => 4.0,
        }
    }
}

choice! {
    /// FM mode for oscillator frequency modulation.
    FmMode {
        #[default]
        Exponential = "Exponential", "Pitch-tracking FM in musical intervals — modulation stays harmonic across the keyboard.";
        Linear = "Linear", "True linear frequency modulation — can pass through zero for classic DX-style sidebands.";
    }
}

choice! {
    /// Anti-aliasing mode for the oscillator.
    AntiAliasMode {
        #[default]
        PolyBlep = "PolyBLEP", "Polynomial band-limited step — lightweight anti-aliasing with good quality.";
        MinBlep = "MinBLEP", "Minimum-phase band-limited step — higher-quality anti-aliasing via a lookup table.";
        Raw = "Raw", "No band-limiting — the raw, aliased waveform for a gritty lo-fi / SID edge.";
    }
}

choice! {
    /// Noise color/type.
    NoiseType {
        #[default]
        White = "White", "Flat spectrum, equal energy per frequency — bright, full hiss.";
        Pink = "Pink", "−3 dB/octave, equal energy per octave — natural, balanced hiss.";
        Brown = "Brown", "−6 dB/octave — dark, rumbling low-end noise.";
        Blue = "Blue", "+3 dB/octave — bright, airy hiss tilted toward the highs.";
        Violet = "Violet", "+6 dB/octave — very bright, sharp high-frequency noise.";
        Lfsr = "LFSR", "Deterministic linear-feedback shift register — gritty retro digital noise (NES-style).";
        Chip = "Chip", "SID-inspired 23-bit shift register — sparse, metallic chip noise, great for drums and FX.";
    }
}

choice! {
    /// Mechanical noise type.
    MechanicalNoiseType {
        #[default]
        KeyDown = "Key Down", "Key-press mechanical noise — the thud as a key is pressed.";
        KeyUp = "Key Up", "Key-release mechanical noise — the click as a key returns.";
        Pedal = "Pedal", "Damper-pedal mechanism noise.";
        Hammer = "Hammer", "Hammer-strike noise against the string.";
    }
}

choice! {
    /// Available wavetable banks.
    WavetableSelect {
        #[default]
        Basic = "Basic", "Morphs sine → triangle → saw → square across the scan.";
        Harmonics = "Harmonics", "Additive sweep from 1 to 32 harmonics.";
        Pwm = "PWM", "Pulse-width morph from 50% down to 5%.";
        Formant = "Formant", "Vowel formants a/e/i/o/u for vocal timbres.";
        Digital = "Digital", "Mathematical, hard-edged digital waveforms.";
        Warm = "Warm", "Soft, analog-style waveform variants.";
    }
}

choice! {
    /// Phase and amplitude warp modes for the wavetable oscillator.
    WavetableWarp {
        #[default]
        None = "None", "No phase or amplitude warping.";
        Sync = "Sync", "Hard-sync phase multiplication for classic resonant sweep harmonics.";
        Bend = "Bend", "Asymmetric phase bending that stretches one half of the cycle.";
        Fold = "Fold", "West-Coast sine wavefolding that adds rich odd harmonics.";
        Pwm = "PWM", "Compresses the cycle into a narrowing pulse width.";
    }
}

choice! {
    /// Math oscillator algorithm types.
    MathAlgo {
        #[default]
        SineFM = "Sine FM", "Two-operator FM: a sine carrier modulated by a sine — DX-style metallic and bell tones.";
        TanChaos = "Tan Chaos", "Tangent waveshaping pushed toward chaos — harsh, unstable digital timbres.";
        SuperSaw = "Super Saw", "Stack of detuned saws — wide, lush supersaw character.";
        BitWise = "BitWise", "Bitwise logic on the phase counter — glitchy, aliased digital tones.";
        WaveFolder = "Wave Folder", "Sine driven through a wavefolder — rich West-Coast harmonics that grow with drive.";
        Formant = "Formant", "Sine shaped around a movable formant peak — vocal, vowel-like resonance.";
        PhaseDist = "Phase Dist", "Casio-style phase distortion — morphs a sine toward saw and resonant shapes.";
        Metallic = "Metallic", "Inharmonic partials — clangorous, bell- and metal-like tones.";
        Fractal = "Fractal", "Self-similar fractal waveform — complex, evolving spectra.";
        Chebyshev = "Chebyshev", "Chebyshev-polynomial waveshaping — precise control over the harmonic series.";
        Bytebeat = "Bytebeat", "Bytebeat formula (integer math on a sample counter) — lo-fi 8-bit/chiptune textures.";
        Lorenz = "Lorenz", "Lorenz strange attractor — smooth chaotic, noise-like motion.";
        KarplusStrong = "Karplus-Strong", "Karplus-Strong plucked string — tuned, decaying string and percussion tones.";
        Walsh = "Walsh", "Walsh functions (square-wave basis) — hard, hollow digital timbres.";
        Logistic = "Logistic", "Logistic-map iteration — chaotic noise that sharpens with the control parameter.";
        Pulsar = "Pulsar", "Pulsar synthesis — trains of band-limited pulses with strong, movable formants.";
        Shepard = "Shepard", "Shepard tone — the illusion of endlessly rising or falling pitch.";
        FeedbackFM = "Feedback FM", "Single operator feeding back on itself — saw-like, turning noisy as feedback rises.";
        Vosim = "VOSIM", "VOSIM voice simulation — pulse bursts producing strong formants, vocal and speech-like.";
    }
}

choice! {
    /// Chaotic system type.
    ChaoticSystem {
        #[default]
        Rossler = "Rössler", "Rössler attractor — a single-scroll chaotic system with smooth, slowly evolving motion.";
        Lorenz = "Lorenz", "Lorenz attractor — a two-lobe chaotic system with more turbulent motion.";
    }
}

choice! {
    /// LA synth attack transient type.
    LaAttackType {
        #[default]
        Click = "Click", "Short percussive impulse transient.";
        NoiseBurst = "Noise burst", "Decaying noise burst transient.";
        Pluck = "Pluck", "Metallic chirped sine transient.";
        Hammer = "Hammer", "Noise impact followed by a woody thump.";
    }
}

choice! {
    /// Grain source waveform.
    GrainSource {
        #[default]
        Saw = "Saw", "Sawtooth grains — bright, with full harmonics.";
        Sine = "Sine", "Sine grains — pure, smooth tone.";
        Square = "Square", "Square grains — hollow, odd-harmonic character.";
        Triangle = "Triangle", "Triangle grains — soft, mellow tone.";
        Noise = "Noise", "Noise grains — textured, unpitched clouds.";
    }
}

choice! {
    /// Grain window envelope shape.
    GrainWindow {
        #[default]
        Hann = "Hann", "Raised-cosine envelope — smooth grains with low artifacts.";
        Gaussian = "Gaussian", "Bell-shaped envelope — the smoothest, cleanest grains.";
        Trapezoid = "Trapezoid", "Flat sustain with short ramps — louder but grittier grains.";
    }
}
