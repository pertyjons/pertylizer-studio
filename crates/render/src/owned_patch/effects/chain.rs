//! Prepares and emits an ordered effect chain with structural bypass.
use super::*;
use perty_project::graph::EffectChain;

pub(in super::super) fn source_budget(
    snapshot: &ProjectSnapshot,
    instance: &InstrumentInstance,
    limits: &NativeLimits,
) -> Result<EdgeCount> {
    let voice = &instance.patch.graph;
    let channel = &instance.channel.inserts;
    let master = &snapshot.document().data().master.effects;
    let channel_active = channel.active_nodes().count();
    let master_active = master.active_nodes().count();
    let required = NodeCount::measured(count(&[voice.nodes.len(), channel_active, master_active])?);
    if required > limits.graph_nodes {
        return Err(Fault::Graph {
            required,
            limit: limits.graph_nodes,
        });
    }
    // Each active effect introduces one input edge in addition to its optional external detector.
    let extra = EdgeCount::measured(count(&[
        detector_edge_count(channel),
        detector_edge_count(master),
        channel_active,
        master_active,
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
        chain: &EffectChain,
        scope: ExecutionScope,
        ns: ProjectNamespace,
        bank: &mut SamplerResourceBank,
        host: HostProfile,
    ) -> Result<Self> {
        let mut effects = Vec::new();
        let mut dormant = Vec::new();
        for effect in &chain.effects {
            if effect.bypassed {
                continue;
            }
            let node = &effect.node;
            let (kind, fields) = kind(node, bank, host)?;
            if let Some(field) = fields {
                dormant.push(Disposition::DormantEffectField {
                    node: node.id,
                    field,
                });
            }
            effects.push(ReadyEffect {
                source: node.id,
                identity: checked(LogicalNodeIdentity::new(ns, node.id.as_u64()))?,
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
    pub(in super::super) fn remap_samples(
        &mut self,
        remap: &BTreeMap<perty_engine::sample::SampleRef, perty_engine::sample::SampleRef>,
    ) -> Result<()> {
        for effect in &mut self.effects {
            if let IrNodeKind::Convolver { settings } = &mut effect.kind
                && let perty_engine::inserts::ConvolverSource::Sample { sample, .. } =
                    &mut settings.source
            {
                *sample = *remap
                    .get(sample)
                    .ok_or(Fault::ProjectGraph("project convolver sample relocation"))?;
            }
        }
        Ok(())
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
