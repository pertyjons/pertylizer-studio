#![cfg(feature = "simulated-ingress")]
//! Phase 3's exit gate: a simulated ingress producer and the compiled path reach the same
//! samples.
//!
//! > Equivalent simulated-ingress and precompiled events carrying the same engine-epoch
//! > `SampleTime` reach the same sample offsets. This proves the scheduler boundary, not a
//! > physical adapter's hardware-clock mapping; ADR-0022 and Phase 9 own that later claim.
//!
//! # The fixture uses note edges, and that is not a style choice
//!
//! An earlier attempt at this gate moved a **sine's frequency** and displacing every
//! ingress event by one frame did not fail it. A frequency is control-rate, so ADR-0001
//! clause 14 makes it take effect at the next quantum boundary either way. Only a
//! sample-positioned payload — a note edge — makes a one-frame error observable, so a
//! placement test built on a control-rate parameter measures nothing.
//!
//! # One producer per plan
//!
//! ADR-0051 clause 6 leaves a scalar gate reached by more than one producer with no
//! ownership law, and the rule forbids two producers **emitting** onto a gate rather than
//! only both sounding at once. The boundary is a check rather than a convention:
//! `PerformanceIngress::prepare` refuses a plan that also declares a compiled producer, so
//! no plan can carry a live **store** beside one. Declaring both is a different thing and is
//! not forbidden — one fixture below builds such a plan precisely to assert the refusal, and
//! plans declaring both already exist elsewhere in this crate's fixtures, harmless because
//! none builds a store. Nothing here needs a mixed plan anyway: the exit gate asks whether
//! two paths reach the same offsets, which is a comparison between renders rather than
//! inside one.

#[path = "../common/mod.rs"]
mod common;

use perty_engine::identity::ProducerId;
use perty_engine::ingress::{
    ExhaustedResource, IngressCounters, IngressRefused, PerformanceIngress,
};
use perty_engine::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId,
    SignalDomain, parameters,
};
use perty_engine::plan::CompiledPlan;
use perty_engine::publish::{ProducerClass, PublicationArbiter};
use perty_engine::quantities::{
    Amplitude, ChannelLayout, EventCount, HeldNoteCount, NormalizedValue, Seconds,
};
use perty_engine::render::{AudioBlockMut, PreparedRenderer};
use perty_engine::schedule::{
    AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent,
};
use perty_engine::stream::{ActivationBuildError, ActivationRequest, StreamControl};
use perty_engine::time::{PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor, TimeSource};

mod articulation;
mod bends;
mod fixtures;
use fixtures::*;
mod offers;
mod render;
use render::*;
mod stealing;
use stealing::*;
mod stores;

const SOURCE: NodeId = NodeId::new(1);
const OUTPUT: NodeId = NodeId::new(2);
const ENVELOPE: NodeId = NodeId::new(11);
const AMPLIFIER: NodeId = NodeId::new(12);

const Q: u64 = QUANTUM_FRAMES as u64;
const ORIGIN: StreamAnchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);
const TOTAL_FRAMES: usize = 4_096;

/// Deliberately not on a quantum boundary, in either edge.
///
/// A boundary-aligned pair would agree between the two paths even if one of them rounded to
/// a quantum, which is the error the gate exists to catch.
const ON: u64 = 2 * Q + 17;
const OFF: u64 = 40 * Q + 3;

const WHOLE: [usize; 1] = [4_096];
const BLOCKS_256: [usize; 16] = [256; 16];
const BLOCKS_64: [usize; 64] = [64; 64];
const IRREGULAR: [usize; 10] = [17, 511, 3, 64, 1_024, 1, 700, 256, 63, 1_457];

/// The producer position every plan a fixture **renders** declares, alone.
///
/// One mixed plan exists below and is never rendered: it asserts that a live store refuses
/// to join a plan that also declares a compiled producer.
const ONLY_PRODUCER: ProducerId = ProducerId::new(0);

mod continuous;

mod capacity;
