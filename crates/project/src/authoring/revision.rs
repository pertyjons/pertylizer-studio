//! Application-owned snapshot revisions, separate from canonical authoring data.

use std::{collections::BTreeSet, fmt, str::FromStr};
use thiserror::Error;

use crate::{
    assets::{AssetError, CanonicalAssets},
    document::{DocumentError, ProjectCandidate, ProjectDocument},
    identity::NodeId,
    script_parameters::ScriptParameterStateError,
    scripts::ScriptParameterHistory,
};
use std::{collections::BTreeMap, sync::Arc};

mod identity;
pub use identity::*;
mod publication;
pub use publication::*;
mod registry;
pub use registry::*;

#[derive(Debug)]
struct SnapshotContent {
    document: ProjectDocument,
    assets: CanonicalAssets,
    encoded: Box<[u8]>,
}

/// Immutable Application capture; serialize its document, never its runtime wrapper.
///
/// ```compile_fail
/// use perty_project::authoring::revision::ProjectSnapshot;
/// fn save(snapshot: &ProjectSnapshot) {
///     let _: Vec<u8> = serde_json::to_vec(snapshot).unwrap();
/// }
/// ```
#[derive(Debug, Clone)]
#[must_use]
pub struct ProjectSnapshot {
    revision: ProjectRevision,
    content: Arc<SnapshotContent>,
    owner: Arc<()>,
}
/// Opaque open-owner provenance without retaining any document or asset content.
#[derive(Debug, Clone)]
#[must_use]
pub(in crate::authoring) struct SnapshotLifetime(Arc<()>);
impl SnapshotLifetime {
    pub(in crate::authoring) fn matches(&self, snapshot: &ProjectSnapshot) -> bool {
        Arc::ptr_eq(&self.0, &snapshot.owner)
    }
}

impl ProjectSnapshot {
    pub(in crate::authoring) fn lifetime(&self) -> SnapshotLifetime {
        SnapshotLifetime(Arc::clone(&self.owner))
    }
    /// Complete retained requested backing for one pin, including its inline
    /// handle and all reachable owners without sharing credit. This is separate
    /// from encoded-size admission. See snapshot_storage's supported-build Arc
    /// assumption and allocator-overhead exclusions before using it as a grant.
    pub fn retained_storage_bytes(
        &self,
    ) -> Result<
        crate::snapshot_storage::SnapshotStorageBytes,
        crate::snapshot_storage::SnapshotStorageError,
    > {
        use crate::snapshot_storage::{HeapBacking, bytes};
        self.heap_backing()?.add(bytes::<Self>(1)?)
    }
    pub(super) fn shares_lifetime(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner)
    }
    pub(super) fn encoded_length(&self) -> usize {
        self.content.encoded.len()
    }
    pub const fn revision(&self) -> ProjectRevision {
        self.revision
    }
    pub fn document(&self) -> &ProjectDocument {
        &self.content.document
    }
    pub fn assets(&self) -> &CanonicalAssets {
        &self.content.assets
    }
}
crate::snapshot_storage::fields!(SnapshotContent {
    document,
    assets,
    encoded
});
crate::snapshot_storage::fields!(ProjectSnapshot {
    revision,
    content,
    owner
});

/// Privileged publication primitive. 10B must still admit typed operation effects
/// and fresh creation IDs; a high-water floor alone cannot distinguish ID reuse
/// from legitimate restoration. Keep one mutable owner per opened lifetime.
#[derive(Debug)]
#[must_use]
pub struct DocumentRevisionOwner {
    current: ProjectSnapshot,
    script_floors: BTreeMap<NodeId, ScriptParameterHistory>,
    admitted_assets: CanonicalAssets,
}
impl DocumentRevisionOwner {
    pub(super) fn admitted_assets(&self) -> &CanonicalAssets {
        &self.admitted_assets
    }
    pub(super) fn release_exclusive_assets(
        &mut self,
        selected: impl FnMut(crate::assets::AssetId) -> bool,
    ) {
        self.admitted_assets.release_exclusive_where(selected);
    }
    #[cfg(test)]
    pub(super) fn exhaust_revision_for_test(&mut self) {
        self.current.revision.ordinal = RevisionOrdinal(u64::MAX);
    }

    pub fn snapshot(&self) -> ProjectSnapshot {
        self.current.clone()
    }
    pub fn is_current(&self, snapshot: &ProjectSnapshot) -> bool {
        Arc::ptr_eq(&self.current.owner, &snapshot.owner)
            && self.current.revision == snapshot.revision
    }
    pub fn check_expected(&self, expected: ExpectedRevision) -> Result<(), RevisionError> {
        let actual = self.current.revision;
        if expected.0.instance != actual.instance {
            return Err(RevisionError::ForeignInstance { expected, actual });
        }
        if expected.0 != actual {
            return Err(RevisionError::StaleRevision { expected, actual });
        }
        Ok(())
    }
    /// Stage all fallible content/storage work, after the caller's typed operation
    /// authority/admission checks. Commit repeats the expected-base comparison.
    pub fn prepare(
        &self,
        expected: ExpectedRevision,
        mut candidate: ProjectCandidate,
        assets: CanonicalAssets,
    ) -> Result<PreparedDocumentSnapshot, RevisionError> {
        self.check_expected(expected)?;
        let current = self.current.document().data();
        if candidate.allocation.namespace() != current.allocation.namespace() {
            return Err(RevisionError::ForeignNamespace);
        }
        candidate.canonicalize();
        candidate.allocation = candidate.allocation.with_high_water(
            candidate
                .allocation
                .high_water()
                .max(current.allocation.high_water()),
        );
        candidate.for_each_script_mut(&mut |id, script| {
            if let Some(floor) = self.script_floors.get(&id) {
                *script = script.restore_parameters(floor)?;
            }
            Ok::<_, ScriptParameterStateError>(())
        })?;
        let document = candidate
            .validate(&assets)
            .map_err(|error| RevisionError::Document(Box::new(error)))?;
        let assets = assets.referenced_snapshot(document.data().sampling.asset_references())?;
        let admitted_assets = self.admitted_assets.retain_admitted(&assets)?;
        let script_floors = collect_script_floors(document.data(), self.script_floors.clone())?;
        let encoded = serde_json::to_vec(&document)?.into_boxed_slice();
        let next = publication_ordinal(
            self.current.revision,
            encoded != self.current.content.encoded,
        )?;
        let content = if next.is_some() {
            Arc::new(SnapshotContent {
                document,
                assets,
                encoded,
            })
        } else {
            Arc::clone(&self.current.content)
        };
        Ok(PreparedDocumentSnapshot {
            base: self.current.revision,
            owner: Arc::clone(&self.current.owner),
            content,
            next,
            script_floors,
            admitted_assets,
        })
    }
    /// Restore only a retained Application source from the same private lifetime.
    /// Ordinary rollback preserves no-op semantics after floor reconciliation.
    pub(super) fn prepare_capture_restore(
        &self,
        expected: ExpectedRevision,
        snapshot: &ProjectSnapshot,
    ) -> Result<PreparedDocumentSnapshot, RevisionError> {
        if !self.current.shares_lifetime(snapshot) {
            return Err(RevisionError::ForeignPreparation);
        }
        self.prepare(
            expected,
            snapshot.document().candidate(),
            snapshot.assets().clone(),
        )
    }

    /// Moving a nonempty undo/redo position is a real Application change even
    /// when floor reconciliation leaves the canonical bytes unchanged.
    pub(super) fn prepare_history_restore(
        &self,
        expected: ExpectedRevision,
        snapshot: &ProjectSnapshot,
    ) -> Result<PreparedDocumentSnapshot, RevisionError> {
        let mut prepared = self.prepare_capture_restore(expected, snapshot)?;
        if prepared.next.is_none() {
            prepared.next = publication_ordinal(self.current.revision, true)?;
        }
        Ok(prepared)
    }

    /// Check private owner identity even when independently minted public revisions
    /// happen to compare equal. No candidate authority comes from public counters.
    pub(super) fn check_capture(&self, snapshot: &ProjectSnapshot) -> Result<(), RevisionError> {
        if !Arc::ptr_eq(&self.current.owner, &snapshot.owner) {
            return Err(RevisionError::ForeignPreparation);
        }
        self.check_expected(snapshot.revision.expected())
    }

    /// The exclusive borrow makes this final owner/base check stable through publish.
    pub(super) fn reserve(
        &mut self,
        prepared: Box<PreparedDocumentSnapshot>,
    ) -> Result<ReservedDocumentSnapshot<'_>, RevisionError> {
        if !Arc::ptr_eq(&self.current.owner, &prepared.owner) {
            return Err(RevisionError::ForeignPreparation);
        }
        self.check_expected(prepared.base.expected())?;
        Ok(ReservedDocumentSnapshot {
            owner: self,
            prepared,
        })
    }

    /// The ordinary primitive uses the same reservation and infallible swap.
    pub fn commit(
        &mut self,
        prepared: PreparedDocumentSnapshot,
    ) -> Result<RevisionPublication, RevisionError> {
        Ok(self.reserve(Box::new(prepared))?.publish())
    }
}
fn collect_script_floors(
    document: &ProjectCandidate,
    mut floors: BTreeMap<NodeId, ScriptParameterHistory>,
) -> Result<BTreeMap<NodeId, ScriptParameterHistory>, RevisionError> {
    document.for_each_script(&mut |id, script| {
        let history = match floors.get(&id) {
            Some(floor) => script.parameters().retain_floor(floor)?,
            None => script.parameters().clone(),
        };
        floors.insert(id, history);
        Ok::<_, ScriptParameterStateError>(())
    })?;
    Ok(floors)
}
#[derive(Debug, Error)]
pub enum RevisionError {
    #[error("invalid snapshot document: {0}")]
    Document(#[source] Box<DocumentError>),
    #[error("invalid captured asset: {0}")]
    Asset(#[from] AssetError),
    #[error("cannot reconcile Script allocation: {0}")]
    Script(#[from] ScriptParameterStateError),
    #[error("instance minting failed: {0}")]
    Mint(#[from] InstanceMintError),
    #[error("canonical document encoding failed: {0}")]
    Encoding(#[from] serde_json::Error),
    #[error("expected {expected} belongs to another open instance; current is {actual}")]
    ForeignInstance {
        expected: ExpectedRevision,
        actual: ProjectRevision,
    },
    #[error("expected revision {expected} is stale; current is {actual}")]
    StaleRevision {
        expected: ExpectedRevision,
        actual: ProjectRevision,
    },
    #[error("a within-instance publication cannot change project namespace")]
    ForeignNamespace,
    #[error("prepared snapshot belongs to another publication owner")]
    ForeignPreparation,
    #[error("the document revision counter is exhausted")]
    CounterExhausted,
}

/// Fully checked authoring data, with no open-instance or revision capability.
#[derive(Debug)]
pub(super) struct InitialDocument {
    content: SnapshotContent,
    script_floors: BTreeMap<NodeId, ScriptParameterHistory>,
}
impl InitialDocument {
    pub(super) fn prepare(
        candidate: ProjectCandidate,
        assets: CanonicalAssets,
    ) -> Result<Self, RevisionError> {
        let document = candidate
            .validate(&assets)
            .map_err(|error| RevisionError::Document(Box::new(error)))?;
        let assets = assets.referenced_snapshot(document.data().sampling.asset_references())?;
        let script_floors = collect_script_floors(document.data(), BTreeMap::new())?;
        let encoded = serde_json::to_vec(&document)?.into_boxed_slice();
        Ok(Self {
            content: SnapshotContent {
                document,
                assets,
                encoded,
            },
            script_floors,
        })
    }
    pub(super) fn document(&self) -> &ProjectDocument {
        &self.content.document
    }
    pub fn assets(&self) -> &CanonicalAssets {
        &self.content.assets
    }
    pub(super) fn encoded_length(&self) -> usize {
        self.content.encoded.len()
    }
}

#[cfg(test)]
mod tests;
