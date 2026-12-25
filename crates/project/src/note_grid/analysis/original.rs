//! Test-only original topology algorithm from 5fc51141. Its result and error
//! behavior are the oracle; this allocation-heavy code is never a storage grant.
//! Original function SHA-256: de1c186b1274c9de43c9a26195d52c240241bcf7ebfcd0d36f64ad7e48e8afad
use super::*;
use std::collections::{BTreeMap, BTreeSet};
pub(super) fn analyze(
    graph: &NoteGrid,
    limits: NoteGridAnalysisLimits,
) -> Result<NoteGridAnalysis, NoteGridAnalysisError> {
    if u64::try_from(graph.nodes.len()).map_err(|_| NoteGridAnalysisError::Capacity)?
        > u64::from(limits.nodes.get())
        || u64::try_from(graph.edges.len()).map_err(|_| NoteGridAnalysisError::Capacity)?
            > u64::from(limits.edges.get())
    {
        return Err(NoteGridAnalysisError::Capacity);
    }
    let nodes: BTreeMap<_, _> = graph
        .nodes
        .iter()
        .map(|node| (node.id, &node.config))
        .collect();
    let mut incoming = BTreeMap::new();
    let mut successors = BTreeSet::new();
    let mut inputs = BTreeSet::new();
    let mut indegrees: BTreeMap<_, usize> = nodes.keys().map(|id| (*id, 0)).collect();
    let mut outgoing: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    let mut predecessors: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    for edge in &graph.edges {
        let source = nodes
            .get(&edge.from)
            .ok_or(NoteGridAnalysisError::MissingNode(edge.from))?;
        let target = nodes
            .get(&edge.to)
            .ok_or(NoteGridAnalysisError::MissingNode(edge.to))?;
        match (&edge.signal, &edge.input) {
            (NoteSignal::Notes, NoteInput::Notes) => {
                if !source.stream_output() {
                    return Err(NoteGridAnalysisError::Port(edge.from));
                }
                if !target.stream_input() {
                    return Err(NoteGridAnalysisError::Port(edge.to));
                }
                if !successors.insert(edge.from) {
                    return Err(NoteGridAnalysisError::StreamFanOut(edge.from));
                }
                incoming.insert(edge.to, edge.from);
            }
            (NoteSignal::Value | NoteSignal::Gate, NoteInput::Control(key)) => {
                if !source.value_output() {
                    return Err(NoteGridAnalysisError::Port(edge.from));
                }
                if !target.control_input(key) {
                    return Err(NoteGridAnalysisError::Port(edge.to));
                }
            }
            _ => return Err(NoteGridAnalysisError::Port(edge.to)),
        }
        if !inputs.insert((edge.to, &edge.input)) {
            return Err(NoteGridAnalysisError::InputWriter(edge.to));
        }
        let degree = indegrees
            .get_mut(&edge.to)
            .ok_or(NoteGridAnalysisError::MissingNode(edge.to))?;
        *degree += 1;
        outgoing.entry(edge.from).or_default().push(edge.to);
        predecessors.entry(edge.to).or_default().push(edge.from);
    }
    if let NoteGridOutput::Node(node) = graph.output
        && !nodes
            .get(&node)
            .ok_or(NoteGridAnalysisError::MissingNode(node))?
            .stream_output()
    {
        return Err(NoteGridAnalysisError::Port(node));
    }
    if let NoteGridOutput::Node(node) = graph.output
        && successors.contains(&node)
    {
        return Err(NoteGridAnalysisError::OutputConsumed(node));
    }
    let mut external_reads = vec![];
    for (node, config) in &nodes {
        for source in old_external_reads(config) {
            external_reads.push(NoteGridRead {
                node: *node,
                source,
            });
            if source == NoteGridReadSource::FinalStream
                && let NoteGridOutput::Node(terminal) = graph.output
            {
                let degree = indegrees
                    .get_mut(node)
                    .ok_or(NoteGridAnalysisError::MissingNode(*node))?;
                *degree += 1;
                outgoing.entry(terminal).or_default().push(*node);
            }
        }
    }
    let mut ready: BTreeSet<_> = indegrees
        .iter()
        .filter_map(|(id, degree)| (*degree == 0).then_some(*id))
        .collect();
    let mut processing_order = Vec::with_capacity(nodes.len());
    while let Some(node) = ready.pop_first() {
        processing_order.push(node);
        if let Some(targets) = outgoing.get(&node) {
            for target in targets {
                let degree = indegrees
                    .get_mut(target)
                    .ok_or(NoteGridAnalysisError::MissingNode(*target))?;
                *degree = degree.checked_sub(1).ok_or(NoteGridAnalysisError::Cycle)?;
                if *degree == 0 {
                    ready.insert(*target);
                }
            }
        }
    }
    if processing_order.len() != nodes.len() {
        return Err(NoteGridAnalysisError::Cycle);
    }
    let mut stream_spine = vec![];
    if let NoteGridOutput::Node(mut node) = graph.output {
        loop {
            stream_spine.push(node);
            let Some(previous) = incoming.get(&node) else {
                break;
            };
            node = *previous;
        }
        stream_spine.reverse();
    }
    let seeded_input = if matches!(graph.output, NoteGridOutput::Source)
        || stream_spine
            .first()
            .is_some_and(|head| nodes.get(head).is_some_and(|config| config.stream_input()))
    {
        if let Some(head) = stream_spine.first() {
            external_reads.push(NoteGridRead {
                node: *head,
                source: NoteGridReadSource::SeededNotes,
            });
        }
        NoteGridSeedInput::Required
    } else {
        NoteGridSeedInput::Unused
    };
    // Drawn predecessors include both the note spine and its scalar suppliers.
    // Kahn validation above has already refused every full dependency cycle.
    let mut active = BTreeSet::new();
    let mut pending = match graph.output {
        NoteGridOutput::Node(node) => vec![node],
        NoteGridOutput::Source => vec![],
    };
    while let Some(node) = pending.pop() {
        if !active.insert(node) {
            continue;
        }
        if let Some(incoming) = predecessors.get(&node) {
            pending.extend(incoming.iter().copied());
        }
    }
    let active_nodes: Vec<_> = processing_order
        .iter()
        .copied()
        .filter(|node| active.contains(node))
        .collect();
    let mut native_external_reads = Vec::new();
    for node in &active_nodes {
        let config = nodes
            .get(node)
            .ok_or(NoteGridAnalysisError::MissingNode(*node))?;
        native_external_reads.extend(old_native_external_reads(config).into_iter().map(|source| {
            NoteGridRead {
                node: *node,
                source,
            }
        }));
    }
    if let Some(head) = stream_spine.first()
        && seeded_input == NoteGridSeedInput::Required
    {
        native_external_reads.push(NoteGridRead {
            node: *head,
            source: NoteGridReadSource::SeededNotes,
        });
    }
    Ok(NoteGridAnalysis {
        graph: graph.id,
        processing_order,
        stream_spine,
        external_reads,
        active_nodes,
        native_external_reads,
        seeded_input,
    })
}

use super::super::{ArpRate, EnvelopeTrigger};
fn old_native_external_reads(config: &super::super::NoteGridConfig) -> Vec<NoteGridReadSource> {
    match config {
        super::super::NoteGridConfig::Arpeggiator(arp) => match arp.rate {
            ArpRate::MilliHertz(_) => vec![NoteGridReadSource::Tempo],
            ArpRate::Quarter
            | ArpRate::QuarterDotted
            | ArpRate::QuarterTriplet
            | ArpRate::Eighth
            | ArpRate::EighthDotted
            | ArpRate::EighthTriplet
            | ArpRate::Sixteenth
            | ArpRate::SixteenthDotted
            | ArpRate::SixteenthTriplet
            | ArpRate::ThirtySecond
            | ArpRate::ThirtySecondDotted
            | ArpRate::ThirtySecondTriplet
            | ArpRate::Ticks(_) => vec![],
        },
        super::super::NoteGridConfig::Envelope {
            trigger: EnvelopeTrigger::SourceOnset,
            ..
        } => vec![NoteGridReadSource::RawNotes],
        super::super::NoteGridConfig::Envelope {
            trigger: EnvelopeTrigger::StreamOnset,
            ..
        } => vec![NoteGridReadSource::FinalStream],
        super::super::NoteGridConfig::ScaleQuantize { .. }
        | super::super::NoteGridConfig::Chord { .. }
        | super::super::NoteGridConfig::Humanize { .. }
        | super::super::NoteGridConfig::Euclidean { .. }
        | super::super::NoteGridConfig::ProbabilityGate { .. }
        | super::super::NoteGridConfig::NoteLfo { .. }
        | super::super::NoteGridConfig::StepLfo { .. }
        | super::super::NoteGridConfig::Script { .. }
        | super::super::NoteGridConfig::Delay { .. }
        | super::super::NoteGridConfig::Ratchet { .. } => vec![],
    }
}

/// Original V1-oriented inventory. Keep final-stream declarations in full
/// topology validation; native execution uses native_external_reads().
fn old_external_reads(config: &super::super::NoteGridConfig) -> Vec<NoteGridReadSource> {
    match config {
        super::super::NoteGridConfig::Arpeggiator(arp) => {
            let mut reads = vec![
                NoteGridReadSource::RawNotes,
                NoteGridReadSource::UpstreamPitchView,
            ];
            if matches!(arp.rate, ArpRate::MilliHertz(_)) {
                reads.push(NoteGridReadSource::Tempo);
            }
            reads
        }
        super::super::NoteGridConfig::Chord { strum, .. } if strum.as_u64() > 0 => vec![
            NoteGridReadSource::RawNotes,
            NoteGridReadSource::UpstreamPitchView,
        ],
        super::super::NoteGridConfig::Envelope {
            trigger: EnvelopeTrigger::SourceOnset,
            ..
        } => vec![NoteGridReadSource::RawNotes],
        super::super::NoteGridConfig::Envelope {
            trigger: EnvelopeTrigger::StreamOnset,
            ..
        } => vec![NoteGridReadSource::FinalStream],
        _ => vec![],
    }
}
