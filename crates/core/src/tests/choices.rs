//! The choices, registers and identities that a project file holds.
use crate::{
    effects::*, filter::*, identity::*, midi::*, modulation::*, notes::*, oscillator::*,
    sampler::*, sid::*,
};

fn saved<T: serde::Serialize, const N: usize>(all: [T; N], names: &str) {
    let written = all.map(|choice| serde_json::to_value(choice).unwrap());
    let expected: Vec<_> = names.split(' ').collect();
    assert_eq!(written.as_slice(), expected.as_slice());
}

/// Old projects hold these names. Add to them, but never change one.
#[test]
fn the_saved_names_of_the_choices_stay() {
    saved(DelayMode::ALL, "Mono Stereo PingPong");
    saved(
        DistortionMode::ALL,
        "SoftClip HardClip Tube Foldback Bitcrush VariableClip",
    );
    saved(
        WaveshaperCurve::ALL,
        "SoftClip Asymmetric Fold Chebyshev SineFold Quantize",
    );
    saved(ImpulseResponse::ALL, "Plate Room Spring Hall");
    saved(ReverseGateMode::ALL, "Reverse Gate Stutter");
    saved(ReverseGateTrigger::ALL, "Periodic Threshold");
    saved(FrequencyShifterMode::ALL, "Up Down Stereo");
    saved(FftSizeOption::ALL, "Fft512 Fft1024 Fft2048 Fft4096");
    saved(
        EqShape::ALL,
        "LowCut12 LowCut24 LowShelf Bell Notch HighShelf HighCut12 HighCut24",
    );
    saved(CompressorDetector::ALL, "Peak Rms");
    saved(ChannelMode::ALL, "Stereo Mono Left Right");
    saved(
        FilterMode::ALL,
        "Lowpass Highpass Bandpass Notch Peak LowShelf HighShelf",
    );
    saved(FilterModel::ALL, "Standard Fluid Screamer Acid Karlsen");
    saved(
        LfoWaveform::ALL,
        "Sine Triangle Sawtooth Square SampleAndHold SmoothRandom",
    );
    saved(
        EasingCurve::ALL,
        "Linear QuadOut CubicOut QuartOut QuintOut ExpoOut CircOut BackOut ElasticOut BounceOut",
    );
    saved(KineticLoopMode::ALL, "OneShot Loop PingPong");
    saved(TuringScale::ALL, "Chromatic Major Minor Pentatonic");
    saved(Polarity::ALL, "Normal Inverted");
    saved(SlewShape::ALL, "Linear Exponential");
    saved(SampleHoldSource::ALL, "Input Noise");
    saved(SampleHoldMode::ALL, "SampleAndHold TrackAndHold");
    saved(GlideInterpolation::ALL, "continuous stepped");
    saved(VibratoShape::ALL, "sine triangle square saw");
    saved(Waveform::ALL, "Sine Triangle Sawtooth Square Pulse DsfSaw");
    saved(
        SubOscWaveform::ALL,
        "Sine Triangle Sawtooth Square Pulse25 DsfSaw",
    );
    saved(SubOscOctave::ALL, "MinusOne MinusTwo");
    saved(FmMode::ALL, "Exponential Linear");
    saved(AntiAliasMode::ALL, "PolyBlep MinBlep Raw");
    saved(NoiseType::ALL, "White Pink Brown Blue Violet Lfsr Chip");
    saved(MechanicalNoiseType::ALL, "KeyDown KeyUp Pedal Hammer");
    saved(
        WavetableSelect::ALL,
        "Basic Harmonics Pwm Formant Digital Warm",
    );
    saved(WavetableWarp::ALL, "None Sync Bend Fold Pwm");
    saved(
        MathAlgo::ALL,
        "SineFM TanChaos SuperSaw BitWise WaveFolder Formant PhaseDist Metallic Fractal Chebyshev Bytebeat Lorenz KarplusStrong Walsh Logistic Pulsar Shepard FeedbackFM Vosim",
    );
    saved(ChaoticSystem::ALL, "Rossler Lorenz");
    saved(LaAttackType::ALL, "Click NoiseBurst Pluck Hammer");
    saved(GrainSource::ALL, "Saw Sine Square Triangle Noise");
    saved(GrainWindow::ALL, "Hann Gaussian Trapezoid");
    saved(PlayDirection::ALL, "Forward Reverse PingPong");
    saved(SamplerPlayMode::ALL, "OneShot Sustain Loop");
    saved(SidClock::ALL, "Pal Ntsc");
    saved(SidModel::ALL, "Mos6581 Mos8580");
    saved(SidQuality::ALL, "Fast High");
}

#[test]
fn registers_refuse_what_the_chip_cannot_hold() {
    assert!(SidFrequencyRegister::try_from(65_536).is_err());
    assert!(SidPulseWidthRegister::try_from(4_096).is_err());
    assert!(SidSequenceLength::try_from(17).is_err());
    assert!(SidSequenceRate::try_from(0).is_err());
    assert!(SidSequenceRate::try_from(17).is_err());
    assert!(SidWaveformMask::try_from(16).is_err());
    assert!(SidSeed::try_from(0).is_err());
    assert!(SidSeed::try_from(SidSeed::MAX.as_u32() + 1).is_err());
    assert_eq!(SidSeed::try_from(1).unwrap().as_u32(), 1);
    assert!(serde_json::from_str::<SidWaveformMask>("16").is_err());
    assert_eq!(
        serde_json::to_string(&SidWaveformMask::DEFAULT).unwrap(),
        "0"
    );
}

#[test]
fn a_seed_and_a_namespace_are_saved_as_one_exact_text() {
    for text in ["0", "7", "18446744073709551615"] {
        assert_eq!(text.parse::<ProjectSeed>().unwrap().to_string(), text);
    }
    for text in ["", "01", "+1", " 1", "18446744073709551616"] {
        assert_eq!(
            text.parse::<ProjectSeed>(),
            Err(ProjectIdentityError::Seed),
            "{text:?}"
        );
    }
    let text = "000102030405060708090a0b0c0d0e0f";
    let namespace: ProjectNamespace = text.parse().unwrap();
    assert_eq!(namespace.to_string(), text);
    assert_eq!(
        namespace.as_words(),
        [0x0001_0203_0405_0607, 0x0809_0a0b_0c0d_0e0f]
    );
    for text in [
        "",
        "0",
        "000102030405060708090A0B0C0D0E0F",
        "+00102030405060708090a0b0c0d0e0f",
    ] {
        assert_eq!(
            text.parse::<ProjectNamespace>(),
            Err(ProjectIdentityError::Namespace)
        );
    }
}

#[test]
fn a_key_range_has_both_ends_and_is_never_inverted() {
    let key = |raw| MidiNote::new(raw).unwrap();
    let range = KeyRange::new(key(60), key(62)).unwrap();
    assert!([60, 61, 62].iter().all(|raw| range.holds(key(*raw))));
    assert!(!range.holds(key(59)) && !range.holds(key(63)));
    assert_eq!(KeyRange::new(key(62), key(60)), Err(InvertedKeyRange));
    for text in [
        r#"{"low":62,"high":60}"#,
        r#"{"low":60}"#,
        r#"{"low":60,"high":61,"x":1}"#,
    ] {
        assert!(serde_json::from_str::<KeyRange>(text).is_err(), "{text}");
    }
}
