//! Service errors with bounded text.
use super::*;

/// Bound an error or diagnostic description string cleanly to at most [`MAX_ERROR_MESSAGE_BYTES`]
/// UTF-8 bytes with explicit truncation indication whenever shortened (`JOB-INV-019`).
#[must_use]
pub fn bound_diagnostic_text(text: impl AsRef<str>) -> String {
    let raw = text.as_ref();
    if raw.len() <= MAX_ERROR_MESSAGE_BYTES {
        return raw.to_owned();
    }
    let mut end = MAX_ERROR_MESSAGE_BYTES.saturating_sub(TRUNCATED_TEXT_SUFFIX.len());
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{TRUNCATED_TEXT_SUFFIX}", &raw[..end])
}

pub(crate) fn bounded_error_text(text: impl AsRef<str>) -> String {
    bound_diagnostic_text(text)
}

/// Typed refusal and error inventory for the windowless V2 service facade (`MCP-INV-001..004`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ServiceError {
    #[error("a local client is already attached to this host")]
    ClientAlreadyAttached,
    #[error("this host's single session lifetime has already ended")]
    SessionLifetimeEnded,
    #[error("invalid, foreign, or disconnected session handle")]
    SessionInvalid,
    #[error("session or request identity space exhausted")]
    IdentityExhausted,
    #[error("headless host is in read-only mode; mutations require qualified custody")]
    HeadlessMutationsDisabled,
    #[error("unsupported or disabled operation: {0}")]
    UnsupportedOperation(&'static str),
    #[error("authorization denied: {0}")]
    Denied(&'static str),
    #[error("invalid request: {0}")]
    InvalidRequest(&'static str),
    #[error("invalid pagination cursor")]
    InvalidCursor,
    #[error("stale project revision (expected {expected:?}, actual {actual:?})")]
    StaleRevision {
        expected: ExpectedRevision,
        actual: ProjectRevision,
    },
    #[error("admission paused: FIFO slots occupied or outbound writer stalled")]
    AdmissionPaused,
    #[error("reply acknowledgement does not match front outbound reply")]
    UnexpectedReplyAck,
    #[error("request exceeds byte ceiling ({bytes} > {limit})")]
    RequestTooLarge { bytes: usize, limit: usize },
    #[error("reply exceeds byte ceiling ({bytes} > {limit})")]
    ReplyTooLarge { bytes: usize, limit: usize },
    #[error("session disconnected after stalled output expiry")]
    StallTimeoutDisconnected,
    #[error("request cancelled before dispatch")]
    Cancelled,
    #[error("partial document commit occurred: {0}")]
    PartialCommit(String),
    #[error("service execution failed: {0}")]
    Execution(String),
}

impl ServiceError {
    /// Conservative encoded byte footprint of this error outcome (`MCP-INV-003`).
    pub fn estimated_bytes(&self) -> usize {
        let base = size_of::<Self>();
        match self {
            Self::Execution(msg) | Self::PartialCommit(msg) => base.saturating_add(msg.len()),
            Self::Denied(msg) | Self::InvalidRequest(msg) | Self::UnsupportedOperation(msg) => {
                base.saturating_add(msg.len())
            }
            _ => base,
        }
    }
}
