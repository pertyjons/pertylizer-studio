//! ADR-0050's activation, driven through actual host calls.
//!
//! `SOUND-INV-018` is what these check. The unit tests beside `transport.rs` cover the value
//! types; this file covers the properties that need a rendering stream — where the boundary
//! falls, what the carry keeps, what a crossing note does, and what an offer refuses.

#[path = "../common/mod.rs"]
mod common;

use std::collections::BTreeSet;

use perty_engine::admit::AdmissionError;
use perty_engine::host::mixed_targets::{
    MixedCompiledInput, MixedTargetAdmission, MixedTargetError,
};
use perty_engine::identity::ProducerId;
use perty_engine::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain};
use perty_engine::plan::{CompiledPlan, NodeSlot, PlanOp};
use perty_engine::publish::{ProducerClass, PublicationArbiter};
use perty_engine::quantities::{
    Amplitude, ChannelLayout, EventCount, MidiNote, NormalizedValue, Seconds, Velocity,
};
use perty_engine::render::{AudioBlockMut, PreparedRenderer};
use perty_engine::schedule::{
    AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent,
};
use perty_engine::stream::{
    ActivationBuildError, ActivationRequest, MixedInitialPrepareError, MixedJoinedStream,
    StreamControl,
};
use perty_engine::time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor};
use perty_engine::transport::{ActivationRefused, ActivationSequence, LoopInterval};

mod boundary;
mod exact;
mod fixtures;
use fixtures::*;
mod histories;
mod loops;
mod mixed_targets;
use mixed_targets::*;
mod offers;
mod producers;
use producers::*;
mod timing;

const SOURCE: NodeId = NodeId::new(1);
const OUTPUT: NodeId = NodeId::new(2);
const ENVELOPE: NodeId = NodeId::new(11);
const AMPLIFIER: NodeId = NodeId::new(12);
const SECOND_ENVELOPE: NodeId = NodeId::new(13);
const SECOND_AMPLIFIER: NodeId = NodeId::new(14);

const Q: u64 = QUANTUM_FRAMES as u64;
const ORIGIN: StreamAnchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);
const TOTAL: usize = 2_048;

#[test]
fn the_retired_schedule_comes_back_rather_than_being_dropped() {
    // ADR-0050 clause 3: adoption **exchanges**. Every piece that owns an allocation moves
    // into the slot for the off-thread half to free, so nothing is deallocated in a callback.
    // That the outgoing schedule's events are still there when it is collected is what makes
    // that observable from outside.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();

    let two = admitted(&plan, &[note(&plan, 0, true), note(&plan, 16 * Q, false)]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &two).expect("the outgoing stream prepares");

    let quiet = admitted(&plan, &[]);
    let activation = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("the candidate builds");
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");

    let mut out = Vec::new();
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        8 * Q as usize,
        64,
        &mut out,
    );

    let retired = scheduler
        .collect()
        .expect("adoption produced a retired value");
    assert_eq!(
        retired.events(),
        2,
        "the outgoing schedule's storage came back for the control to free"
    );
    assert_eq!(
        retired.producers(),
        1,
        "and so did the producer list its boundary release named"
    );
    assert!(
        retired.release_capacity() >= 8,
        "the release's report storage is sized to the identity partition, which is what makes \
         it all-or-nothing rather than partial"
    );
}

#[test]
fn a_bend_of_a_note_opened_before_the_anchor_is_omitted_and_counted() {
    // A seek lands inside a note: the boundary release ends it, so a bend of it after the
    // anchor moves nothing and is omitted and counted, as its release is; a bend of a note the
    // suffix opens is stamped.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");
    let slot = plan.resolve_note(ENVELOPE).expect("playable");
    let bend = |at: u64, key: u8| {
        PlanEvent::new(
            PlanPosition::new(at),
            CompiledPayload::Bend {
                slot,
                key: MidiNote::new(key).expect("a keyboard position"),
                cents: perty_engine::quantities::Cents::new(50.0).expect("a bend"),
            },
        )
    };
    let stream = admitted(
        &plan,
        &[
            keyed(&plan, 0, 60, true),
            bend(6 * Q, 60),
            keyed(&plan, 8 * Q, 67, true),
            bend(9 * Q, 67),
            keyed(&plan, 10 * Q, 60, false),
            keyed(&plan, 12 * Q, 67, false),
        ],
    );
    let activation = control
        .plan_activation(&stream, request(4 * Q, 4 * Q))
        .expect("the seek builds");
    assert_eq!(
        activation.omitted_expressions(),
        1,
        "the bend of the ended note"
    );
    assert_eq!(activation.omitted_releases(), 1);
    assert_eq!(
        activation.events(),
        4,
        "the suffix's note, its bend and release, and the crossing release's bare gate-down"
    );
}

#[test]
fn every_committed_stamping_keeps_its_reservations_reclaimable() {
    // Stamping commits into the one authoritative table and releases nothing, so a second
    // committed list's live set is *additional* rather than a replacement. Overwriting lost
    // the first list's reservations while the minter still held them — and an activation
    // could then not reclaim an index that no schedule admitted to holding, so a valid
    // replacement was refused as over-emission. An independent review found it.
    //
    // The falsifier needs a partition small enough to exhaust: one simultaneous note.
    let plan = single_note_plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");

    // The first committed list leaves the partition's only index live.
    let held = admitted(&plan, &[note(&plan, 0, true)]);
    let _first =
        CompiledEventScheduler::prepare(&mut control, &held).expect("the held note prepares");

    // A second committed stamping against the same control, holding nothing itself. Through
    // `stamp_compiled` rather than a second scheduler, because a stream has one schedule —
    // this is about what stamping does to the table, not about how many schedules exist.
    let _second =
        perty_engine::schedule::stamp_compiled(&mut control, &[]).expect("an empty list stamps");

    // The replacement still reclaims the index the first list holds, because the control
    // remembers that it holds it.
    let replacement = admitted(&plan, &[note(&plan, 8 * Q, true)]);
    let candidate = control
        .plan_activation(&replacement, request(4 * Q, 8 * Q))
        .expect("the earlier stamping's reservation is still reclaimable");
    assert_eq!(candidate.outstanding(), 1);
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
}

#[test]
fn an_activation_needs_a_schedule_to_replace() {
    // A candidate needs a schedule to be offered to, and one that does not exist yet cannot
    // be created afterwards: preparing it stamps against the authoritative minter, which an
    // outstanding candidate holds still. Building here would hand back a value whose only
    // legal next step is withdrawal. An independent review found the dead end.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);

    let refusal = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect_err("there is nothing to replace yet");
    assert!(matches!(
        refusal,
        perty_engine::stream::ActivationBuildError::NoSchedule
    ));
    assert_eq!(
        control.outstanding_candidates(),
        0,
        "and the refusal left nothing outstanding to block the schedule"
    );

    // Which is what keeps the stream usable: the schedule prepares, and then it builds.
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("the schedule prepares");
    let candidate = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("and now there is something to replace");
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
}

fn note_on_node(plan: &CompiledPlan, node: NodeId, position: u64, on: bool) -> PlanEvent {
    let slot = plan.resolve_note(node).expect("the node is playable");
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
