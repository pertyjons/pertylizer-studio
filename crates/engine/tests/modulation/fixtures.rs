//! Plans with one modulated parameter.
use super::*;

pub(super) fn hz(raw: f32) -> Hertz {
    Hertz::new(raw).expect("finite")
}

pub(super) fn depth(unit: ModulationUnit, amount: f32) -> ModulationDepth {
    ModulationDepth::new(unit, amount).expect("finite")
}

pub(super) fn semitones(amount: f32) -> ModulationDepth {
    depth(ModulationUnit::Semitones, amount)
}

pub(super) fn lfo_setting(name: &str) -> perty_engine::ir::ParameterId {
    common::setting(perty_engine::node::NodeKindId::Lfo, name)
}

pub(super) fn sine() -> IrNodeKind {
    IrNodeKind::Sine {
        frequency: hz(BASE),
        amplitude: Amplitude::new(PEAK).expect("finite"),
    }
}

pub(super) fn lfo(waveform: LfoWaveform, rate: f32) -> IrNodeKind {
    IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform,
        rate: hz(rate),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::ZERO,
        polarity: LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: None,
    }
}

pub(super) fn admit(ir: &GraphIr) -> CompiledPlan {
    common::admit(ir, profile(FRAMES, ChannelLayout::Mono))
}

pub(super) fn refuse(ir: &GraphIr) -> CompileError {
    common::refuse(ir, profile(FRAMES, ChannelLayout::Mono))
}

/// A sine into the output, with the LFOs given and the edges given, all in one scope.
pub(super) fn modulated(
    scope: ExecutionScope,
    lfos: &[(NodeId, IrNodeKind)],
    edges: &[(NodeId, perty_engine::ir::ParameterId, ModulationDepth)],
) -> GraphIr {
    let mut builder = GraphIr::builder()
        .node(SOURCE, sine(), scope)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        );
    for (id, kind) in lfos {
        builder = builder.node(*id, *kind, scope);
    }
    for (source, parameter, depth) in edges {
        builder = builder.modulate((*source, PortId::FIRST), (SOURCE, *parameter), *depth);
    }
    builder.build().expect("a readable plan")
}

/// The LFO's own per-frame values: patched into an amplifier's control port over a constant
/// of one, so the render **is** the modulator's signal, frame for frame.
pub(super) fn read_lfo(kind: IrNodeKind) -> Vec<f32> {
    let ir = GraphIr::builder()
        .node(
            CONSTANT,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(LFO, kind, ExecutionScope::Global)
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
        .build()
        .expect("a readable plan");
    render(&admit(&ir), &[])
}

pub(super) fn render(plan: &CompiledPlan, events: &[OfflineEvent]) -> Vec<f32> {
    render_offline(
        plan.clone(),
        FrameCount::new(FRAMES),
        PlanPosition::ZERO,
        events,
    )
    .expect("renders")
}

pub(super) fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|sample| sample.to_bits()).collect()
}

/// The sine alone, driven by one positioned frequency write per quantum boundary carrying
/// `value_at(q)` — the oracle's second half.
pub(super) fn driven_sine(value_at: impl Fn(u64) -> f32) -> Vec<f32> {
    let plan = admit(&common::source_plan(sine()));
    let frequency = plan
        .resolve_parameter(SOURCE, parameters::SINE_FREQUENCY)
        .expect("the sine declares a frequency");
    let events: Vec<OfflineEvent> = (0..QUANTA)
        .map(|q| {
            OfflineEvent::new(
                SampleTime::new(q * Q),
                CompiledPayload::SetParameter {
                    slot: frequency,
                    value: ParameterValue::new(value_at(q)).expect("finite"),
                },
            )
        })
        .collect();
    render(&plan, &events)
}

/// The slot's semitone law over one contribution, in the slot's own `f32` steps.
pub(super) fn composed_frequency(base: f32, modulation: f32) -> f32 {
    base * (modulation / 12.0).exp2()
}

/// The renderer driven directly in the caller's blocks, with no events.
pub(super) fn render_partitioned(plan: &CompiledPlan, partition: &[usize]) -> Vec<f32> {
    let (_control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut out = Vec::with_capacity(FRAMES as usize);
    for block in partition.iter().copied() {
        let mut samples = vec![0.0_f32; block];
        let output =
            AudioBlockMut::new(&mut samples, block, ChannelLayout::Mono).expect("a shaped block");
        renderer
            .render(output, TimedEvents::EMPTY)
            .expect("the block renders");
        out.extend_from_slice(&samples);
    }
    assert_eq!(
        out.len(),
        FRAMES as usize,
        "the partition covers the render"
    );
    out
}

/// A voice-scope sine modulated by an LFO in `scope`, with `voices` compiled voices.
pub(super) fn voiced(scope: ExecutionScope, voices: u32) -> CompiledPlan {
    let ir = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Voice)
        .node(LFO, lfo(LfoWaveform::Sine, 5.0), scope)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(7.0),
        )
        .declaring(common::compiled_notes(voices))
        .build()
        .expect("a readable plan");
    admit(&ir)
}

/// A sawtooth into a low-pass into the output, all in one scope, with an LFO and the edges
/// given: a shape with harmonics for the corner to act on.
pub(super) fn filtered(
    lfos: &[(NodeId, IrNodeKind)],
    edges: &[(NodeId, perty_engine::ir::ParameterId, ModulationDepth)],
) -> GraphIr {
    let mut builder = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Saw {
                frequency: hz(110.0),
                amplitude: Amplitude::new(PEAK).expect("finite"),
            },
            ExecutionScope::Global,
        )
        .node(
            FILTER,
            IrNodeKind::Filter {
                cutoff: perty_engine::quantities::CutoffFrequency::new(CUTOFF).expect("positive"),
                resonance: perty_engine::quantities::Resonance::BUTTERWORTH,
            },
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (FILTER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (FILTER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        );
    for (id, kind) in lfos {
        builder = builder.node(*id, *kind, ExecutionScope::Global);
    }
    for (source, parameter, depth) in edges {
        builder = builder.modulate((*source, PortId::FIRST), (FILTER, *parameter), *depth);
    }
    builder.build().expect("a readable plan")
}

/// The filtered sawtooth alone, driven by one quantum-rate write per boundary on `parameter`
/// carrying `value_at(q)`.
pub(super) fn driven_filter(
    parameter: perty_engine::ir::ParameterId,
    value_at: impl Fn(u64) -> f32,
) -> Vec<f32> {
    let plan = admit(&filtered(&[], &[]));
    let slot = plan
        .resolve_parameter(FILTER, parameter)
        .expect("the filter declares it");
    let events: Vec<OfflineEvent> = (0..QUANTA)
        .map(|q| {
            OfflineEvent::new(
                SampleTime::new(q * Q),
                CompiledPayload::SetParameter {
                    slot,
                    value: ParameterValue::new(value_at(q)).expect("finite"),
                },
            )
        })
        .collect();
    render(&plan, &events)
}

/// A played voice — sine, envelope, amplifier — with an LFO and the edges given into the
/// envelope, one compiled voice, twelve-tone tuning.
pub(super) fn envelope_setting(name: &str) -> perty_engine::ir::ParameterId {
    common::setting(perty_engine::node::NodeKindId::Envelope, name)
}

pub(super) fn played_envelope(
    attack: f32,
    lfos: &[(NodeId, IrNodeKind)],
    edges: &[(NodeId, perty_engine::ir::ParameterId, ModulationDepth)],
) -> CompiledPlan {
    let mut builder = GraphIr::builder()
        .moves(ENVELOPE, envelope_setting("attack"))
        .moves(ENVELOPE, envelope_setting("sustain"))
        .node(SOURCE, sine(), ExecutionScope::Voice)
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::new(attack).expect("finite"),
                decay: Seconds::new(0.005).expect("finite"),
                sustain: NormalizedValue::new(0.5).expect("in range"),
                release: Seconds::new(0.01).expect("finite"),
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(ExecutionScope::Voice, common::twelve_tet())
        .declaring(common::compiled_notes(1));
    for (id, kind) in lfos {
        builder = builder.node(*id, *kind, ExecutionScope::InstrumentInstance);
    }
    for (source, parameter, depth) in edges {
        builder = builder.modulate((*source, PortId::FIRST), (ENVELOPE, *parameter), *depth);
    }
    admit(&builder.build().expect("a readable plan"))
}

/// Three notes across the render, each held fourteen quanta, as offline events.
///
/// Fourteen quanta is 896 frames: past the longest attack the tests modulate (nine
/// milliseconds, 432 frames) plus the five-millisecond decay (240), so every note reaches
/// its sustain and holds it before the release — an independent read found the notes
/// released mid-decay, with the sustain never held.
pub(super) fn three_notes(plan: &CompiledPlan) -> Vec<OfflineEvent> {
    let slot = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope is playable");
    let mut events = Vec::new();
    for start in [2_u64, 20, 40] {
        events.push(OfflineEvent::new(
            SampleTime::new(start * Q + 7),
            CompiledPayload::NoteOn {
                slot,
                key: common::any_key(),
                velocity: perty_engine::quantities::Velocity::FULL,
            },
        ));
        events.push(OfflineEvent::new(
            SampleTime::new((start + 14) * Q + 7),
            CompiledPayload::NoteOff {
                slot,
                key: common::any_key(),
            },
        ));
    }
    events
}
