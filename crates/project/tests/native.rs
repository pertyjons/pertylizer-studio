//! Strict reference-free authoring shapes, distinct from renderer capability.
#[path = "support/native_configurations.rs"]
mod configurations;
use perty_core::units::{Decibels, Gain, Milliseconds, Ratio, Seconds};
use perty_project::{graph::NodeDefinition, native::*};
use serde_json::{Value, json};
fn tagged(kind: &str, body: Value) -> String {
    Value::Object([(kind.to_owned(), body)].into_iter().collect()).to_string()
}
fn decode(kind: &str, body: Value) -> Result<NodeDefinition, serde_json::Error> {
    serde_json::from_str(&tagged(kind, body))
}
#[test]
fn every_shape_round_trips_and_refuses_each_missing_or_unknown_field() {
    let cases = configurations::cases();
    assert_eq!(cases.len(), 77);
    for (kind, body) in cases {
        let definition = decode(kind, body.clone()).unwrap();
        let encoded = serde_json::to_vec(&definition).unwrap();
        assert_eq!(
            serde_json::from_slice::<NodeDefinition>(&encoded).unwrap(),
            definition
        );
        assert_eq!(
            serde_json::to_vec(&serde_json::from_slice::<NodeDefinition>(&encoded).unwrap())
                .unwrap(),
            encoded
        );
        for field in body.as_object().unwrap().keys() {
            let mut missing = body.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(decode(kind, missing).is_err(), "{kind}.{field}");
        }
        let mut unknown = body.clone();
        unknown["unknown_field"] = json!(0);
        assert!(decode(kind, unknown).is_err(), "{kind}");
        for (field, value) in body.as_object().unwrap() {
            if value.is_string() {
                let mut bad = body.clone();
                bad[field] = json!("unknown_choice");
                assert!(decode(kind, bad).is_err(), "{kind}.{field}");
            }
        }
    }
    assert!(serde_json::from_str::<NodeDefinition>("{\"unrecognized_kind\":{}}").is_err());
}
#[test]
fn canonical_domains_preserve_values_outside_legacy_knob_and_array_limits() {
    for (kind, body) in configurations::cases() {
        let definition = decode(kind, body).unwrap();
        match definition {
            NodeDefinition::Chorus(c) => assert_eq!(c.voices.as_u32(), 9),
            NodeDefinition::Compressor(c) => {
                assert_eq!(c.ratio.as_ratio().as_f32(), 64.0);
                assert_eq!(c.attack.as_milliseconds().as_f32(), 0.0);
                assert_eq!(c.makeup.as_decibels().as_f32(), -3.25);
            }
            NodeDefinition::SlewLimiter(s) => assert_eq!(s.rise.as_milliseconds().as_f32(), 25.0),
            NodeDefinition::SampleHold(s) => assert_eq!(s.seed.as_u32(), 99),
            NodeDefinition::ClockDivider(c) => assert_eq!(c.factor.as_u8(), 4),
            NodeDefinition::Attenuverter(a) => assert_eq!(a.scale.as_gain().as_f32(), -1.5),
            NodeDefinition::CombFilter(c) => assert_eq!(c.feedback.as_normalized().as_f32(), 0.85),
            NodeDefinition::FmSynth(f) => {
                assert_eq!(f.index.as_gain().as_f32(), 4.5);
                assert_eq!(f.ops[1].detune.as_cents().as_f32(), 3.5);
            }
            NodeDefinition::Delay(d) => {
                assert_eq!(d.time_left.as_seconds().as_f32(), 8.0);
                assert_eq!(d.time_right.as_seconds().as_f32(), 0.0);
                assert_eq!(d.feedback.as_normalized().as_f32(), 0.99);
                assert_eq!(d.sync_division.as_f32(), 0.0625);
            }
            NodeDefinition::Waveshaper(fx) => assert_eq!(fx.mix.as_normalized().as_f32(), 0.7),
            NodeDefinition::Phaser(fx) => assert_eq!(fx.mix.as_normalized().as_f32(), 0.65),
            NodeDefinition::Univibe(fx) => assert_eq!(fx.mix.as_normalized().as_f32(), 0.75),
            NodeDefinition::Flanger(fx) => assert_eq!(fx.mix.as_normalized().as_f32(), 0.7),
            NodeDefinition::EnsembleChorus(fx) => assert_eq!(fx.mix.as_normalized().as_f32(), 0.7),
            NodeDefinition::TransientShaper(fx) => {
                assert_eq!(fx.mix.as_normalized().as_f32(), 0.65)
            }
            NodeDefinition::CrossoverSplitter(fx) => {
                assert_eq!(fx.mix.as_normalized().as_f32(), 0.65)
            }
            NodeDefinition::FrequencyShifter(fx) => {
                assert_eq!(fx.mix.as_normalized().as_f32(), 0.65)
            }
            NodeDefinition::ModalResonator(fx) => assert_eq!(fx.mix.as_normalized().as_f32(), 0.65),
            NodeDefinition::BbdDelay(fx) => assert_eq!(fx.mix.as_normalized().as_f32(), 0.65),
            NodeDefinition::ReverseGateReverb(fx) => {
                assert_eq!(fx.mix.as_normalized().as_f32(), 0.65)
            }
            NodeDefinition::GranularFx(fx) => assert_eq!(fx.mix.as_normalized().as_f32(), 0.65),
            NodeDefinition::ShimmerReverb(fx) => assert_eq!(fx.mix.as_normalized().as_f32(), 0.65),
            NodeDefinition::Vocoder(fx) => assert_eq!(fx.mix.as_normalized().as_f32(), 0.65),
            NodeDefinition::SubOscillator(fx) => {
                assert_eq!(fx.glide_time.as_seconds().as_f32(), 3.5_f32)
            }
            NodeDefinition::AdditiveOsc(fx) => {
                assert_eq!(fx.glide_time.as_seconds().as_f32(), 4.75_f32)
            }
            NodeDefinition::AmFormant(fx) => assert_eq!(fx.vowel.as_normalized().as_f32(), 0.0_f32),
            NodeDefinition::MechanicalNoise(fx) => {
                assert_eq!(fx.level.as_gain().as_f32(), 1.25_f32)
            }
            NodeDefinition::RingMod(fx) => assert_eq!(fx.mix.as_normalized().as_f32(), 0.5_f32),
            NodeDefinition::LadderFilter(fx) => assert_eq!(fx.drive.as_gain().as_f32(), 4.75_f32),
            NodeDefinition::FormantFilter(fx) => {
                assert_eq!(fx.vowel.as_normalized().as_f32(), 0.0_f32)
            }
            NodeDefinition::BodyResonance(fx) => {
                assert_eq!(fx.freq.as_hertz().as_f32(), 2200.0_f32)
            }
            NodeDefinition::EnvelopeFollower(fx) => {
                assert_eq!(fx.sensitivity.as_normalized().as_f32(), 0.5_f32)
            }
            NodeDefinition::DriftGenerator(fx) => {
                assert_eq!(fx.depth.as_normalized().as_f32(), 0.5_f32)
            }
            NodeDefinition::BeatDetector(v) => {
                assert_eq!(v.sensitivity.as_normalized().as_f32(), 0.5_f32)
            }
            NodeDefinition::ChaoticOsc(v) => assert_eq!(v.chaos.as_normalized().as_f32(), 0.5_f32),
            NodeDefinition::Convolver(v) => {
                assert_eq!(v.mix.as_normalized().as_f32(), 0.3_f32)
            }
            NodeDefinition::Euclidean(v) => assert_eq!(v.swing.as_normalized().as_f32(), 0.0_f32),
            NodeDefinition::Fof(v) => assert_eq!(v.vowel.as_normalized().as_f32(), 0.0_f32),
            NodeDefinition::Fooglers(v) => {
                assert_eq!(v.damping.as_normalized().as_f32(), 0.3_f32)
            }
            NodeDefinition::FractalOsc(v) => {
                assert_eq!(v.roughness.as_normalized().as_f32(), 0.5_f32)
            }
            NodeDefinition::GranularOsc(v) => {
                assert_eq!(v.density.as_normalized().as_f32(), 0.5_f32)
            }
            NodeDefinition::KeyboardPanner(v) => {
                assert_eq!(v.spread.as_normalized().as_f32(), 0.5_f32)
            }
            NodeDefinition::KineticModulator(v) => {
                assert_eq!(v.overshoot.as_normalized().as_f32(), 0.5_f32)
            }
            NodeDefinition::LaSynth(v) => {
                assert_eq!(v.attack_type, perty_core::oscillator::LaAttackType::Click)
            }
            NodeDefinition::MathOscillator(v) => {
                assert_eq!(v.param_a.as_normalized().as_f32(), 0.5_f32)
            }
            NodeDefinition::PadSynth(v) => {
                assert_eq!(v.bandwidth.as_normalized().as_f32(), 0.4_f32)
            }
            NodeDefinition::PhaseVocoder(v) => assert_eq!(v.mix.as_normalized().as_f32(), 1.0_f32),
            NodeDefinition::PitchTracker(v) => {
                assert_eq!(v.sensitivity.as_normalized().as_f32(), 0.5_f32)
            }
            NodeDefinition::RandomGates(v) => {
                assert_eq!(v.density.as_normalized().as_f32(), 0.5_f32)
            }
            NodeDefinition::SidOscillator(v) => assert_eq!(v.level.as_gain().as_f32(), 1.0_f32),
            NodeDefinition::SpatialPanner(v) => {
                assert_eq!(v.diffusion.as_normalized().as_f32(), 0.3_f32)
            }
            NodeDefinition::SpectralBlur(v) => {
                assert_eq!(v.blur_time.as_normalized().as_f32(), 0.7_f32)
            }
            NodeDefinition::TuringMachine(v) => {
                assert_eq!(v.mutation.as_normalized().as_f32(), 0.5_f32)
            }
            NodeDefinition::VectorMixer(v) => assert_eq!(v.x.as_bipolar().as_f32(), 0.0_f32),
            NodeDefinition::VocalTract(v) => assert_eq!(v.tongue.as_normalized().as_f32(), 0.5_f32),
            NodeDefinition::VoiceSynth(v) => assert_eq!(v.vowel.as_normalized().as_f32(), 0.0_f32),
            NodeDefinition::MidSide(fx) => assert_eq!(fx.side_gain.as_decibels().as_f32(), 2.0),
            NodeDefinition::TiltEq(eq) => assert_eq!(eq.center_freq.as_hertz().as_f32(), 1234.5),
            NodeDefinition::Distortion(d) => assert_eq!(d.bit_depth.as_f32(), 12.75),
            NodeDefinition::Envelope(e) => assert_eq!(e.time_scale.as_f32(), 0.005),
            NodeDefinition::Eq(e) => {
                assert_eq!(e.bands[2].q.as_f32(), 2.5);
                assert_eq!(e.output_trim.as_decibels().as_f32(), -1.5);
            }
            NodeDefinition::AudioUtility(u) => {
                assert_eq!(u.gain.as_decibels().as_f32(), -3.0);
                assert!(u.invert_left);
            }
            NodeDefinition::NoiseGate(g) => {
                assert_eq!(g.threshold.as_decibels().as_f32(), -36.0);
                assert_eq!(g.range.as_decibels().as_f32(), 60.0);
            }
            NodeDefinition::Lfo(l) => {
                assert_eq!(l.rate.as_hertz().as_f32(), 0.0);
                assert_eq!(l.sync_division.as_f32(), 8.0);
            }
            NodeDefinition::Mixer(m) => {
                assert_eq!(m.input_levels[0].as_gain().as_f32(), -1.5);
                assert_eq!(m.input_levels[7].as_gain().as_f32(), 3.0);
            }
            NodeDefinition::Mseg(m) => {
                assert_eq!(m.time_scale().as_f32(), 32.0);
                assert_eq!(m.sustain_segment().as_u8(), 15);
            }
            NodeDefinition::WavetableOscillator(w) => {
                assert_eq!(w.octave.as_i32(), 7);
                assert_eq!(w.detune.as_cents().as_f32().to_bits(), (-0.0_f32).to_bits());
            }
            NodeDefinition::LevelMeter(_)
            | NodeDefinition::Oscilloscope(_)
            | NodeDefinition::SignalMonitor(_)
            | NodeDefinition::SpectrumAnalyzer(_)
            | NodeDefinition::AudioInput(_)
            | NodeDefinition::Filter(_)
            | NodeDefinition::Limiter(_)
            | NodeDefinition::Noise(_)
            | NodeDefinition::Reverb(_)
            | NodeDefinition::StereoOutput(_) => {}
            NodeDefinition::Script(_)
            | NodeDefinition::Oscillator(_)
            | NodeDefinition::Amplifier(_)
            | NodeDefinition::Sampler(_)
            | NodeDefinition::ModMatrix(_) => panic!("kind outside reference-free cases"),
        }
    }
}
#[test]
fn effect_parameters_refuse_outlying_decimals_before_binary32_rounding() {
    fn bounds<T: serde::de::DeserializeOwned>(low: &str, high: &str, below: &str, above: &str) {
        for endpoint in [low, high] {
            assert!(serde_json::from_str::<T>(endpoint).is_ok(), "{endpoint}");
        }
        for invalid in [below, above, "true", "null"] {
            assert!(serde_json::from_str::<T>(invalid).is_err(), "{invalid}");
        }
    }
    for text in ["-0", "-0.0"] {
        let sweep: SweepFeedback = serde_json::from_str(text).unwrap();
        let vibe: VibeFeedback = serde_json::from_str(text).unwrap();
        assert_eq!(sweep.as_bipolar().as_f32().to_bits(), (-0.0_f32).to_bits());
        assert_eq!(
            vibe.as_normalized().as_f32().to_bits(),
            (-0.0_f32).to_bits()
        );
    }
    bounds::<SweepRate>("0.05", "5", "0.0499999999999999", "5.0000000000000001");
    bounds::<SweepFeedback>("-0.95", "0.95", "-0.9500000000000001", "0.9500000000000001");
    bounds::<PhaserCenter>(
        "100",
        "4000",
        "99.9999999999999999",
        "4000.0000000000000001",
    );
    bounds::<VibeRate>("0.1", "10", "0.0999999999999999", "10.0000000000000001");
    bounds::<VibeFeedback>("0", "0.95", "-0.0000000000000001", "0.9500000000000001");
    bounds::<FlangerDelay>("0.1", "10", "0.0999999999999999", "10.0000000000000001");
    bounds::<EnsembleRate>("0.2", "1.5", "0.1999999999999999", "1.5000000000000001");
    bounds::<EnsembleDepth>("0.2", "2.5", "0.1999999999999999", "2.5000000000000001");
    bounds::<EnsembleDelay>("5", "20", "4.9999999999999999", "20.0000000000000001");
    bounds::<EnsembleVoices>("2", "3", "1", "4");
    bounds::<TransientGain>("-24", "24", "-24.0000000000000001", "24.0000000000000001");
    bounds::<TransientWindow>("1", "50", "0.9999999999999999", "50.0000000000000001");
    bounds::<CrossoverFrequency>(
        "20",
        "20000",
        "19.9999999999999999",
        "20000.0000000000000001",
    );
    bounds::<ShiftFrequency>(
        "-1000",
        "1000",
        "-1000.0000000000000001",
        "1000.0000000000000001",
    );
    bounds::<VoiceLevel>("0", "1", "-1E-16", "1.0000000000000001");
    bounds::<RingFrequency>(
        "0.1",
        "20000",
        "0.0999999999999999",
        "20000.0000000000000001",
    );
    bounds::<LadderCutoff>(
        "20",
        "20000",
        "19.9999999999999999",
        "20000.0000000000000001",
    );
    bounds::<FormantCutoff>(
        "200",
        "5000",
        "199.9999999999999999",
        "5000.0000000000000001",
    );
    bounds::<FollowerAttack>("0.1", "100", "0.0999999999999999", "100.0000000000000001");
    bounds::<FollowerRelease>("1", "1000", "0.9999999999999999", "1000.0000000000000001");
    assert!(serde_json::from_str::<VoiceFrequency>("-1").is_err());
    assert_eq!(
        serde_json::from_str::<VoiceFrequency>("-0.0")
            .unwrap()
            .as_hertz()
            .as_f32()
            .to_bits(),
        0
    );
    assert_eq!(
        serde_json::from_str::<VoiceFrequency>("100000")
            .unwrap()
            .as_hertz()
            .as_f32(),
        100000.0
    );
    bounds::<DriftRate>("0.01", "5", "0.0099999999999999", "5.0000000000000001");
    bounds::<BbdTime>("0.01", "1", "0.0099999999999999", "1.0000000000000001");
    bounds::<ReverseWindow>(
        "100",
        "2000",
        "99.9999999999999999",
        "2000.0000000000000001",
    );
    bounds::<ReverseThreshold>("-60", "0", "-60.0000000000000001", "0.0000000000000001");
    bounds::<GateTime>("20", "500", "19.9999999999999999", "500.0000000000000001");
    bounds::<GrainBufferTime>("0.5", "4", "0.4999999999999999", "4.0000000000000001");
    bounds::<GrainSize>("10", "120", "9.9999999999999999", "120.0000000000000001");
    bounds::<ShimmerPreDelay>("0", "0.5", "-0.0000000000000001", "0.5000000000000001");
    bounds::<ShimmerPitch>("-12", "24", "-12.0000000000000001", "24.0000000000000001");
    bounds::<VocoderWindow>("5", "50", "4.9999999999999999", "50.0000000000000001");
    bounds::<ModalNote>("24", "96", "23", "97");
    bounds::<ModalModes>("4", "16", "3", "17");
}

#[test]
fn mid_side_gain_checks_both_inclusive_bounds_before_narrowing() {
    for (text, expected) in [
        ("-12", -12.0_f32),
        ("12", 12.0),
        ("-2.5", -2.5),
        ("-120e-1", -12.0),
        ("-0", -0.0),
    ] {
        let gain: MidSideGain = serde_json::from_str(text).unwrap();
        assert_eq!(gain.as_decibels().as_f32().to_bits(), expected.to_bits());
    }
    for bound in ["-12.00000000000001", "12.00000000000001", "-13", "13"] {
        assert!(
            serde_json::from_str::<MidSideGain>(bound).is_err(),
            "{bound}"
        );
    }
}

#[test]
fn tilt_pivot_rejects_out_of_range_decimal_before_rounding() {
    for text in ["99.99999999999", "8000.00000000001", "-100", "null"] {
        assert!(
            serde_json::from_str::<TiltCenterFrequency>(text).is_err(),
            "{text}"
        );
    }
    for text in ["100", "8000", "0.8e4"] {
        assert!(
            serde_json::from_str::<TiltCenterFrequency>(text).is_ok(),
            "{text}"
        );
    }
}

#[test]
fn continuous_bit_depth_checks_exact_decimal_bounds_without_integer_rounding_or_clamp() {
    for good in [
        "1",
        "1.0",
        "10e-1",
        "16",
        "1600e-2",
        "12.75",
        "1.000000000000000000000001",
    ] {
        let value: ContinuousBitDepth = serde_json::from_str(good).unwrap();
        assert!((1.0..=16.0).contains(&value.as_f32()));
    }
    for bad in [
        "0",
        "-0",
        "-1",
        "0.999999999999999999999999999",
        "16.000000000000000000000000001",
        "1e999999999999999999999999999999",
        "1e-999999999999999999999999999999",
        "null",
        "\"8\"",
        "[8]",
        "{\"value\":8}",
    ] {
        assert!(
            serde_json::from_str::<ContinuousBitDepth>(bad).is_err(),
            "{bad}"
        );
    }
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, 16.5] {
        assert!(ContinuousBitDepth::try_from(bad).is_err());
    }
    assert_eq!(
        serde_json::from_str::<ContinuousBitDepth>("12.75")
            .unwrap()
            .as_f32(),
        12.75
    );
}
#[test]
fn physical_boundaries_refuse_nonfinite_zero_underflow_and_out_of_domain_values() {
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(Seconds::new(value).is_err());
        assert!(Milliseconds::new(value).is_err());
        assert!(Decibels::new(value).is_err());
        assert!(Gain::new(value).is_err());
        assert!(Ratio::new(value).is_err());
        assert!(AuthoredBeatDivision::try_from(value).is_err());
        assert!(TimeMultiplier::try_from(value).is_err());
        assert!(QualityFactor::try_from(value).is_err());
    }
    for text in [
        "-1",
        "1e-999999999999999999999999999",
        "1e999999999999999999999999999",
        "null",
        "\"1\"",
    ] {
        assert!(serde_json::from_str::<AuthoredSeconds>(text).is_err());
        assert!(serde_json::from_str::<AuthoredMilliseconds>(text).is_err());
        assert!(serde_json::from_str::<TimeMultiplier>(text).is_err());
        assert!(serde_json::from_str::<QualityFactor>(text).is_err());
        assert!(serde_json::from_str::<AuthoredBeatDivision>(text).is_err());
    }
    for text in ["0", "-0.0", "0e99999999999999999999999"] {
        assert_eq!(
            serde_json::from_str::<AuthoredSeconds>(text)
                .unwrap()
                .as_seconds()
                .as_f32()
                .to_bits(),
            0.0_f32.to_bits()
        );
        assert!(serde_json::from_str::<AuthoredBeatDivision>(text).is_err());
        assert!(serde_json::from_str::<TimeMultiplier>(text).is_err());
        assert!(serde_json::from_str::<QualityFactor>(text).is_err());
    }
    let minimum = AuthoredBeatDivision::try_from(f32::from_bits(1)).unwrap();
    assert_eq!(
        serde_json::from_str::<AuthoredBeatDivision>(&serde_json::to_string(&minimum).unwrap())
            .unwrap(),
        minimum
    );
    for text in ["0.999999999999999999999", "-1", "0"] {
        assert!(
            serde_json::from_str::<CompressionRatio>(text).is_err(),
            "{text}"
        );
    }
    assert_eq!(
        SignedAmplitude::try_from(Gain::new(-0.0).unwrap())
            .unwrap()
            .as_gain()
            .as_f32()
            .to_bits(),
        0.0_f32.to_bits()
    );
    assert_eq!(
        AuthoredDecibels::try_from(Decibels::new(-0.0).unwrap())
            .unwrap()
            .as_decibels()
            .as_f32()
            .to_bits(),
        0.0_f32.to_bits()
    );
}
#[test]
fn phase_curve_and_counts_do_not_wrap_saturate_or_substitute_inputs() {
    for text in [
        "1",
        "1.0",
        "1.0000000000000000001",
        "-0.1",
        "0.9999999999999999999",
        "1e-999999999999999",
    ] {
        assert!(serde_json::from_str::<PhaseCycle>(text).is_err(), "{text}");
    }
    let near = PhaseCycle::try_from(f32::from_bits(1.0_f32.to_bits() - 1)).unwrap();
    assert_eq!(
        serde_json::from_str::<PhaseCycle>(&serde_json::to_string(&near).unwrap()).unwrap(),
        near
    );
    assert_eq!(
        PhaseCycle::try_from(-0.0).unwrap().as_f32().to_bits(),
        0.0_f32.to_bits()
    );
    for text in [
        "-1.0000000000000000000001",
        "1.0000000000000000000001",
        "1e-9999999999999999",
    ] {
        assert!(serde_json::from_str::<CurveShape>(text).is_err(), "{text}");
    }
    assert_eq!(CurveShape::try_from(-1.0).unwrap().as_f32(), -1.0);
    assert_eq!(CurveShape::try_from(1.0).unwrap().as_f32(), 1.0);
    for text in ["-1", "0", "1.0", "4294967296"] {
        assert!(
            serde_json::from_str::<ChorusVoiceCount>(text).is_err(),
            "{text}"
        );
    }
    for count in [1, 4, 9, u32::MAX] {
        let value = ChorusVoiceCount::try_from(count).unwrap();
        assert_eq!(value.as_u32(), count);
    }
    assert!(MsegActiveCount::try_from(0).is_err());
    assert!(MsegActiveCount::try_from(17).is_err());
}
#[test]
fn mseg_segments_preserve_array_order_with_inactive_and_inverted_loops() {
    let (_, body) = configurations::cases()
        .into_iter()
        .find(|(kind, _)| *kind == "mseg")
        .unwrap();
    let before = decode("mseg", body.clone()).unwrap();
    let NodeDefinition::Mseg(mseg) = before else {
        panic!("MSEG case")
    };
    assert_eq!(mseg.active_count().as_u8(), 2);
    assert_eq!(mseg.sustain_segment().as_u8(), 15);
    assert_eq!(mseg.loop_start().as_u8(), 15);
    assert_eq!(mseg.loop_end().as_u8(), 0);
    assert!(mseg.loop_enabled());
    for (i, segment) in mseg.segments().iter().enumerate() {
        let slot = u8::try_from(i).unwrap();
        assert_eq!(segment.time.as_seconds().as_f32(), f32::from(slot) * 0.125);
    }
    for (field, bad) in [
        ("active_count", json!(0)),
        ("active_count", json!(17)),
        ("sustain_segment", json!(16)),
        ("loop_start", json!(16)),
        ("loop_end", json!(-1)),
    ] {
        let mut invalid = body.clone();
        invalid[field] = bad;
        assert!(decode("mseg", invalid).is_err(), "{field}");
    }
    for length in [15, 17] {
        let mut invalid = body.clone();
        let mut segments = invalid["segments"].as_array().unwrap().clone();
        if length == 15 {
            segments.pop();
        } else {
            segments.push(segments[0].clone());
        }
        invalid["segments"] = json!(segments);
        assert!(decode("mseg", invalid).is_err());
    }
    for field in ["time", "level", "curve"] {
        let mut invalid = body.clone();
        invalid["segments"][0]
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(decode("mseg", invalid).is_err(), "{field}");
    }
    let mut legacy_slot = body.clone();
    legacy_slot["segments"][0]["slot"] = json!(0);
    assert!(decode("mseg", legacy_slot).is_err());
    let mut unknown = body;
    unknown["segments"][0]["unknown"] = json!(true);
    assert!(decode("mseg", unknown).is_err());
}

#[test]
fn fixed_mixer_tuple_and_non_state_aliases_are_refused() {
    for (kind, body) in configurations::cases() {
        if kind == "mixer" {
            for length in [7, 9] {
                let mut invalid = body.clone();
                let mut levels = invalid["input_levels"].as_array().unwrap().clone();
                if length == 7 {
                    levels.pop();
                } else {
                    levels.push(json!(0.25));
                }
                invalid["input_levels"] = json!(levels);
                assert!(decode(kind, invalid).is_err(), "{length} mixer inputs");
            }
        }
        let invalid_keys: &[(&str, Option<&str>, Value)] = match kind {
            "mixer" => &[("dither", None, json!(true))],
            "chorus" => &[("delay", None, json!(0.5)), ("feedback", None, json!(0.5))],
            "delay" => &[
                ("time", Some("time_left"), json!(0.5)),
                ("damping", Some("high_cut"), json!(0.5)),
                ("high_cut_position", Some("high_cut"), json!(0.5)),
            ],
            _ => &[],
        };
        for (key, replaced, value) in invalid_keys {
            let mut invalid = body.clone();
            // An accepted alias must not hide behind a duplicate canonical field.
            if let Some(replaced) = replaced {
                invalid.as_object_mut().unwrap().remove(*replaced);
            }
            invalid[*key] = value.clone();
            assert!(decode(kind, invalid).is_err(), "{kind}.{key}");
        }
    }
}

#[test]
fn authored_observation_settings_reject_capture_state_and_invalid_values() {
    for (kind, body) in configurations::cases().into_iter().filter(|(kind, _)| {
        matches!(
            *kind,
            "level_meter" | "oscilloscope" | "signal_monitor" | "spectrum_analyzer"
        )
    }) {
        for field in [
            "buffer",
            "fft_frames",
            "subscribers",
            "freeze_snapshot",
            "meter_peaks",
        ] {
            let mut bad = body.clone();
            bad[field] = json!([]);
            assert!(decode(kind, bad).is_err(), "{kind}.{field}");
        }
        for field in ["peak_hold", "time_scale", "gain", "trigger_level"] {
            if body.get(field).is_some() {
                for value in [json!(-0.125), json!(1e50), Value::Null] {
                    let mut bad = body.clone();
                    bad[field] = value;
                    assert!(decode(kind, bad).is_err(), "{kind}.{field}");
                }
            }
        }
        if body.get("trigger_level").is_some() {
            let mut bad = body.clone();
            bad["trigger_level"] = json!(1.25);
            assert!(decode(kind, bad).is_err());
            let mut bad = body.clone();
            bad["initially_frozen"] = json!(0);
            assert!(decode(kind, bad).is_err());
        }
    }
}
