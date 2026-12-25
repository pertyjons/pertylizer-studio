//! Refusals from each family of note transforms.
use super::*;

#[derive(Debug, Clone, PartialEq, Error)]
pub enum NoteTransformError {
    #[error("note preparation storage layout overflows")]
    StorageLayout,
    #[error("note preparation storage allocation refused for {0}")]
    StorageAllocation(&'static str),
    #[error("note preparation storage grant/capacity violated for {0}")]
    StorageCapacity(&'static str),
    #[error("transform placement is missing or is not a pattern placement")]
    Placement,
    #[error("transform pattern is missing")]
    Pattern,
    #[error("source material is missing authored note {note:?}")]
    SourcePartition { note: NoteId },
    #[error("source preparation failed: {0}")]
    Sources(#[from] NoteSourceError),
    #[error("graph analysis failed: {0}")]
    Analysis(#[from] NoteGridAnalysisError),
    #[error("graph {graph:?} node {node:?} has no qualified deterministic transform")]
    Unsupported { graph: GraphId, node: NodeId },
    #[error("node {node:?} requires {required:?} branches, capacity is {capacity:?}")]
    FanOut {
        node: NodeId,
        required: NoteMaterialCount,
        capacity: NoteMaterialCount,
    },
    #[error("stage {node:?} requires {required:?} material records, capacity is {capacity:?}")]
    Material {
        node: Option<NodeId>,
        required: NoteMaterialCount,
        capacity: NoteMaterialCount,
    },
    #[error("stage {node:?} exceeds transform work capacity {capacity:?}")]
    Work {
        node: Option<NodeId>,
        capacity: NoteTransformWork,
    },
    #[error("node {node:?} produces a pitch outside MIDI range for {origin:?}")]
    Pitch { node: NodeId, origin: NoteOrigin },
    #[error("node {node:?} produces an unrepresentable onset or velocity")]
    Arithmetic { node: NodeId },
    #[error("node {node:?} occurrence is invalid: {cause}")]
    Occurrence {
        node: NodeId,
        #[source]
        cause: OccurrenceError,
    },
}

#[derive(Debug)]
pub(crate) enum ExecutionError {
    Script {
        graph: GraphId,
        node: NodeId,
        cause: NoteScriptError,
    },
    Transform(NoteTransformError),
    Arpeggiator {
        node: NodeId,
        cause: ArpeggiatorError,
    },
}
impl ExecutionError {
    pub(super) fn into_transform(self) -> NoteTransformError {
        match self {
            Self::Transform(error) => error,
            Self::Script { node, .. } => NoteTransformError::Arithmetic { node },
            // Legacy entry points never enable Arpeggiator execution. Preserve
            // their exhaustive error families even if that invariant is broken.
            Self::Arpeggiator { node, .. } => NoteTransformError::Arithmetic { node },
        }
    }
}
impl From<NoteTransformError> for ExecutionError {
    fn from(value: NoteTransformError) -> Self {
        Self::Transform(value)
    }
}
impl From<NoteSourceError> for ExecutionError {
    fn from(value: NoteSourceError) -> Self {
        Self::Transform(value.into())
    }
}
impl From<NoteGridAnalysisError> for ExecutionError {
    fn from(value: NoteGridAnalysisError) -> Self {
        Self::Transform(value.into())
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum ArpeggiatedNoteTransformError {
    #[error("arpeggiator input preparation failed: {0}")]
    Input(#[from] ControlledNoteTransformError),
    #[error("arpeggiator placement clock failed: {0}")]
    Clock(#[from] PlacementNoteClockError),
    #[error("note transformation failed: {0}")]
    Transform(#[from] NoteTransformError),
    #[error("arpeggiator node {node:?} failed: {cause}")]
    Arpeggiator {
        node: NodeId,
        #[source]
        cause: ArpeggiatorError,
    },
}
impl From<ExecutionError> for ArpeggiatedNoteTransformError {
    fn from(value: ExecutionError) -> Self {
        match value {
            ExecutionError::Transform(error) => Self::Transform(error),
            ExecutionError::Script { node, .. } => {
                Self::Transform(NoteTransformError::Arithmetic { node })
            }
            ExecutionError::Arpeggiator { node, cause } => Self::Arpeggiator { node, cause },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum ScriptedNoteTransformError {
    #[error("scripted preparation requires an explicit authored project seed")]
    MissingProjectSeed,
    #[error("scripted transformation failed: {0}")]
    Transform(#[from] NoteTransformError),
    #[error("scripted control preparation failed: {0}")]
    Control(#[from] NoteControlError),
    #[error("scripted placement clock failed: {0}")]
    Clock(#[from] PlacementNoteClockError),
    #[error("arpeggiator node {node:?} failed: {cause}")]
    Arpeggiator {
        node: NodeId,
        #[source]
        cause: ArpeggiatorError,
    },
    #[error("graph {graph:?} Script node {node:?} failed: {cause}")]
    Script {
        graph: GraphId,
        node: NodeId,
        #[source]
        cause: NoteScriptError,
    },
}
impl From<ControlledNoteTransformError> for ScriptedNoteTransformError {
    fn from(value: ControlledNoteTransformError) -> Self {
        match value {
            ControlledNoteTransformError::MissingProjectSeed => Self::MissingProjectSeed,
            ControlledNoteTransformError::Transform(error) => Self::Transform(error),
            ControlledNoteTransformError::Control(error) => Self::Control(error),
        }
    }
}
impl From<ExecutionError> for ScriptedNoteTransformError {
    fn from(value: ExecutionError) -> Self {
        match value {
            ExecutionError::Script { graph, node, cause } => Self::Script { graph, node, cause },
            ExecutionError::Transform(error) => Self::Transform(error),
            ExecutionError::Arpeggiator { node, cause } => Self::Arpeggiator { node, cause },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum ControlledNoteTransformError {
    #[error("controlled note preparation requires an explicit authored project seed")]
    MissingProjectSeed,
    #[error("controlled note preparation failed: {0}")]
    Transform(#[from] NoteTransformError),
    #[error("control preparation failed: {0}")]
    Control(#[from] NoteControlError),
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum SeededNoteTransformError {
    #[error("seeded note preparation requires an explicit authored project seed")]
    MissingProjectSeed,
    #[error("seeded note preparation failed: {0}")]
    Transform(#[from] NoteTransformError),
}
