//! Refusals from complete document validation.
use super::*;

#[derive(Debug, Error)]
pub enum DocumentError {
    #[error("invalid parameter reference at {field} on {owner:?}: {cause}")]
    ParameterReference {
        field: &'static str,
        owner: TargetOwner,
        #[source]
        cause: crate::parameter_reference::ParameterReferenceError,
    },
    #[error("Mod Grid tap node {node} requires an instrument track, but {track} has another role")]
    ModGridTapRole {
        node: crate::identity::NodeId,
        track: TrackId,
    },
    #[error("Script {owner} has an invalid retained binding: {cause}")]
    ScriptBinding {
        owner: crate::identity::NodeId,
        #[source]
        cause: crate::script_bindings::ScriptBindingError,
    },
    #[error("document identity census failed: {0}")]
    Identity(#[from] IdentityTableError),
    #[error("invalid reference at {field}: {error}")]
    Reference {
        field: &'static str,
        #[source]
        error: IdentityTableError,
    },
    #[error("pattern validation failed: {0}")]
    Pattern(#[from] crate::patterns::PatternError),
    #[error("saved Note Grid data failed validation: {0}")]
    NoteGrid(#[from] crate::note_grid::NoteGridDataError),
    #[error("timeline validation failed: {0}")]
    Timeline(#[from] crate::timeline::TimelineError),
    #[error("transport validation failed: {0}")]
    Transport(#[from] crate::transport::TransportError),
    #[error("sample validation failed: {0}")]
    Sampling(#[from] SamplingError),
    #[error("automation validation failed: {0}")]
    Automation(#[from] AutomationError),
    #[error("send target {0} must be a return bus, not the master")]
    SendRole(BusId),
    #[error("ordered insert list does not name each channel graph node exactly once")]
    InsertOrder,
    #[error("effect order for graph {graph} omits node {node}")]
    MissingOrderedEffect {
        graph: GraphId,
        node: crate::identity::NodeId,
    },
    #[error("source {source_entity:?} has more than one send to bus {target}")]
    DuplicateSend {
        source_entity: EntityIdentity,
        target: BusId,
    },
    #[error("more than one editor layout declares intent for graph {0}")]
    DuplicateGraphLayout(crate::identity::GraphId),
    #[error("editor scope instrument {0} is not declared")]
    EditorInstrumentMissing(InstrumentId),
    #[error("editor node {node:?} must be owned directly by one of {graphs:?}")]
    EditorNodeScope {
        node: EntityIdentity,
        graphs: Vec<GraphId>,
    },
    #[error("group membership or exposed-port endpoints are repeated")]
    DuplicateGroupReference,
    #[error("node {0} belongs to more than one editor group")]
    GroupMembershipConflict(crate::identity::NodeId),
    #[error("exposed port node {node} is not a member of group {group}")]
    ExposedPortNotMember {
        group: crate::identity::GroupId,
        node: crate::identity::NodeId,
    },
    #[error("editor layout contains repeated node positions")]
    DuplicateNodeLayout,
    #[error("editor row grid exceeds musical-time integer capacity")]
    EditorGridOverflow,
    #[error("more than one editor voice lane is assigned to the same note")]
    DuplicateNoteLane,
    #[error("reference at {field} requires a Note Grid, but {target:?} has another role")]
    GraphRole {
        field: &'static str,
        target: EntityIdentity,
    },
    #[error("reference at {field} requires a DSP node, but {target:?} has another role")]
    NodeRole {
        field: &'static str,
        target: EntityIdentity,
    },
}
