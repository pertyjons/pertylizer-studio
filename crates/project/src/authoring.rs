//! Provisional Application-side authoring capability, outside canonical data.
//!
//! These objects are neither serializable nor part of ProjectDocument. The
//! eventual Application facade owns this capability; frontend adapters receive
//! operations, not mutable access to it. Keeping it in this development crate
//! does not settle ADR-0020's final crate boundaries.
//!
//! Allocation publication alone is not a canonical mutation. Application must
//! stage content and history with it and check its document revision. A content
//! edit that does not use this capability is not detected here.

use std::sync::Arc;

use thiserror::Error;

use crate::identity::{
    AllocationError, AllocationHighWater, AllocationState, PersistentId, ProjectNamespace,
};

pub mod instrument_ranges;
pub mod parameter_domains;
pub mod parameter_fields;
pub mod presentation;
pub mod sample_map_editor;
pub mod save;

/// Application-owned capability retaining allocation history for one lineage.
/// It implements neither `Clone` nor `Deserialize`. `open` is the explicit trust
/// boundary starting a new allocation lifetime without earlier unsaved history;
/// undo and reload within a retained lineage must use `restore` instead.
///
/// ```compile_fail
/// use perty_project::{authoring::AllocationAuthority, identity::{AllocationState, ProjectNamespace}};
/// let authority = AllocationAuthority::open(AllocationState::new(ProjectNamespace::from_bytes([0; 16])));
/// let duplicate = authority.clone();
/// ```
#[derive(Debug)]
#[must_use]
pub struct AllocationAuthority {
    state: AllocationState,
    generation: Arc<()>,
}

impl AllocationAuthority {
    /// Open a distinct allocation lifetime from its saved state. This does not
    /// discover unsaved history from previous lifetimes or independent copies.
    /// Reload within a retained lineage must call `restore` on its existing
    /// authority so an older file cannot erase that lineage's known floor.
    pub fn open(snapshot: AllocationState) -> Self {
        Self {
            state: snapshot,
            generation: Arc::new(()),
        }
    }

    pub const fn snapshot(&self) -> &AllocationState {
        &self.state
    }

    #[must_use = "a staged allocation batch must be committed or explicitly discarded"]
    pub fn begin(&self) -> AllocationBatch {
        AllocationBatch {
            identity: AllocationBatchIdentity(Arc::new(())),
            generation: Arc::clone(&self.generation),
            candidate: self.state.high_water(),
            failed: false,
        }
    }

    /// Retain the maximum known floor while restoring same-namespace content.
    /// Every successful restoration invalidates outstanding allocation batches,
    /// including a restoration that leaves the high-water value unchanged.
    /// A namespace mismatch preserves the authority and outstanding batches.
    pub fn restore(&mut self, snapshot: &AllocationState) -> Result<(), AllocationError> {
        if snapshot.namespace() != self.state.namespace() {
            return Err(AllocationError::NamespaceMismatch);
        }
        self.state = self
            .state
            .with_high_water(self.state.high_water().max(snapshot.high_water()));
        self.generation = Arc::new(());
        Ok(())
    }
}

/// Private candidates guarded by their originating authority's generation.
/// Dropping a failed operation's batch publishes nothing.
#[derive(Debug)]
#[must_use]
pub struct AllocationBatch {
    identity: AllocationBatchIdentity,
    generation: Arc<()>,
    candidate: AllocationHighWater,
    failed: bool,
}

/// Ephemeral provenance for one batch, distinct from the authority generation
/// shared by sibling batches. Never persisted or reconstructed from a floor.
#[derive(Debug, Clone)]
#[must_use]
pub struct AllocationBatchIdentity(Arc<()>);
impl AllocationBatchIdentity {
    pub fn matches(&self, batch: &AllocationBatch) -> bool {
        Arc::ptr_eq(&self.0, &batch.identity.0)
    }
}
impl AllocationBatch {
    pub fn identity(&self) -> AllocationBatchIdentity {
        self.identity.clone()
    }
    pub fn allocate<I: PersistentId>(&mut self) -> Result<I, AllocationError> {
        if self.failed {
            return Err(AllocationError::AbortedBatch);
        }
        let Some(raw) = self.candidate.as_u64().checked_add(1) else {
            self.failed = true;
            return Err(AllocationError::Exhausted);
        };
        // Checked construction publishes no candidate on failure.
        let id = I::try_from(raw).map_err(|_| AllocationError::Exhausted)?;
        self.candidate = AllocationHighWater::from_committed_ordinal(id.ordinal());
        Ok(id)
    }

    /// Read the prospective allocation record for off-thread candidate validation.
    /// Neither the authority nor this batch changes. The returned plain value
    /// grants no publication authority and does not reserve the generation:
    /// `commit` must still succeed after content/asset validation and Application
    /// must still enforce its document instance/revision precondition.
    pub fn candidate_snapshot(
        &self,
        destination: &AllocationAuthority,
    ) -> Result<AllocationState, AllocationError> {
        if self.failed {
            return Err(AllocationError::AbortedBatch);
        }
        if !Arc::ptr_eq(&destination.generation, &self.generation) {
            return Err(AllocationError::StaleBatch);
        }
        Ok(destination.state.with_high_water(self.candidate))
    }

    /// Commit allocation state through its Application capability. Canonical
    /// content/history publication and revision checks remain the caller's job.
    pub fn commit(self, destination: &mut AllocationAuthority) -> Result<(), AllocationError> {
        destination.state = self.candidate_snapshot(destination)?;
        destination.generation = Arc::new(());
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum NamespaceGenerationError {
    #[error("project namespace entropy is unavailable: {0}")]
    Entropy(#[from] getrandom::Error),
    #[error("all eight project namespace candidates collided with excluded namespaces")]
    CollisionLimit,
}

/// Application-side namespace minting. Boundary decoding remains separate.
#[derive(Debug)]
pub struct NamespaceGenerator;

impl NamespaceGenerator {
    /// Use OS entropy with all admitted and captured-source namespace exclusions.
    pub fn generate(
        excluded: &[ProjectNamespace],
    ) -> Result<ProjectNamespace, NamespaceGenerationError> {
        Self::generate_with(excluded, getrandom::fill)
    }

    /// Inject a trusted host entropy provider. Production hosts must supply OS
    /// randomness; this hook also permits controlled failure/collision tests.
    pub fn generate_with(
        excluded: &[ProjectNamespace],
        mut fill: impl FnMut(&mut [u8]) -> Result<(), getrandom::Error>,
    ) -> Result<ProjectNamespace, NamespaceGenerationError> {
        for _ in 0..8 {
            let mut bytes = [0; 16];
            fill(&mut bytes)?;
            let candidate = ProjectNamespace::from_bytes(bytes);
            if !excluded.contains(&candidate) {
                return Ok(candidate);
            }
        }
        Err(NamespaceGenerationError::CollisionLimit)
    }
}

/// Application-owned retained Script parameter allocation, separate from plain data.
pub mod script;

/// Application document-instance and revision ownership, never serialized content.
pub mod revision;

/// Typed atomic application mutations over one privately owned document lifetime.
pub mod operations;

/// Cold revision tracking between canonical edits, compilation and host acknowledgements.
pub mod compilation;

/// Serialized canonical mutations plus separately observed runtime preparation.
pub mod application;

/// Bounded cold jobs with immutable captures and supervised worker custody.
pub mod jobs;

/// Serial capture custody and atomic canonical recording transactions.
pub mod recording;

/// Canonical symbolic analysis and composition proposals below frontend DTOs.
pub mod symbolic;

/// Snapshot-bound staged identity mapping for the central duplication service.
pub mod copy;

/// Snapshot-qualified construction of canonical pattern processor-rack graphs.
pub mod note_rack;
