//! Signal-path latency and scheduled compensation (`SOUND-INV-035`).

use crate::diagnostics::CompileError;
use crate::ir::{EdgeId, GraphIr, IrEdge, IrNodeKind, NodeId, SignalDomain};
use crate::quantities::SampleRate;
use crate::time::FrameCount;

/// Whether signal cables entering a node are aligned to the latest input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub enum CompensationPolicy {
    /// Align audio, control and gate cables at each consuming node. Parameter events keep processing time.
    #[default]
    Compensate,
    /// Preserve the authored delays and report the remaining skew.
    Decline,
}

/// The earliest and latest signal arrival at a node's output, including its own latency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PathLatency {
    node: NodeId,
    earliest: FrameCount,
    latest: FrameCount,
}

impl PathLatency {
    pub const fn node(self) -> NodeId {
        self.node
    }
    pub const fn earliest(self) -> FrameCount {
        self.earliest
    }
    pub const fn latest(self) -> FrameCount {
        self.latest
    }
}

/// A signal cable's skew at its destination and the delay actually inserted there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct EdgeLatency {
    edge: EdgeId,
    skew: FrameCount,
    compensation: FrameCount,
}

impl EdgeLatency {
    pub const fn edge(self) -> EdgeId {
        self.edge
    }
    pub const fn skew(self) -> FrameCount {
        self.skew
    }
    pub const fn compensation(self) -> FrameCount {
        self.compensation
    }
}

/// Diagnostics in identity order. Path bounds include upstream compensation under `Compensate`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct PathLatencies {
    policy: CompensationPolicy,
    feedback: Vec<NodeId>,
    paths: Vec<PathLatency>,
    edges: Vec<EdgeLatency>,
    output: FrameCount,
    voice_groups: crate::quantities::RecordCount,
    compensation_records: crate::quantities::RecordCount,
    compensation_history: crate::quantities::PreparedBytes,
}

impl Default for PathLatencies {
    fn default() -> Self {
        Self {
            policy: CompensationPolicy::default(),
            feedback: Vec::new(),
            paths: Vec::new(),
            edges: Vec::new(),
            output: FrameCount::ZERO,
            voice_groups: crate::quantities::RecordCount::measured(0),
            compensation_records: crate::quantities::RecordCount::measured(0),
            compensation_history: crate::quantities::PreparedBytes::measured(0),
        }
    }
}

impl PathLatencies {
    pub const fn policy(&self) -> CompensationPolicy {
        self.policy
    }
    /// Explicit Q-frame boundaries. With any boundary, paths describe one cut-graph
    /// traversal, not the age of recurring content (ADR-0033).
    pub fn feedback_boundaries(&self) -> &[NodeId] {
        &self.feedback
    }
    pub fn paths(&self) -> &[PathLatency] {
        &self.paths
    }
    pub fn edges(&self) -> &[EdgeLatency] {
        &self.edges
    }
    /// The longest signal path reaching the output; disconnected nodes do not contribute.
    pub const fn output(&self) -> FrameCount {
        self.output
    }
    pub(crate) const fn voice_groups(&self) -> u32 {
        self.voice_groups.get()
    }
    pub(crate) const fn compensation_records(&self) -> crate::quantities::RecordCount {
        self.compensation_records
    }
    pub(crate) const fn compensation_history(&self) -> crate::quantities::PreparedBytes {
        self.compensation_history
    }
    pub(crate) fn prepared_bytes(&self) -> u64 {
        (self.feedback.len() as u64)
            .saturating_mul((size_of::<NodeId>() + size_of::<crate::plan::PlanOp>()) as u64)
            .saturating_add(
                (self.paths.len() as u64)
                    .saturating_mul(size_of::<PathLatency>() as u64)
                    .saturating_add(
                        (self.edges.len() as u64).saturating_mul(size_of::<EdgeLatency>() as u64),
                    ),
            )
    }
}

/// One topological walk; no path enumeration, which would be exponential on reconvergence.
pub(crate) fn analyze(
    ir: &GraphIr,
    order: &[NodeId],
    rate: SampleRate,
    policy: CompensationPolicy,
) -> Result<PathLatencies, CompileError> {
    let mut index = LatencyIndex::new(ir);
    let voices = ir.voice_instances().get();
    let mut result = PathLatencies {
        policy,
        ..PathLatencies::default()
    };
    for id in order {
        let Some(node) = index.node(*id) else {
            continue;
        };
        let kind = node.kind();
        let in_voice = node.scope().is_voice();
        let arrivals = index.incoming(*id);
        let arrival = |edge: &IrEdge| -> Result<PathLatency, CompileError> {
            let from = edge.from().0;
            let source = index.path(from).copied().unwrap_or(PathLatency {
                node: from,
                earliest: FrameCount::ZERO,
                latest: FrameCount::ZERO,
            });
            let conversion = if in_voice {
                FrameCount::ZERO
            } else {
                ir.scope_of(from)
                    .map_or(FrameCount::ZERO, |scope| ir.scope_rate(scope).latency())
            };
            let add = |value: FrameCount| {
                value
                    .checked_add(conversion)
                    .ok_or(CompileError::PathLatencyOverflow { node: *id })
            };
            Ok(PathLatency {
                node: from,
                earliest: add(source.earliest)?,
                latest: add(source.latest)?,
            })
        };
        let latest = arrivals
            .iter()
            .try_fold(FrameCount::ZERO, |max, (_, edge)| {
                arrival(edge).map(|path| max.max(path.latest))
            })?;
        let align = policy == CompensationPolicy::Compensate;
        let earliest = arrivals.iter().try_fold(latest, |min, (_, edge)| {
            arrival(edge).map(|path| min.min(path.earliest))
        })?;
        for (_, edge) in arrivals {
            let arrival = arrival(edge)?.latest;
            // The maximum above proves this subtraction is nonnegative.
            let skew = FrameCount::new(latest.as_u64() - arrival.as_u64());
            if align && skew != FrameCount::ZERO {
                let instances = ir.scope_voice_instances(node.scope()).get();
                if in_voice {
                    result.voice_groups = crate::quantities::RecordCount::measured(
                        result.voice_groups.get().saturating_add(1),
                    );
                }
                result.compensation_records = crate::quantities::RecordCount::measured(
                    result.compensation_records.get().saturating_add(instances),
                );
                // Validated input identity; an output has only one cable and zero skew.
                let channels = ir
                    .descriptor(kind)
                    .and_then(|descriptor| {
                        descriptor.ports.into_iter().find(|port| {
                            port.direction() == crate::validate::PortDirection::Input
                                && port.id() == edge.to().1
                        })
                    })
                    .map_or(0, |port| port.layout().channels());
                result.compensation_history = crate::quantities::PreparedBytes::measured(
                    result.compensation_history.get().saturating_add(
                        skew.as_u64()
                            .saturating_mul(channels as u64)
                            .saturating_mul(u64::from(ir.scope_rate(node.scope()).multiplier()))
                            .saturating_mul(size_of::<f32>() as u64)
                            .saturating_mul(u64::from(instances)),
                    ),
                );
            }
            result.edges.push(EdgeLatency {
                edge: edge.id(),
                skew,
                compensation: if align { skew } else { FrameCount::ZERO },
            });
        }
        let own = if matches!(kind, IrNodeKind::FeedbackDelay) {
            result.feedback.push(*id);
            FrameCount::ZERO
        } else {
            let factor = ir.scope_rate(node.scope());
            let effective = factor.effective(rate).unwrap_or(rate);
            let frames = crate::node::timing_of(kind, effective).latency.as_u64();
            let scale = u64::from(factor.multiplier());
            if !frames.is_multiple_of(scale) {
                return Err(CompileError::FractionalInstrumentLatency { node: *id });
            }
            FrameCount::new(frames / scale)
        };
        // Preserve any skew inherited from an uncompensated multi-input node.
        let earliest = if align {
            arrivals
                .iter()
                .filter_map(|(_, edge)| index.path(edge.from().0))
                .map(|path| {
                    FrameCount::new(
                        latest.as_u64() - (path.latest.as_u64() - path.earliest.as_u64()),
                    )
                })
                .min()
                .unwrap_or(FrameCount::ZERO)
        } else {
            earliest
        };
        let path = PathLatency {
            node: *id,
            earliest: earliest
                .checked_add(own)
                .ok_or(CompileError::PathLatencyOverflow { node: *id })?,
            latest: latest
                .checked_add(own)
                .ok_or(CompileError::PathLatencyOverflow { node: *id })?,
        };
        if ir.is_modulation_source(*id) && path.latest != FrameCount::ZERO {
            return Err(CompileError::ModulationLatencyUnsupported { node: *id });
        }
        if matches!(kind, IrNodeKind::Output) {
            let _total = path
                .latest
                .checked_add(FrameCount::QUANTUM)
                .ok_or(CompileError::PathLatencyOverflow { node: *id })?;
            result.output = path.latest;
        }
        if let Some(slot) = index
            .slot(*id)
            .and_then(|position| index.paths.get_mut(position))
        {
            *slot = Some(path);
        }
    }
    // Vec allocations must fit isize::MAX bytes, even when a profile permits u64::MAX.
    // Saturation here is a lower bound that necessarily exceeds the platform ceiling;
    // it cannot turn an unrepresentable history into an apparently fitting demand.
    let history = guarded_history_bytes(ir, rate, voices, result.compensation_history.get());
    if history > u64::try_from(isize::MAX).unwrap_or(u64::MAX) {
        return Err(CompileError::HistoryStorageUnrepresentable {
            bytes: crate::quantities::PreparedBytes::measured(history),
        });
    }
    result.feedback.sort_unstable();
    for (_, position) in &index.nodes {
        if let Some(path) = index.paths.get(*position).copied().flatten() {
            result.paths.push(path);
        }
    }
    result.edges.sort_unstable_by_key(|edge| edge.edge);
    Ok(result)
}

struct LatencyIndex<'a> {
    ir: &'a GraphIr,
    nodes: Vec<(NodeId, usize)>,
    incoming: Vec<(usize, &'a IrEdge)>,
    paths: Vec<Option<PathLatency>>,
}
impl<'a> LatencyIndex<'a> {
    fn new(ir: &'a GraphIr) -> Self {
        let mut nodes = Vec::new();
        for (position, node) in ir.nodes().iter().enumerate() {
            nodes.push((node.id(), position));
        }
        nodes.sort_unstable_by_key(|entry| entry.0);
        let mut out = Self {
            ir,
            nodes,
            incoming: Vec::new(),
            paths: vec![None; ir.nodes().len()],
        };
        for (position, edge) in ir.edges().iter().enumerate() {
            if edge.domain() != SignalDomain::Event
                && !out
                    .node(edge.to().0)
                    .is_some_and(|node| matches!(node.kind(), IrNodeKind::FeedbackDelay))
            {
                out.incoming.push((position, edge));
            }
        }
        out.incoming
            .sort_unstable_by_key(|(position, edge)| (edge.to().0, *position));
        out
    }
    fn slot(&self, id: NodeId) -> Option<usize> {
        self.nodes
            .binary_search_by_key(&id, |entry| entry.0)
            .ok()
            .and_then(|i| self.nodes.get(i))
            .map(|entry| entry.1)
    }
    fn node(&self, id: NodeId) -> Option<&crate::ir::IrNode> {
        self.slot(id).and_then(|i| self.ir.nodes().get(i))
    }
    fn path(&self, id: NodeId) -> Option<&PathLatency> {
        self.slot(id)
            .and_then(|i| self.paths.get(i))
            .and_then(Option::as_ref)
    }
    fn incoming(&self, id: NodeId) -> &[(usize, &'a IrEdge)] {
        let start = self.incoming.partition_point(|(_, edge)| edge.to().0 < id);
        let end = self.incoming.partition_point(|(_, edge)| edge.to().0 <= id);
        self.incoming.get(start..end).unwrap_or(&[])
    }
}

fn guarded_history_bytes(
    ir: &GraphIr,
    rate: SampleRate,
    voices: u32,
    compensation_history: u64,
) -> u64 {
    compensation_history.saturating_add(ir.history_bytes(rate, u64::from(voices)))
}

#[cfg(test)]
mod oversampled_history_tests;
