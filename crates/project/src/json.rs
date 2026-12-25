//! Explicit off-thread admission of canonical candidate JSON, not a native file codec.
pub use crate::schema::json::{Strict, from_str};
use crate::{
    assets::CanonicalAssets,
    document::{DocumentError, ProjectCandidate, ProjectDocument},
};
use thiserror::Error;
pub(crate) mod preflight;

/// Check that a JSON document does not exceed the container nesting limit.
pub fn check_depth(text: &str, limit: CanonicalJsonDepth) -> Result<(), CanonicalJsonError> {
    preflight::check(text, limit)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct CanonicalJsonBytes(usize);
impl CanonicalJsonBytes {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}
/// Maximum container nesting; zero refuses every document, 128 is the hard cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct CanonicalJsonDepth(usize);
impl CanonicalJsonDepth {
    pub const MAX: Self = Self(128);
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, Error)]
#[error("canonical JSON depth limit must be at most 128")]
pub struct CanonicalJsonDepthError;
impl TryFrom<usize> for CanonicalJsonDepth {
    type Error = CanonicalJsonDepthError;
    fn try_from(value: usize) -> Result<Self, Self::Error> {
        if value <= Self::MAX.get() {
            Ok(Self(value))
        } else {
            Err(CanonicalJsonDepthError)
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub struct CanonicalJsonLimits {
    pub bytes: CanonicalJsonBytes,
    pub depth: CanonicalJsonDepth,
}
#[derive(Debug, Error)]
pub enum CanonicalJsonError {
    #[error("canonical JSON needs {required:?} bytes, limit {limit:?}")]
    Bytes {
        required: CanonicalJsonBytes,
        limit: CanonicalJsonBytes,
    },
    #[error("canonical JSON at {path} exceeds container depth limit {limit:?}")]
    Depth {
        path: String,
        limit: CanonicalJsonDepth,
    },
    #[error("canonical JSON object at {path} repeats key {key:?}")]
    DuplicateKey { path: String, key: String },
    #[error("canonical JSON at {path}: {source}")]
    Json {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("canonical document validation failed: {0}")]
    Document(#[source] Box<DocumentError>),
}
impl ProjectDocument {
    /// Admit canonical candidate text and verify its complete root and assets.
    /// This neither reads a native/legacy file nor publishes a live revision.
    /// Generic DTO Serde callers do not implicitly acquire this admission policy.
    pub fn decode_json(
        text: &str,
        assets: &CanonicalAssets,
        limits: CanonicalJsonLimits,
    ) -> Result<Self, CanonicalJsonError> {
        if text.len() > limits.bytes.get() {
            return Err(CanonicalJsonError::Bytes {
                required: CanonicalJsonBytes::new(text.len()),
                limit: limits.bytes,
            });
        }
        preflight::check(text, limits.depth)?;
        let mut de = serde_json::Deserializer::from_str(text);
        let candidate: ProjectCandidate = serde_path_to_error::deserialize(Strict(&mut de))
            .map_err(|error| CanonicalJsonError::Json {
                path: error.path().to_string(),
                source: error.into_inner(),
            })?;
        de.end().map_err(|source| CanonicalJsonError::Json {
            path: String::new(),
            source,
        })?;
        candidate
            .validate(assets)
            .map_err(|error| CanonicalJsonError::Document(Box::new(error)))
    }
}
