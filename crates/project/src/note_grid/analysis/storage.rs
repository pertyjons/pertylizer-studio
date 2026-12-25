//! All topology-analysis heap backings, counted before construction. These are
//! computed payload bounds, not a recording/runtime entitlement or RSS estimate.
use super::super::{NoteGridNode, NoteInput};
use super::*;
use std::{alloc::Layout, cmp::Reverse, collections::BinaryHeap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NoteGridStorageBytes(u64);
impl NoteGridStorageBytes {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    fn add(self, other: Self) -> Result<Self, NoteGridAnalysisError> {
        self.0
            .checked_add(other.0)
            .map(Self)
            .ok_or(NoteGridAnalysisError::StorageLayout)
    }
}
fn bytes<T>(count: usize) -> Result<NoteGridStorageBytes, NoteGridAnalysisError> {
    let layout = Layout::array::<T>(count).map_err(|_| NoteGridAnalysisError::StorageLayout)?;
    u64::try_from(layout.size())
        .map(NoteGridStorageBytes)
        .map_err(|_| NoteGridAnalysisError::StorageLayout)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteGridStorageQuote {
    nodes: usize,
    edges: usize,
    outgoing: usize,
    legacy_reads: usize,
    native_reads: usize,
    peak: NoteGridStorageBytes,
    retained: NoteGridStorageBytes,
}
impl NoteGridStorageQuote {
    pub const fn peak_backing_bytes(self) -> NoteGridStorageBytes {
        self.peak
    }
    pub const fn retained_backing_bytes(self) -> NoteGridStorageBytes {
        self.retained
    }
    pub(super) fn for_graph(
        graph: &NoteGrid,
        limits: NoteGridAnalysisLimits,
    ) -> Result<Self, NoteGridAnalysisError> {
        if u64::try_from(graph.nodes.len()).map_err(|_| NoteGridAnalysisError::Capacity)?
            > u64::from(limits.nodes.get())
            || u64::try_from(graph.edges.len()).map_err(|_| NoteGridAnalysisError::Capacity)?
                > u64::from(limits.edges.get())
        {
            return Err(NoteGridAnalysisError::Capacity);
        }
        let mut legacy = usize::from(matches!(graph.output, NoteGridOutput::Node(_)));
        let mut native = legacy;
        let mut outgoing = graph.edges.len();
        for node in &graph.nodes {
            legacy = add(legacy, node.config.external_reads().len())?;
            native = add(native, node.config.native_external_reads().len())?;
            for &read in node.config.external_reads() {
                outgoing = add(outgoing, usize::from(virtual_read(read, &graph.output)))?;
            }
        }
        let n = graph.nodes.len();
        let m = graph.edges.len();
        let mut retained = bytes::<NodeId>(n)?;
        retained = retained
            .add(bytes::<NodeId>(n)?)?
            .add(bytes::<NodeId>(n)?)?
            .add(bytes::<NoteGridRead>(legacy)?)?
            .add(bytes::<NoteGridRead>(native)?)?;
        let peak = retained
            .add(bytes::<&NoteGridNode>(n)?)?
            .add(bytes::<NodeState>(n)?)?
            .add(bytes::<WriterKey<'_>>(m)?)?
            .add(bytes::<Link>(outgoing)?)?
            .add(bytes::<Link>(m)?)?
            .add(bytes::<Reverse<NodeIndex>>(n)?)?
            .add(bytes::<NodeIndex>(n)?)?;
        Ok(Self {
            nodes: n,
            edges: m,
            outgoing,
            legacy_reads: legacy,
            native_reads: native,
            peak,
            retained,
        })
    }
}
fn add(a: usize, b: usize) -> Result<usize, NoteGridAnalysisError> {
    a.checked_add(b).ok_or(NoteGridAnalysisError::StorageLayout)
}
pub(super) fn virtual_read(read: NoteGridReadSource, output: &NoteGridOutput) -> bool {
    read == NoteGridReadSource::FinalStream && matches!(output, NoteGridOutput::Node(_))
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PatternNoteGridStorageQuote {
    peak: NoteGridStorageBytes,
    retained: NoteGridStorageBytes,
}
impl PatternNoteGridStorageQuote {
    pub const fn peak_backing_bytes(self) -> NoteGridStorageBytes {
        self.peak
    }
    pub const fn retained_backing_bytes(self) -> NoteGridStorageBytes {
        self.retained
    }
    pub(super) fn new(
        graph: Option<NoteGridStorageQuote>,
        seeds: usize,
    ) -> Result<Self, NoteGridAnalysisError> {
        let seeds = bytes::<SeededNoteSource>(seeds)?;
        Ok(Self {
            peak: seeds.add(graph.map_or(
                NoteGridStorageBytes(0),
                NoteGridStorageQuote::peak_backing_bytes,
            ))?,
            retained: seeds.add(graph.map_or(
                NoteGridStorageBytes(0),
                NoteGridStorageQuote::retained_backing_bytes,
            ))?,
        })
    }
}
impl NoteGridAnalysis {
    /// Actual retained capacities only; construction scratch and inline headers
    /// are separate. Cloning an analysis creates separately accountable owners.
    pub fn backing_bytes(&self) -> Result<NoteGridStorageBytes, NoteGridAnalysisError> {
        bytes::<NodeId>(self.processing_order.capacity())?
            .add(bytes::<NodeId>(self.stream_spine.capacity())?)?
            .add(bytes::<NodeId>(self.active_nodes.capacity())?)?
            .add(bytes::<NoteGridRead>(self.external_reads.capacity())?)?
            .add(bytes::<NoteGridRead>(
                self.native_external_reads.capacity(),
            )?)
    }
}
impl PatternNoteGridAnalysis {
    pub fn backing_bytes(&self) -> Result<NoteGridStorageBytes, NoteGridAnalysisError> {
        bytes::<SeededNoteSource>(self.seeded_sources.capacity())?.add(
            self.graph
                .as_ref()
                .map(NoteGridAnalysis::backing_bytes)
                .transpose()?
                .unwrap_or(NoteGridStorageBytes(0)),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub(super) struct NodeIndex(usize);
impl NodeIndex {
    pub(super) const fn at(offset: usize) -> Self {
        Self(offset)
    }
    pub(super) const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Default)]
pub(super) struct NodeState {
    pub(super) degree: usize,
    pub(super) previous: Option<NodeIndex>,
    pub(super) successor: bool,
    pub(super) active: bool,
}
#[derive(Debug, Clone, Copy)]
pub(super) struct Link {
    pub(super) from: NodeIndex,
    pub(super) to: NodeIndex,
}
#[derive(Debug)]
pub(super) struct WriterKey<'a> {
    pub(super) to: NodeId,
    pub(super) input: &'a NoteInput,
    pub(super) ordinal: usize,
}

pub(super) fn reserve<T>(
    count: usize,
    name: &'static str,
) -> Result<Vec<T>, NoteGridAnalysisError> {
    reserve_with(count, name, |buffer, count| buffer.try_reserve_exact(count))
}
fn reserve_with<T>(
    count: usize,
    name: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<Vec<T>, NoteGridAnalysisError> {
    let _layout = bytes::<T>(count)?;
    let mut buffer = Vec::new();
    allocate(&mut buffer, count).map_err(|_| NoteGridAnalysisError::StorageAllocation(name))?;
    check_grant(buffer.len(), buffer.capacity(), count, name)?;
    Ok(buffer)
}
fn check_grant(
    len: usize,
    capacity: usize,
    count: usize,
    name: &'static str,
) -> Result<(), NoteGridAnalysisError> {
    if len != 0 || capacity != count {
        return Err(NoteGridAnalysisError::StorageCapacity(name));
    }
    Ok(())
}
pub(super) fn push<T>(
    buffer: &mut Vec<T>,
    value: T,
    name: &'static str,
) -> Result<(), NoteGridAnalysisError> {
    if buffer.len() == buffer.capacity() {
        return Err(NoteGridAnalysisError::StorageCapacity(name));
    }
    buffer.push(value);
    Ok(())
}

pub(super) struct Workspace<'a> {
    pub(super) nodes: Vec<&'a NoteGridNode>,
    pub(super) states: Vec<NodeState>,
    pub(super) writers: Vec<WriterKey<'a>>,
    pub(super) outgoing: Vec<Link>,
    pub(super) predecessors: Vec<Link>,
    pub(super) ready: BinaryHeap<Reverse<NodeIndex>>,
    pub(super) pending: Vec<NodeIndex>,
    pub(super) processing_order: Vec<NodeId>,
    pub(super) stream_spine: Vec<NodeId>,
    pub(super) external_reads: Vec<NoteGridRead>,
    pub(super) active_nodes: Vec<NodeId>,
    pub(super) native_external_reads: Vec<NoteGridRead>,
}
impl<'a> Workspace<'a> {
    pub(super) fn new(
        graph: &'a NoteGrid,
        quote: NoteGridStorageQuote,
    ) -> Result<Self, NoteGridAnalysisError> {
        let n = quote.nodes;
        let mut ready = BinaryHeap::new();
        ready
            .try_reserve_exact(n)
            .map_err(|_| NoteGridAnalysisError::StorageAllocation("ready heap"))?;
        check_grant(ready.len(), ready.capacity(), n, "ready heap")?;
        let mut this = Self {
            nodes: reserve(n, "nodes")?,
            states: reserve(n, "node states")?,
            writers: reserve(quote.edges, "writer keys")?,
            outgoing: reserve(quote.outgoing, "outgoing links")?,
            predecessors: reserve(quote.edges, "drawn predecessors")?,
            ready,
            pending: reserve(n, "active stack")?,
            processing_order: reserve(n, "processing order")?,
            stream_spine: reserve(n, "stream spine")?,
            active_nodes: reserve(n, "active nodes")?,
            external_reads: reserve(quote.legacy_reads, "legacy reads")?,
            native_external_reads: reserve(quote.native_reads, "native reads")?,
        };
        for node in &graph.nodes {
            push(&mut this.nodes, node, "nodes")?;
            push(&mut this.states, NodeState::default(), "node states")?;
        }
        this.nodes.sort_unstable_by_key(|node| node.id);
        for (ordinal, edge) in graph.edges.iter().enumerate() {
            push(
                &mut this.writers,
                WriterKey {
                    to: edge.to,
                    input: &edge.input,
                    ordinal,
                },
                "writer keys",
            )?;
        }
        this.writers
            .sort_unstable_by(|a, b| (a.to, a.input, a.ordinal).cmp(&(b.to, b.input, b.ordinal)));
        Ok(this)
    }
    pub(super) fn index(&self, id: NodeId) -> Result<NodeIndex, NoteGridAnalysisError> {
        self.nodes
            .binary_search_by_key(&id, |node| node.id)
            .map(NodeIndex)
            .map_err(|_| NoteGridAnalysisError::MissingNode(id))
    }
    pub(super) fn node(&self, index: NodeIndex) -> Result<&NoteGridNode, NoteGridAnalysisError> {
        self.nodes
            .get(index.get())
            .copied()
            .ok_or(NoteGridAnalysisError::StorageCapacity("node index"))
    }
    pub(super) fn state(&self, index: NodeIndex) -> Result<&NodeState, NoteGridAnalysisError> {
        self.states
            .get(index.get())
            .ok_or(NoteGridAnalysisError::StorageCapacity("state index"))
    }
    pub(super) fn state_mut(
        &mut self,
        index: NodeIndex,
    ) -> Result<&mut NodeState, NoteGridAnalysisError> {
        self.states
            .get_mut(index.get())
            .ok_or(NoteGridAnalysisError::StorageCapacity("state index"))
    }
    pub(super) fn ready(&mut self, index: NodeIndex) -> Result<(), NoteGridAnalysisError> {
        if self.ready.len() == self.ready.capacity() {
            return Err(NoteGridAnalysisError::StorageCapacity("ready heap"));
        }
        self.ready.push(Reverse(index));
        Ok(())
    }
    pub(super) fn degree(&mut self, index: NodeIndex) -> Result<(), NoteGridAnalysisError> {
        let state = self.state_mut(index)?;
        state.degree = state
            .degree
            .checked_add(1)
            .ok_or(NoteGridAnalysisError::StorageLayout)?;
        Ok(())
    }
    pub(super) fn enqueue_active(&mut self, index: NodeIndex) -> Result<(), NoteGridAnalysisError> {
        if !self.state(index)?.active {
            self.state_mut(index)?.active = true;
            push(&mut self.pending, index, "active stack")?;
        }
        Ok(())
    }
    pub(super) fn finish(
        self,
        graph: GraphId,
        seeded_input: NoteGridSeedInput,
    ) -> NoteGridAnalysis {
        NoteGridAnalysis {
            graph,
            processing_order: self.processing_order,
            stream_spine: self.stream_spine,
            external_reads: self.external_reads,
            active_nodes: self.active_nodes,
            native_external_reads: self.native_external_reads,
            seeded_input,
        }
    }
}

#[cfg(test)]
mod tests;
