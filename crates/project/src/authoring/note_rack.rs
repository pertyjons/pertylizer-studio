//! Snapshot-qualified preparation of a linear canonical Note Grid rack.
//! This does not parse V1 input or qualify conversion, source admission or audio.

use thiserror::Error;

use super::{
    AllocationAuthority,
    revision::{DocumentRevisionOwner, ExpectedRevision, PreparedDocumentSnapshot, RevisionError},
};
use crate::{
    identity::{AllocationError, GraphId, NodeId, PatternId},
    note_grid::{
        NoteGrid, NoteGridAnalysisError, NoteGridAnalysisLimits, NoteGridConfig, NoteGridEdge,
        NoteGridNode, NoteGridOutput, NoteInput, NoteSignal,
    },
    values::ProjectColor,
};

/// Zero-based position in this request's authored sequence, never a node identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteRackPosition(usize);
impl NoteRackPosition {
    pub const fn get(self) -> usize {
        self.0
    }
}

/// Caller-owned input; only the four rack processors are accepted by preparation.
/// The complete NoteGrid vocabulary remains available for ordinary graph editing.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct NoteRackStage {
    pub description: String,
    pub config: NoteGridConfig,
}

/// Operation input, not a persisted parallel rack representation or wire format.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct NoteRackDraft {
    pub name: String,
    pub description: String,
    pub color: Option<ProjectColor>,
    pub stages: Vec<NoteRackStage>,
}

#[derive(Debug, Error)]
pub enum NoteRackError {
    #[error("note-rack preparation failed: {0}")]
    Revision(#[source] Box<RevisionError>),
    #[error("pattern {0} is not declared")]
    MissingPattern(PatternId),
    #[error("pattern {pattern} already binds note graph {graph}")]
    ExistingGraph { pattern: PatternId, graph: GraphId },
    #[error("stage {position:?} is not one of the four rack processor kinds")]
    UnsupportedProcessor { position: NoteRackPosition },
    #[error("cannot allocate note-rack identities: {0}")]
    Allocation(#[from] AllocationError),
    #[error("note-rack graph analysis failed: {0}")]
    Analysis(#[from] NoteGridAnalysisError),
}

impl DocumentRevisionOwner {
    /// Prepare a fresh note graph and bind it to an unbound pattern atomically.
    /// An empty rack is an explicit named Source graph. Admission limits here
    /// bound graph preparation only; they promise no event-rendering capacity.
    /// The pattern identity is interpreted in the expected revision's namespace.
    pub fn prepare_pattern_note_rack(
        &self,
        expected: ExpectedRevision,
        pattern: PatternId,
        draft: NoteRackDraft,
        limits: NoteGridAnalysisLimits,
    ) -> Result<PreparedDocumentSnapshot, NoteRackError> {
        self.check_expected(expected).map_err(revision_error)?;
        let captured = self.snapshot();
        let mut candidate = captured.document().candidate();
        let selected = candidate
            .patterns
            .iter_mut()
            .find(|selected| selected.id == pattern)
            .ok_or(NoteRackError::MissingPattern(pattern))?;
        if let Some(graph) = selected.note_graph {
            return Err(NoteRackError::ExistingGraph { pattern, graph });
        }
        validate_draft(&draft, limits)?;
        // This private allocation lifetime starts at the exact captured revision's
        // retained floor. Only owner.commit can publish its prospective record.
        let authority = AllocationAuthority::open(candidate.allocation.clone());
        let mut batch = authority.begin();
        let graph_id = batch.allocate()?;
        let mut graph = NoteGrid {
            id: graph_id,
            name: draft.name,
            description: draft.description,
            color: draft.color,
            nodes: Vec::with_capacity(draft.stages.len()),
            edges: Vec::with_capacity(draft.stages.len().saturating_sub(1)),
            output: NoteGridOutput::Source,
        };
        let mut previous: Option<NodeId> = None;
        for stage in draft.stages {
            let node = batch.allocate()?;
            if let Some(from) = previous {
                graph.edges.push(NoteGridEdge {
                    id: batch.allocate()?,
                    from,
                    to: node,
                    signal: NoteSignal::Notes,
                    input: NoteInput::Notes,
                });
            }
            graph.nodes.push(NoteGridNode {
                id: node,
                description: stage.description,
                config: stage.config,
            });
            previous = Some(node);
        }
        if let Some(terminal) = previous {
            graph.output = NoteGridOutput::Node(terminal);
        }
        selected.note_graph = Some(graph_id);
        candidate.note_graphs.push(graph);
        candidate.allocation = batch.candidate_snapshot(&authority)?;
        let prepared = self
            .prepare(expected, candidate, captured.assets().clone())
            .map_err(revision_error)?;
        // Validate topology now; execution preparation will derive its own report
        // from whichever immutable snapshot is actually committed and captured.
        let _checked_topology = prepared.candidate().analyze_note_graph(graph_id, limits)?;
        Ok(prepared)
    }
}

fn revision_error(error: RevisionError) -> NoteRackError {
    NoteRackError::Revision(Box::new(error))
}
fn validate_draft(
    draft: &NoteRackDraft,
    limits: NoteGridAnalysisLimits,
) -> Result<(), NoteRackError> {
    let nodes = u64::try_from(draft.stages.len()).map_err(|_| NoteGridAnalysisError::Capacity)?;
    let edges = nodes.saturating_sub(1);
    if nodes > u64::from(limits.nodes.get()) || edges > u64::from(limits.edges.get()) {
        return Err(NoteGridAnalysisError::Capacity.into());
    }
    for (position, stage) in draft.stages.iter().enumerate() {
        let accepted = match &stage.config {
            NoteGridConfig::ScaleQuantize { .. }
            | NoteGridConfig::Chord { .. }
            | NoteGridConfig::Arpeggiator(_)
            | NoteGridConfig::Humanize { .. } => true,
            NoteGridConfig::Euclidean { .. }
            | NoteGridConfig::ProbabilityGate { .. }
            | NoteGridConfig::NoteLfo { .. }
            | NoteGridConfig::StepLfo { .. }
            | NoteGridConfig::Envelope { .. }
            | NoteGridConfig::Script { .. }
            | NoteGridConfig::Delay { .. }
            | NoteGridConfig::Ratchet { .. } => false,
        };
        if !accepted {
            return Err(NoteRackError::UnsupportedProcessor {
                position: NoteRackPosition(position),
            });
        }
    }
    Ok(())
}
