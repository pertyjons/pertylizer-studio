//! Off-thread topology analysis only. No event expansion, source admission or VM.

use super::{NoteGrid, NoteGridOutput, NoteInput, NoteSignal};
use crate::{
    document::ProjectDocument,
    identity::{GraphId, NodeId, NoteId, PatternId},
};
use std::{cmp::Reverse, num::NonZeroU32};
mod storage;
use storage::{Link, NodeIndex, Workspace, push, reserve, virtual_read};
pub use storage::{NoteGridStorageBytes, NoteGridStorageQuote, PatternNoteGridStorageQuote};
use thiserror::Error;

macro_rules! capacity {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[must_use]
        pub struct $name(NonZeroU32);
        impl $name {
            pub const fn get(self) -> u32 {
                self.0.get()
            }
        }
        impl TryFrom<u32> for $name {
            type Error = NoteGridAnalysisError;
            fn try_from(value: u32) -> Result<Self, Self::Error> {
                NonZeroU32::new(value)
                    .map(Self)
                    .ok_or(NoteGridAnalysisError::ZeroCapacity)
            }
        }
    };
}
capacity!(GraphNodeCapacity);
capacity!(GraphEdgeCapacity);

/// Caller-owned analysis budgets, not persisted graph fields or a declaration
/// of event-rendering capacity. An event compiler needs separate admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteGridAnalysisLimits {
    pub nodes: GraphNodeCapacity,
    pub edges: GraphEdgeCapacity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct NoteGridAnalysis {
    graph: GraphId,
    processing_order: Vec<NodeId>,
    stream_spine: Vec<NodeId>,
    external_reads: Vec<NoteGridRead>,
    active_nodes: Vec<NodeId>,
    native_external_reads: Vec<NoteGridRead>,
    seeded_input: NoteGridSeedInput,
}
impl NoteGridAnalysis {
    pub const fn seeded_input(&self) -> NoteGridSeedInput {
        self.seeded_input
    }
    /// Original conservative whole-graph view inventory, retained for V1
    /// comparison. Use native_external_reads() for native preparation.
    pub fn external_reads(&self) -> &[NoteGridRead] {
        &self.external_reads
    }
    /// Selected terminal's complete drawn dependency closure, including scalar
    /// inputs, in deterministic topological order. Source output has none.
    pub fn active_nodes(&self) -> &[NodeId] {
        &self.active_nodes
    }

    /// Conservative native non-edge note/time views for the active topology.
    /// All drawn scalar ports participate, including Script inputs its bytecode
    /// might not read; this analysis does not specialize on program or events.
    /// Random context, identity and
    /// fixed Script coefficients are separate explicit preparation inputs.
    /// Source passthrough additionally requires seeded_input() == Required.
    pub fn native_external_reads(&self) -> &[NoteGridRead] {
        &self.native_external_reads
    }

    pub const fn graph(&self) -> GraphId {
        self.graph
    }
    pub fn processing_order(&self) -> &[NodeId] {
        &self.processing_order
    }
    /// Only nodes reaching the explicit terminal through note-stream links.
    /// An unconnected processor head receives seeded notes after articulation,
    /// ornaments and per-note probability; a generator head
    /// generates independently. Source output has an empty spine (pass-through).
    pub fn stream_spine(&self) -> &[NodeId] {
        &self.stream_spine
    }
}
/// Non-edge note/time view classification. Each inventory declares its scope
/// and execution profile; these labels are not sampled state or admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteGridReadSource {
    /// Undecorated authored source slice, distinct from the seeded event input.
    RawNotes,
    /// Caller-supplied input after note-scope graphs, ornaments and probability.
    SeededNotes,
    /// V1-oriented view; native Arpeggiator/strum use their actual input stream.
    UpstreamPitchView,
    FinalStream,
    Tempo,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteGridRead {
    pub node: NodeId,
    pub source: NoteGridReadSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteGridSeedInput {
    Required,
    Unused,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeededNoteSource {
    pub note: NoteId,
    pub note_graph: Option<GraphId>,
}
/// Pattern binding dependencies only. Per-note graph links are recorded, not
/// recursively executed or admitted; scope-specific event lowering is separate.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct PatternNoteGridAnalysis {
    pattern: PatternId,
    graph: Option<NoteGridAnalysis>,
    seeded_sources: Vec<SeededNoteSource>,
}
impl PatternNoteGridAnalysis {
    pub const fn pattern(&self) -> PatternId {
        self.pattern
    }
    pub const fn graph(&self) -> Option<&NoteGridAnalysis> {
        self.graph.as_ref()
    }
    pub fn seeded_sources(&self) -> &[SeededNoteSource] {
        &self.seeded_sources
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NoteGridAnalysisError {
    #[error("analysis capacity must be positive")]
    ZeroCapacity,
    #[error("graph {0} is not a root-pooled note graph")]
    NotNoteGraph(GraphId),
    #[error("pattern {0} is not declared")]
    MissingPattern(PatternId),
    #[error("selected output node {0} also has a note-stream successor")]
    OutputConsumed(NodeId),
    #[error("graph exceeds the declared analysis capacity")]
    Capacity,
    #[error("graph analysis encountered an undeclared node {0}")]
    MissingNode(NodeId),
    #[error("node {0} does not expose the requested input/output interface")]
    Port(NodeId),
    #[error("node {0} has more than one writer to the same input")]
    InputWriter(NodeId),
    #[error("node {0} has more than one note-stream successor")]
    StreamFanOut(NodeId),
    #[error("graph contains a directed dependency cycle")]
    Cycle,
    #[error("topology-analysis storage layout overflows")]
    StorageLayout,
    #[error("topology-analysis allocation refused for {0}")]
    StorageAllocation(&'static str),
    #[error("topology-analysis storage grant/capacity violated for {0}")]
    StorageCapacity(&'static str),
}
impl ProjectDocument {
    /// Construction peak and retained backing bounds, without allocation or
    /// graph execution. Headers and caller-created clones are separate owners.
    pub fn note_graph_storage_quote(
        &self,
        graph: GraphId,
        limits: NoteGridAnalysisLimits,
    ) -> Result<NoteGridStorageQuote, NoteGridAnalysisError> {
        let graph = self
            .data()
            .note_graphs
            .iter()
            .find(|candidate| candidate.id == graph)
            .ok_or(NoteGridAnalysisError::NotNoteGraph(graph))?;
        NoteGridStorageQuote::for_graph(graph, limits)
    }
    /// Conservatively includes all authored seeds even if analysis will find
    /// that the pattern generator does not consume them.
    pub fn pattern_note_graph_storage_quote(
        &self,
        pattern: PatternId,
        limits: NoteGridAnalysisLimits,
    ) -> Result<PatternNoteGridStorageQuote, NoteGridAnalysisError> {
        let pattern = self
            .data()
            .patterns
            .iter()
            .find(|candidate| candidate.id == pattern)
            .ok_or(NoteGridAnalysisError::MissingPattern(pattern))?;
        let graph = pattern
            .note_graph
            .map(|id| self.note_graph_storage_quote(id, limits))
            .transpose()?;
        PatternNoteGridStorageQuote::new(graph, pattern.notes.len())
    }
    pub fn analyze_pattern_note_graph(
        &self,
        pattern: PatternId,
        limits: NoteGridAnalysisLimits,
    ) -> Result<PatternNoteGridAnalysis, NoteGridAnalysisError> {
        let pattern = self
            .data()
            .patterns
            .iter()
            .find(|candidate| candidate.id == pattern)
            .ok_or(NoteGridAnalysisError::MissingPattern(pattern))?;
        let _quote = self.pattern_note_graph_storage_quote(pattern.id, limits)?;
        let graph = pattern
            .note_graph
            .map(|graph| self.analyze_note_graph(graph, limits))
            .transpose()?;
        let seeded_sources = if graph
            .as_ref()
            .is_none_or(|graph| graph.seeded_input() == NoteGridSeedInput::Required)
        {
            // Hidden authored notes may own active generators/lead-in figures;
            // source dependency collection never filters them by onset/length.
            let mut seeds = reserve(pattern.notes.len(), "pattern seeds")?;
            for note in &pattern.notes {
                push(
                    &mut seeds,
                    SeededNoteSource {
                        note: note.id,
                        note_graph: note.note_graph,
                    },
                    "pattern seeds",
                )?;
            }
            seeds
        } else {
            Vec::new()
        };
        Ok(PatternNoteGridAnalysis {
            pattern: pattern.id,
            graph,
            seeded_sources,
        })
    }

    pub fn analyze_note_graph(
        &self,
        graph: GraphId,
        limits: NoteGridAnalysisLimits,
    ) -> Result<NoteGridAnalysis, NoteGridAnalysisError> {
        let graph = self
            .data()
            .note_graphs
            .iter()
            .find(|candidate| candidate.id == graph)
            .ok_or(NoteGridAnalysisError::NotNoteGraph(graph))?;
        analyze(graph, limits)
    }
}
fn analyze(
    graph: &NoteGrid,
    limits: NoteGridAnalysisLimits,
) -> Result<NoteGridAnalysis, NoteGridAnalysisError> {
    let quote = NoteGridStorageQuote::for_graph(graph, limits)?;
    let mut work = Workspace::new(graph, quote)?;
    work.edges(graph)?;
    work.output(&graph.output)?;
    work.reads(graph)?;
    work.topological()?;
    let seeded = work.spine(&graph.output)?;
    work.active(&graph.output, seeded)?;
    Ok(work.finish(graph.id, seeded))
}

impl Workspace<'_> {
    fn edges(&mut self, graph: &NoteGrid) -> Result<(), NoteGridAnalysisError> {
        for (ordinal, edge) in graph.edges.iter().enumerate() {
            let from = self.index(edge.from)?;
            let to = self.index(edge.to)?;
            match (&edge.signal, &edge.input) {
                (NoteSignal::Notes, NoteInput::Notes) => {
                    if !self.node(from)?.config.stream_output() {
                        return Err(NoteGridAnalysisError::Port(edge.from));
                    }
                    if !self.node(to)?.config.stream_input() {
                        return Err(NoteGridAnalysisError::Port(edge.to));
                    }
                    if self.state(from)?.successor {
                        return Err(NoteGridAnalysisError::StreamFanOut(edge.from));
                    }
                    self.state_mut(from)?.successor = true;
                    self.state_mut(to)?.previous = Some(from);
                }
                (NoteSignal::Value | NoteSignal::Gate, NoteInput::Control(key)) => {
                    if !self.node(from)?.config.value_output() {
                        return Err(NoteGridAnalysisError::Port(edge.from));
                    }
                    if !self.node(to)?.config.control_input(key) {
                        return Err(NoteGridAnalysisError::Port(edge.to));
                    }
                }
                _ => return Err(NoteGridAnalysisError::Port(edge.to)),
            }
            let first = self
                .writers
                .partition_point(|key| (key.to, key.input) < (edge.to, &edge.input));
            if self
                .writers
                .get(first)
                .ok_or(NoteGridAnalysisError::StorageCapacity("writer index"))?
                .ordinal
                != ordinal
            {
                return Err(NoteGridAnalysisError::InputWriter(edge.to));
            }
            self.degree(to)?;
            push(&mut self.outgoing, Link { from, to }, "outgoing links")?;
            push(
                &mut self.predecessors,
                Link { from, to },
                "drawn predecessors",
            )?;
        }
        Ok(())
    }
    fn output(&self, output: &NoteGridOutput) -> Result<(), NoteGridAnalysisError> {
        if let NoteGridOutput::Node(id) = output {
            let index = self.index(*id)?;
            if !self.node(index)?.config.stream_output() {
                return Err(NoteGridAnalysisError::Port(*id));
            }
            if self.state(index)?.successor {
                return Err(NoteGridAnalysisError::OutputConsumed(*id));
            }
        }
        Ok(())
    }
    fn reads(&mut self, graph: &NoteGrid) -> Result<(), NoteGridAnalysisError> {
        for offset in 0..self.nodes.len() {
            let index = NodeIndex::at(offset);
            let id = self.node(index)?.id;
            let reads = self.node(index)?.config.external_reads();
            for &source in reads {
                push(
                    &mut self.external_reads,
                    NoteGridRead { node: id, source },
                    "legacy reads",
                )?;
                if virtual_read(source, &graph.output)
                    && let NoteGridOutput::Node(terminal) = graph.output
                {
                    let from = self.index(terminal)?;
                    self.degree(index)?;
                    push(
                        &mut self.outgoing,
                        Link { from, to: index },
                        "outgoing links",
                    )?;
                }
            }
        }
        self.outgoing
            .sort_unstable_by_key(|link| (link.from, link.to));
        self.predecessors
            .sort_unstable_by_key(|link| (link.to, link.from));
        Ok(())
    }
    fn topological(&mut self) -> Result<(), NoteGridAnalysisError> {
        for offset in 0..self.nodes.len() {
            let index = NodeIndex::at(offset);
            if self.state(index)?.degree == 0 {
                self.ready(index)?;
            }
        }
        while let Some(Reverse(index)) = self.ready.pop() {
            let id = self.node(index)?.id;
            push(&mut self.processing_order, id, "processing order")?;
            let start = self.outgoing.partition_point(|link| link.from < index);
            let end = self.outgoing.partition_point(|link| link.from <= index);
            for offset in start..end {
                let to = self
                    .outgoing
                    .get(offset)
                    .ok_or(NoteGridAnalysisError::StorageCapacity("outgoing index"))?
                    .to;
                let state = self.state_mut(to)?;
                state.degree = state
                    .degree
                    .checked_sub(1)
                    .ok_or(NoteGridAnalysisError::Cycle)?;
                if state.degree == 0 {
                    self.ready(to)?;
                }
            }
        }
        if self.processing_order.len() != self.nodes.len() {
            return Err(NoteGridAnalysisError::Cycle);
        }
        Ok(())
    }
    fn spine(
        &mut self,
        output: &NoteGridOutput,
    ) -> Result<NoteGridSeedInput, NoteGridAnalysisError> {
        if let NoteGridOutput::Node(id) = output {
            let mut index = self.index(*id)?;
            loop {
                let id = self.node(index)?.id;
                push(&mut self.stream_spine, id, "stream spine")?;
                let Some(previous) = self.state(index)?.previous else {
                    break;
                };
                index = previous;
            }
            self.stream_spine.reverse();
        }
        let head = self.stream_spine.first().copied();
        let seeded = matches!(output, NoteGridOutput::Source)
            || head
                .map(|id| {
                    self.index(id)
                        .and_then(|index| self.node(index))
                        .map(|node| node.config.stream_input())
                })
                .transpose()?
                .unwrap_or(false);
        if seeded {
            if let Some(node) = head {
                push(
                    &mut self.external_reads,
                    NoteGridRead {
                        node,
                        source: NoteGridReadSource::SeededNotes,
                    },
                    "legacy reads",
                )?;
            }
            Ok(NoteGridSeedInput::Required)
        } else {
            Ok(NoteGridSeedInput::Unused)
        }
    }
    fn active(
        &mut self,
        output: &NoteGridOutput,
        seeded: NoteGridSeedInput,
    ) -> Result<(), NoteGridAnalysisError> {
        if let NoteGridOutput::Node(id) = output {
            self.enqueue_active(self.index(*id)?)?;
        }
        while let Some(index) = self.pending.pop() {
            let start = self.predecessors.partition_point(|link| link.to < index);
            let end = self.predecessors.partition_point(|link| link.to <= index);
            for offset in start..end {
                let from = self
                    .predecessors
                    .get(offset)
                    .ok_or(NoteGridAnalysisError::StorageCapacity("predecessor index"))?
                    .from;
                self.enqueue_active(from)?;
            }
        }
        for offset in 0..self.processing_order.len() {
            let id = *self
                .processing_order
                .get(offset)
                .ok_or(NoteGridAnalysisError::StorageCapacity("processing index"))?;
            let index = self.index(id)?;
            if !self.state(index)?.active {
                continue;
            }
            push(&mut self.active_nodes, id, "active nodes")?;
            for &source in self.node(index)?.config.native_external_reads() {
                push(
                    &mut self.native_external_reads,
                    NoteGridRead { node: id, source },
                    "native reads",
                )?;
            }
        }
        if seeded == NoteGridSeedInput::Required
            && let Some(&node) = self.stream_spine.first()
        {
            push(
                &mut self.native_external_reads,
                NoteGridRead {
                    node,
                    source: NoteGridReadSource::SeededNotes,
                },
                "native reads",
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod original;

#[cfg(test)]
mod tests;

/// Check a proposed connection against the same rules as a captured graph.
pub(crate) fn check_topology(graph: &NoteGrid) -> Result<(), NoteGridAnalysisError> {
    let capacity = |count: usize| {
        u32::try_from(count.max(1)).map_err(|_| NoteGridAnalysisError::StorageLayout)
    };
    let _analysis = analyze(
        graph,
        NoteGridAnalysisLimits {
            nodes: capacity(graph.nodes.len())?.try_into()?,
            edges: capacity(graph.edges.len())?.try_into()?,
        },
    )?;
    Ok(())
}
