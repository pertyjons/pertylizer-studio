//! Plans, clocks and prepared owners.
use super::*;

// ---------------------------------------------------------------------------------------
// The bound mixed plan.

pub(super) fn profile() -> HostProfile {
    common::profile(BLOCK, ChannelLayout::Mono)
}

/// The admitted command/result bound: the profile's live ingress depth.
pub(super) fn depth() -> usize {
    profile()
        .limits()
        .events()
        .queues()
        .performance_ingress_capacity()
        .as_usize()
        .expect("depth fits")
}

/// Places each bridge host queue must report: the admitted bound and Panic's protected
/// place beyond it.
pub(super) fn places() -> usize {
    depth() + 1
}

fn key(raw: u8) -> MidiNote {
    MidiNote::new(raw).expect("valid key")
}

pub(super) fn at(frames: u64) -> SampleTime {
    SampleTime::new(frames)
}

/// One compiled producer and one live producer of four notes and four holds, through one
/// pitched voice graph. The compiled note sounds from frame 64 to the end, so a silent
/// callback can only be a terminal one.
pub(super) fn plan() -> CompiledPlan {
    plan_with(0.25, profile())
}

pub(super) fn plan_with(amplitude: f32, profile: HostProfile) -> CompiledPlan {
    let compiled = NoteProducerDeclaration {
        compiled: true,
        simultaneous_notes: HeldNoteCount::measured(2),
        simultaneous_holds: EventCount::NONE,
    };
    let live = NoteProducerDeclaration {
        compiled: false,
        simultaneous_notes: HeldNoteCount::measured(4),
        simultaneous_holds: EventCount::measured(4),
    };
    let ir = GraphIr::builder()
        .node(
            SOURCE_NODE,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).expect("finite"),
                amplitude: Amplitude::new(amplitude).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE_NODE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(ExecutionScope::Voice, common::twelve_tet())
        .declaring(PlanDeclarations {
            note_producers: vec![compiled, live],
            held_notes: HeldNoteCount::measured(6),
            ..PlanDeclarations::default()
        })
        .build()
        .expect("a readable mixed graph");
    common::admit(&ir, profile)
}

/// The bound schedule and an activation candidate at `requested` that replays a
/// compiled note held across the boundary.
pub(super) fn prepared_at(requested: SampleTime) -> (MixedJoinedPrepared, MixedStampedCandidate) {
    prepared_plan_at(plan(), requested)
}

pub(super) fn prepared_plan_at(
    plan: CompiledPlan,
    requested: SampleTime,
) -> (MixedJoinedPrepared, MixedStampedCandidate) {
    let note = plan.resolve_note(ENVELOPE).expect("playable envelope");
    let events = [PlanEvent::new(
        PlanPosition::new(10),
        CompiledPayload::NoteOn {
            slot: note,
            key: key(57),
            velocity: Velocity::FULL,
        },
    )];
    let stream = AdmittedCompiledStream::admit(&plan, &events).expect("admitted stream");
    let binding = MixedTargetAdmission::admit(plan, stream, note).expect("disjoint targets");
    let prepared = MixedJoinedStream::open(
        binding,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("joined owner")
    .prepare_initial()
    .expect("sealed initial schedule");
    let history = prepared
        .prepare_history(requested, PlanPosition::new(10))
        .expect("history");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let candidate = prepared.stamp_suffix(suffix).expect("stamped candidate");
    (prepared, candidate)
}

pub(super) fn prepared() -> (MixedJoinedPrepared, MixedStampedCandidate) {
    prepared_at(at(64))
}

// ---------------------------------------------------------------------------------------
// The raw owner: a prepared two-input capture session, split for concurrent ownership.

/// One tick per frame, so a source tick is its nominal stamp.
pub(super) fn clock(epoch: perty_engine::time::StreamEpoch) -> SimulatedInputClock {
    SimulatedInputClock::new(
        epoch,
        SampleTime::ZERO,
        InputTick::new(0),
        InputRate::new(FrameCount::new(1), InputTickSpan::new(1)).expect("rate"),
        InputTickSpan::new(0),
    )
}
