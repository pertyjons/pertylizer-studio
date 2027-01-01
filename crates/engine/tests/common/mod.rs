//! Shared fixtures for the Phase 1 contract tests.
//!
//! Compiled into every test binary that declares `mod common`, so a helper only one
//! binary uses is not dead code — it is unused *here*.
#![allow(dead_code, reason = "each test binary uses a subset of these fixtures")]

use perty_engine::compile::{RenderConfig, compile};
use perty_engine::diagnostics::CompileError;
use perty_engine::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, ParameterId, PlanDeclarations, PortId,
    SignalDomain,
};
use perty_engine::node::NodeKindId;
use perty_engine::plan::CompiledPlan;
use perty_engine::profile::{HostProfile, RenderLimits};
use perty_engine::quantities::{ChannelLayout, SampleRate};
use perty_engine::time::FrameCount;

/// The source node every fixture patches into the output.
pub const SOURCE: NodeId = NodeId::new(1);
/// The output node.
pub const OUTPUT: NodeId = NodeId::new(2);

/// The tuning a fixture resolves its keys through.
///
/// `SOUND-INV-021` refuses a plan whose note scope declares a pitch destination and states
/// no tuning, rather than substituting a default: choosing a scale is the authored model's
/// decision. Every fixture here states this one, which is what nearly every project states.
pub fn twelve_tet() -> perty_engine::tuning::PreparedTuning {
    perty_engine::tuning::PreparedTuning::equal_temperament()
        .expect("twelve-tone equal temperament prepares")
}

/// Nineteen-tone equal temperament, the one non-twelve-tone mapping Phase 6's gate holds
/// every path to (`P06-S006`). It steps smaller than a semitone, so a key resolved through
/// it cannot coincide with the twelve-tone value by accident, and it cannot share a digest
/// with [`twelve_tet`].
#[allow(dead_code, reason = "each test binary uses the helpers it needs")]
pub fn nineteen_tet() -> perty_engine::tuning::PreparedTuning {
    perty_engine::tuning::PreparedTuning::prepare(
        &perty_engine::tuning::TuningTable::equal_temperament_19(),
    )
    .expect("nineteen-tone equal temperament prepares")
}

/// The key a fixture plays where the pitch is not what it is testing.
///
/// Middle C. `SOUND-INV-021` makes every note-on carry one, so a fixture about identity,
/// placement or scheduling still has to name a key — and naming the same one everywhere is
/// what keeps those fixtures about what they were about.
pub fn any_key() -> perty_engine::quantities::MidiNote {
    perty_engine::quantities::MidiNote::new(60).expect("middle C is a keyboard position")
}

/// The parameter behind a setting that every source can move.
pub fn setting(kind: NodeKindId, name: &str) -> ParameterId {
    perty_engine::node::driven::parameter(kind, name).expect("a setting that sources can move")
}

/// A compiled note-on at [`any_key`] and full velocity.
pub fn note_on(slot: perty_engine::plan::NoteSlot) -> perty_engine::schedule::CompiledPayload {
    perty_engine::schedule::CompiledPayload::NoteOn {
        slot,
        key: any_key(),
        velocity: perty_engine::quantities::Velocity::FULL,
    }
}

/// A rate that is certainly valid.
pub fn rate(hz: f32) -> SampleRate {
    SampleRate::new(hz).expect("test rate is valid")
}

/// A harness profile at 48 kHz with the given maximum block and layout.
pub fn profile(block: u64, layout: ChannelLayout) -> HostProfile {
    HostProfile::harness(rate(48_000.0), FrameCount::new(block), layout)
        .expect("the default harness profile is valid")
}

/// The default limits for a profile, as a starting point for overriding one group.
pub fn defaults_for(profile: &HostProfile) -> RenderLimits {
    RenderLimits::engine_defaults(profile.capabilities()).expect("defaults are valid")
}

/// A plan with one source patched into an output.
pub fn source_plan(kind: IrNodeKind) -> GraphIr {
    GraphIr::builder()
        .node(SOURCE, kind, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("a source into an output is a readable plan")
}

/// A plan that declares what it needs but has no nodes.
pub fn declaring(declarations: PlanDeclarations) -> GraphIr {
    GraphIr::builder()
        .declaring(declarations)
        .build()
        .expect("declarations alone are a readable plan")
}

/// Admit a plan, expecting it to fit.
pub fn admit(ir: &GraphIr, profile: HostProfile) -> CompiledPlan {
    compile(ir, &RenderConfig::new(profile))
        .into_plan()
        .expect("the plan fits this profile")
}

/// Admit a plan, expecting a refusal.
pub fn refuse(ir: &GraphIr, profile: HostProfile) -> CompileError {
    compile(ir, &RenderConfig::new(profile))
        .into_plan()
        .expect_err("the plan must be refused")
}

/// Declarations for a plan that plays notes from one compiled source.
///
/// A plan that starts notes must say who starts them: ADR-0046 partitions hold entitlements
/// across admitted note-on producers and ADR-0047 partitions identity ranges across a
/// superset of those, and neither partition can be computed from a plan that names none.
/// Compiled sources declare no hold — their releases use plan entitlements.
pub fn compiled_notes(simultaneous: u32) -> perty_engine::ir::PlanDeclarations {
    perty_engine::ir::PlanDeclarations {
        note_producers: vec![perty_engine::ir::NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: perty_engine::quantities::HeldNoteCount::measured(simultaneous),
            simultaneous_holds: perty_engine::quantities::EventCount::NONE,
        }],
        ..perty_engine::ir::PlanDeclarations::default()
    }
}
