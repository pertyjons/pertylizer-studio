//! Modulated filters and envelopes.
use super::*;

#[test]
fn an_lfo_on_the_filters_cutoff_is_the_filter_driven_by_the_composed_corner_at_each_boundary() {
    // The corner is quantum-rate under the semitone law: the kernel re-derives its
    // coefficients at the first frame of every quantum the corner moves, and the oracle is
    // the filter alone written the composed corner at every boundary.
    let modulator = lfo(LfoWaveform::Sine, 3.0);
    let plan = admit(&filtered(
        &[(LFO, modulator)],
        &[(LFO, parameters::FILTER_CUTOFF, semitones(24.0))],
    ));
    let wave = read_lfo(modulator);
    let swept = render(&plan, &[]);
    let driven = driven_filter(parameters::FILTER_CUTOFF, |q| {
        composed_frequency(CUTOFF, 24.0 * wave[(q * Q) as usize])
    });
    assert_eq!(bits(&swept), bits(&driven));
    let still = render(&admit(&filtered(&[], &[])), &[]);
    assert_ne!(
        bits(&swept),
        bits(&still),
        "two octaves of sweep changed nothing"
    );
    assert!(still.iter().any(|sample| sample.abs() > 0.05));
}

#[test]
fn an_lfo_on_the_filters_resonance_is_the_filter_driven_by_the_composed_quality() {
    // A triangle started a quarter turn in, so it rises from zero through the render and the
    // quality moves from its authored value upward rather than below zero, where it is held.
    let modulator = IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform: LfoWaveform::Triangle,
        rate: hz(2.0),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::new(0.25).expect("in range"),
        polarity: LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: None,
    };
    let plan = admit(&filtered(
        &[(LFO, modulator)],
        &[(
            LFO,
            parameters::FILTER_RESONANCE,
            depth(ModulationUnit::Physical, 4.0),
        )],
    ));
    let wave = read_lfo(modulator);
    let swept = render(&plan, &[]);
    let base = perty_engine::quantities::Resonance::BUTTERWORTH.as_f32();
    let driven = driven_filter(parameters::FILTER_RESONANCE, |q| {
        base + 4.0 * wave[(q * Q) as usize]
    });
    assert_eq!(bits(&swept), bits(&driven));
    assert_ne!(
        bits(&swept),
        bits(&render(&admit(&filtered(&[], &[])), &[])),
        "the quality's sweep changed nothing"
    );
}

#[test]
fn a_corner_with_no_usable_filter_holds_the_coefficients_in_force() {
    // Two hundred semitones on a kilohertz is far past Nyquist, and a quality moved below
    // zero has no filter: the kernel keeps the coefficients it had, so the render is the
    // unmodulated filter's, bit for bit, rather than a filter nobody asked for or a `NaN`.
    let still = render(&admit(&filtered(&[], &[])), &[]);
    let constant = IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform: LfoWaveform::Sine,
        rate: hz(0.0),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::new(0.25).expect("in range"),
        polarity: LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: None,
    };
    let past_nyquist = admit(&filtered(
        &[(LFO, constant)],
        &[(LFO, parameters::FILTER_CUTOFF, semitones(200.0))],
    ));
    assert_eq!(bits(&render(&past_nyquist, &[])), bits(&still));
    let below_zero = admit(&filtered(
        &[(LFO, constant)],
        &[(
            LFO,
            parameters::FILTER_RESONANCE,
            depth(ModulationUnit::Physical, -5.0),
        )],
    ));
    assert_eq!(bits(&render(&below_zero, &[])), bits(&still));
    // A corner near Nyquist with a quality in the tens of millions passes the range tests
    // and fails Jury's criterion on the rounded coefficients, which preparation refuses as
    // unstable; the kernel holds. Both edges move from the first quantum, so the pair is
    // never usable and the unmodulated coefficients stand throughout.
    let unstable = admit(&filtered(
        &[(LFO, constant)],
        &[
            (LFO, parameters::FILTER_CUTOFF, semitones(52.0)),
            (
                LFO,
                parameters::FILTER_RESONANCE,
                depth(ModulationUnit::Physical, 5.4e7),
            ),
        ],
    ));
    assert_eq!(bits(&render(&unstable, &[])), bits(&still));
    // The same corner at the authored quality is usable, so the hold was the quality's.
    let near_nyquist = admit(&filtered(
        &[(LFO, constant)],
        &[(LFO, parameters::FILTER_CUTOFF, semitones(52.0))],
    ));
    assert_ne!(bits(&render(&near_nyquist, &[])), bits(&still));
    assert!(
        render(&past_nyquist, &[])
            .iter()
            .all(|sample| sample.is_finite())
    );
}

#[test]
fn an_lfo_on_the_envelopes_attack_and_sustain_is_the_envelope_driven_at_each_boundary() {
    // The attack is read where a gate rises, the sustain where it is held; both are
    // quantum-rate under the physical and the normalized law. The oracle is the same voice
    // written the composed values at every boundary, playing the same three notes.
    let modulator = lfo(LfoWaveform::Sine, 0.7);
    let plan = played_envelope(
        0.005,
        &[(LFO, modulator)],
        &[
            (
                LFO,
                envelope_setting("attack"),
                depth(ModulationUnit::Physical, 0.004),
            ),
            (
                LFO,
                envelope_setting("sustain"),
                depth(ModulationUnit::Normalized, 0.4),
            ),
        ],
    );
    let wave = read_lfo(modulator);
    let shaped = render(&plan, &three_notes(&plan));

    let alone = played_envelope(0.005, &[], &[]);
    let attack = alone
        .resolve_parameter(ENVELOPE, envelope_setting("attack"))
        .expect("declared");
    let sustain = alone
        .resolve_parameter(ENVELOPE, envelope_setting("sustain"))
        .expect("declared");
    let mut events = three_notes(&alone);
    for q in 0..QUANTA {
        let v = wave[(q * Q) as usize];
        events.push(OfflineEvent::new(
            SampleTime::new(q * Q),
            CompiledPayload::SetParameter {
                slot: attack,
                value: ParameterValue::new(0.005 + 0.004 * v).expect("finite"),
            },
        ));
        events.push(OfflineEvent::new(
            SampleTime::new(q * Q),
            CompiledPayload::SetParameter {
                slot: sustain,
                value: ParameterValue::new((0.5_f32 + 0.4 * v).clamp(0.0, 1.0)).expect("finite"),
            },
        ));
    }
    events.sort_by_key(|event| event.time());
    let driven = render(&alone, &events);
    assert_eq!(bits(&shaped), bits(&driven));
    assert_ne!(
        bits(&shaped),
        bits(&render(&alone, &three_notes(&alone))),
        "the modulation changed nothing"
    );
    assert!(shaped.iter().any(|sample| sample.abs() > 0.1));
    // Each control on its own moves the render, so neither could be ignored behind the other.
    for (parameter, unit, amount) in [
        (envelope_setting("attack"), ModulationUnit::Physical, 0.004),
        (envelope_setting("sustain"), ModulationUnit::Normalized, 0.4),
    ] {
        let one = played_envelope(
            0.005,
            &[(LFO, modulator)],
            &[(LFO, parameter, depth(unit, amount))],
        );
        assert_ne!(
            bits(&render(&one, &three_notes(&one))),
            bits(&render(&alone, &three_notes(&alone))),
            "{parameter:?} changed nothing"
        );
    }
}

#[test]
fn a_duration_moved_below_zero_is_an_instant_segment() {
    // The slot holds a duration at or above zero: an attack of fifty milliseconds moved by
    // minus one second is the instant attack, bit for bit.
    let constant = IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform: LfoWaveform::Sine,
        rate: hz(0.0),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::new(0.25).expect("in range"),
        polarity: LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: None,
    };
    let negative = played_envelope(
        0.05,
        &[(LFO, constant)],
        &[(
            LFO,
            envelope_setting("attack"),
            depth(ModulationUnit::Physical, -1.0),
        )],
    );
    let instant = played_envelope(0.0, &[], &[]);
    assert_eq!(
        bits(&render(&negative, &three_notes(&negative))),
        bits(&render(&instant, &three_notes(&instant)))
    );
}

#[test]
fn the_filter_and_the_envelope_are_discoverable_with_their_new_controls() {
    use perty_engine::node::{NodeKindId, catalog};
    let entries = catalog();
    let filter = entries
        .iter()
        .find(|entry| entry.id == NodeKindId::Filter)
        .expect("discoverable");
    let names: Vec<&str> = filter.parameters.iter().map(|p| p.name).collect();
    assert_eq!(names, ["cutoff", "resonance"]);
    let envelope = entries
        .iter()
        .find(|entry| entry.id == NodeKindId::Envelope)
        .expect("discoverable");
    let names: Vec<&str> = envelope.parameters.iter().map(|p| p.name).collect();
    assert_eq!(
        names,
        [
            "gate",
            "velocity",
            "attack",
            "attack_curve",
            "decay",
            "decay_curve",
            "release",
            "release_curve",
            "sustain",
            "time_scale",
            "velocity_sensitivity"
        ]
    );
}
