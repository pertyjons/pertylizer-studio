//! Mixed plans, profiles and bound histories.
use super::*;

pub(super) fn bound(compiled_first: bool) -> MixedJoinedPrepared {
    bound_with_events(compiled_first, |note| {
        vec![
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(10),
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(72),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(20),
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(72),
                },
            ),
            PlanEvent::new(
                PlanPosition::new(30),
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(60),
                },
            ),
        ]
    })
}

pub(super) fn bound_with_compiled_note_held_at_boundary(
    compiled_first: bool,
) -> MixedJoinedPrepared {
    bound_with_events(compiled_first, |note| {
        vec![
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(100),
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(72),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(150),
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(72),
                },
            ),
            PlanEvent::new(
                PlanPosition::new(200),
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(60),
                },
            ),
        ]
    })
}

pub(in super::super::super) fn bound_with_events(
    compiled_first: bool,
    events: impl FnOnce(NoteSlot) -> Vec<PlanEvent>,
) -> MixedJoinedPrepared {
    bound_with_events_and_holds(compiled_first, EventCount::measured(2), events)
}

fn bound_with_events_and_holds(
    compiled_first: bool,
    live_holds: EventCount,
    events: impl FnOnce(NoteSlot) -> Vec<PlanEvent>,
) -> MixedJoinedPrepared {
    bound_with_events_and_live(
        compiled_first,
        HeldNoteCount::measured(2),
        live_holds,
        events,
    )
}

fn bound_with_events_and_live(
    compiled_first: bool,
    live_notes: HeldNoteCount,
    live_holds: EventCount,
    events: impl FnOnce(NoteSlot) -> Vec<PlanEvent>,
) -> MixedJoinedPrepared {
    bound_with_spans(
        compiled_first,
        HeldNoteCount::measured(2),
        live_notes,
        live_holds,
        events,
    )
}

/// The mixed fixture with explicit compiled and live ranges.
pub(in super::super::super) fn bound_with_spans(
    compiled_first: bool,
    compiled_notes: HeldNoteCount,
    live_notes: HeldNoteCount,
    live_holds: EventCount,
    events: impl FnOnce(NoteSlot) -> Vec<PlanEvent>,
) -> MixedJoinedPrepared {
    let plan = mixed_plan_with_spans(compiled_first, compiled_notes, live_notes, live_holds);
    let note = plan.resolve_note(ENVELOPE).expect("playable envelope");
    let events = events(note);
    let stream = AdmittedCompiledStream::admit(&plan, &events).expect("admitted stream");
    let binding = MixedTargetAdmission::admit(plan, stream, note).expect("mixed target binding");
    MixedJoinedStream::open(
        binding,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("joined owner")
    .prepare_initial()
    .expect("stamped initial schedule")
}

pub(in super::super::super) fn mixed_profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).expect("rate"),
        FrameCount::new(512),
        ChannelLayout::Mono,
    )
    .expect("profile")
}

/// The mixed harness profile with an explicit ingress depth.
#[cfg(feature = "simulated-ingress")]
pub(in super::super) fn profile_with_ingress_depth(depth: EventCount) -> HostProfile {
    use crate::profile::{EventLimits, QueueCapacities, RenderLimits};

    let original = mixed_profile();
    let limits = original.limits();
    let events = limits.events();
    let queues = events.queues();
    let queues = QueueCapacities::new(
        depth,
        queues.command_queue_capacity(),
        queues.event_egress_capacity(),
    )
    .expect("valid shallow queue");
    let events = EventLimits::new(
        events.max_events_per_quantum(),
        events.max_note_expansion_per_tick(),
        events.max_scheduled_events_in_flight(),
        events.forward_event_horizon(),
        queues,
        events.shares(),
    )
    .expect("valid shallow event profile");
    let limits = RenderLimits::new(
        limits.stream(),
        limits.graph(),
        limits.voices(),
        events,
        limits.observation(),
        limits.mixing(),
        limits.memory(),
        limits.script(),
        limits.recording(),
        limits.cost(),
    )
    .expect("valid limits");
    HostProfile::new(original.capabilities(), limits).expect("valid profile")
}

pub(in super::super::super) fn profile_with_session_share(session: EventCount) -> HostProfile {
    use crate::profile::{EventLimits, ProducerShares, RenderLimits};

    let original = mixed_profile();
    let limits = original.limits();
    let events = limits.events();
    let shares = events.shares();
    let shares = ProducerShares::new(
        shares.compiled_event_share(),
        shares.authored_runtime_event_share(),
        shares.live_event_share(),
        session,
        shares.internal_event_share(),
        shares.release_event_share(),
        shares.release_hold_capacity(),
    )
    .expect("valid shares");
    let events = EventLimits::new(
        events.max_events_per_quantum(),
        events.max_note_expansion_per_tick(),
        events.max_scheduled_events_in_flight(),
        events.forward_event_horizon(),
        events.queues(),
        shares,
    )
    .expect("valid event limits");
    let limits = RenderLimits::new(
        limits.stream(),
        limits.graph(),
        limits.voices(),
        events,
        limits.observation(),
        limits.mixing(),
        limits.memory(),
        limits.script(),
        limits.recording(),
        limits.cost(),
    )
    .expect("valid limits");
    HostProfile::new(original.capabilities(), limits).expect("valid profile")
}

#[cfg(feature = "simulated-ingress")]
pub(in super::super::super) fn profile_with_release_limits(
    release_share: EventCount,
    hold_capacity: EventCount,
) -> HostProfile {
    use crate::profile::{EventLimits, ProducerShares, RenderLimits};

    let original = mixed_profile();
    let limits = original.limits();
    let events = limits.events();
    let shares = events.shares();
    let shares = ProducerShares::new(
        shares.compiled_event_share(),
        shares.authored_runtime_event_share(),
        shares.live_event_share(),
        shares.session_event_share(),
        shares.internal_event_share(),
        release_share,
        hold_capacity,
    )
    .expect("valid shares");
    let events = EventLimits::new(
        events.max_events_per_quantum(),
        events.max_note_expansion_per_tick(),
        events.max_scheduled_events_in_flight(),
        events.forward_event_horizon(),
        events.queues(),
        shares,
    )
    .expect("valid event limits");
    let limits = RenderLimits::new(
        limits.stream(),
        limits.graph(),
        limits.voices(),
        events,
        limits.observation(),
        limits.mixing(),
        limits.memory(),
        limits.script(),
        limits.recording(),
        limits.cost(),
    )
    .expect("valid limits");
    HostProfile::new(original.capabilities(), limits).expect("valid profile")
}

pub(in super::super::super) fn one_shot_with_boundary_on(
    compiled_first: bool,
) -> (MixedJoinedPrepared, MixedStampedCandidate) {
    one_shot_with_boundary_on_at(compiled_first, SampleTime::new(64))
}

#[cfg(feature = "simulated-ingress")]
pub(in super::super) fn one_shot_with_one_live_hold() -> (MixedJoinedPrepared, MixedStampedCandidate)
{
    let prepared = bound_with_events_and_holds(true, EventCount::measured(1), |note| {
        vec![PlanEvent::new(
            PlanPosition::new(10),
            CompiledPayload::NoteOn {
                slot: note,
                key: key(60),
                velocity: Velocity::FULL,
            },
        )]
    });
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::new(10))
        .expect("history");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let candidate = prepared.stamp_suffix(suffix).expect("stamp");
    (prepared, candidate)
}

/// The boundary-on one-shot with a live range of `notes` identities and `holds` holds.
#[cfg(feature = "simulated-ingress")]
pub(in super::super) fn one_shot_with_live(
    compiled_first: bool,
    notes: HeldNoteCount,
    holds: EventCount,
) -> (MixedJoinedPrepared, MixedStampedCandidate) {
    let prepared = bound_with_events_and_live(compiled_first, notes, holds, |note| {
        vec![PlanEvent::new(
            PlanPosition::new(10),
            CompiledPayload::NoteOn {
                slot: note,
                key: key(60),
                velocity: Velocity::FULL,
            },
        )]
    });
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::new(10))
        .expect("history");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let candidate = prepared.stamp_suffix(suffix).expect("stamp");
    (prepared, candidate)
}

pub(super) fn one_shot_with_boundary_on_at(
    compiled_first: bool,
    requested: SampleTime,
) -> (MixedJoinedPrepared, MixedStampedCandidate) {
    let prepared = bound_with_events(compiled_first, |note| {
        vec![PlanEvent::new(
            PlanPosition::new(10),
            CompiledPayload::NoteOn {
                slot: note,
                key: key(60),
                velocity: Velocity::FULL,
            },
        )]
    });
    let history = prepared
        .prepare_history(requested, PlanPosition::new(10))
        .expect("history");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let candidate = prepared.stamp_suffix(suffix).expect("stamp");
    (prepared, candidate)
}

pub(super) fn one_shot_at_compiled_share(
    compiled_first: bool,
) -> (MixedJoinedPrepared, MixedStampedCandidate) {
    let share = mixed_profile()
        .limits()
        .events()
        .shares()
        .compiled_event_share();
    assert_eq!(share.get() % 2, 0);
    let prepared = bound_with_events(compiled_first, |note| {
        let mut events = Vec::new();
        for frame in 0..share.get() / 2 {
            let at = PlanPosition::new(u64::from(frame));
            events.push(PlanEvent::new(
                at,
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            ));
            events.push(PlanEvent::new(
                at,
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(60),
                },
            ));
        }
        events
    });
    let history = prepared
        .prepare_history(SampleTime::new(32), PlanPosition::ZERO)
        .expect("empty prefix");
    let suffix = prepared.prepare_suffix(history).expect("full suffix");
    let candidate = prepared.stamp_suffix(suffix).expect("valid stamp");
    (prepared, candidate)
}

pub(super) fn mixed_plan(compiled_first: bool) -> CompiledPlan {
    mixed_plan_with_live_holds(compiled_first, EventCount::measured(2))
}

fn mixed_plan_with_live_holds(compiled_first: bool, live_holds: EventCount) -> CompiledPlan {
    mixed_plan_with_live(compiled_first, HeldNoteCount::measured(2), live_holds)
}

fn mixed_plan_with_live(
    compiled_first: bool,
    live_notes: HeldNoteCount,
    live_holds: EventCount,
) -> CompiledPlan {
    mixed_plan_with_spans(
        compiled_first,
        HeldNoteCount::measured(2),
        live_notes,
        live_holds,
    )
}

pub(super) fn mixed_plan_with_spans(
    compiled_first: bool,
    compiled_notes: HeldNoteCount,
    live_notes: HeldNoteCount,
    live_holds: EventCount,
) -> CompiledPlan {
    mixed_plan_with_policy(
        compiled_first,
        compiled_notes,
        live_notes,
        live_holds,
        crate::ir::StealingPolicy::None,
    )
}

pub(super) fn mixed_plan_with_policy(
    compiled_first: bool,
    compiled_notes: HeldNoteCount,
    live_notes: HeldNoteCount,
    live_holds: EventCount,
    stealing: crate::ir::StealingPolicy,
) -> CompiledPlan {
    mixed_performance_plan(
        compiled_first,
        compiled_notes,
        live_notes,
        live_holds,
        stealing,
        crate::ir::VoiceAllocation::Polyphonic,
    )
}

pub(in super::super::super) fn mixed_performance_plan(
    compiled_first: bool,
    compiled_notes: HeldNoteCount,
    live_notes: HeldNoteCount,
    live_holds: EventCount,
    stealing: crate::ir::StealingPolicy,
    allocation: crate::ir::VoiceAllocation,
) -> CompiledPlan {
    let compiled = NoteProducerDeclaration {
        compiled: true,
        simultaneous_notes: compiled_notes,
        simultaneous_holds: EventCount::NONE,
    };
    let live = NoteProducerDeclaration {
        compiled: false,
        simultaneous_notes: live_notes,
        simultaneous_holds: live_holds,
    };
    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).expect("finite frequency"),
                amplitude: Amplitude::new(0.8).expect("finite amplitude"),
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
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(
            CONTROLLER,
            IrNodeKind::Controller {
                kind: crate::controller::ControllerKind::ModWheel,
            },
            ExecutionScope::Voice,
        )
        .node(
            NOTE_SOURCE,
            IrNodeKind::NoteSource {
                kind: crate::controller::NoteSource::Velocity,
            },
            ExecutionScope::Voice,
        )
        .node(
            GLOBAL,
            IrNodeKind::Sine {
                frequency: Hertz::new(110.0).expect("finite frequency"),
                amplitude: Amplitude::new(0.1).expect("finite amplitude"),
            },
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, crate::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .instrument_performance(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().expect("tuning"),
            Seconds::ZERO,
            crate::oversampling::InstrumentRate::Base,
            allocation,
        )
        .declaring(PlanDeclarations {
            note_producers: if compiled_first {
                vec![compiled, live]
            } else {
                vec![live, compiled]
            },
            stealing,
            held_notes: HeldNoteCount::measured(4),
            ..PlanDeclarations::default()
        })
        .build()
        .expect("mixed graph");
    compile(&ir, &RenderConfig::new(mixed_profile()))
        .into_plan()
        .expect("plan")
}
