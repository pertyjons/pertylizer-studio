//! Operation results, diagnostics and admission errors.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationEffect {
    Complete,
    Partial,
    None,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    Error,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticCode {
    StaleRevision,
    StalePreparation,
    ForeignInstance,
    InvalidOperation,
    ReferenceMissing,
    ReferenceInUse,
    ResourceLimit,
    CounterExhausted,
    InternalFailure,
}
/// Authored locations that can change without inventing a persisted entity ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AffectedReference {
    Entity(EntityIdentity),
    ProjectEditor,
    /// The name of the song or its tempo.
    Song,
    /// The project seed, which notes, Note Grids and Scripts share.
    Seed,
}

/// Stable structural paths; never display names or inferred persistent identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticPath {
    ProjectEditor,
    ExpectedRevision,
    Operation(OperationPosition),
    Entity(EntityIdentity),
    Asset(crate::assets::AssetId),
    Candidate,
    History,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationDiagnostic {
    pub code: DiagnosticCode,
    pub severity: DiagnosticSeverity,
    pub path: DiagnosticPath,
    pub message: String,
}

#[derive(Debug)]
#[must_use]
pub struct OperationResult {
    pub(super) id: OperationId,
    pub(super) base: ProjectRevision,
    pub(super) result: ProjectRevision,
    pub(super) effect: OperationEffect,
    pub(super) diagnostics: Vec<OperationDiagnostic>,
    pub(super) created: Vec<EntityIdentity>,
    pub(super) affected: Vec<AffectedReference>,
}
impl OperationResult {
    pub const fn id(&self) -> OperationId {
        self.id
    }
    pub const fn base_revision(&self) -> ProjectRevision {
        self.base
    }
    pub const fn result_revision(&self) -> ProjectRevision {
        self.result
    }
    pub const fn effect(&self) -> OperationEffect {
        self.effect
    }
    pub fn diagnostics(&self) -> &[OperationDiagnostic] {
        &self.diagnostics
    }
    pub fn created(&self) -> &[EntityIdentity] {
        &self.created
    }
    pub fn affected(&self) -> &[AffectedReference] {
        &self.affected
    }
}

/// One retained transaction in the provisional snapshot history. Captures share
/// immutable assets; revision labels describe the original commit, not replay.
#[derive(Debug)]
#[must_use]
pub struct CommittedChange {
    pub(super) operation: OperationId,
    pub(super) before: ProjectSnapshot,
    pub(super) after: ProjectSnapshot,
    pub(super) affected: Vec<AffectedReference>,
}
impl CommittedChange {
    pub const fn operation(&self) -> OperationId {
        self.operation
    }
    pub fn before(&self) -> &ProjectSnapshot {
        &self.before
    }
    pub fn after(&self) -> &ProjectSnapshot {
        &self.after
    }
    pub fn affected(&self) -> &[AffectedReference] {
        &self.affected
    }
}

#[derive(Debug, Error)]
pub enum OperationAdmissionError {
    #[error("the operation counter is exhausted; no request was admitted")]
    CounterExhausted,
    #[error("prepared capability belongs to another owner; no receiving operation was admitted")]
    ForeignPreparation(Box<PreparedOperation>),
    #[error("initial snapshot exceeds the application document-byte limit")]
    InitialDocumentLimit,
    #[error("initial owner assets exceed the application retained-asset limit")]
    InitialAssetLimit,
    #[error("the project exceeds the memory limit for undo and redo")]
    InitialHistoryLimit,
    #[error("cannot reserve the configured history capacity")]
    HistoryCapacity,
}
