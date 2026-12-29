//! Working tables of the topology analysis.
use super::super::{NoteGridNode, NoteInput};
use super::*;
use std::{cmp::Reverse, collections::BinaryHeap};

pub(super) fn virtual_read(read: NoteGridReadSource, output: &NoteGridOutput) -> bool {
    read == NoteGridReadSource::FinalStream && matches!(output, NoteGridOutput::Node(_))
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
    pub(super) fn new(graph: &'a NoteGrid) -> Self {
        let mut nodes: Vec<_> = graph.nodes.iter().collect();
        nodes.sort_unstable_by_key(|node| node.id);
        let mut writers: Vec<_> = graph
            .edges
            .iter()
            .enumerate()
            .map(|(ordinal, edge)| WriterKey {
                to: edge.to,
                input: &edge.input,
                ordinal,
            })
            .collect();
        writers.sort_unstable_by_key(|key| (key.to, key.input, key.ordinal));
        Self {
            states: nodes.iter().map(|_| NodeState::default()).collect(),
            nodes,
            writers,
            outgoing: Vec::new(),
            predecessors: Vec::new(),
            ready: BinaryHeap::new(),
            pending: Vec::new(),
            processing_order: Vec::new(),
            stream_spine: Vec::new(),
            external_reads: Vec::new(),
            active_nodes: Vec::new(),
            native_external_reads: Vec::new(),
        }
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
            .ok_or(NoteGridAnalysisError::Lookup("node index"))
    }
    pub(super) fn state(&self, index: NodeIndex) -> Result<&NodeState, NoteGridAnalysisError> {
        self.states
            .get(index.get())
            .ok_or(NoteGridAnalysisError::Lookup("state index"))
    }
    pub(super) fn state_mut(
        &mut self,
        index: NodeIndex,
    ) -> Result<&mut NodeState, NoteGridAnalysisError> {
        self.states
            .get_mut(index.get())
            .ok_or(NoteGridAnalysisError::Lookup("state index"))
    }
    pub(super) fn degree(&mut self, index: NodeIndex) -> Result<(), NoteGridAnalysisError> {
        self.state_mut(index)?.degree += 1;
        Ok(())
    }
    pub(super) fn enqueue_active(&mut self, index: NodeIndex) -> Result<(), NoteGridAnalysisError> {
        if !self.state(index)?.active {
            self.state_mut(index)?.active = true;
            self.pending.push(index);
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
