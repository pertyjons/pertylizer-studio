use super::*;
fn scalar(config: &NoteGridConfig, tick: i128, onsets: &[i128]) -> UnitValue {
    let raw: Vec<_> = onsets.iter().copied().map(LocalNoteTick::new).collect();
    ControlSource::prepare(
        GraphId::try_from(1).unwrap(),
        NodeId::try_from(2).unwrap(),
        config,
    )
    .unwrap()
    .sample(LocalNoteTick::new(tick), &raw)
    .unwrap()
}
fn lfo(shape: LfoShape, period: u64, phase: f32) -> NoteGridConfig {
    NoteGridConfig::NoteLfo {
        shape,
        period: TickSpan::new(period),
        phase: UnitValue::try_from(phase).unwrap(),
        depth: UnitValue::MAX,
    }
}
#[test]
fn all_waveforms_have_declared_quarter_cycle_values() {
    for (shape, expected) in [
        (LfoShape::Sine, [0.5, 1.0, 0.5, 0.0]),
        (LfoShape::Triangle, [0.0, 0.5, 1.0, 0.5]),
        (LfoShape::Saw, [0.0, 0.25, 0.5, 0.75]),
        (LfoShape::Square, [1.0, 1.0, 0.0, 0.0]),
    ] {
        for (tick, value) in [0, 4, 8, 12].into_iter().zip(expected) {
            assert!(
                (scalar(&lfo(shape, 16, 0.0), tick, &[])
                    .as_normalized()
                    .as_f32()
                    - value)
                    .abs()
                    < 1.0e-6
            );
        }
    }
    assert_eq!(
        scalar(&lfo(LfoShape::Saw, 16, 0.0), -4, &[]),
        UnitValue::try_from(0.75).unwrap()
    );
    assert_eq!(
        scalar(&lfo(LfoShape::Square, 0, 1.0), i128::MAX, &[]),
        UnitValue::MAX
    );
    assert_eq!(
        scalar(&lfo(LfoShape::Saw, 0, 0.25), -100, &[]),
        UnitValue::try_from(0.25).unwrap()
    );
}
#[test]
fn huge_phase_boundaries_and_tiny_wrapped_phases_do_not_round_through_a_cycle() {
    let tick = i128::from(u64::MAX - 1);
    assert_eq!(
        scalar(&lfo(LfoShape::Square, u64::MAX, 0.0), tick, &[]),
        UnitValue::MIN
    );
    // True wrapped phase is just below 1/2, although binary64 rounds it to 1/2.
    assert_eq!(
        scalar(&lfo(LfoShape::Square, u64::MAX, 0.5), tick, &[]),
        UnitValue::MAX
    );
    let phase = f32::from_bits(0x1f80_0001); // next binary32 above 2^-64
    let value = scalar(&lfo(LfoShape::Saw, u64::MAX, phase), tick, &[])
        .as_normalized()
        .as_f32();
    assert!(
        value > 0.0 && value < 1.0e-25,
        "tiny wrapped phase was cancelled: {value}"
    );
    let tiny_triangle = scalar(&lfo(LfoShape::Triangle, u64::MAX, phase), tick, &[])
        .as_normalized()
        .as_f32();
    assert!(tiny_triangle > 0.0 && tiny_triangle < 1.0e-25);
    let end_triangle = scalar(&lfo(LfoShape::Triangle, u64::MAX, 0.0), tick, &[])
        .as_normalized()
        .as_f32();
    assert!(end_triangle > 0.0 && end_triangle < 1.0e-18);
}
#[test]
fn step_lfo_signed_division_empty_and_frozen_tables_are_explicit() {
    let steps = vec![
        UnitValue::MIN,
        UnitValue::try_from(0.5).unwrap(),
        UnitValue::MAX,
    ];
    let config = NoteGridConfig::StepLfo {
        steps: steps.clone(),
        step_length: TickSpan::new(10),
    };
    for (tick, expected) in [
        (-11, 0.5),
        (-1, 1.0),
        (0, 0.0),
        (10, 0.5),
        (20, 1.0),
        (30, 0.0),
    ] {
        assert_eq!(
            scalar(&config, tick, &[]),
            UnitValue::try_from(expected).unwrap()
        );
    }
    let config = NoteGridConfig::StepLfo {
        steps,
        step_length: TickSpan::new(0),
    };
    assert_eq!(scalar(&config, i128::MIN, &[]), UnitValue::MIN);
    let config = NoteGridConfig::StepLfo {
        steps: vec![],
        step_length: TickSpan::new(10),
    };
    assert_eq!(scalar(&config, i128::MAX, &[]), UnitValue::MIN);
}
#[test]
fn source_envelopes_retrigger_keep_full_tails_and_zero_decay_peak() {
    let config = NoteGridConfig::Envelope {
        attack: TickSpan::new(10),
        decay: TickSpan::new(20),
        peak: UnitValue::MAX,
        trigger: EnvelopeTrigger::SourceOnset,
    };
    for (tick, expected) in [
        (-1, 0.0),
        (0, 0.0),
        (5, 0.5),
        (10, 1.0),
        (20, 0.5),
        (30, 0.0),
        (40, 0.0),
    ] {
        assert_eq!(
            scalar(&config, tick, &[0]),
            UnitValue::try_from(expected).unwrap()
        );
    }
    assert_eq!(scalar(&config, 20, &[0, 20]), UnitValue::MIN);
    let config = NoteGridConfig::Envelope {
        attack: TickSpan::new(0),
        decay: TickSpan::new(4000),
        peak: UnitValue::MAX,
        trigger: EnvelopeTrigger::SourceOnset,
    };
    assert_eq!(
        scalar(&config, 2000, &[0]),
        UnitValue::try_from(0.5).unwrap()
    );
    let config = NoteGridConfig::Envelope {
        attack: TickSpan::new(10),
        decay: TickSpan::new(0),
        peak: UnitValue::MAX,
        trigger: EnvelopeTrigger::SourceOnset,
    };
    assert_eq!(scalar(&config, 10, &[0]), UnitValue::MAX);
    assert_eq!(scalar(&config, 11, &[0]), UnitValue::MIN);
    let config = NoteGridConfig::Envelope {
        attack: TickSpan::new(0),
        decay: TickSpan::new(0),
        peak: UnitValue::MAX,
        trigger: EnvelopeTrigger::SourceOnset,
    };
    assert_eq!(scalar(&config, 0, &[0]), UnitValue::MIN);
}
