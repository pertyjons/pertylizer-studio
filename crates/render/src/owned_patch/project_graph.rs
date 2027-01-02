//! One project IR, assembled from uncompiled instrument descriptions and one master.
mod bindings;
mod ir;
mod limits;
mod pcm;
use super::*;
pub(super) use bindings::{ProjectBindings, checked_request, requested_instance};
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

/// What a compilation tries to include besides the sound itself.
#[derive(Debug, Clone)]
pub(crate) struct Extras {
    /// The signals of Mod Grids.
    pub(crate) watched: bool,
    /// Effect nodes whose external sidechain detector is not connected.
    pub(crate) unheard: BTreeSet<NodeId>,
    /// Active effect detector sources captured when this plan compiled.
    pub(crate) detectors: Vec<(NodeId, perty_project::document::DetectorSource)>,
}

/// Observation must never cost a project its playback. If the plan does not fit with
/// the Mod Grid signals, it is compiled without any of them. That depends on the
/// project and the host alone, never on whether someone observes.
///
/// Sidechains that listen to each other in a circle cannot play. They are left out, one
/// at a time, until the rest can.
pub(super) fn compile(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: &NativeLimits,
) -> Result<(GraphProduct<BTreeMap<InstrumentId, NoteSlot>>, Extras)> {
    let mut extras = Extras {
        watched: mod_grids::signals(snapshot).next().is_some(),
        unheard: BTreeSet::new(),
        detectors: effects::all_detector_sources(snapshot),
    };
    let compile = |extras: &Extras| compile_with(snapshot, requests, host, limits, extras);
    let detector_nodes = effects::external_detector_nodes(snapshot);
    let mut sidechains = detector_nodes.iter();
    let mut product = loop {
        match compile(&extras) {
            Ok(product) => break product,
            Err(fault) => {
                if matches!(fault, Fault::Core(CompileError::Cycle { .. }))
                    && let Some((node_id, _)) = sidechains.next()
                {
                    extras.unheard.insert(*node_id);
                } else if extras.watched {
                    extras.watched = false;
                } else {
                    return Err(fault);
                }
            }
        }
    };
    // Those that were not in the circle listen again.
    for id in extras.unheard.clone() {
        extras.unheard.remove(&id);
        match compile(&extras) {
            Ok(better) => product = better,
            Err(_) => {
                extras.unheard.insert(id);
            }
        }
    }
    for (node_id, name) in &detector_nodes {
        if extras.unheard.contains(node_id) {
            product.dispositions.push(Disposition::LeftOut(format!(
                "the sidechain of {name}: it listens to something that listens to {name}"
            )));
        }
    }
    Ok((product, extras))
}

/// The actual whole-project compiler enters Core once, then resolves a bounded
/// table of instrument-qualified note slots. No per-instrument plan is built.
fn compile_with(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: &NativeLimits,
    extras: &Extras,
) -> Result<GraphProduct<BTreeMap<InstrumentId, NoteSlot>>> {
    let raw = prepare(snapshot, requests, host, limits, extras)?;
    let config = RenderConfig::new(host);
    let plan = match compile_core(&raw.ir, &config).into_plan() {
        Ok(plan) => plan,
        Err(error) => {
            // The whole graph does not say which patch is wrong, so ask each alone.
            for binding in ProjectBindings::prepare(snapshot, requests, limits)?.iter() {
                let binding = binding?;
                let alone = lower_graph_ir(snapshot, &binding, host, limits)?;
                if let Err(error) = compile_core(&alone.ir, &config).into_plan() {
                    let part = Part::Instrument(binding.instance.id);
                    return Err(Fault::from(error).in_part(part));
                }
            }
            return Err(error.into());
        }
    };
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
