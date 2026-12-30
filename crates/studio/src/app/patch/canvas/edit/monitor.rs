//! Prepare a parallel observer without changing any of the original edges.
use super::*;
use perty_project::{
    authoring::operations::{LocalEndpoint, LocalGraphEdit},
    graph::GraphEndpoint,
};
use perty_render::owned_patch::jobs::{ObservationTarget, audition::Audition};

pub(super) fn branch(graph: GraphTarget, source: GraphEndpoint) -> Result<ProjectOperation, Error> {
    Ok(ProjectOperation::LocalGraph(LocalGraphEdit::Connect {
        graph,
        from: LocalEndpoint {
            node: NodeTarget::Existing(source.node),
            port: source.port,
        },
        to: LocalEndpoint {
            node: NodeTarget::AddedBy(OperationPosition::new(0)),
            port: "in".to_owned().try_into()?,
        },
    }))
}
fn added(snapshot: &ProjectSnapshot, before: &InstrumentInstance) -> Result<NodeId, Error> {
    let graph = &snapshot
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.id == before.id)
        .ok_or("Instrument removed")?
        .patch
        .graph;
    graph
        .nodes
        .iter()
        .find(|n| {
            matches!(n.definition, NodeDefinition::SignalMonitor(_))
                && !before.patch.graph.nodes.iter().any(|old| old.id == n.id)
        })
        .map(|n| n.id)
        .ok_or_else(|| "Signal monitor was not added".into())
}

/// Validate the same local factory operations on a detached document. Its
/// allocation IDs never cross back into the real document.
pub(super) fn preflight(
    before: &ProjectSnapshot,
    instrument: &InstrumentInstance,
    edit: &AtomicEdit,
) -> Result<(), Error> {
    let mut trial =
        crate::document::open_core(before.document().candidate(), before.assets().clone())?;
    if let Some(warning) = trial.edit(edit.clone())? {
        return Err(warning.into());
    }
    let snapshot = trial.snapshot();
    let node = added(&snapshot, instrument)?;
    let mut graph = snapshot
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.id == instrument.id)
        .ok_or("Instrument removed")?
        .patch
        .graph
        .clone();
    let index = graph
        .edges
        .iter()
        .position(|e| e.to.node == node)
        .ok_or("Missing monitor cable")?;
    let edge = graph.edges.remove(index);
    crate::song::check_cable(
        &graph,
        &perty_project::authoring::operations::GraphConnection {
            graph: graph.id,
            from: edge.from,
            to: edge.to,
        },
    )?;
    if !Audition::probe_observation(
        &snapshot,
        instrument.id,
        perty_core::units::DeviceSampleRate::DVD_QUALITY,
        &ObservationTarget::VoiceObserverNode {
            node,
            instance: perty_engine::plan::VoiceInstanceIndex::FIRST,
        },
    )? {
        return Err("No active monitor tap for this output".into());
    }
    Ok(())
}
