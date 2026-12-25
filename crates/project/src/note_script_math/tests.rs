use super::*;
#[test]
fn binary32_views_match_the_independent_decimal_parser() {
    let mut bits = 0x1234_5678_9abc_def0_fedc_ba98_7654_3210_u128;
    for _ in 0..5000 {
        bits = bits
            .wrapping_mul(0xda94_2042_e4dd_58b5_1319_8a2e_0370_7345)
            .wrapping_add(1);
        let signed = i128::from_le_bytes(bits.to_le_bytes());
        let expected = signed.to_string().parse::<f32>().unwrap();
        assert_eq!(
            tick_view(LocalNoteTick::new(signed)).unwrap().to_bits(),
            expected.to_bits()
        );
    }
    for value in [0, 1, 16_777_217, 16_777_219, i128::MAX, i128::MIN] {
        assert_eq!(
            tick_view(LocalNoteTick::new(value)).unwrap().to_bits(),
            value.to_string().parse::<f32>().unwrap().to_bits()
        );
    }
    assert_eq!(
        duration_view(TickSpan::new(u64::MAX)).unwrap().to_bits(),
        0x5f80_0000
    );
}
#[test]
fn duration_outputs_round_ties_up_and_saturate_only_computed_outputs() {
    for (value, expected) in [
        (0.0, 0),
        (-0.0, 0),
        (0.49, 0),
        (0.5, 1),
        (1.5, 2),
        (2.5, 3),
        (f32::from_bits(0x5f80_0000), u64::MAX),
        (f32::MAX, u64::MAX),
    ] {
        assert_eq!(rounded_duration(value), Some(TickSpan::new(expected)));
    }
    for value in [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(rounded_duration(value), None);
    }
}
#[test]
fn pitch_rounding_uses_only_the_midi_domain() {
    for (value, expected) in [
        (-120.0, 0),
        (-0.5, 0),
        (0.49, 0),
        (0.5, 1),
        (60.49, 60),
        (60.5, 61),
        (127.5, 127),
    ] {
        assert_eq!(rounded_pitch(value), Some(MidiNote::new(expected).unwrap()));
    }
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(rounded_pitch(value), None);
    }
}
#[test]
fn gate_rounding_matches_integer_eighths_and_keeps_large_exact_inputs() {
    for duration in 0..=20_u64 {
        for numerator in 0..=8_u16 {
            let gate = UnitValue::try_from(f32::from(numerator) / 8.0).unwrap();
            assert_eq!(
                gated_duration(TickSpan::new(duration), gate),
                Some(TickSpan::new((duration * u64::from(numerator) + 4) / 8))
            );
        }
    }
    for (gate, expected) in [
        (0.0, 0),
        (1.0, u64::MAX),
        (0.5, 1_u64 << 63),
        (0.75, (3_u64 << 62) - 1),
        (f32::from_bits(1), 0),
    ] {
        assert_eq!(
            gated_duration(TickSpan::new(u64::MAX), UnitValue::try_from(gate).unwrap()),
            Some(TickSpan::new(expected))
        );
    }
    assert_eq!(
        gated_duration(
            rounded_duration(2.5).unwrap(),
            UnitValue::try_from(0.5).unwrap()
        ),
        Some(TickSpan::new(2))
    );
}
