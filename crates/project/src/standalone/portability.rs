//! Explicit source-provenance projection of validated package data, with no file authority.
use super::{PackageValidationError, SourceContextCandidate, SourceSeedProvenance};
use crate::{
    assets::{AssetError, CanonicalAssets},
    format::{FormatError, FormatReadLimits, package::ValidatedPackage},
    sampling::{
        ProvenanceRedaction, SamplingData, SourceProvenancePolicy, redact_source_provenance,
        source_redaction_count,
    },
};

/// Maximum/actual local report records. This is not a retained-byte or heap grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct ProvenanceRedactionCount(usize);
impl ProvenanceRedactionCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn as_usize(self) -> usize {
        self.0
    }
}

/// Local audit only: contains no private path or seed value. Removed source-asset
/// identities remain content fingerprints; this report is not embedded or
/// automatically exported with the image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum PackageProvenanceRedaction {
    Sample(ProvenanceRedaction),
    SeedProvenance,
}

#[derive(Debug, thiserror::Error)]
pub enum PortablePackageError {
    #[error(transparent)]
    Format(#[from] FormatError),
    #[error(transparent)]
    Validation(#[from] PackageValidationError),
    #[error(transparent)]
    Asset(#[from] AssetError),
    #[error("package provenance report count overflowed")]
    ReportOverflow,
    #[error("package provenance report requires {required:?}, exceeding {limit:?}")]
    ReportLimit {
        required: ProvenanceRedactionCount,
        limit: ProvenanceRedactionCount,
    },
    #[error("package provenance report allocation: {0}")]
    Allocation(#[from] std::collections::TryReserveError),
}

/// A validated export image, not a file receipt, open instance or saved marker.
#[must_use]
pub struct PreparedPortablePackage {
    package: ValidatedPackage,
    redactions: Vec<PackageProvenanceRedaction>,
    policy: SourceProvenancePolicy,
}
impl PreparedPortablePackage {
    pub const fn package(&self) -> &ValidatedPackage {
        &self.package
    }
    pub fn redactions(&self) -> &[PackageProvenanceRedaction] {
        &self.redactions
    }
    pub const fn policy(&self) -> SourceProvenancePolicy {
        self.policy
    }
    #[must_use = "retain the explicit policy and local audit beside the export image"]
    pub fn into_parts(
        self,
    ) -> (
        ValidatedPackage,
        Vec<PackageProvenanceRedaction>,
        SourceProvenancePolicy,
    ) {
        (self.package, self.redactions, self.policy)
    }
}

/// Prepare a separately owned validated package, without changing its originating
/// project/file or acquiring any owner/publication authority. Both incoming and
/// outgoing JSON members/assets must fit `limits`: redaction cannot hide a large
/// original blob. `report_limit` admits actual records before report reservation.
/// These are data/member/record bounds, not transient or retained heap grants;
/// trusted callers separately admit prior cloning and cold serialization scratch.
/// Refusal consumes this owned export image; retain its originating canonical
/// capture separately. Changed images are revalidated; unchanged images reuse
/// their checked input capability.
/// Namespace/high-water, names, descriptions, scripts, tuning text and catalogue
/// metadata are preserved. Redact is not an anonymity guarantee or identity rebase.
///
/// ```compile_fail
/// use perty_project::{standalone::{PresetCandidate, prepare_portable_package, ProvenanceRedactionCount}, sampling::SourceProvenancePolicy, format::FormatReadLimits};
/// fn unchecked(candidate: PresetCandidate) {
///     let _image = prepare_portable_package(candidate, SourceProvenancePolicy::Redact, FormatReadLimits::DEFAULT, ProvenanceRedactionCount::new(0));
/// }
/// ```
pub fn prepare_portable_package(
    package: ValidatedPackage,
    policy: SourceProvenancePolicy,
    limits: FormatReadLimits,
    report_limit: ProvenanceRedactionCount,
) -> Result<PreparedPortablePackage, PortablePackageError> {
    // Serialization checks the same member/asset quotas as ordinary package I/O.
    // Release its cold scratch buffer before modifying the separate export body.
    drop(package.encode(limits)?);
    let (sampling, context) = match &package {
        ValidatedPackage::Preset(preset) => (
            &preset.body().resources.sampling,
            preset.body().source_context.as_ref(),
        ),
        ValidatedPackage::Template(template) => (
            &template.body().resources.sampling,
            template.body().source_context.as_ref(),
        ),
    };
    let required = if policy == SourceProvenancePolicy::Redact {
        source_redaction_count(sampling)
            .and_then(|count| count.checked_add(usize::from(seed_redaction(context))))
            .ok_or(PortablePackageError::ReportOverflow)?
    } else {
        0
    };
    let required = ProvenanceRedactionCount::new(required);
    if required > report_limit {
        return Err(PortablePackageError::ReportLimit {
            required,
            limit: report_limit,
        });
    }
    let mut redactions = Vec::new();
    redactions.try_reserve_exact(required.as_usize())?;
    if required.as_usize() == 0 {
        return Ok(PreparedPortablePackage {
            package,
            redactions,
            policy,
        });
    }
    let package = match package {
        ValidatedPackage::Preset(preset) => {
            let (mut body, assets) = (*preset).into_parts();
            redact(
                &mut body.resources.sampling,
                body.source_context.as_mut(),
                &mut redactions,
            );
            let selected = select_assets(&body.resources.sampling, &assets)?;
            ValidatedPackage::Preset(Box::new(body.validate(selected)?))
        }
        ValidatedPackage::Template(template) => {
            let (mut body, assets) = (*template).into_parts();
            redact(
                &mut body.resources.sampling,
                body.source_context.as_mut(),
                &mut redactions,
            );
            let selected = select_assets(&body.resources.sampling, &assets)?;
            ValidatedPackage::Template(Box::new(body.validate(selected)?))
        }
    };
    drop(package.encode(limits)?);
    Ok(PreparedPortablePackage {
        package,
        redactions,
        policy,
    })
}

fn seed_redaction(context: Option<&SourceContextCandidate>) -> bool {
    match context.map(|context| context.seed_provenance) {
        None | Some(SourceSeedProvenance::Redacted) => false,
        Some(SourceSeedProvenance::Unseeded | SourceSeedProvenance::Value(_)) => true,
    }
}
fn redact(
    sampling: &mut SamplingData,
    context: Option<&mut SourceContextCandidate>,
    changes: &mut Vec<PackageProvenanceRedaction>,
) {
    redact_source_provenance(sampling, |change| {
        changes.push(PackageProvenanceRedaction::Sample(change))
    });
    if seed_redaction(context.as_deref())
        && let Some(context) = context
    {
        context.seed_provenance = SourceSeedProvenance::Redacted;
        changes.push(PackageProvenanceRedaction::SeedProvenance);
    }
}
fn select_assets(
    sampling: &SamplingData,
    assets: &CanonicalAssets,
) -> Result<CanonicalAssets, AssetError> {
    assets.referenced_snapshot(sampling.asset_references())
}
