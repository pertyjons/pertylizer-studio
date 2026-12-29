//! One project IR, assembled from uncompiled instrument descriptions and one master.
mod bindings;
mod ir;
mod limits;
mod pcm;
use super::*;
pub(super) use bindings::{ProjectBindings, requested_instance};
pub(crate) use ir::prepare;
use limits::check_project;
use pcm::check_pcm_upper_bound;
use perty_engine::{
    identity::ProducerId,
    ir::{BusTag, VoiceGroup, VoiceGroupGrant},
    sample::{SampleMap, SampleMapRef, SampleRef, SampleSelectionPolicy, SampleZone},
};
use perty_project::identity::BusId;

fn sum(a: usize, b: usize, field: &'static str) -> Result<usize> {
    a.checked_add(b).ok_or(Fault::Overflow(field))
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
) -> Result<GraphProduct<BTreeMap<InstrumentId, NoteSlot>>> {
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
) -> Result<GraphProduct<BTreeMap<InstrumentId, NoteSlot>>> {
    let raw = prepare(snapshot, requests, host, limits, policy, watched)?;
    let plan = compile_core(&raw.ir, &RenderConfig::new(host)).into_plan()?;
    let mut targets = BTreeMap::new();
    for (instrument, gate) in raw.gates.iter() {
        let slot = plan
            .resolve_note(*gate)
            .ok_or_else(|| unsupported(*instrument, "compiled instrument note address"))?;
        if targets.insert(*instrument, slot).is_some() {
            return Err(unsupported(
                *instrument,
                "duplicate compiled instrument target",
            ));
        }
    }
    Ok(GraphProduct {
        lowered_nodes: raw.ir.nodes().to_vec(),
        lowered_edges: raw.ir.edges().to_vec(),
        plan,
        target: targets,
        authored: raw.authored,
        derived: raw.derived,
        modulations: raw.modulations,
        dispositions: raw.dispositions,
    })
}
