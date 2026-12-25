//! Gated plans, notes and offers.
use super::*;

/// A gated constant: one note edge changes the output between silence and full scale, so a
/// sample's value says exactly which side of an edge it is on.
pub(super) fn gated_constant(simultaneous: u32) -> GraphIr {
    gated_constant_declaring(common::compiled_notes(simultaneous))
}

/// The same, stealing the oldest voice over V1's fade (ADR-0058).
pub(super) fn gated_constant_stealing(simultaneous: u32) -> GraphIr {
    gated_constant_declaring(perty_engine::ir::PlanDeclarations {
        stealing: perty_engine::ir::StealingPolicy::Oldest {
            fade: FrameCount::new(128),
        },
        ..common::compiled_notes(simultaneous)
    })
}

fn gated_constant_declaring(declarations: perty_engine::ir::PlanDeclarations) -> GraphIr {
    GraphIr::builder()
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

pub(super) fn plan() -> CompiledPlan {
    common::admit(
        &gated_constant(8),
        common::profile(TOTAL as u64, ChannelLayout::Mono),
    )
}

pub(super) fn arbiter() -> PublicationArbiter {
    PublicationArbiter::prepare(&common::profile(TOTAL as u64, ChannelLayout::Mono))
        .expect("the publication store is preparable")
}

/// One catch-up row per addressable parameter, plus the boundary mass release's single
/// operation.
///
/// ADR-0051 clause 1 and clause 4: the batch covers every addressable parameter and the rule
/// decides a row's value, never whether it exists, so this is what the session share carries at
/// a locate. The per-instance rows behind one address are the renderer's fan-out (`P06-S001`),
/// not the batch's.
pub(super) fn session_load(plan: &CompiledPlan) -> EventCount {
    EventCount::measured(1 + plan.parameter_addresses().len() as u32)
}

pub(super) fn note(plan: &CompiledPlan, position: u64, on: bool) -> PlanEvent {
    let slot = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope is playable");
    let payload = if on {
        common::note_on(slot)
    } else {
        CompiledPayload::NoteOff {
            slot,
            key: common::any_key(),
        }
    };
    PlanEvent::new(PlanPosition::new(position), payload)
}

/// A note edge on the envelope at a named key, so two notes can overlap on one node.
pub(super) fn keyed(plan: &CompiledPlan, position: u64, key: u8, on: bool) -> PlanEvent {
    let slot = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope is playable");
    let key = MidiNote::new(key).expect("a keyboard position");
    let payload = if on {
        CompiledPayload::NoteOn {
            slot,
            key,
            velocity: Velocity::FULL,
        }
    } else {
        CompiledPayload::NoteOff { slot, key }
    };
    PlanEvent::new(PlanPosition::new(position), payload)
}

pub(super) fn admitted(plan: &CompiledPlan, events: &[PlanEvent]) -> AdmittedCompiledStream {
    AdmittedCompiledStream::admit(plan, events).expect("the stream fits its share")
}

/// Render `frames` frames in `block`-sized calls, collecting the output.
pub(super) fn drive(
    scheduler: &mut CompiledEventScheduler,
    renderer: &mut PreparedRenderer,
    arbiter: &mut PublicationArbiter,
    frames: usize,
    block: usize,
    out: &mut Vec<f32>,
) {
    let mut done = 0;
    while done < frames {
        let this = block.min(frames - done);
        let mut samples = vec![0.0_f32; this];
        let output =
            AudioBlockMut::new(&mut samples, this, ChannelLayout::Mono).expect("a shaped block");
        scheduler
            .render(renderer, arbiter, output)
            .expect("the stream renders");
        out.extend_from_slice(&samples);
        done += this;
    }
}

pub(super) fn request(at: u64, position: u64) -> ActivationRequest {
    ActivationRequest {
        at: SampleTime::new(at),
        position: PlanPosition::new(position),
        loop_interval: None,
    }
}

/// Play silence, then seek at a non-boundary time into a position where a note sounds.
pub(super) fn seek_and_render(block: usize) -> Vec<f32> {
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();

    // The stream in force: nothing at all, so the output is silent until the seek.
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    // The stream after the seek: a note that is already on at the destination.
    let sounding = admitted(&plan, &[note(&plan, 8 * Q, true)]);
    let activation = control
        .plan_activation(&sounding, request(3 * Q + 17, 8 * Q))
        .expect("the candidate builds");
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");

    let mut out = Vec::with_capacity(TOTAL);
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        TOTAL,
        block,
        &mut out,
    );
    out
}

/// The same gated constant, with a partition of exactly one index.
///
/// Small enough that a leaked reservation is the difference between a build and a refusal.
pub(super) fn single_note_plan() -> CompiledPlan {
    common::admit(
        &gated_constant(1),
        common::profile(TOTAL as u64, ChannelLayout::Mono),
    )
}

/// Two gated stages in series, so a plan has **two** note slots.
///
/// One slot cannot exhibit ADR-0051 clause 5's crossing release at all: a release takes the
/// most recent unclosed on edge for its own slot, so on a single-slot plan the crossing
/// branch is reachable only when nothing is open — and then no count it could lower is
/// non-zero. Two slots let one note be open while the other's release crosses into the pass.
pub(super) fn two_gated_stages(simultaneous: u32) -> GraphIr {
    GraphIr::builder()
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
        // In **another scope**, and it has to be: `SOUND-INV-021` binds a note's
        // magnitudes by execution scope, so two playable nodes sharing one would each move
        // the other's velocity and admission refuses the plan. Nothing here plays a
        // magnitude; the scope is what keeps the two notes independently addressable.
        .node(
            SECOND_ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.0).expect("not negative"),
                decay: Seconds::new(0.0).expect("not negative"),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.0).expect("not negative"),
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::InstrumentInstance,
        )
        .node(
            SECOND_AMPLIFIER,
            IrNodeKind::Amplifier,
            ExecutionScope::InstrumentInstance,
        )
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
            (SECOND_AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SECOND_ENVELOPE, PortId::FIRST),
            (SECOND_AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (SECOND_AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(common::compiled_notes(simultaneous))
        .build()
        .expect("a readable plan")
}

/// The `gated_constant` voice with a sine in place of the constant, so the restored pitch is
/// audible.
///
/// A constant cannot show it: what a locate restores to an oscillator's frequency is only
/// observable in a signal whose *pitch* can be read back.
pub(super) fn gated_sine(simultaneous: u32) -> GraphIr {
    GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Sine {
                frequency: perty_engine::quantities::Hertz::new(220.0).expect("finite"),
                amplitude: Amplitude::new(1.0).expect("finite"),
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
        .tuning(ExecutionScope::Voice, common::twelve_tet())
        .declaring(common::compiled_notes(simultaneous))
        .build()
        .expect("a readable plan")
}
