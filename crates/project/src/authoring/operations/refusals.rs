//! Translate refused edits into operation diagnostics.
use super::*;

// An exhaustive vocabulary of directly editable records. New entity kinds
// require defining their comparison and compile effect rather than falling
// through a catch-all that can silently discard a real edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum EditedEntity {
    ProjectEditor,
    Song,
    Seed,
    Group(crate::identity::GroupId),
    Track(TrackId),
    Placement(PlacementId),
    Node(NodeId),
    Graph(GraphId),
    Edge(EdgeId),
    Lane(AutomationLaneId),
    Note(NoteId),
    Pattern(PatternId),
    Clip(ClipId),
    Instrument(InstrumentId),
    Patch(PatchId),
    Channel(ChannelId),
    Bus(BusId),
    Layout(crate::identity::EditorLayoutId),
    Sample(crate::identity::SampleId),
    SampleMap(crate::identity::SampleMapId),
    SampleZone(crate::identity::SampleZoneId),
}
impl EditedEntity {
    pub(super) fn reference(self) -> AffectedReference {
        match self {
            Self::Song => return AffectedReference::Song,
            Self::Seed => return AffectedReference::Seed,
            _ => {}
        }
        match self.entity() {
            Some(entity) => AffectedReference::Entity(entity),
            None => AffectedReference::ProjectEditor,
        }
    }
    pub(super) fn entity(self) -> Option<EntityIdentity> {
        Some(match self {
            Self::ProjectEditor | Self::Song | Self::Seed => return None,
            Self::Group(id) => EntityIdentity::of(id),
            Self::Track(id) => EntityIdentity::of(id),
            Self::Placement(id) => EntityIdentity::of(id),
            Self::Node(id) => EntityIdentity::of(id),
            Self::Graph(id) => EntityIdentity::of(id),
            Self::Edge(id) => EntityIdentity::of(id),
            Self::Lane(id) => EntityIdentity::of(id),
            Self::Note(id) => EntityIdentity::of(id),
            Self::Pattern(id) => EntityIdentity::of(id),
            Self::Clip(id) => EntityIdentity::of(id),
            Self::Instrument(id) => EntityIdentity::of(id),
            Self::Patch(id) => EntityIdentity::of(id),
            Self::Channel(id) => EntityIdentity::of(id),
            Self::Bus(id) => EntityIdentity::of(id),
            Self::Layout(id) => EntityIdentity::of(id),
            Self::Sample(id) => EntityIdentity::of(id),
            Self::SampleMap(id) => EntityIdentity::of(id),
            Self::SampleZone(id) => EntityIdentity::of(id),
        })
    }
    pub(super) fn changed(self, old: &ProjectCandidate, new: &ProjectCandidate) -> bool {
        edits::changed(self, old, new)
    }
    pub(super) fn removed(&self, new: &ProjectCandidate) -> bool {
        !edits::present(*self, new)
    }
    pub(super) fn compile_impact(
        &self,
        old: &ProjectCandidate,
        new: &ProjectCandidate,
    ) -> CompileImpact {
        edits::compile_impact(*self, old, new)
    }
}

#[derive(Debug, Error)]
pub(super) enum EditError {
    #[error(transparent)]
    RecordedMaterial(#[from] RecordedAudioMaterialError),
    #[error("cannot allocate a fresh domain identity: {0}")]
    Allocation(#[from] AllocationError),
    #[error("requested target kind, role or owner is unavailable: {0:?}")]
    Missing(EntityIdentity),
    #[error(transparent)]
    ParameterField(#[from] super::super::parameter_fields::FieldError),
    #[error("parameter value does not match the target node kind")]
    ParameterKind,
    #[error("track dependency must name an earlier CreateTrack in this atomic edit")]
    TrackDependency,
    #[error("Script parameter reservation failed: {0}")]
    Script(#[from] crate::script_parameters::ScriptParameterStateError),
    #[error("{0}")]
    Invalid(&'static str),
}
impl EditError {
    pub(super) fn at(self, path: DiagnosticPath) -> OperationDiagnostic {
        let (code, path) = match &self {
            Self::RecordedMaterial(error) => (
                match error {
                    RecordedAudioMaterialError::Definition(_)
                    | RecordedAudioMaterialError::Encoding(_) => DiagnosticCode::InvalidOperation,
                    _ => DiagnosticCode::ResourceLimit,
                },
                path,
            ),
            Self::Allocation(AllocationError::Exhausted | AllocationError::AbortedBatch) => {
                (DiagnosticCode::CounterExhausted, path)
            }
            Self::Allocation(
                AllocationError::StaleBatch
                | AllocationError::NamespaceMismatch
                | AllocationError::BeyondHighWater,
            ) => (DiagnosticCode::InternalFailure, path),
            Self::Missing(id) => (
                DiagnosticCode::ReferenceMissing,
                DiagnosticPath::Entity(*id),
            ),
            Self::ParameterKind
            | Self::TrackDependency
            | Self::Invalid(_)
            | Self::Script(_)
            | Self::ParameterField(_) => (DiagnosticCode::InvalidOperation, path),
        };
        diagnostic(code, path, self.to_string())
    }
}

pub(super) fn deletion_diagnostic(
    error: RevisionError,
    removed: &BTreeSet<EntityIdentity>,
) -> OperationDiagnostic {
    use crate::{document::DocumentError, sampling::SamplingError};
    let missing = match &error {
        RevisionError::Document(document) => match document.as_ref() {
            DocumentError::Reference {
                error: IdentityTableError::Missing(target),
                ..
            }
            | DocumentError::Sampling(SamplingError::Identity(IdentityTableError::Missing(
                target,
            ))) => Some(*target),
            DocumentError::Sampling(SamplingError::MissingSample(id)) => {
                Some(EntityIdentity::of(*id))
            }
            DocumentError::EditorInstrumentMissing(id) => Some(EntityIdentity::of(*id)),
            _ => None,
        },
        _ => None,
    };
    if let Some(target) = missing
        && removed.contains(&target)
    {
        return diagnostic(
            DiagnosticCode::ReferenceInUse,
            DiagnosticPath::Entity(target),
            format!("deletion leaves a retained reference: {error}"),
        );
    }
    revision_diagnostic(error)
}

pub(super) fn diagnostic(
    code: DiagnosticCode,
    path: DiagnosticPath,
    message: impl Into<String>,
) -> OperationDiagnostic {
    OperationDiagnostic {
        code,
        severity: DiagnosticSeverity::Error,
        path,
        message: message.into(),
    }
}
pub(super) fn revision_diagnostic(error: RevisionError) -> OperationDiagnostic {
    let (code, path) = match &error {
        RevisionError::StaleRevision { .. } => (
            DiagnosticCode::StaleRevision,
            DiagnosticPath::ExpectedRevision,
        ),
        RevisionError::ForeignInstance { .. } => (
            DiagnosticCode::ForeignInstance,
            DiagnosticPath::ExpectedRevision,
        ),
        RevisionError::CounterExhausted => {
            (DiagnosticCode::CounterExhausted, DiagnosticPath::Candidate)
        }
        RevisionError::Document(error) => return document_diagnostic(error),
        RevisionError::Asset(crate::assets::AssetError::Allocation(_)) => {
            (DiagnosticCode::ResourceLimit, DiagnosticPath::Candidate)
        }
        RevisionError::Asset(crate::assets::AssetError::Missing(id)) => {
            (DiagnosticCode::ReferenceMissing, DiagnosticPath::Asset(*id))
        }
        RevisionError::Asset(_)
        | RevisionError::Script(_)
        | RevisionError::Mint(_)
        | RevisionError::Encoding(_)
        | RevisionError::ForeignNamespace
        | RevisionError::ForeignPreparation => {
            (DiagnosticCode::InternalFailure, DiagnosticPath::Candidate)
        }
    };
    diagnostic(code, path, error.to_string())
}

pub(super) fn document_diagnostic(error: &crate::document::DocumentError) -> OperationDiagnostic {
    use crate::document::DocumentError;
    let (code, path) = match error {
        // Declaration identities and ownership are prepared by the service.
        // A failed declaration census is a preparation defect, not bad intent.
        DocumentError::Identity(cause) => (
            DiagnosticCode::InternalFailure,
            DiagnosticPath::Entity(identity_error_target(cause)),
        ),
        DocumentError::Reference { error: cause, .. } => {
            let code = match cause {
                IdentityTableError::Missing(_)
                | IdentityTableError::KindMismatch { .. }
                | IdentityTableError::OwnerMismatch { .. } => DiagnosticCode::ReferenceMissing,
                IdentityTableError::Duplicate { .. }
                | IdentityTableError::BeyondHighWater(_)
                | IdentityTableError::OwnershipCycle(_) => DiagnosticCode::InternalFailure,
            };
            (code, DiagnosticPath::Entity(identity_error_target(cause)))
        }
        DocumentError::GraphRole { target, .. } | DocumentError::NodeRole { target, .. } => (
            DiagnosticCode::ReferenceMissing,
            DiagnosticPath::Entity(*target),
        ),
        DocumentError::EditorInstrumentMissing(id) => (
            DiagnosticCode::ReferenceMissing,
            DiagnosticPath::Entity(EntityIdentity::of(*id)),
        ),
        DocumentError::SendRole(id) => (
            DiagnosticCode::ReferenceMissing,
            DiagnosticPath::Entity(EntityIdentity::of(*id)),
        ),
        _ => (DiagnosticCode::InvalidOperation, DiagnosticPath::Candidate),
    };
    diagnostic(code, path, error.to_string())
}

fn identity_error_target(error: &IdentityTableError) -> EntityIdentity {
    match error {
        IdentityTableError::Missing(id)
        | IdentityTableError::BeyondHighWater(id)
        | IdentityTableError::OwnershipCycle(id) => *id,
        IdentityTableError::KindMismatch { expected, .. } => *expected,
        IdentityTableError::Duplicate { second, .. } => *second,
        IdentityTableError::OwnerMismatch { entity, .. } => *entity,
    }
}
