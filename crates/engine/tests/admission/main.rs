//! Admission: the report, the refusals, and the advisory budget.
//!
//! The refusal cases are `HOST-INV-007`'s conformance row: **one per render limit a
//! plan can exceed**, each asserting the error names the field, both amounts, and the
//! responsible object, and that the plan the caller handed in is unchanged.
//! A test asserts that against [`ResourceField::ALL`], so a new limit cannot arrive
//! without a case.

#[path = "../common/mod.rs"]
mod common;

#[path = "../support/sampler_admission.rs"]
mod sampler_admission;

use common::{OUTPUT, SOURCE, declaring, profile, source_plan};

use perty_engine::compile::{RenderConfig, compile};
use perty_engine::diagnostics::{CompileError, CompileWarning};
use perty_engine::ir::{
    ChannelTag, ExecutionScope, GraphIr, IrNodeKind, IrObject, IrProgram, LfoPolarity, LfoWaveform,
    ModulationDepth, ModulationUnit, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId,
    ProgramId, SignalDomain, parameters,
};
use perty_engine::profile::{
    CostBudget, EventLimits, GraphLimits, HostProfile, MemoryLimits, MixingLimits,
    ObservationLimits, ProducerShares, RenderLimits, ScriptLimits, StreamLimits, VoiceLimits,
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
mod outputs;
mod producers;
mod reports;
use reports::*;
mod scratch;
