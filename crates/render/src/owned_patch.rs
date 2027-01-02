//! Compile captured native graphs and report unsupported fields before execution.
mod cables;
mod convert;
mod driven;
pub use driven::AutomationScale;
mod fault;
mod limits;
mod lower;
mod order;
mod program;
mod route;
mod send_chains;
mod settings;
mod sockets;
pub use cables::VoiceCables;
mod voices;
use super::sampler_core_bridge::{self, SamplerResourceBank};
use convert::{amplitude, midi_note, namespace};
pub use fault::{Disposition, Fault};
use fault::{Part, checked, missing, note, unsupported};
use limits::check_pcm_profile;
pub use limits::{MixPolicy, NativeLimits, SourcePassCount};
#[cfg(test)]
use lower::simple_kind;
use lower::{GraphProduct, lower_graph, lower_graph_ir};
use perty_engine::{
    articulation::NoteLane,
    compile::{RenderConfig, compile as compile_core},
    controller::BipolarValue,
    diagnostics::CompileError,
    ir::{
        ChannelTag, ExecutionScope, GraphIr, IrNode, IrNodeKind, NodeId as CoreNode,
        NoteProducerDeclaration, PlanDeclarations, PortId, SignalDomain, StealingPolicy,
    },
    logical::{
        DerivedNodeIdentity, DerivedNodeRole, LogicalBusIdentity, LogicalChannelIdentity,
        LogicalGraphIdentity, LogicalInstrumentIdentity, LogicalNodeIdentity, LogicalPatchIdentity,
        LogicalTrackIdentity,
    },
    plan::{CompiledPlan, NoteSlot},
    profile::HostProfile,
    quantities::{
        Amplitude, ChannelLayout, EdgeCount, EventCount, HeldNoteCount, NodeCount, NormalizedValue,
        PreparedBytes, SamplerSelectionWork, SamplerZoneCount, VoiceCount,
    },
    report::{ResourceAmount, ResourceField},
    sample::selection::SelectionRequirements,
    schedule::exact::notes::{AdmittedProjectedNotes, ExactNoteBuildLimits},
    tempo::projection::ProjectionLimits,
};
use perty_project::{
    authoring::revision::ProjectSnapshot,
    document::{
        AllocationMode, InstrumentInstance, InstrumentTrack, Oversampling, StealingStrategy, Track,
    },
    graph::{GraphDefinition, NodeDefinition},
    identity::{GraphId, InstrumentId, NodeId, NoteId, PersistentId, ProjectNamespace},
    identity_table::EntityIdentity,
    note_clock::NoteClockSegmentCount,
    note_sources::NoteSourceCount,
    note_transforms::{NoteMaterialCount, NoteTransformLimits, NoteTransformWork},
    placement_source::{PlacementSourceContext, PlacementSourceRequest},
    timeline::{PatternPlacement, Placement},
    tuning::TuningSelection,
};
pub use program::NativeProgram;
use route::{
    Binding, CompilerBindings, GraphRoute, PerformanceStage, bind_instance, compiler_bindings,
    master_gain, performance_stages, source_placement, track_lane, tracks_of, validate_settings,
};
use sockets::{authored_outlet, control_mixer_input_port, oscillator_audio_modulation_port};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;
use voices::{declarations, stealing_disposition, stealing_policy, voice_allocation};
mod automation;
mod effects;
mod mod_grids;
pub use mod_grids::{MixChannel, ModGridReach, ModGridRefusal, mod_grid_channels};
mod modulation;
pub(super) mod project_graph;
mod sources;
pub use modulation::{Audible, LoweredModulation, ModGridTargetIdentity, NativeModulationIdentity};
pub use sources::{NativeIntent, VoiceFilter};

type Result<T> = std::result::Result<T, Fault>;

fn clock_tempo(
    transport: &perty_project::transport::Transport,
) -> Result<perty_engine::tempo::Bpm> {
    checked(perty_engine::tempo::Bpm::try_from(
        transport.default_tempo.as_f64(),
    ))
}

/// The next free execution address. `what` names it when there is none left.
fn take_address(next: &mut u32, what: &'static str) -> Result<CoreNode> {
    let address = CoreNode::new(*next);
    *next = next.checked_add(1).ok_or(Fault::Overflow(what))?;
    Ok(address)
}

/// A clock that follows the song, or none for the bar in a song that changes meter.
fn transport_clock(
    transport: &perty_project::transport::Transport,
    source: perty_engine::ir::TransportClockSource,
) -> Result<Option<IrNodeKind>> {
    use perty_engine::ir::{BarBeats, TransportClockSource};
    let bar_beats = if source == TransportClockSource::BarPhase {
        if !transport.meter_changes.is_empty() {
            return Ok(None);
        }
        let meter = transport.default_meter;
        checked(BarBeats::new(
            f64::from(meter.numerator.as_u16()) * 4.0 / f64::from(meter.denominator.as_u16()),
        ))?
    } else {
        BarBeats::FOUR_FOUR
    };
    Ok(Some(IrNodeKind::TransportClock {
        source,
        tempo: clock_tempo(transport)?,
        bar_beats,
    }))
}
mod native_kinds;
mod scripts;
pub use scripts::{is_matrix_source, script_parameter_binding, script_signal_bindings};

fn compile_route(
    snapshot: &ProjectSnapshot,
    route: GraphRoute<'_>,
    host: HostProfile,
    limits: &NativeLimits,
    policy: MixPolicy,
) -> Result<GraphProduct> {
    let instance = route.instance();
    if let GraphRoute::Arrangement(binding) = &route
        && (!snapshot.document().data().returns.is_empty()
            || binding.tracks().any(|track| !track.sends.is_empty())
            || !snapshot.document().data().mod_grids.is_empty())
    {
        return Err(unsupported(
            instance.id,
            "returns, sends, or general Mod Grids require whole-project compilation",
        ));
    }
    let ready = lower_graph_ir(snapshot, route, host, limits, policy)?;
    let plan = compile_core(&ready.ir, &RenderConfig::new(host)).into_plan()?;
    let target = plan
        .resolve_note(ready.gate)
        .ok_or_else(|| unsupported(ready.gate_source, "compiled note address"))?;
    Ok(GraphProduct {
        plan,
        target,
        authored: ready.authored,
        derived: ready.derived,
        lowered_nodes: ready.lowered_nodes,
        lowered_edges: ready.lowered_edges,
        modulations: ready.modulations,
        dispositions: ready.dispositions,
    })
}

pub fn compile(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: NativeLimits,
    policy: MixPolicy,
) -> Result<NativeProgram> {
    sources::compile(snapshot, requests, host, limits, policy)
}

pub mod jobs;

#[cfg(test)]
mod tests;
