//! Logical software connections for the experimental Arrival-stamped mixed route.
//! No native endpoint or timestamp mapping is opened or inferred here.
use super::{HostError, NEXT_GENERATION, issue_generation};
use crate::stream::{MixedTransferSources, MixedTransferSourcesError};
use std::sync::atomic::AtomicU64;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SoftwareInputError {
    #[error(transparent)]
    Host(#[from] HostError),
    #[error(transparent)]
    Sources(#[from] MixedTransferSourcesError),
}

/// Retain these logical connections until their source releases and owner teardown
/// have settled. Reopening always receives new process-local generations. They
/// authorize software Arrival provenance, never hardware-clock provenance.
#[derive(Debug)]
#[must_use]
pub struct SoftwareInputPair {
    sources: MixedTransferSources,
}
impl SoftwareInputPair {
    pub fn open() -> Result<Self, SoftwareInputError> {
        Self::open_with_counter(&NEXT_GENERATION)
    }
    fn open_with_counter(counter: &AtomicU64) -> Result<Self, SoftwareInputError> {
        let first = issue_generation(counter)?;
        let second = issue_generation(counter)?;
        Ok(Self {
            sources: MixedTransferSources::new(first, second)?,
        })
    }
    pub const fn sources(&self) -> MixedTransferSources {
        self.sources
    }
}

#[cfg(test)]
mod tests;
