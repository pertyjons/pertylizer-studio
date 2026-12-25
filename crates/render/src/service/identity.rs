//! Identities of hosts, sessions, requests and documents.
use super::*;

static NEXT_HOST_ID: AtomicU64 = AtomicU64::new(1);

/// Opaque process-unique host identifier preventing cross-host session handle reuse.
/// Fails closed on `u64::MAX` exhaustion rather than wrapping (`MCP-INV-001`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub(crate) struct HostId(u64);

impl HostId {
    pub(crate) fn try_mint() -> Result<Self, ServiceError> {
        let mut current = NEXT_HOST_ID.load(Ordering::Relaxed);
        loop {
            if current == 0 {
                return Err(ServiceError::IdentityExhausted);
            }
            let next = current.checked_add(1).unwrap_or(0);
            match NEXT_HOST_ID.compare_exchange_weak(
                current,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Ok(Self(current)),
                Err(observed) => current = observed,
            }
        }
    }
}

/// Opaque, non-serializable local session handle bound to one host instance (`MCP-INV-001`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct SessionHandle {
    pub(super) host: HostId,
    pub(super) ordinal: u64,
}

impl SessionHandle {
    pub(crate) const fn new(host: HostId, ordinal: u64) -> Self {
        Self { host, ordinal }
    }
}

/// Monotonic non-zero request identifier scoped to one session (`MCP-INV-001`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct RequestId(NonZeroU64);

impl RequestId {
    pub fn try_new(value: u64) -> Result<Self, ServiceError> {
        NonZeroU64::new(value)
            .map(Self)
            .ok_or(ServiceError::InvalidRequest("request ID must be nonzero"))
    }

    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}

/// Typed document handle distinct from session and request handles (`MCP-INV-001`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct DocumentHandle(OpenInstanceId);

impl DocumentHandle {
    pub const fn from_revision(revision: ProjectRevision) -> Self {
        Self(revision.instance())
    }

    pub const fn instance(self) -> OpenInstanceId {
        self.0
    }
}
