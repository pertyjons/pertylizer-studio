//! Explicit portable-export image; no file, Application or saved-marker authority.
use super::*;
use crate::document::{DocumentError, ProjectCandidate, ProjectDocument};

/// Required at each call: preservation is never an implicit packaging default.
/// The project seed is authored data and stays.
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
}

/// A separate validated image, never an Application-issued canonical capture.
#[must_use]
pub struct PreparedPortableProject {
    document: ProjectDocument,
    assets: CanonicalAssets,
    redactions: Vec<ProvenanceRedaction>,
    policy: SourceProvenancePolicy,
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
    pub(crate) fn into_redactions(self) -> Vec<ProvenanceRedaction> {
        self.redactions
    }
    pub const fn policy(&self) -> SourceProvenancePolicy {
        self.policy
    }
}

/// Consume a separately owned DTO, validate its original sample/source references
/// before redaction, and produce a validated export image with its exact asset
/// closure. No file is read or written.
/// Ordinary Save must still serialize its unchanged canonical capture.
/// This policy classifies sample-source metadata only. New provenance carriers
/// elsewhere in the root schema require a corresponding export-policy review;
/// user-authored names, descriptions, scripts and tuning text are preserved.
pub fn prepare_portable_project(
    mut candidate: ProjectCandidate,
    assets: &CanonicalAssets,
    policy: SourceProvenancePolicy,
) -> Result<PreparedPortableProject, PortableProjectError> {
    // Redaction must not turn missing/corrupt original references into a valid
    // apparently clean native input. Other root fields are not modified.
    candidate.sampling.validate(&candidate.allocation, assets)?;
    let mut redactions = Vec::new();
    if policy == SourceProvenancePolicy::Redact {
        redact_source_provenance(&mut candidate.sampling, |change| redactions.push(change));
    }
    let selected = assets.referenced_snapshot(candidate.sampling.asset_references())?;
    let document = candidate
        .validate(&selected)
        .map_err(|error| PortableProjectError::Document(Box::new(error)))?;
    Ok(PreparedPortableProject {
        document,
        assets: selected,
        redactions,
        policy,
    })
}

/// No private path value enters the report.
fn redact_source_provenance(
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
