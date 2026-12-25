//! Admission: the report, the refusals, and the advisory budget.
//!
//! The refusal cases are `HOST-INV-007`'s conformance row: **one per render limit a
//! plan can exceed**, each asserting the error names the field, both amounts, and the
//! responsible object, and that the plan the caller handed in is unchanged. There are
//! thirty-four: twenty-eight in Phase 1, plus the five ADR-0046 fields a plan states —
//! `compiled_event_share`, `release_hold_capacity`, `session_event_share`,
//! `authored_runtime_event_share` and `internal_event_share` — less
//! `max_events_per_quantum`, which left when a plan stopped requesting the cap directly,
//! plus Phase 7's modulation and script-host slots. Capture settings are admitted
//! separately by storage preparation and the later capture consumers.
//! The test asserts that number against
//! [`ResourceField::is_admission_checked`] so a new limit cannot arrive without a case.

#[path = "../common/mod.rs"]
mod common;

#[path = "../support/sampler_admission.rs"]
mod sampler_admission;

use common::{OUTPUT, SOURCE, declaring, profile, source_plan};

use perty_engine::compile::{RenderConfig, compile};
use perty_engine::diagnostics::{CompileError, CompileWarning};
use perty_engine::identity::ProducerId;
use perty_engine::ir::{
    AuthoredSourceDeclaration, ChannelTag, ExecutionScope, GraphIr, InternalProducerDeclaration,
    IrNodeKind, IrObject, IrProgram, LfoPolarity, LfoWaveform, ModulationDepth, ModulationUnit,
    NodeId, NoteProducerDeclaration, PlanDeclarations, PortId, ProgramId, SignalDomain, parameters,
};
use perty_engine::profile::{
    CostBudget, EventLimits, GraphLimits, HostProfile, MemoryLimits, MixingLimits,
    ObservationLimits, ProducerShares, QueueCapacities, RecordingLimits, RenderLimits,
    ScriptLimits, StreamLimits, VoiceLimits,
};
use perty_engine::quantities::{
    Amplitude, BusCount, ChannelLayout, CostRatio, EdgeCount, EventCount, FanOut, Gain,
    HeldNoteCount, Hertz, InstructionCount, MixChannelCount, NodeCount, NormalizedValue,
    PhaseOffset, PreparedBytes, SendCount, SlotCount, TapCount, VoiceCount,
};
use perty_engine::report::{ResourceAmount, ResourceField, ResourceReport};
use perty_engine::time::FrameCount;
use perty_engine::validate::PortDirection;

mod cases;
use cases::*;
mod grounds;
mod outputs;
mod producers;
mod reports;
use reports::*;
mod scratch;
