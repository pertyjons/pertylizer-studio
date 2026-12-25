//! Frozen ee5eab7a latency analysis; imports/caller only, shared result record.
use super::*;
use std::collections::HashMap;
pub(super) fn analyze_original(
    ir: &GraphIr,
    order: &[NodeId],
    rate: SampleRate,
    policy: CompensationPolicy,
) -> Result<PathLatencies, CompileError> {
    let kinds: HashMap<_, _> = ir
        .nodes()
        .iter()
        .map(|node| (node.id(), node.kind()))
        .collect();
    let scopes: HashMap<_, _> = ir
        .nodes()
        .iter()
        .map(|node| (node.id(), node.scope()))
        .collect();
    let mut incoming: HashMap<NodeId, Vec<&IrEdge>> = HashMap::new();
    for edge in ir.edges().iter().filter(|edge| {
        edge.domain() != SignalDomain::Event
            && kinds.get(&edge.to().0) != Some(&IrNodeKind::FeedbackDelay)
    }) {
        incoming.entry(edge.to().0).or_default().push(edge);
    }
    let voices = ir.voice_instances().get();
    let mut paths: HashMap<NodeId, PathLatency> = HashMap::new();
    let mut result = PathLatencies {
        policy,
        ..PathLatencies::default()
    };
    for id in order {
        let Some(kind) = kinds.get(id) else { continue };
        let arrivals = incoming.get(id).map_or(&[][..], Vec::as_slice);
        let latest = arrivals
            .iter()
            .filter_map(|edge| paths.get(&edge.from().0))
            .map(|path| path.latest)
            .max()
            .unwrap_or(FrameCount::ZERO);
        let align = policy == CompensationPolicy::Compensate;
        let earliest = arrivals
            .iter()
            .filter_map(|edge| paths.get(&edge.from().0))
            .map(|path| path.earliest)
            .min()
            .unwrap_or(FrameCount::ZERO);
        for edge in arrivals {
            let arrival = paths
                .get(&edge.from().0)
                .map_or(FrameCount::ZERO, |path| path.latest);
            // The maximum above proves this subtraction is nonnegative.
            let skew = FrameCount::new(latest.as_u64() - arrival.as_u64());
            if align && skew != FrameCount::ZERO {
                let in_voice = scopes.get(id) == Some(&crate::ir::ExecutionScope::Voice);
                let instances = if in_voice { voices } else { 1 };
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
                    .descriptor(*kind)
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
            crate::node::timing_of(*kind, rate).latency
        };
        // Preserve any skew inherited from an uncompensated multi-input node.
        let earliest = if align {
            arrivals
                .iter()
                .filter_map(|edge| paths.get(&edge.from().0))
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
        paths.insert(*id, path);
    }
    // Vec allocations must fit isize::MAX bytes, even when a profile permits u64::MAX.
    // Saturation here is a lower bound that necessarily exceeds the platform ceiling;
    // it cannot turn an unrepresentable history into an apparently fitting demand.
    let history = ir
        .nodes()
        .iter()
        .fold(result.compensation_history.get(), |total, node| {
            let instances = if node.scope() == crate::ir::ExecutionScope::Voice {
                voices
            } else {
                1
            };
            total.saturating_add(
                crate::node::history_bytes(node.kind(), rate).saturating_mul(u64::from(instances)),
            )
        });
    if history > u64::try_from(isize::MAX).unwrap_or(u64::MAX) {
        return Err(CompileError::HistoryStorageUnrepresentable {
            bytes: crate::quantities::PreparedBytes::measured(history),
        });
    }
    result.feedback.sort_unstable();
    result.feedback = result.feedback.into_boxed_slice().into_vec();
    result.paths = paths.into_values().collect();
    result.paths.sort_by_key(|path| path.node);
    result.edges.sort_by_key(|edge| edge.edge);
    result.paths = result.paths.into_boxed_slice().into_vec();
    result.edges = result.edges.into_boxed_slice().into_vec();
    Ok(result)
}
