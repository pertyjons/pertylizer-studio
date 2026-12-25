use super::*;

#[test]
fn a_capacity_of_zero_is_refused_and_a_measurement_of_zero_is_not() {
    assert_eq!(
        NodeCount::limit(0),
        Err(QuantityError::ZeroCapacity {
            quantity: "NodeCount"
        })
    );
    assert_eq!(NodeCount::measured(0).get(), 0);
    assert_eq!(NodeCount::limit(1).map(NodeCount::get), Ok(1));
}

#[test]
fn every_counted_quantity_refuses_a_zero_capacity() {
    // One assertion per type, so a type added without the rule fails here
    // rather than silently accepting a capacity that admits nothing.
    assert!(NodeCount::limit(0).is_err());
    assert!(EdgeCount::limit(0).is_err());
    assert!(FanOut::limit(0).is_err());
    assert!(VoiceCount::limit(0).is_err());
    assert!(HeldNoteCount::limit(0).is_err());
    assert!(EventCount::limit(0).is_err());
    assert!(TapCount::limit(0).is_err());
    assert!(SlotCount::limit(0).is_err());
    assert!(InstructionCount::limit(0).is_err());
    assert!(MixChannelCount::limit(0).is_err());
    assert!(BusCount::limit(0).is_err());
    assert!(SendCount::limit(0).is_err());
    assert!(PreparedBytes::limit(0).is_err());
    assert!(CostRatio::limit(0.0).is_err());
}

#[test]
fn a_cost_ratio_refuses_nan_from_both_constructors() {
    assert!(CostRatio::limit(f32::NAN).is_err());
    // The measurement path is the one that would otherwise put a `NaN` in the
    // resource report, where it compares false against everything.
    assert!(CostRatio::measured(f32::NAN).is_err());
    assert!(CostRatio::measured(f32::INFINITY).is_err());
    assert!(CostRatio::measured(-0.5).is_err());
    assert_eq!(CostRatio::measured(0.0).map(CostRatio::as_f32), Ok(0.0));
}

#[test]
fn a_sample_rate_refuses_what_v1_would_have_clamped() {
    // Each of these is `1.0` after `synth_core::SampleRate::new`, which is
    // why V2 has its own type.
    assert!(SampleRate::new(f32::NAN).is_err());
    assert!(SampleRate::new(0.0).is_err());
    assert!(SampleRate::new(-48_000.0).is_err());
    assert!(SampleRate::new(48_000.0).is_ok());
}

#[test]
fn a_rate_range_refuses_inversion_and_the_engine_ceiling() {
    let low = SampleRate::new(8_000.0).expect("valid rate");
    let high = SampleRate::new(48_000.0).expect("valid rate");
    assert!(SampleRateRange::new(low, high).is_ok());
    assert!(matches!(
        SampleRateRange::new(high, low),
        Err(QuantityError::InvertedRange { .. })
    ));

    // 384 kHz against a 192 kHz engine is `LIMIT-0004` exactly: V1 accepted
    // it and silently halved the limiter's advertised look-ahead.
    let above = SampleRate::new(384_000.0).expect("valid rate");
    assert!(matches!(
        SampleRateRange::new(low, above),
        Err(QuantityError::AboveEngineCeiling { .. })
    ));
}

#[test]
fn a_range_may_be_one_rate_wide() {
    let fixed = SampleRate::new(44_100.0).expect("valid rate");
    let range = SampleRateRange::new(fixed, fixed).expect("equal endpoints are legal");
    assert!(range.contains(fixed));
}

#[test]
fn the_engine_range_includes_both_endpoints_and_excludes_neighbours() {
    let range = SampleRateRange::engine_supported();
    assert!(range.contains(range.minimum()));
    assert!(range.contains(range.maximum()));
    assert!(!range.contains(SampleRate::new(7_999.0).expect("valid rate")));
    assert!(!range.contains(SampleRate::new(192_001.0).expect("valid rate")));
}

#[test]
fn frames_per_second_is_the_rate_rounded() {
    let rate = SampleRate::new(44_100.0).expect("valid rate");
    assert_eq!(crate::time::FrameCount::per_second(rate).as_u64(), 44_100);
}

#[test]
fn the_dsp_control_types_refuse_what_would_poison_a_phase() {
    // A `NaN` frequency makes every later sample `NaN`, and no later event recovers
    // it — which is why the refusal is at construction and not at the parameter.
    assert!(Hertz::new(f32::NAN).is_err());
    assert!(Hertz::new(f32::INFINITY).is_err());
    assert!(Amplitude::new(f32::NAN).is_err());
    assert!(ParameterValue::new(f32::NAN).is_err());

    // Negative is legal for both: a reversed phase and an inverted signal.
    assert!(Hertz::new(-440.0).is_ok());
    assert!(Amplitude::new(-1.0).is_ok());
    assert!(ParameterValue::new(-1.0).is_ok());
}

#[test]
fn a_layout_reports_its_channel_count() {
    assert_eq!(ChannelLayout::Mono.channels(), 1);
    assert_eq!(ChannelLayout::Stereo.channels(), 2);
}
#[test]
fn bit_depth_preserves_fractional_values_and_refuses_invalid_external_values() {
    for value in [1.0, 2.25, 5.5, 8.0, 16.0] {
        assert_eq!(
            BitDepth::new(value)
                .expect("valid depth")
                .as_f32()
                .to_bits(),
            value.to_bits()
        );
    }
    for value in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        0.0,
        0.999,
        16.001,
    ] {
        assert!(BitDepth::new(value).is_err(), "{value}");
    }
}
