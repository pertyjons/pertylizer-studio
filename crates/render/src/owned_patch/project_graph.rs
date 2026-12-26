//! One project IR, assembled from uncompiled instrument descriptions and one master.
mod bindings;
mod ir;
mod pcm;
mod quote;
use super::*;
pub(super) use bindings::{ProjectBindings, requested_instance};
pub(crate) use ir::{ProjectGraphIr, prepare};
use pcm::check_pcm_upper_bound;
use perty_engine::{
    compile::storage::{
        NativeCompilationStorageQuote, NativeCompilationStorageShape, NativeSamplerStorageShape,
        PreparationEntries,
    },
    identity::ProducerId,
    ir::{BusTag, IrStorageEntries, IrStorageQuote, IrStorageShape, VoiceGroup, VoiceGroupGrant},
    sample::{SampleMap, SampleMapRef, SampleRef, SampleSelectionPolicy, SampleZone},
};
use perty_project::{authoring::recording::RuntimeBytes, identity::BusId};
pub(super) use quote::ProjectGraphQuote;

fn entries(value: usize) -> SourceStorageEntries {
    SourceStorageEntries::new(value)
}
fn sum(a: usize, b: usize, field: &'static str) -> Result<usize> {
    a.checked_add(b).ok_or(Fault::Overflow(field))
}
fn amount<T>(n: usize, field: &'static str) -> Result<RuntimeBytes> {
    source_storage::bytes::<T>(entries(n), field)
}
fn add(a: RuntimeBytes, b: RuntimeBytes) -> Result<RuntimeBytes> {
    source_storage::add(a, b)
}

#[cfg(test)]
mod tests;

/// Observation must never cost a project its playback. If the plan does not fit with
/// the Mod Grid signals, it is compiled without any of them. That depends on the
/// project and the host alone, never on whether someone observes.
pub(super) fn compile(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: &NativeLimits,
    policy: MixPolicy,
) -> Result<GraphProduct<NativeBindings<InstrumentId, NoteSlot>>> {
    let watched = mod_grids::signals(snapshot).next().is_some();
    match compile_with(snapshot, requests, host, limits, policy, watched) {
        Err(_) if watched => compile_with(snapshot, requests, host, limits, policy, false),
        compiled => compiled,
    }
}

/// The actual whole-project compiler enters Core once, then resolves a bounded
/// table of instrument-qualified note slots. No per-instrument plan is built.
fn compile_with(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: &NativeLimits,
    policy: MixPolicy,
    watched: bool,
) -> Result<GraphProduct<NativeBindings<InstrumentId, NoteSlot>>> {
    let raw = prepare(snapshot, requests, host, limits, policy, watched)?;
    #[cfg(test)]
    core_storage::hooks::core_entry();
    let plan = compile_core(&raw.ir, &RenderConfig::new(host)).into_plan()?;
    let mut targets = NativeBindings::prepare(
        BindingEntries::new(raw.quote.groups.get()),
        "project note targets",
    )?;
    for (instrument, gate) in raw.gates.iter() {
        let slot = plan
            .resolve_note(*gate)
            .ok_or_else(|| unsupported(*instrument, "compiled instrument note address"))?;
        if targets.insert(*instrument, slot)?.is_some() {
            return Err(unsupported(
                *instrument,
                "duplicate compiled instrument target",
            ));
        }
    }
    let mut lowered_nodes = source_storage::reserve(
        entries(raw.quote.shape.nodes.get()),
        "project lowered nodes",
    )?;
    for node in raw.ir.nodes() {
        source_storage::push(&mut lowered_nodes, *node, "project lowered nodes")?;
    }
    let mut lowered_edges = source_storage::reserve(
        entries(raw.quote.shape.edges.get()),
        "project lowered edges",
    )?;
    for edge in raw.ir.edges() {
        source_storage::push(&mut lowered_edges, *edge, "project lowered edges")?;
    }
    Ok(GraphProduct {
        plan,
        target: targets,
        authored: raw.authored,
        derived: raw.derived,
        lowered_nodes,
        lowered_edges,
        modulations: raw.modulations,
        dispositions: raw.dispositions,
    })
}
