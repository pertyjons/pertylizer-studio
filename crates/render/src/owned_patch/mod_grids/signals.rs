//! Observation points on Mod Grid outputs.
//!
//! Only monitors carry taps, and a monitor passes audio. A control output is therefore
//! multiplied by a constant one, which gives an audio signal with the same samples.
use super::*;
use perty_engine::quantities::Amplitude;

/// One output of a grid module, for one track when the grid runs per track.
pub(in super::super) struct ModGridSignal<'a> {
    pub(in super::super) grid: &'a ModGridCandidate,
    pub(in super::super) node: &'a ModGridNode,
    pub(in super::super) output: &'static str,
    pub(in super::super) port: PortId,
    pub(in super::super) track: Option<TrackId>,
}

/// Each run of a grid, and whether its outputs are observed. A track that is listed
/// again gives an equal run, so only the first one is.
pub(super) fn runs(grid: &ModGridDefinition) -> impl Iterator<Item = (Option<TrackId>, bool)> {
    invocations(grid).enumerate().map(|(at, track)| {
        let first = invocations(grid).take(at).all(|earlier| earlier != track);
        (track, first)
    })
}

/// Every output that the lowered grids can be observed at.
pub(in super::super) fn signals(
    snapshot: &ProjectSnapshot,
) -> impl Iterator<Item = ModGridSignal<'_>> {
    let grids = &snapshot.document().data().mod_grids;
    let lowered = has_general_mod_grids(snapshot);
    grids.iter().filter(move |_| lowered).flat_map(|grid| {
        let observed = runs(grid).filter_map(|(track, first)| first.then_some(track));
        observed.flat_map(move |track| {
            grid.data().nodes.iter().flat_map(move |node| {
                module_outlets(&node.config)
                    .iter()
                    .map(move |(output, port)| ModGridSignal {
                        grid: grid.data(),
                        node,
                        output,
                        port: *port,
                        track,
                    })
            })
        })
    })
}

#[derive(Clone, Copy)]
pub(in super::super) struct Storage {
    pub(in super::super) nodes: usize,
    pub(in super::super) edges: usize,
}

/// What [`watch`] adds for this many outputs.
pub(super) const fn storage(outlets: usize) -> Storage {
    Storage {
        nodes: outlets.saturating_mul(3),
        edges: outlets.saturating_mul(3),
    }
}

/// The identity of the monitor on one output.
pub(in super::super) fn identity(
    snapshot: &ProjectSnapshot,
    node: NodeId,
    output: PortId,
    track: Option<TrackId>,
) -> Result<DerivedNodeIdentity> {
    let namespace = namespace(snapshot);
    let track = track
        .map(|track| LogicalTrackIdentity::new(namespace, track.as_u64()))
        .transpose()?;
    Ok(DerivedNodeIdentity::new(DerivedNodeRole::ModGridSignal {
        owner: LogicalNodeIdentity::new(namespace, node.as_u64())?,
        output,
        track,
    })?)
}

/// The identity of an LFO, which finds it again in the plan of an edited project.
pub(super) fn lfo_identity(
    snapshot: &ProjectSnapshot,
    node: NodeId,
    track: Option<TrackId>,
) -> Result<DerivedNodeIdentity> {
    let namespace = namespace(snapshot);
    let track = track
        .map(|track| LogicalTrackIdentity::new(namespace, track.as_u64()))
        .transpose()?;
    Ok(DerivedNodeIdentity::new(DerivedNodeRole::ModGridLfo {
        owner: LogicalNodeIdentity::new(namespace, node.as_u64())?,
        track,
    })?)
}

/// Adds a monitor behind one output. Nothing else in the graph reads it.
pub(super) fn watch(
    builder: perty_engine::ir::GraphIrBuilder,
    next: &mut u32,
    source: (CoreNode, PortId),
    signal: DerivedNodeIdentity,
    derived: &mut NativeBindings<DerivedNodeIdentity, CoreNode>,
) -> Result<perty_engine::ir::GraphIrBuilder> {
    let mut node = || -> Result<CoreNode> {
        let id = CoreNode::new(*next);
        *next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("mod grid signal node address"))?;
        Ok(id)
    };
    let (one, product, monitor) = (node()?, node()?, node()?);
    if derived.insert(signal, monitor)?.is_some() {
        return Err(Fault::ProjectGraph("duplicate Mod Grid signal identity"));
    }
    Ok(builder
        .node(
            one,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(product, IrNodeKind::Amplifier, ExecutionScope::Global)
        .derived_node(monitor, signal, IrNodeKind::Monitor, ExecutionScope::Global)
        .connect(
            (one, PortId::FIRST),
            (product, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(source, (product, PortId::new(1)), SignalDomain::Control)
        .connect(
            (product, PortId::FIRST),
            (monitor, PortId::FIRST),
            SignalDomain::Audio,
        ))
}
