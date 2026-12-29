//! Runtime session, owner and compilation identity.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RuntimeSessionOrdinal(pub(super) u64);
impl RuntimeSessionOrdinal {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Application runtime lifetime, distinct from device stream epochs and tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RuntimeSessionId {
    pub(super) instance: OpenInstanceId,
    pub(super) ordinal: RuntimeSessionOrdinal,
}
impl RuntimeSessionId {
    pub const fn instance(self) -> OpenInstanceId {
        self.instance
    }
    pub const fn ordinal(self) -> RuntimeSessionOrdinal {
        self.ordinal
    }
}

/// Opaque coordinator-owner identity, independent of public session labels.
/// This observation is not proof of native rendering or a PCM source.
///
/// ```compile_fail
/// use perty_project::authoring::compilation::RuntimeOwnerIdentity;
/// let forged = RuntimeOwnerIdentity(std::sync::Arc::new(()));
/// ```
#[derive(Debug, Clone)]
#[must_use]
pub struct RuntimeOwnerIdentity(pub(super) Arc<()>);
impl PartialEq for RuntimeOwnerIdentity {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for RuntimeOwnerIdentity {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct CompilationSequence(pub(super) u64);
impl CompilationSequence {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}
