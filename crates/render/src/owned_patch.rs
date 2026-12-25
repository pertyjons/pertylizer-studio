//! Compile captured native graphs and report unsupported fields before execution.
mod cables;
mod convert;
mod fault;
mod limits;
mod lower;
mod program;
mod route;
mod sockets;
pub use cables::VoiceCables;
mod voices;
use super::sampler_core_bridge::{self, SamplerResourceBank};
use convert::{
    amplitude, bipolar, cents, db, gain, hz, midi_note, ms, namespace, norm, pan, ratio, sec, semi,
    unit,
};
pub use fault::{Disposition, Fault};
use fault::{checked, unsupported};
use limits::check_pcm_profile;
pub use limits::{MixPolicy, NativeLimits, SourcePassCount};
use lower::{GraphIrProduct, GraphProduct, lower_graph, lower_graph_ir};
#[cfg(test)]
use lower::{active_nodes, selector_preflight, simple_kind};
use perty_engine::{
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
        LogicalTrackIdentity, ProjectNamespace as CoreNamespace,
    },
    plan::{CompiledPlan, NoteSlot},
    profile::HostProfile,
    quantities::{
        Amplitude, ChannelLayout, EdgeCount, EventCount, HeldNoteCount, NodeCount, NormalizedValue,
        PreparedBytes, SamplerSelectionWork, SamplerZoneCount, Seconds, VoiceCount,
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
pub use program::{BindingTableQuote, NativeProgram};
use route::{
    Binding, CompilerBindings, GraphRoute, PerformanceStage, bind_instance, binding,
    compiler_bindings, master_gain, master_gain_for_route, performance_stages, source_placement,
    validate_settings,
};
use sockets::{authored_outlet, control_mixer_input_port, oscillator_audio_modulation_port};
use thiserror::Error;
#[cfg(all(test, feature = "mixed-source-rehearsal"))]
pub use voices::MixedVoiceSplit;
pub(crate) use voices::VoiceOwnership;
#[cfg(test)]
use voices::require_no_stealing;
use voices::{ProducerShape, stealing_disposition, stealing_policy, voice_allocation};
mod automation;
mod bindings;
use bindings::NativeSet;
pub use bindings::{BindingEntries, NativeBindings};
mod effects;
mod mod_grids;
mod modulation;
pub(super) mod project_graph;
mod sources;
mod timing_sites;
pub use modulation::{
    CUTOFF_MOD_SEMITONES, LoweredModulation, ModGridTargetIdentity, NativeModulationIdentity,
};
pub use sources::{NativeIntent, VoiceFilter};
pub use timing_sites::TimingSiteStorageQuote;
mod source_storage;
pub use source_storage::{SourceAssemblyStorageQuote, SourceStorageEntries};
mod graph_storage;
pub use graph_storage::GraphAuxiliaryStorageQuote;
mod ir_storage;
pub use ir_storage::NativeGraphArrayStorageQuote;
mod core_storage;
pub use core_storage::NativeCoreStorageQuote;
mod program_storage;
pub use program_storage::{ManagedNativeProgram, NativeProgramStorageQuote, ProgramStorageError};
#[cfg(test)]
#[path = "../../project/tests/support/owned_patch_core_original.rs"]
mod core_original;
#[cfg(all(test, feature = "mixed-source-rehearsal"))]
#[path = "../../project/tests/support/owned_patch_pcm.rs"]
pub(crate) mod pcm;

#[cfg(test)]
#[path = "../../project/tests/support/owned_patch_graph_aux_original.rs"]
mod graph_aux_original;
#[cfg(test)]
#[path = "../../project/tests/support/owned_patch_ir_original.rs"]
mod ir_original;
#[cfg(test)]
#[path = "../../project/tests/support/owned_patch_sampler_original.rs"]
mod sampler_original;

type Result<T> = std::result::Result<T, Fault>;

fn clock_tempo(
    transport: &perty_project::transport::Transport,
    _node: NodeId,
) -> Result<perty_engine::tempo::Bpm> {
    checked(perty_engine::tempo::Bpm::try_from(
        transport.default_tempo.as_f64(),
    ))
}
mod native_kinds;
mod scripts;
pub use scripts::script_parameter_binding;

#[allow(dead_code)]
pub(crate) fn is_control_modulation_source_for_probe(def: &NodeDefinition) -> bool {
    modulation::is_control_modulation_source(def)
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn refuses_unavailable_parameter_routes(node: &perty_project::graph::GraphNode) -> bool {
    matches!(
        simple_kind(node),
        Err(Fault::Unsupported {
            field: "node kind",
            ..
        })
    ) && matches!(
        effects::kind(node),
        Err(Fault::Unsupported {
            field: "effect node kind",
            ..
        })
    )
}

fn compile_route(
    snapshot: &ProjectSnapshot,
    route: GraphRoute<'_>,
    host: HostProfile,
    limits: &NativeLimits,
    policy: MixPolicy,
    ownership: VoiceOwnership,
) -> Result<GraphProduct> {
    let instance = route.instance();
    if let GraphRoute::Arrangement(binding) = &route
        && (!snapshot.document().data().returns.is_empty()
            || !binding.track.sends.is_empty()
            || mod_grids::has_general_mod_grids(snapshot))
    {
        return Err(unsupported(
            instance.id,
            "returns, sends, or general Mod Grids require whole-project compilation",
        ));
    }
    if let Some(tap) = &instance.performance.sidechain
        && effects::detector_edge_count(instance) != 0
        && tap.owner != perty_project::document::AudioTapOwner::Channel(instance.channel.id)
    {
        return Err(unsupported(
            instance.id,
            "sidechain source outside the single instrument",
        ));
    }
    let ready = lower_graph_ir(snapshot, route, host, limits, policy, ownership)?;
    #[cfg(test)]
    core_storage::hooks::core_entry();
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
    sources::compile(
        snapshot,
        requests,
        host,
        limits,
        policy,
        VoiceOwnership::Exclusive,
    )
}

#[cfg(all(test, feature = "mixed-source-rehearsal"))]
pub fn compile_mixed(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: NativeLimits,
    policy: MixPolicy,
    split: MixedVoiceSplit,
) -> Result<NativeProgram> {
    sources::compile(
        snapshot,
        requests,
        host,
        limits,
        policy,
        VoiceOwnership::Mixed(split),
    )
}

#[cfg(any(not(test), feature = "mixed-source-rehearsal"))]
pub mod jobs;

#[cfg(test)]
mod tests;
