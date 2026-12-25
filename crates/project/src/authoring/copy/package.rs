//! Package-backed identity plans and preset import preparation.
//! Template insertion has a separate graph/container attachment policy.
use super::{
    CopyContext, CopyDestination, CopyIdentityError, CopyLimits, CopyModelBindings, CopyModelError,
    CopyReferenceBindings, CopyReferenceError, CopySourceId, DefaultTuningResolution,
    InheritedGlideCopy,
    admission::{admit_input, admit_result},
    composite::check_identity_delta,
    source::{CopySource, context},
    stage_mapping,
};
use crate::{
    authoring::revision::{DocumentRevisionOwner, PreparedDocumentSnapshot, ProjectSnapshot},
    format::package::ValidatedPackage,
    identity::{AllocationState, InstrumentId, PatchId, PersistentId, ProjectNamespace},
    identity_table::{EntityIdentity, OwnedEntityClosure},
    standalone::{PresetContent, SourceContextCandidate},
    tuning::TuningSelection,
    values::GlideTime,
};
use std::{collections::BTreeSet, sync::Arc};

mod bare;
pub use bare::{BarePatchCreationSettings, BarePatchImportPlan};
mod template;
pub use template::{
    ChainInsertionPoint, PreparedTemplateInsertion, TemplateDestination, TemplateImportReport,
    TemplateInsertionError, TemplateInsertionOptions, TemplateInsertionPlan, TemplateOutputPolicy,
};

/// One actual immutable package, one captured destination and one staged ID batch.
/// Source IDs are plan-qualified; matching destination ordinals confer no authority.
#[derive(Debug)]
#[must_use]
pub struct PackageCopyPlan {
    context: CopyContext,
    source: Arc<ValidatedPackage>,
    destination: ProjectSnapshot,
}

impl DocumentRevisionOwner {
    /// Select owned entities from the package's validated census. Referenced
    /// resources may be selected too, or require an explicit destination binding.
    /// Planning never mints an OpenInstance or publishes destination allocation.
    pub fn plan_package_copy(
        &self,
        source: Arc<ValidatedPackage>,
        selected: impl IntoIterator<Item = EntityIdentity>,
    ) -> Result<PackageCopyPlan, CopyIdentityError> {
        let census = match source.as_ref() {
            ValidatedPackage::Preset(preset) => preset.identity_table(),
            ValidatedPackage::Template(template) => template.identity_table(),
        }
        .clone();
        let closure = census.owned_closure(selected)?;
        let captured = CopySource::package(Arc::clone(&source))?;
        let destination = self.snapshot();
        let (mappings, allocation) = stage_mapping(
            &closure,
            captured.allocation(),
            &destination.document().data().allocation,
        )?;
        Ok(PackageCopyPlan {
            source,
            destination: destination.clone(),
            context: CopyContext {
                source: captured,
                destination: CopyDestination::Existing(destination),
                census,
                closure,
                mappings,
                allocation,
                token: Arc::new(()),
                source_is_destination: false,
            },
        })
    }

    /// Prepare one complete instrument plus selected resources and associated
    /// layouts. The owner must commit the returned snapshot to publish anything.
    /// Root defaults, transport, seed, tracks and unrelated destination data remain
    /// the captured destination's values. Reports qualify remapped randomness.
    pub fn prepare_instrument_package_import(
        &self,
        plan: &PackageCopyPlan,
        bindings: &CopyModelBindings<'_>,
        limits: CopyLimits,
    ) -> Result<PreparedPackageImport, CopyModelError> {
        plan.check_destination(self)?;
        let source = match plan.source.as_ref() {
            ValidatedPackage::Preset(preset) => match &preset.body().content {
                PresetContent::Instrument(instrument) => instrument.as_ref(),
                PresetContent::Patch(_) => {
                    return Err(CopyModelError::CompleteInstrumentPackageRequired);
                }
            },
            ValidatedPackage::Template(_) => {
                return Err(CopyModelError::CompleteInstrumentPackageRequired);
            }
        };
        let captured = &plan.context;
        bindings.check_plan(captured)?;
        admit_input(captured, bindings, limits)?;
        let before = plan
            .destination
            .document()
            .identity_table()
            .map_err(|error| CopyModelError::CopyCensus(Box::new(error)))?;
        let (audited, audit) = bindings.audited();
        let (instrument, layouts) = captured.copy_instrument(source.id, &audited)?.into_parts();
        let mut candidate = plan.destination.document().candidate();
        candidate.allocation = captured.allocation.clone();
        candidate.tunings = captured.copy_tunings(&audited)?.into_definitions();
        let (sampling, assets) = captured.copy_sampling(&audited)?.into_parts();
        candidate.sampling = sampling;
        candidate.editor.layouts.extend(layouts);
        let report = PackageImportReport {
            source: PresetImportSource::Instrument(source.id),
            destination_instrument: instrument.id,
            source_namespace: captured.source.allocation().namespace(),
            destination_namespace: candidate.allocation.namespace(),
            source_context: context(plan.source.as_ref()).cloned(),
            imported_tuning: instrument.performance.tuning,
            imported_glide_override: instrument.performance.glide_override,
            inherited_glide_policy: bindings.glide_policy(source.id),
            default_tuning_resolution: bindings.tuning_resolution(source.id),
            randomness: IdentityRemapQualification::RandomnessMayChange,
        };
        candidate.instruments.push(instrument);
        audit.finish(&bindings.expected_uses())?;
        let prepared = self
            .prepare(plan.destination.revision().expected(), candidate, assets)
            .map_err(|error| CopyModelError::Publication(Box::new(error)))?;
        check_identity_delta(captured, &before, prepared.candidate(), &BTreeSet::new())?;
        admit_result(prepared.encoded_length(), prepared.assets(), limits)?;
        Ok(PreparedPackageImport { prepared, report })
    }
}

impl PackageCopyPlan {
    pub fn source(&self) -> &ValidatedPackage {
        &self.source
    }
    pub const fn destination(&self) -> &ProjectSnapshot {
        &self.destination
    }
    pub const fn closure(&self) -> &OwnedEntityClosure {
        &self.context.closure
    }
    pub const fn candidate_allocation(&self) -> &AllocationState {
        &self.context.allocation
    }
    pub fn mappings(&self) -> impl Iterator<Item = (EntityIdentity, EntityIdentity)> + '_ {
        self.context.mappings()
    }
    pub fn qualify_owned<I: PersistentId>(
        &self,
        source: I,
    ) -> Result<CopySourceId<I>, CopyIdentityError> {
        self.context.qualify_owned(source)
    }
    pub fn remap_owned<I: PersistentId>(
        &self,
        source: &CopySourceId<I>,
    ) -> Result<I, CopyIdentityError> {
        self.context.remap_owned(source)
    }
    pub fn reference_bindings(&self) -> Result<CopyReferenceBindings<'_>, CopyReferenceError> {
        self.context.reference_bindings()
    }
    pub fn model_bindings(&self) -> Result<CopyModelBindings<'_>, CopyModelError> {
        self.context.model_bindings()
    }
    pub fn check_destination(
        &self,
        owner: &DocumentRevisionOwner,
    ) -> Result<(), CopyIdentityError> {
        if owner.is_current(&self.destination) {
            Ok(())
        } else {
            Err(CopyIdentityError::DestinationNotCurrent)
        }
    }
}

/// Inspection data, not a persistence/publication receipt or an audio parity claim.
#[derive(Debug)]
#[must_use]
pub struct PackageImportReport {
    pub source: PresetImportSource,
    pub destination_instrument: InstrumentId,
    pub source_namespace: ProjectNamespace,
    pub destination_namespace: ProjectNamespace,
    pub source_context: Option<SourceContextCandidate>,
    /// Resulting destination selection: resolved source performance for an
    /// instrument preset, caller-authored creation intent for a bare patch.
    pub imported_tuning: TuningSelection,
    /// Resulting destination override, with the same source/creation distinction.
    pub imported_glide_override: Option<GlideTime>,
    pub inherited_glide_policy: Option<InheritedGlideCopy>,
    pub default_tuning_resolution: Option<DefaultTuningResolution>,
    pub randomness: IdentityRemapQualification,
}

/// Actual source root; bare patches have no source instrument identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetImportSource {
    Instrument(InstrumentId),
    Patch(PatchId),
}

/// Persisted Script state/node identities are remapped. An equal project seed
/// therefore cannot establish unchanged random sequences or audio equivalence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityRemapQualification {
    RandomnessMayChange,
}

/// Caller must use the owner's ordinary guarded commit. Dropping this publishes
/// no project or allocation state. Remapped identities change ID-derived randomness
/// even when the source and destination happen to have the same seed.
#[must_use]
pub struct PreparedPackageImport {
    prepared: PreparedDocumentSnapshot,
    report: PackageImportReport,
}
impl PreparedPackageImport {
    pub const fn report(&self) -> &PackageImportReport {
        &self.report
    }
    pub fn candidate(&self) -> &crate::document::ProjectDocument {
        self.prepared.candidate()
    }
    #[must_use = "commit the prepared snapshot and retain the import report"]
    pub fn into_parts(self) -> (PreparedDocumentSnapshot, PackageImportReport) {
        (self.prepared, self.report)
    }
}
