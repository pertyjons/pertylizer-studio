//! Sources, scopes and refused ports.
use super::*;

#[test]
fn the_pre_pass_holds_the_sources_and_every_composition_ahead_of_the_main_walk() {
    // One source, one edge: the pre-pass is the LFO's step and the one composition; the
    // sine and the output follow. A source scheduled in the main walk, or a composition
    // after its target's step, reads the wrong quantum.
    let plan = admit(&modulated(
        ExecutionScope::Global,
        &[(LFO, lfo(LfoWaveform::Sine, 5.0))],
        &[(LFO, parameters::SINE_FREQUENCY, semitones(7.0))],
    ));
    assert_eq!(plan.prepass_ops(), 2);
    assert!(matches!(plan.ops()[0], PlanOp::Node(_)));
    assert!(matches!(plan.ops()[1], PlanOp::Modulate(step) if step.last()));
    assert!(
        plan.ops()[2..]
            .iter()
            .all(|op| !matches!(op, PlanOp::Modulate(_)))
    );
}

#[test]
fn a_voice_scope_source_is_instantiated_per_voice_and_an_outer_one_is_shared() {
    // Two voices. A voice-scope LFO gives two source steps and two compositions reading two
    // different buffers; an instrument-scope LFO gives one step and two compositions reading
    // one buffer — the master plan's broadcast. Either way the render of two identical,
    // silent-until-played voices is exactly twice the render of one, which is the sum
    // kernel adding equal samples.
    let per_voice = voiced(ExecutionScope::Voice, 2);
    let steps = |plan: &CompiledPlan| -> (usize, Vec<usize>) {
        let pre = &plan.ops()[..plan.prepass_ops()];
        (
            pre.iter()
                .filter(|op| matches!(op, PlanOp::Node(_)))
                .count(),
            pre.iter()
                .filter_map(|op| match op {
                    PlanOp::Modulate(step) => {
                        step.source().map(perty_engine::plan::BufferSlot::index)
                    }
                    _ => None,
                })
                .collect(),
        )
    };
    let (sources, reads) = steps(&per_voice);
    assert_eq!(sources, 2, "one LFO step per voice");
    assert_eq!(reads.len(), 2);
    assert_ne!(reads[0], reads[1], "each instance reads its own LFO");

    let shared = voiced(ExecutionScope::InstrumentInstance, 2);
    let (sources, reads) = steps(&shared);
    assert_eq!(sources, 1, "one LFO for the instrument");
    assert_eq!(reads.len(), 2);
    assert_eq!(reads[0], reads[1], "both instances read the one LFO");

    let one = render(&voiced(ExecutionScope::Voice, 1), &[]);
    let two = render(&per_voice, &[]);
    let doubled: Vec<f32> = one.iter().map(|sample| 2.0 * sample).collect();
    assert_eq!(bits(&two), bits(&doubled));
    assert!(one.iter().any(|sample| sample.abs() > 0.1));
}

#[test]
fn a_parameter_the_target_does_not_declare_is_refused() {
    let error = refuse(&modulated(
        ExecutionScope::Global,
        &[(LFO, lfo(LfoWaveform::Sine, 5.0))],
        &[(LFO, perty_engine::ir::ParameterId::new(9), semitones(1.0))],
    ));
    assert!(
        matches!(error, CompileError::ModulationUnknownParameter { node, .. } if node == SOURCE),
        "{error:?}"
    );
}

#[test]
fn a_source_port_that_is_not_a_control_signal_is_refused() {
    // An audio output as a modulation source: reading its first frame as a control value
    // would be a downsampling law nobody declared.
    let ir = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(SECOND_LFO, sine(), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (SECOND_LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(1.0),
        )
        .build()
        .expect("a readable plan");
    let error = refuse(&ir);
    assert!(
        matches!(
            error,
            CompileError::ModulationSourceNotControl {
                node,
                domain: SignalDomain::Audio,
                ..
            } if node == SECOND_LFO
        ),
        "{error:?}"
    );
}

#[test]
fn a_source_with_a_sample_positioned_control_cannot_run_ahead_and_is_refused() {
    // The envelope's output is a control signal, but its gate is sample-positioned, and a
    // source is evaluated before the quantum's positioned writes exist. Refused by name
    // rather than evaluated a quantum late; the slice that lowers V1's envelope source owns
    // the split collection that would let it run.
    let ir = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (ENVELOPE, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(1.0),
        )
        .build()
        .expect("a readable plan");
    let error = refuse(&ir);
    assert!(
        matches!(error, CompileError::ModulationSourceNotAhead { node, .. } if node == ENVELOPE),
        "{error:?}"
    );
}

#[test]
fn a_port_the_source_does_not_declare_is_refused() {
    let ir = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(LFO, lfo(LfoWaveform::Sine, 5.0), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (LFO, PortId::new(3)),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(1.0),
        )
        .build()
        .expect("a readable plan");
    let error = refuse(&ir);
    assert!(
        matches!(error, CompileError::ModulationUnknownPort { node, port, .. } if node == LFO && port == PortId::new(3)),
        "{error:?}"
    );
}

#[test]
fn a_source_inside_its_targets_scope_is_refused_for_want_of_a_reduction() {
    let ir = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(LFO, lfo(LfoWaveform::Sine, 5.0), ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(1.0),
        )
        .build()
        .expect("a readable plan");
    let error = refuse(&ir);
    assert!(
        matches!(
            error,
            CompileError::ModulationScopeCrossing {
                source_scope: ExecutionScope::Voice,
                target_scope: ExecutionScope::Global,
                ..
            }
        ),
        "{error:?}"
    );
    // The other way is the broadcast the master plan allows.
    let ir = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Voice)
        .node(LFO, lfo(LfoWaveform::Sine, 5.0), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(1.0),
        )
        .build()
        .expect("a readable plan");
    let _ = admit(&ir);
}

#[test]
fn a_voice_scope_source_also_cabled_outside_its_scope_is_refused() {
    // Summed across voices for the outer reader, the source's sum steps would sit in the
    // pre-pass beyond a steal's fade. Refused by name; the same source cabled inside the
    // scope is fine.
    let cabled_out = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Voice)
        .node(LFO, lfo(LfoWaveform::Sine, 5.0), ExecutionScope::Voice)
        .node(
            CONSTANT,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (CONSTANT, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (LFO, PortId::FIRST),
            (AMPLIFIER, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(1.0),
        )
        .declaring(common::compiled_notes(2))
        .build()
        .expect("a readable plan");
    let error = refuse(&cabled_out);
    assert!(
        matches!(error, CompileError::ModulationSourceReadOutsideScope { node, .. } if node == LFO),
        "{error:?}"
    );

    let cabled_in = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Voice)
        .node(LFO, lfo(LfoWaveform::Sine, 5.0), ExecutionScope::Voice)
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (LFO, PortId::FIRST),
            (AMPLIFIER, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(1.0),
        )
        .declaring(common::compiled_notes(2))
        .build()
        .expect("a readable plan");
    let plan = admit(&cabled_in);
    // A source cabled inside its scope is a pre-pass step whose buffer the main walk reads:
    // the render is tremolo and vibrato at once, and audible.
    assert!(render(&plan, &[]).iter().any(|sample| sample.abs() > 0.1));
}

#[test]
fn two_sources_modulating_each_others_rate_are_a_cycle() {
    let ir = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(LFO, lfo(LfoWaveform::Sine, 5.0), ExecutionScope::Global)
        .node(
            SECOND_LFO,
            lfo(LfoWaveform::Sine, 3.0),
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SECOND_LFO, parameters::LFO_RATE),
            semitones(1.0),
        )
        .modulate(
            (SECOND_LFO, PortId::FIRST),
            (LFO, parameters::LFO_RATE),
            semitones(1.0),
        )
        .build()
        .expect("a readable plan");
    let error = refuse(&ir);
    assert!(
        matches!(error, CompileError::ModulationCycle { .. }),
        "{error:?}"
    );
}

#[test]
fn a_source_modulating_another_sources_rate_is_composed_before_that_source_runs() {
    // A→B.rate, B→sine.frequency: the pre-pass is A's step, the composition into B's rate,
    // B's step, the composition into the frequency — and B's cycle speeds up under A, which
    // the render shows against B alone.
    let ir = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(LFO, lfo(LfoWaveform::Sine, 0.0), ExecutionScope::Global)
        .node(
            SECOND_LFO,
            lfo(LfoWaveform::Sine, 3.0),
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (SECOND_LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(7.0),
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SECOND_LFO, parameters::LFO_RATE),
            semitones(12.0),
        )
        .build()
        .expect("a readable plan");
    let plan = admit(&ir);
    assert_eq!(plan.prepass_ops(), 4);
    let shape: Vec<&str> = plan.ops()[..4]
        .iter()
        .map(|op| match op {
            PlanOp::Node(_) => "node",
            PlanOp::Modulate(_) => "modulate",
            PlanOp::FeedbackWrite { .. } => "feedback_write",
            PlanOp::CaptureModulation { .. } => "capture_modulation",
            PlanOp::Output { .. } => "output",
        })
        .collect();
    assert_eq!(shape, ["node", "modulate", "node", "modulate"]);

    // A at rate zero and phase zero is a constant zero, so B runs at its authored rate and
    // the render is B alone on the frequency; a phase offset of a quarter makes A a constant
    // one, +12 semitones on B's rate, and B runs at twice its rate.
    let with_quarter = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(
            LFO,
            IrNodeKind::Lfo {
                restart_on_assignment: false,
                waveform: LfoWaveform::Sine,
                rate: hz(0.0),
                depth: NormalizedValue::FULL,
                phase_offset: PhaseOffset::new(0.25).expect("in range"),
                polarity: LfoPolarity::Bipolar,
                tempo_sync: None,
                seed: None,
            },
            ExecutionScope::Global,
        )
        .node(
            SECOND_LFO,
            lfo(LfoWaveform::Sine, 3.0),
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (SECOND_LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(7.0),
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SECOND_LFO, parameters::LFO_RATE),
            semitones(12.0),
        )
        .build()
        .expect("a readable plan");
    let doubled_rate = modulated(
        ExecutionScope::Global,
        &[(SECOND_LFO, lfo(LfoWaveform::Sine, 6.0))],
        &[(SECOND_LFO, parameters::SINE_FREQUENCY, semitones(7.0))],
    );
    let plain_rate = modulated(
        ExecutionScope::Global,
        &[(SECOND_LFO, lfo(LfoWaveform::Sine, 3.0))],
        &[(SECOND_LFO, parameters::SINE_FREQUENCY, semitones(7.0))],
    );
    assert_eq!(
        bits(&render(&plan, &[])),
        bits(&render(&admit(&plain_rate), &[])),
        "a zero source leaves B at its authored rate"
    );
    assert_eq!(
        bits(&render(&admit(&with_quarter), &[])),
        bits(&render(&admit(&doubled_rate), &[])),
        "+12 semitones on B's rate is B at twice its rate"
    );
}
