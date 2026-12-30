//! Prepares and emits an effect chain.
use super::*;

pub(in super::super) fn source_budget(
    snapshot: &ProjectSnapshot,
    instance: &InstrumentInstance,
    limits: &NativeLimits,
) -> Result<EdgeCount> {
    let voice = &instance.patch.graph;
    let channel = &instance.channel.inserts;
    let master = &snapshot.document().data().master.effects;
    let required = NodeCount::measured(count(&[
        voice.nodes.len(),
        channel.nodes.len(),
        master.nodes.len(),
    ])?);
    if required > limits.graph_nodes {
        return Err(Fault::Graph {
            required,
            limit: limits.graph_nodes,
        });
    }
    // Each ordered effect introduces one input edge in addition to the original
    // derived chain. Authored effect cables also count, even though unqualified.
    let extra = EdgeCount::measured(count(&[
        channel.edges.len(),
        detector_edge_count(instance),
        master.edges.len(),
        channel.nodes.len(),
        master.nodes.len(),
    ])?);
    let required = EdgeCount::measured(count(&[
        voice.edges.len(),
        usize::try_from(extra.get()).map_err(|_| Fault::Overflow("effect edges"))?,
    ])?);
    if required > limits.graph_edges {
        return Err(Fault::GraphEdges {
            required,
            limit: limits.graph_edges,
        });
    }
    Ok(extra)
}

#[derive(Debug)]
pub(super) struct ReadyEffect {
    pub(super) source: NodeId,
    pub(super) identity: LogicalNodeIdentity,
    pub(super) kind: IrNodeKind,
}

#[derive(Debug)]
#[must_use]
pub(in super::super) struct PreparedChain {
    pub(super) effects: Vec<ReadyEffect>,
    pub(super) scope: ExecutionScope,
    pub(super) dormant: Vec<Disposition>,
}

impl PreparedChain {
    pub(in super::super) fn prepare(
        graph: &GraphDefinition,
        order: &[NodeId],
        scope: ExecutionScope,
        ns: ProjectNamespace,
    ) -> Result<Self> {
        if !graph.edges.is_empty() || graph.output.is_some() {
            return Err(unsupported(graph.id, "effect graph topology"));
        }
        if order
            .iter()
            .enumerate()
            .any(|(i, id)| order.iter().take(i).any(|old| old == id))
            || order
                .iter()
                .any(|id| !graph.nodes.iter().any(|node| node.id == *id))
            || graph.nodes.iter().any(|node| !order.contains(&node.id))
        {
            return Err(unsupported(graph.id, "effect order"));
        }
        let mut effects = Vec::new();
        let mut dormant = Vec::new();
        for id in order {
            let node = graph
                .nodes
                .iter()
                .rev()
                .find(|node| node.id == *id)
                .ok_or_else(|| unsupported(*id, "effect binding"))?;
            let (kind, fields) = kind(node)?;
            if let Some(field) = fields {
                dormant.push(Disposition::DormantEffectField { node: *id, field });
            }
            effects.push(ReadyEffect {
                source: *id,
                identity: checked(LogicalNodeIdentity::new(ns, id.as_u64()))?,
                kind,
            });
        }
        Ok(Self {
            effects,
            scope,
            dormant,
        })
    }
    pub(in super::super) fn dispositions(&self) -> &[Disposition] {
        &self.dormant
    }
    pub(in super::super) fn kinds(&self) -> impl Iterator<Item = (NodeId, IrNodeKind)> + '_ {
        (self.effects.iter()).map(|effect| (effect.source, effect.kind))
    }
    pub(in super::super) fn emit(
        &self,
        mut builder: GraphIrBuilder,
        mut previous: CoreNode,
        next: &mut u32,
        authored: &mut BTreeMap<NodeId, CoreNode>,
    ) -> Result<(GraphIrBuilder, CoreNode)> {
        for effect in &self.effects {
            let id = CoreNode::new(*next);
            *next = next
                .checked_add(1)
                .ok_or(Fault::Overflow("effect node address"))?;
            if authored.insert(effect.source, id).is_some() {
                return Err(unsupported(effect.source, "duplicate executable identity"));
            }
            builder = builder
                .logical_node(id, effect.identity, effect.kind, self.scope)
                .connect(
                    (previous, PortId::FIRST),
                    (id, PortId::FIRST),
                    SignalDomain::Audio,
                );
            previous = id;
        }
        Ok((builder, previous))
    }
}
