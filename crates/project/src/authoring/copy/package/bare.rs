//! Create a real destination instrument around a bare canonical patch.
use super::{
    CopyContext, CopyDestination, CopyIdentityError, CopyLimits, CopyModelBindings, CopyModelError,
    CopySource, IdentityRemapQualification, PackageCopyPlan, PackageImportReport,
    PreparedPackageImport, PresetImportSource, context,
};
use crate::{
    authoring::{
        AllocationBatch,
        copy::{
            admission::{admit_input, admit_result},
            composite::check_identity_delta_with_creations,
            editor::associated_layout,
            instrument::copy_patch,
            stage_mapping_with,
        },
        revision::DocumentRevisionOwner,
    },
    document::{
        ChannelMix, ChannelStrip, InstrumentCategory, InstrumentInstance, PatchDefinition,
        PerformanceSettings,
    },
    format::package::ValidatedPackage,
    graph::GraphDefinition,
    identity::{AllocationError, ChannelId, GraphId, InstrumentId},
    identity_table::EntityIdentity,
    standalone::PresetContent,
    values::{LinearGain, ProjectColor},
};
use std::{collections::BTreeSet, sync::Arc};

/// Explicit new-destination settings, never values attributed to a source project.
/// References in performance settings name destination entities, including typed
/// provisional creation IDs from this plan. Whole-candidate validation checks them.
#[derive(Debug, Clone, PartialEq)]
pub struct BarePatchCreationSettings {
    pub name: String,
    pub description: String,
    pub category: InstrumentCategory,
    pub color: Option<ProjectColor>,
    pub performance: PerformanceSettings,
    pub trim: LinearGain,
    pub channel_mix: ChannelMix,
}

#[derive(Debug)]
struct CreatedInstrument {
    instrument: InstrumentId,
    channel: ChannelId,
    inserts: GraphId,
}
impl CreatedInstrument {
    fn allocate(batch: &mut AllocationBatch) -> Result<Self, AllocationError> {
        Ok(Self {
            instrument: batch.allocate()?,
            channel: batch.allocate()?,
            inserts: batch.allocate()?,
        })
    }
    fn identities(&self) -> BTreeSet<EntityIdentity> {
        BTreeSet::from([
            EntityIdentity::of(self.instrument),
            EntityIdentity::of(self.channel),
            EntityIdentity::of(self.inserts),
        ])
    }
}

/// One selected bare patch and three real destination creations allocated in the
/// same provisional batch as its remaps. No instrument is invented in the source.
#[derive(Debug)]
#[must_use]
pub struct BarePatchImportPlan {
    copy: PackageCopyPlan,
    created: CreatedInstrument,
}
impl BarePatchImportPlan {
    pub const fn copy_plan(&self) -> &PackageCopyPlan {
        &self.copy
    }
    pub const fn instrument(&self) -> InstrumentId {
        self.created.instrument
    }
    pub const fn channel(&self) -> ChannelId {
        self.created.channel
    }
    pub const fn inserts(&self) -> GraphId {
        self.created.inserts
    }
}

fn bare_patch(package: &ValidatedPackage) -> Result<&PatchDefinition, CopyModelError> {
    match package {
        ValidatedPackage::Preset(preset) => match &preset.body().content {
            PresetContent::Patch(patch) => Ok(patch),
            PresetContent::Instrument(_) => Err(CopyModelError::BarePatchPackageRequired),
        },
        ValidatedPackage::Template(_) => Err(CopyModelError::BarePatchPackageRequired),
    }
}

impl DocumentRevisionOwner {
    /// Stage source remaps and a new instrument/channel/empty insert graph in one
    /// private allocation batch. The selected frontier must include the patch.
    /// Resources and associated layouts follow the ordinary explicit copy policy.
    pub fn plan_bare_patch_package_import(
        &self,
        source: Arc<ValidatedPackage>,
        selected: impl IntoIterator<Item = EntityIdentity>,
    ) -> Result<BarePatchImportPlan, CopyModelError> {
        let patch = bare_patch(&source)?.id;
        let ValidatedPackage::Preset(preset) = source.as_ref() else {
            return Err(CopyModelError::BarePatchPackageRequired);
        };
        let census = preset.identity_table().clone();
        let closure = census.owned_closure(selected)?;
        if !closure.contains(patch) {
            return Err(CopyIdentityError::External(EntityIdentity::of(patch)).into());
        }
        let captured = CopySource::package(Arc::clone(&source))?;
        let destination = self.snapshot();
        let (mappings, allocation, created) = stage_mapping_with(
            &closure,
            captured.allocation(),
            &destination.document().data().allocation,
            CreatedInstrument::allocate,
        )
        .map_err(CopyIdentityError::from)?;
        let copy = PackageCopyPlan {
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
        };
        Ok(BarePatchImportPlan { copy, created })
    }

    /// Prepare a create-new-instrument result, retaining graph-scoped layouts.
    /// Creation settings are caller-authored destination intent. No root setting,
    /// existing instrument or track is replaced, and no source performance is inferred.
    pub fn prepare_bare_patch_package_import(
        &self,
        plan: &BarePatchImportPlan,
        bindings: &CopyModelBindings<'_>,
        creation: &BarePatchCreationSettings,
        limits: CopyLimits,
    ) -> Result<PreparedPackageImport, CopyModelError> {
        let copy = &plan.copy;
        copy.check_destination(self)?;
        let source = bare_patch(copy.source.as_ref())?;
        let captured = &copy.context;
        bindings.check_plan(captured)?;
        admit_input(captured, bindings, limits)?;
        let before = copy
            .destination
            .document()
            .identity_table()
            .map_err(|error| CopyModelError::CopyCensus(Box::new(error)))?;
        let (audited, audit) = bindings.audited();
        let patch = copy_patch(captured, source, &audited)?;
        let layouts = captured
            .source
            .layouts()
            .iter()
            .map(|layout| {
                if !captured.closure.contains(layout.id) {
                    return Err(CopyModelError::LayoutNotSelected(layout.id));
                }
                associated_layout(captured, layout)
            })
            .collect::<Result<Vec<_>, CopyModelError>>()?;
        let mut candidate = copy.destination.document().candidate();
        candidate.allocation = captured.allocation.clone();
        candidate.tunings = captured.copy_tunings(&audited)?.into_definitions();
        let (sampling, assets) = captured.copy_sampling(&audited)?.into_parts();
        candidate.sampling = sampling;
        candidate.editor.layouts.extend(layouts);
        let BarePatchCreationSettings {
            name,
            description,
            category,
            color,
            performance,
            trim,
            channel_mix,
        } = creation;
        candidate.instruments.push(InstrumentInstance {
            id: plan.created.instrument,
            name: name.clone(),
            description: description.clone(),
            category: *category,
            color: *color,
            performance: performance.clone(),
            trim: *trim,
            patch,
            channel: ChannelStrip {
                id: plan.created.channel,
                mix: channel_mix.clone(),
                inserts: GraphDefinition {
                    id: plan.created.inserts,
                    nodes: vec![],
                    edges: vec![],
                    output: None,
                },
                insert_order: vec![],
            },
        });
        audit.finish(&bindings.expected_uses())?;
        let report = PackageImportReport {
            source: PresetImportSource::Patch(source.id),
            destination_instrument: plan.created.instrument,
            source_namespace: captured.source.allocation().namespace(),
            destination_namespace: candidate.allocation.namespace(),
            source_context: context(copy.source.as_ref()).cloned(),
            imported_tuning: performance.tuning,
            imported_glide_override: performance.glide_override,
            inherited_glide_policy: None,
            default_tuning_resolution: None,
            randomness: IdentityRemapQualification::RandomnessMayChange,
        };
        let prepared = self
            .prepare(copy.destination.revision().expected(), candidate, assets)
            .map_err(|error| CopyModelError::Publication(Box::new(error)))?;
        check_identity_delta_with_creations(
            captured,
            &before,
            prepared.candidate(),
            &BTreeSet::new(),
            &plan.created.identities(),
        )?;
        admit_result(prepared.encoded_length(), prepared.assets(), limits)?;
        Ok(PreparedPackageImport { prepared, report })
    }
}
