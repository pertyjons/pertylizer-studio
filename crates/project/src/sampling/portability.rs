//! Explicit portable-export image; no file, Application or saved-marker authority.
use super::*;
use crate::{
    document::{DocumentError, ProjectCandidate, ProjectDocument},
    snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError, bytes},
};

/// Required at each call: preservation is never an implicit packaging default.
/// Package export also classifies historical source-context seed provenance;
/// a canonical project execution seed remains authored data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum SourceProvenancePolicy {
    /// Preserve inert authored hints and optional original source bytes.
    Preserve,
    /// Remove imported path hints and all optional original source blobs, which
    /// may themselves contain device names, paths or other private metadata.
    /// Authored descriptions/names and tuning source text are not heuristically rewritten.
    Redact,
}

/// Identifies what was removed without retaining the private path's value.
/// Removed original asset IDs are content fingerprints retained for local audit;
/// this report is not embedded or automatically exported with the portable image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum ProvenanceRedaction {
    ImportedPathHint { sample: SampleId },
    OriginalSourceBytes { sample: SampleId, asset: AssetId },
}

#[derive(Debug, Error)]
pub enum PortableProjectError {
    #[error("portable project validation: {0}")]
    Document(#[source] Box<DocumentError>),
    #[error(transparent)]
    Sampling(#[from] SamplingError),
    #[error(transparent)]
    Asset(#[from] AssetError),
    #[error(transparent)]
    Storage(#[from] SnapshotStorageError),
    #[error("portable export exceeds its retained-output grant")]
    StorageLimit,
    #[error("portable export report allocation: {0}")]
    Allocation(#[from] std::collections::TryReserveError),
}

/// A separate validated image, never an Application-issued canonical capture.
#[must_use]
pub struct PreparedPortableProject {
    document: ProjectDocument,
    assets: CanonicalAssets,
    redactions: Vec<ProvenanceRedaction>,
    policy: SourceProvenancePolicy,
    storage: SnapshotStorageBytes,
}
impl PreparedPortableProject {
    pub fn document(&self) -> &ProjectDocument {
        &self.document
    }
    pub fn assets(&self) -> &CanonicalAssets {
        &self.assets
    }
    pub fn redactions(&self) -> &[ProvenanceRedaction] {
        &self.redactions
    }
    pub(crate) fn redaction_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        bytes::<ProvenanceRedaction>(self.redactions.capacity())
    }
    pub(crate) fn into_redactions(self) -> Vec<ProvenanceRedaction> {
        self.redactions
    }
    pub const fn policy(&self) -> SourceProvenancePolicy {
        self.policy
    }
    pub const fn storage_bytes(&self) -> SnapshotStorageBytes {
        self.storage
    }
}

/// Consume a separately owned DTO, validate its original sample/source references
/// before redaction, and produce a validated export image with its exact asset
/// closure. The caller admits any DTO cloning and validation scratch separately.
/// `storage` covers retained output, without sharing credit for asset leases;
/// it is not a hard cap on transient cold allocations. No file is read or written.
/// Conservative preflight also requires the incoming DTO and maximum report to
/// fit; a smaller eventual redacted image alone does not guarantee admission.
/// Ordinary Save must still serialize its unchanged canonical capture.
/// This policy classifies sample-source metadata only. New provenance carriers
/// elsewhere in the root schema require a corresponding export-policy review;
/// user-authored names, descriptions, scripts and tuning text are preserved.
pub fn prepare_portable_project(
    mut candidate: ProjectCandidate,
    assets: &CanonicalAssets,
    policy: SourceProvenancePolicy,
    storage: SnapshotStorageBytes,
) -> Result<PreparedPortableProject, PortableProjectError> {
    let changes = match policy {
        SourceProvenancePolicy::Preserve => 0,
        SourceProvenancePolicy::Redact => candidate
            .sampling
            .samples
            .len()
            .checked_mul(2)
            .ok_or(SnapshotStorageError)?,
    };
    let preflight = bytes::<PreparedPortableProject>(1)?
        .add(candidate.heap_backing()?)?
        .add(bytes::<ProvenanceRedaction>(changes)?)?;
    if preflight > storage {
        return Err(PortableProjectError::StorageLimit);
    }
    // Redaction must not turn missing/corrupt original references into a valid
    // apparently clean native input. Other root fields are not modified.
    candidate.sampling.validate(&candidate.allocation, assets)?;
    let mut redactions = Vec::new();
    redactions.try_reserve_exact(changes)?;
    if policy == SourceProvenancePolicy::Redact {
        redact_source_provenance(&mut candidate.sampling, |change| redactions.push(change));
    }
    let selected = assets.referenced_snapshot(candidate.sampling.asset_references())?;
    let document = candidate
        .validate(&selected)
        .map_err(|error| PortableProjectError::Document(Box::new(error)))?;
    let required = bytes::<PreparedPortableProject>(1)?
        .add(document.heap_backing()?)?
        .add(selected.heap_backing()?)?
        .add(bytes::<ProvenanceRedaction>(redactions.capacity())?)?;
    if required > storage {
        return Err(PortableProjectError::StorageLimit);
    }
    Ok(PreparedPortableProject {
        document,
        assets: selected,
        redactions,
        policy,
        storage: required,
    })
}

/// Shared mutation of sample provenance only. The caller pre-admits report
/// capacity; no private path value enters the emitted inspection record.
pub(crate) fn redact_source_provenance(
    sampling: &mut SamplingData,
    mut record: impl FnMut(ProvenanceRedaction),
) {
    for sample in &mut sampling.samples {
        let SampleAsset {
            id,
            name: _,
            description: _,
            pcm: _,
            defaults: _,
            source,
        } = sample;
        let SampleSource {
            origin,
            original_bytes,
        } = source;
        match origin {
            SampleOrigin::Imported { path_hint } => {
                if path_hint.take().is_some() {
                    record(ProvenanceRedaction::ImportedPathHint { sample: *id });
                }
            }
            SampleOrigin::Recorded {} | SampleOrigin::Generated {} => {}
        }
        if let Some(asset) = original_bytes.take() {
            record(ProvenanceRedaction::OriginalSourceBytes { sample: *id, asset });
        }
    }
}

/// Actual record count, checked before reserving a package's local report.
pub(crate) fn source_redaction_count(sampling: &SamplingData) -> Option<usize> {
    let mut count = 0_usize;
    for sample in &sampling.samples {
        let SampleSource {
            origin,
            original_bytes,
        } = &sample.source;
        let path = match origin {
            SampleOrigin::Imported { path_hint } => path_hint.is_some(),
            SampleOrigin::Recorded {} | SampleOrigin::Generated {} => false,
        };
        count = count
            .checked_add(usize::from(path))?
            .checked_add(usize::from(original_bytes.is_some()))?;
    }
    Some(count)
}
