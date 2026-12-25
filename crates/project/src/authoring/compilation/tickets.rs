//! Tickets and tokens held by a compilation host.
use super::*;

/// Exclusive cold compilation claim with its exact immutable assets/document.
#[derive(Debug)]
#[must_use]
pub struct CompilationTicket {
    pub(super) owner: Arc<()>,
    pub(super) session: RuntimeSessionId,
    pub(super) work: Work,
    pub(super) snapshot: ProjectSnapshot,
}
impl CompilationTicket {
    pub fn is_owned_by(&self, identity: &RuntimeOwnerIdentity) -> bool {
        Arc::ptr_eq(&self.owner, &identity.0)
    }
    pub fn owner_identity(&self) -> RuntimeOwnerIdentity {
        RuntimeOwnerIdentity(Arc::clone(&self.owner))
    }
    pub const fn session(&self) -> RuntimeSessionId {
        self.session
    }
    pub const fn sequence(&self) -> CompilationSequence {
        self.work.sequence
    }
    pub fn snapshot(&self) -> &ProjectSnapshot {
        &self.snapshot
    }
    pub const fn compile_impact(&self) -> CompileImpact {
        self.work.impact
    }
}

/// A compile result can be superseded without becoming a host installation.
#[derive(Debug)]
#[must_use]
pub enum CompilationCompletion<P> {
    Prepared,
    Failed,
    Superseded(Result<P, RuntimeDiagnostics>),
}

/// Host-only acknowledgement capability. It is neither cloneable nor decoded
/// from frontend input. The host pairs it with its actual transfer identity.
#[derive(Debug)]
#[must_use]
pub struct ActivationToken {
    pub(super) owner: Arc<()>,
    pub(super) session: RuntimeSessionId,
    pub(super) work: Work,
}
impl ActivationToken {
    pub const fn session(&self) -> RuntimeSessionId {
        self.session
    }
    pub const fn revision(&self) -> ProjectRevision {
        self.work.revision
    }
    pub const fn sequence(&self) -> CompilationSequence {
        self.work.sequence
    }
}
#[derive(Debug)]
#[must_use]
pub struct ActivationRequest<P> {
    pub(super) token: ActivationToken,
    pub(super) plan: P,
}
impl<P> ActivationRequest<P> {
    pub const fn program(&self) -> &P {
        &self.plan
    }
    pub fn token(&self) -> &ActivationToken {
        &self.token
    }
    /// Move the candidate into the host's owning preparation/transfer protocol.
    /// Keep the token until actual acknowledgement or explicit host refusal.
    pub fn into_parts(self) -> (P, ActivationToken) {
        (self.plan, self.token)
    }
}

/// A checked coordinator confirmation delivered only through the managed owner.
/// It records host acknowledgement, not independently verified native rendering.
#[derive(Debug)]
#[must_use]
pub struct ConfirmedActivation {
    pub(super) owner: RuntimeOwnerIdentity,
    pub(super) session: RuntimeSessionId,
    pub(super) work: Work,
}
impl ConfirmedActivation {
    pub const fn owner_identity(&self) -> &RuntimeOwnerIdentity {
        &self.owner
    }
    pub const fn session(&self) -> RuntimeSessionId {
        self.session
    }
    pub const fn sequence(&self) -> CompilationSequence {
        self.work.sequence
    }
    pub const fn revision(&self) -> ProjectRevision {
        self.work.revision
    }
    pub fn matches(&self, observation: &RuntimeObservation) -> bool {
        !observation.ended
            && self.owner == observation.owner
            && self.session == observation.session
            && Some(self.work.sequence) == observation.audible_sequence
            && Some(self.work.revision) == observation.audible
    }
}

/// Borrowed actual queued compilation input, never the latest editing snapshot.
#[must_use]
pub struct RuntimeCompilationInput<'a> {
    pub(super) owner: &'a Arc<()>,
    pub(super) session: RuntimeSessionId,
    pub(super) work: &'a Work,
    pub(super) snapshot: &'a ProjectSnapshot,
}
impl RuntimeCompilationInput<'_> {
    pub fn is_owned_by(&self, identity: &RuntimeOwnerIdentity) -> bool {
        Arc::ptr_eq(self.owner, &identity.0)
    }
    pub fn owner_identity(&self) -> RuntimeOwnerIdentity {
        RuntimeOwnerIdentity(Arc::clone(self.owner))
    }
    pub const fn session(&self) -> RuntimeSessionId {
        self.session
    }
    pub const fn snapshot(&self) -> &ProjectSnapshot {
        self.snapshot
    }
    pub const fn sequence(&self) -> CompilationSequence {
        self.work.sequence
    }
    pub const fn compile_impact(&self) -> CompileImpact {
        self.work.impact
    }
}
/// Borrowed prepared program for storage preflight before taking its token.
#[must_use]
pub struct RuntimePreparedInput<'a, P> {
    pub(super) work: &'a Work,
    pub(super) program: &'a P,
}
impl<P> RuntimePreparedInput<'_, P> {
    pub const fn program(&self) -> &P {
        self.program
    }
    pub const fn sequence(&self) -> CompilationSequence {
        self.work.sequence
    }
    pub const fn revision(&self) -> ProjectRevision {
        self.work.revision
    }
}
