//! Compiled and live plans with shared notes.
use super::*;

/// A constant through a gate, so a note edge is audible as a step in the output.
/// The sustain, which the events of these tests move.
pub(super) fn sustain() -> perty_engine::ir::ParameterId {
    common::setting(perty_engine::node::NodeKindId::Envelope, "sustain")
}

pub(super) fn gated_constant(declarations: PlanDeclarations) -> GraphIr {
    GraphIr::builder()
        .moves(ENVELOPE, sustain())
        .node(
            SOURCE,
            IrNodeKind::Constant {
                level: Amplitude::new(1.0).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.0).expect("not negative"),
                decay: Seconds::new(0.0).expect("not negative"),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.0).expect("not negative"),
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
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
            (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(declarations)
        .build()
        .expect("a readable plan")
}

/// A plan whose only note producer is the compiled one.
pub(super) fn compiled_only() -> PlanDeclarations {
    PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(4),
            // ADR-0046: a compiled release uses the plan entitlement the rule
            // established, so a compiled producer declares no hold.
            simultaneous_holds: EventCount::NONE,
        }],
        ..PlanDeclarations::default()
    }
}

/// A plan whose only note producer is live.
///
/// **Deliberately a different plan from [`compiled_only`], not a second producer inside
/// one.** ADR-0051 leaves a scalar gate reached by two producers with no ownership
/// law: ending either producer's note writes `ZERO` to the gate they share and cuts the
/// other's with it, and the rule forbids more than one producer *emitting* onto a gate
/// rather than only both sounding at once. So no plan that a fixture here renders may carry
/// a live store beside a compiled producer — which `PerformanceIngress::prepare` refuses,
/// and which one fixture below asserts by building exactly such a plan and being refused.
///
/// **What that costs is recorded rather than absorbed**: `IdentityTable::release_for`
/// refuses an occurrence outside the offering producer's range, and the fixture that would
/// prove it end to end needs a mixed plan. Its unit-level check lives in
/// `src/tests/identity.rs`, over a bare table with two producer ranges, which reaches no
/// gate and needs no plan.
///
/// Nothing is lost: the exit gate compares two renders, so one producer per plan is all it
/// ever needed. The identity range and the hold entitlement are four so the boundary
/// fixtures below can exhaust each independently.
pub(super) fn live_only(notes: u32, holds: u32) -> PlanDeclarations {
    PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: false,
            simultaneous_notes: HeldNoteCount::measured(notes),
            simultaneous_holds: EventCount::measured(holds),
        }],
        ..PlanDeclarations::default()
    }
}

pub(super) fn plan_with(declarations: PlanDeclarations) -> CompiledPlan {
    common::admit(
        &gated_constant(declarations),
        common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
    )
}

/// The live-producer plan every boundary fixture uses.
pub(super) fn plan() -> CompiledPlan {
    plan_with(live_only(4, 4))
}

pub(super) fn arbiter() -> PublicationArbiter {
    PublicationArbiter::prepare(&common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono))
        .expect("the publication store is preparable")
}

pub(super) fn compiled_note(plan: &CompiledPlan, time: u64, on: bool) -> PlanEvent {
    let slot = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope accepts note edges");
    let payload = if on {
        common::note_on(slot)
    } else {
        CompiledPayload::NoteOff {
            slot,
            key: common::any_key(),
        }
    };
    PlanEvent::new(PlanPosition::new(time), payload)
}

/// One note's edges, as a live producer offers them and as a compiled stream states them.
#[derive(Clone, Copy)]
pub(super) struct Edge {
    pub(super) at: u64,
    pub(super) key: u8,
    pub(super) velocity: f32,
    /// `Some(n)`: the release of the `n`th note-on offered, by order; `None`: a note-on.
    pub(super) releases: Option<usize>,
    /// With `releases`, a bend of that note by these cents rather than its release.
    pub(super) cents: Option<f32>,
}

pub(super) const fn on(at: u64, key: u8, velocity: f32) -> Edge {
    Edge {
        at,
        key,
        velocity,
        releases: None,
        cents: None,
    }
}

pub(super) const fn off(at: u64, of: usize) -> Edge {
    Edge {
        at,
        key: 0,
        velocity: 0.0,
        releases: Some(of),
        cents: None,
    }
}

pub(super) const fn bend(at: u64, of: usize, cents: f32) -> Edge {
    Edge {
        at,
        key: 0,
        velocity: 0.0,
        releases: Some(of),
        cents: Some(cents),
    }
}

/// A voice with a pitch destination — a sine through the envelope into the amplifier, tuned —
/// where the gated constant has none, so a bend has something to move.
pub(super) fn pitched(declarations: PlanDeclarations) -> CompiledPlan {
    pitched_with(declarations, common::twelve_tet())
}

/// The pitched voice under a stated tuning (`P06-S006`): the live boundary carries a key,
/// and which frequency that is belongs to the scope's prepared tuning on this path as on
/// the compiled one.
pub(super) fn pitched_with(
    declarations: PlanDeclarations,
    tuning: perty_engine::tuning::PreparedTuning,
) -> CompiledPlan {
    const OSCILLATOR: NodeId = NodeId::new(31);
    let ir = GraphIr::builder()
        .node(
            OSCILLATOR,
            IrNodeKind::Sine {
                frequency: perty_engine::quantities::Hertz::new(220.0).expect("finite"),
                amplitude: perty_engine::quantities::Amplitude::new(0.25).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: perty_engine::quantities::Seconds::ZERO,
                decay: perty_engine::quantities::Seconds::ZERO,
                sustain: perty_engine::quantities::NormalizedValue::FULL,
                release: perty_engine::quantities::Seconds::ZERO,
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (OSCILLATOR, PortId::FIRST),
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
        .tuning(ExecutionScope::Voice, tuning)
        .declaring(declarations)
        .build()
        .expect("a readable plan");
    common::admit(
        &ir,
        common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
    )
}

/// `compiled_only` with the producer's polyphony chosen.
pub(super) fn compiled_only_notes(simultaneous: u32) -> PlanDeclarations {
    PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(simultaneous),
            simultaneous_holds: EventCount::NONE,
        }],
        ..PlanDeclarations::default()
    }
}
