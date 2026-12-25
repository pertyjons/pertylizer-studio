//! Actual package-source preparation and owner publication; no UI/ZIP/runtime claim.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/standalone_fixture.rs"]
mod fixture;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;

use perty_project::{
    authoring::{
        copy::{
            CopyAdmissionError, CopyByteCount, CopyChoiceCount, CopyEntityCount, CopyIdentityError,
            CopyLimits, CopyModelError, DefaultTuningCopy, InheritedGlideCopy, PackageCopyPlan,
        },
        revision::{DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry},
    },
    document::InstrumentInstance,
    format::{
        FormatReadLimits,
        package::{DecodedPackage, ValidatedPackage},
    },
    identity::{InstrumentId, PersistentId, ProjectNamespace},
    identity_table::EntityIdentity,
    standalone::{PresetCandidate, PresetContent},
    tuning::TuningSelection,
    values::{GlideTime, ProjectSeed},
};
use std::sync::Arc;

fn limits() -> CopyLimits {
    CopyLimits {
        selected_entities: CopyEntityCount::new(10_000),
        binding_choices: CopyChoiceCount::new(10_000),
        captured_document_bytes: CopyByteCount::new(10_000_000),
        prepared_document_bytes: CopyByteCount::new(10_000_000),
        referenced_asset_bytes: CopyByteCount::new(10_000_000),
    }
}
fn glide(seconds: f32) -> GlideTime {
    GlideTime::try_from(perty_core::Seconds::new(seconds).unwrap()).unwrap()
}
fn source() -> Arc<ValidatedPackage> {
    let mut candidate = fixture::preset();
    candidate.source_context.as_mut().unwrap().inherited_glide = Some(glide(0.25));
    admit(candidate)
}
fn admit(candidate: PresetCandidate) -> Arc<ValidatedPackage> {
    let package = ValidatedPackage::Preset(Box::new(
        candidate.validate(fixture::source_with_assets().1).unwrap(),
    ));
    let encoded = package.encode(FormatReadLimits::DEFAULT).unwrap();
    Arc::new(
        DecodedPackage::decode(&encoded, FormatReadLimits::DEFAULT)
            .unwrap()
            .validate(package.assets().clone())
            .unwrap(),
    )
}
fn instrument(package: &ValidatedPackage) -> &InstrumentInstance {
    let ValidatedPackage::Preset(preset) = package else {
        panic!("preset");
    };
    let PresetContent::Instrument(instrument) = &preset.body().content else {
        panic!("instrument");
    };
    instrument
}
fn roots(package: &ValidatedPackage, include_tuning: bool) -> Vec<EntityIdentity> {
    let ValidatedPackage::Preset(preset) = package else {
        panic!("preset");
    };
    let body = preset.body();
    std::iter::once(EntityIdentity::of(instrument(package).id))
        .chain(
            body.layouts
                .iter()
                .map(|layout| EntityIdentity::of(layout.id)),
        )
        .chain(
            body.resources
                .sampling
                .samples()
                .iter()
                .map(|sample| EntityIdentity::of(sample.id())),
        )
        .chain(
            body.resources
                .sampling
                .maps()
                .iter()
                .map(|map| EntityIdentity::of(map.id())),
        )
        .chain(
            body.resources
                .tunings
                .iter()
                .filter(|_| include_tuning)
                .map(|tuning| EntityIdentity::of(tuning.id())),
        )
        .collect()
}
fn owner(different_namespace: bool) -> (OpenInstanceRegistry, DocumentRevisionOwner) {
    let (document, assets) = fixture::source_with_assets();
    let mut candidate = document.candidate();
    candidate.metadata.name = "Destination".into();
    candidate.default_glide = glide(0.5);
    candidate.seed = Some(ProjectSeed::new(912));
    if different_namespace {
        candidate.allocation = serde_json::from_value(serde_json::json!({ "namespace": ProjectNamespace::from_bytes([93;16]), "high_water": candidate.allocation.high_water() })).unwrap();
    }
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(81);
            Ok(())
        })
        .unwrap();
    (registry, owner)
}
fn mapped<I: PersistentId>(plan: &PackageCopyPlan, id: I) -> I {
    plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap()
}

#[test]
fn decoded_package_imports_a_complete_instrument_in_one_publication_without_opening_a_source() {
    for different_namespace in [false, true] {
        let source = source();
        let original = instrument(&source);
        let (registry, mut owner) = owner(different_namespace);
        let before = owner.snapshot();
        let plan = owner
            .plan_package_copy(Arc::clone(&source), roots(&source, true))
            .unwrap();
        let expected_id = mapped(&plan, original.id);
        let mut bindings = plan.model_bindings().unwrap();
        bindings.bind_default_to_copied_tuning(original.id).unwrap();
        bindings
            .bind_inherited_glide(original.id, InheritedGlideCopy::MaterializeCaptured)
            .unwrap();
        let prepared = owner
            .prepare_instrument_package_import(&plan, &bindings, limits())
            .unwrap();
        assert!(owner.is_current(&before));
        assert_eq!(registry.registered_count().get(), 1);
        assert_eq!(
            prepared.report().source,
            perty_project::authoring::copy::PresetImportSource::Instrument(original.id)
        );
        assert_eq!(prepared.report().destination_instrument, expected_id);
        assert_eq!(prepared.report().imported_glide_override, Some(glide(0.25)));
        let imported = prepared.candidate().data().instruments.last().unwrap();
        assert_eq!(imported.id, expected_id);
        assert_eq!(imported.patch.id, mapped(&plan, original.patch.id));
        assert_ne!(imported.id, original.id);
        assert_eq!(imported.patch.metadata, original.patch.metadata);
        assert_eq!(
            imported.patch.graph.nodes.len(),
            original.patch.graph.nodes.len()
        );
        assert_eq!(imported.performance.glide_override, Some(glide(0.25)));
        let (prepared, report) = prepared.into_parts();
        let publication = owner.commit(prepared).unwrap();
        let after = publication.snapshot();
        assert_eq!(
            after.revision().ordinal().as_u64(),
            before.revision().ordinal().as_u64() + 1
        );
        assert_eq!(after.document().data().seed, before.document().data().seed);
        assert_eq!(
            after.document().data().default_tuning,
            before.document().data().default_tuning
        );
        assert_eq!(
            after.document().data().default_glide,
            before.document().data().default_glide
        );
        assert_eq!(
            after.document().data().transport,
            before.document().data().transport
        );
        assert_eq!(
            after.document().data().tracks,
            before.document().data().tracks
        );
        assert_eq!(
            after.document().data().instruments[0],
            before.document().data().instruments[0]
        );
        assert_eq!(after.document().data().instruments.len(), 2);
        assert_eq!(
            after.document().data().editor.layouts.len(),
            before.document().data().editor.layouts.len() + 1
        );
        assert_eq!(
            report.source_namespace == report.destination_namespace,
            !different_namespace
        );
        for asset in source.assets().iter() {
            assert_eq!(
                after
                    .assets()
                    .get(asset.id(), asset.encoding())
                    .unwrap()
                    .bytes(),
                asset.bytes()
            );
        }
    }
}

#[test]
fn missing_policies_and_dropped_preparation_leave_revision_and_allocation_unchanged() {
    let source = source();
    let id = instrument(&source).id;
    let (_registry, owner) = owner(false);
    let before = owner.snapshot();
    let plan = owner
        .plan_package_copy(Arc::clone(&source), roots(&source, false))
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    assert!(
        matches!(owner.prepare_instrument_package_import(&plan, &bindings, limits()), Err(CopyModelError::MissingDefaultTuning(actual)) if actual == id)
    );
    bindings
        .bind_default_tuning(id, DefaultTuningCopy::FollowDestinationDefault)
        .unwrap();
    assert!(
        matches!(owner.prepare_instrument_package_import(&plan, &bindings, limits()), Err(CopyModelError::MissingGlidePolicy(actual)) if actual == id)
    );
    bindings
        .bind_inherited_glide(id, InheritedGlideCopy::FollowDestination)
        .unwrap();
    let prepared = owner
        .prepare_instrument_package_import(&plan, &bindings, limits())
        .unwrap();
    assert_eq!(
        prepared.report().imported_tuning,
        TuningSelection::ProjectDefault {}
    );
    assert_eq!(prepared.report().imported_glide_override, None);
    assert_eq!(
        prepared.candidate().data().tunings,
        before.document().data().tunings
    );
    drop(prepared);
    assert!(owner.is_current(&before));
    assert_eq!(
        owner.snapshot().document().data().allocation,
        before.document().data().allocation
    );
}

#[test]
fn unbound_source_context_cannot_be_filled_from_coincident_destination_ids() {
    let mut candidate = fixture::preset();
    candidate.source_context = None;
    candidate.resources.tunings.clear();
    let source = admit(candidate);
    let id = instrument(&source).id;
    let (_registry, owner) = owner(false);
    let plan = owner
        .plan_package_copy(Arc::clone(&source), roots(&source, false))
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    assert!(
        matches!(bindings.bind_default_to_copied_tuning(id), Err(CopyModelError::MissingSourceTuningContext(actual)) if actual == id)
    );
    for choice in [
        InheritedGlideCopy::RequireEqualCaptured,
        InheritedGlideCopy::MaterializeCaptured,
    ] {
        assert!(
            matches!(bindings.bind_inherited_glide(id, choice), Err(CopyModelError::MissingSourceGlideContext(actual)) if actual == id)
        );
    }
    bindings
        .bind_default_tuning(id, DefaultTuningCopy::FollowDestinationDefault)
        .unwrap();
    bindings
        .bind_inherited_glide(id, InheritedGlideCopy::FollowDestination)
        .unwrap();
    let _prepared = owner
        .prepare_instrument_package_import(&plan, &bindings, limits())
        .unwrap();
}

#[test]
fn glide_comparison_is_exact_and_failed_choices_do_not_install_a_policy() {
    let source = source();
    let id = instrument(&source).id;
    let (_registry, owner) = owner(false);
    let before = owner.snapshot();
    let plan = owner
        .plan_package_copy(Arc::clone(&source), roots(&source, false))
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    assert!(
        matches!(bindings.bind_inherited_glide(id, InheritedGlideCopy::RequireEqualCaptured), Err(CopyModelError::GlideMismatch(actual)) if actual == id)
    );
    bindings
        .bind_inherited_glide(id, InheritedGlideCopy::MaterializeCaptured)
        .unwrap();
    assert!(
        matches!(bindings.bind_inherited_glide(id, InheritedGlideCopy::FollowDestination), Err(CopyModelError::DuplicateGlidePolicy(actual)) if actual == id)
    );
    assert!(owner.is_current(&before));
}

#[test]
fn source_tokens_bindings_and_captured_destination_custody_are_plan_specific() {
    let source = source();
    let id = instrument(&source).id;
    let (_registry, mut owner) = owner(false);
    let first = owner
        .plan_package_copy(Arc::clone(&source), roots(&source, false))
        .unwrap();
    let second = owner
        .plan_package_copy(Arc::clone(&source), roots(&source, false))
        .unwrap();
    let token = first.qualify_owned(id).unwrap();
    assert!(matches!(
        second.remap_owned(&token),
        Err(CopyIdentityError::ForeignSourceToken)
    ));
    let foreign = first.model_bindings().unwrap();
    assert!(matches!(
        owner.prepare_instrument_package_import(&second, &foreign, limits()),
        Err(CopyModelError::Reference(_))
    ));
    let before = owner.snapshot();
    let mut changed = before.document().candidate();
    changed.metadata.name.push_str(" edited");
    let prepared = owner
        .prepare(
            before.revision().expected(),
            changed,
            before.assets().clone(),
        )
        .unwrap();
    let _publication = owner.commit(prepared).unwrap();
    assert!(matches!(
        first.check_destination(&owner),
        Err(CopyIdentityError::DestinationNotCurrent)
    ));
    assert!(matches!(
        owner.prepare_instrument_package_import(&first, &foreign, limits()),
        Err(CopyModelError::Plan(
            CopyIdentityError::DestinationNotCurrent
        ))
    ));
}

#[test]
fn every_copy_budget_refuses_before_publication_and_exact_limits_admit() {
    let source = source();
    let id: InstrumentId = instrument(&source).id;
    let (_registry, owner) = owner(false);
    let before = owner.snapshot();
    let plan = owner
        .plan_package_copy(Arc::clone(&source), roots(&source, false))
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    bindings
        .bind_default_tuning(id, DefaultTuningCopy::FollowDestinationDefault)
        .unwrap();
    bindings
        .bind_inherited_glide(id, InheritedGlideCopy::FollowDestination)
        .unwrap();
    let prepared = owner
        .prepare_instrument_package_import(&plan, &bindings, limits())
        .unwrap();
    let source_length = match source.as_ref() {
        ValidatedPackage::Preset(preset) => serde_json::to_vec(preset.body()).unwrap().len(),
        ValidatedPackage::Template(_) => unreachable!(),
    };
    let exact = CopyLimits {
        selected_entities: CopyEntityCount::new(plan.mappings().count()),
        binding_choices: CopyChoiceCount::new(2),
        captured_document_bytes: CopyByteCount::new(
            u64::try_from(source_length + serde_json::to_vec(before.document()).unwrap().len())
                .unwrap(),
        ),
        prepared_document_bytes: CopyByteCount::new(
            u64::try_from(serde_json::to_vec(prepared.candidate()).unwrap().len()).unwrap(),
        ),
        referenced_asset_bytes: CopyByteCount::new(
            u64::try_from(
                before
                    .assets()
                    .iter()
                    .map(|asset| asset.bytes().len())
                    .sum::<usize>(),
            )
            .unwrap(),
        ),
    };
    let _exact_prepared = owner
        .prepare_instrument_package_import(&plan, &bindings, exact)
        .unwrap();
    let mut rejected = [exact; 5];
    rejected[0].selected_entities = CopyEntityCount::new(exact.selected_entities.as_usize() - 1);
    rejected[1].binding_choices = CopyChoiceCount::new(1);
    rejected[2].captured_document_bytes =
        CopyByteCount::new(exact.captured_document_bytes.as_u64() - 1);
    rejected[3].prepared_document_bytes =
        CopyByteCount::new(exact.prepared_document_bytes.as_u64() - 1);
    rejected[4].referenced_asset_bytes =
        CopyByteCount::new(exact.referenced_asset_bytes.as_u64() - 1);
    for limits in rejected {
        assert!(matches!(
            owner.prepare_instrument_package_import(&plan, &bindings, limits),
            Err(CopyModelError::Admission(
                CopyAdmissionError::SelectedEntities { .. }
                    | CopyAdmissionError::BindingChoices { .. }
                    | CopyAdmissionError::CapturedDocumentBytes { .. }
                    | CopyAdmissionError::PreparedDocumentBytes { .. }
                    | CopyAdmissionError::ReferencedAssetBytes { .. }
            ))
        ));
        assert!(owner.is_current(&before));
    }
}

#[test]
fn template_and_bare_patch_do_not_acquire_complete_instrument_attachment_policy() {
    let template = fixture::template();
    let graph = template.graph.id;
    let template = Arc::new(ValidatedPackage::Template(Box::new(
        template.validate(fixture::source_with_assets().1).unwrap(),
    )));
    let (_registry, owner) = owner(false);
    let before = owner.snapshot();
    let plan = owner
        .plan_package_copy(template, [EntityIdentity::of(graph)])
        .unwrap();
    assert!(matches!(
        owner.prepare_instrument_package_import(&plan, &plan.model_bindings().unwrap(), limits()),
        Err(CopyModelError::CompleteInstrumentPackageRequired)
    ));
    let mut bare = fixture::preset();
    let patch = instrument(&source()).patch.clone();
    let patch_id = patch.id;
    bare.content = PresetContent::Patch(Box::new(patch));
    bare.source_context = None;
    bare.resources.tunings.clear();
    let source = admit(bare);
    let plan = owner
        .plan_package_copy(source, [EntityIdentity::of(patch_id)])
        .unwrap();
    assert!(matches!(
        owner.prepare_instrument_package_import(&plan, &plan.model_bindings().unwrap(), limits()),
        Err(CopyModelError::CompleteInstrumentPackageRequired)
    ));
    assert!(owner.is_current(&before));
}

#[test]
fn equal_captured_glide_and_authored_overrides_have_distinct_explicit_policies() {
    for explicit in [false, true] {
        let mut candidate = fixture::preset();
        let context = candidate.source_context.as_mut().unwrap();
        context.inherited_glide = if explicit { None } else { Some(glide(0.5)) };
        if explicit {
            let PresetContent::Instrument(instrument) = &mut candidate.content else {
                panic!("instrument");
            };
            instrument.performance.glide_override = Some(glide(0.25));
        }
        let source = admit(candidate);
        let id = instrument(&source).id;
        let (_registry, owner) = owner(false);
        let plan = owner
            .plan_package_copy(Arc::clone(&source), roots(&source, false))
            .unwrap();
        let mut bindings = plan.model_bindings().unwrap();
        bindings
            .bind_default_tuning(id, DefaultTuningCopy::FollowDestinationDefault)
            .unwrap();
        if explicit {
            assert!(
                matches!(bindings.bind_inherited_glide(id, InheritedGlideCopy::FollowDestination), Err(CopyModelError::NotInheritedGlide(actual)) if actual == id)
            );
        } else {
            bindings
                .bind_inherited_glide(id, InheritedGlideCopy::RequireEqualCaptured)
                .unwrap();
        }
        let prepared = owner
            .prepare_instrument_package_import(&plan, &bindings, limits())
            .unwrap();
        assert_eq!(
            prepared.report().inherited_glide_policy,
            if explicit {
                None
            } else {
                Some(InheritedGlideCopy::RequireEqualCaptured)
            }
        );
        assert_eq!(
            prepared.report().imported_glide_override,
            if explicit { Some(glide(0.25)) } else { None }
        );
    }
    let mut candidate = fixture::preset();
    candidate.source_context.as_mut().unwrap().inherited_glide =
        Some(glide(f32::from_bits(0.5_f32.to_bits() + 1)));
    let source = admit(candidate);
    let (_registry, owner) = owner(false);
    let plan = owner
        .plan_package_copy(Arc::clone(&source), roots(&source, false))
        .unwrap();
    assert!(matches!(
        plan.model_bindings().unwrap().bind_inherited_glide(
            instrument(&source).id,
            InheritedGlideCopy::RequireEqualCaptured
        ),
        Err(CopyModelError::GlideMismatch(_))
    ));
}

#[test]
fn explicit_destination_map_binding_reuses_the_selected_target_without_copying_source_resources() {
    use perty_project::{graph::NodeDefinition, identity::EntityKind};
    let source = source();
    let original = instrument(&source);
    let (_registry, owner) = owner(false);
    let before = owner.snapshot();
    let selected = roots(&source, false)
        .into_iter()
        .filter(|identity| !matches!(identity.kind(), EntityKind::Sample | EntityKind::SampleMap));
    let plan = owner
        .plan_package_copy(Arc::clone(&source), selected)
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    bindings
        .bind_default_tuning(original.id, DefaultTuningCopy::FollowDestinationDefault)
        .unwrap();
    bindings
        .bind_inherited_glide(original.id, InheritedGlideCopy::FollowDestination)
        .unwrap();
    let NodeDefinition::Sampler(sampler) = &original.patch.graph.nodes[0].definition else {
        panic!("sampler");
    };
    assert!(matches!(
        owner.prepare_instrument_package_import(&plan, &bindings, limits()),
        Err(CopyModelError::Reference(perty_project::authoring::copy::CopyReferenceError::MissingBinding(actual))) if actual == EntityIdentity::of(sampler.map)
    ));
    let target = before.document().data().sampling.maps()[0].id();
    bindings.bind(sampler.map, target).unwrap();
    let prepared = owner
        .prepare_instrument_package_import(&plan, &bindings, limits())
        .unwrap();
    assert_eq!(
        prepared.candidate().data().sampling,
        before.document().data().sampling
    );
    let imported = prepared.candidate().data().instruments.last().unwrap();
    let NodeDefinition::Sampler(sampler) = &imported.patch.graph.nodes[0].definition else {
        panic!("sampler");
    };
    assert_eq!(sampler.map, target);
    assert!(owner.is_current(&before));
}

#[test]
fn another_owner_with_identical_serialized_data_and_runtime_tokens_cannot_use_the_plan() {
    let source = source();
    let (_first_registry, first) = owner(false);
    let (_second_registry, second) = owner(false);
    assert_eq!(first.snapshot().revision(), second.snapshot().revision());
    assert_eq!(first.snapshot().document(), second.snapshot().document());
    let plan = first
        .plan_package_copy(Arc::clone(&source), roots(&source, false))
        .unwrap();
    assert!(matches!(
        plan.check_destination(&second),
        Err(CopyIdentityError::DestinationNotCurrent)
    ));
    assert!(matches!(
        second.prepare_instrument_package_import(&plan, &plan.model_bindings().unwrap(), limits()),
        Err(CopyModelError::Plan(
            CopyIdentityError::DestinationNotCurrent
        ))
    ));
}

#[test]
fn new_asset_transfer_retains_bytes_after_the_package_and_plan_are_dropped() {
    use perty_project::authoring::copy::{DefaultTuningResolution, IdentityRemapQualification};
    let source = source();
    let original_id = instrument(&source).id;
    let pcm = source.assets().iter().next().unwrap();
    let (asset_id, encoding, expected_bytes) = (pcm.id(), pcm.encoding(), pcm.bytes().to_vec());
    let (candidate, assets) = canonical_fixture::fixture();
    assert_eq!(assets.iter().count(), 0);
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let mut owner = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(82);
            Ok(())
        })
        .unwrap();
    let before = owner.snapshot();
    let plan = owner
        .plan_package_copy(Arc::clone(&source), roots(&source, true))
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    bindings.bind_default_to_copied_tuning(original_id).unwrap();
    bindings
        .bind_inherited_glide(original_id, InheritedGlideCopy::MaterializeCaptured)
        .unwrap();
    let exact = CopyLimits {
        referenced_asset_bytes: CopyByteCount::new(u64::try_from(expected_bytes.len()).unwrap()),
        ..limits()
    };
    let short = CopyLimits {
        referenced_asset_bytes: CopyByteCount::new(exact.referenced_asset_bytes.as_u64() - 1),
        ..exact
    };
    assert!(matches!(
        owner.prepare_instrument_package_import(&plan, &bindings, short),
        Err(CopyModelError::Admission(
            CopyAdmissionError::ReferencedAssetBytes { .. }
        ))
    ));
    assert!(owner.is_current(&before));
    assert_eq!(owner.snapshot().assets().iter().count(), 0);
    let prepared = owner
        .prepare_instrument_package_import(&plan, &bindings, exact)
        .unwrap();
    assert_eq!(
        prepared.report().randomness,
        IdentityRemapQualification::RandomnessMayChange
    );
    assert!(matches!(
        prepared.report().default_tuning_resolution,
        Some(DefaultTuningResolution::CopiedDefinition(_))
    ));
    drop(bindings);
    drop(plan);
    drop(source);
    let (prepared, _report) = prepared.into_parts();
    let _publication = owner.commit(prepared).unwrap();
    let after = owner.snapshot();
    assert_eq!(after.assets().iter().count(), 1);
    assert_eq!(
        after.assets().get(asset_id, encoding).unwrap().bytes(),
        expected_bytes
    );
    assert_eq!(registry.registered_count().get(), 1);
}

#[test]
fn existing_destination_tuning_choice_is_reported_separately_from_a_copied_definition() {
    use perty_project::{
        authoring::{AllocationAuthority, copy::DefaultTuningResolution},
        identity::{KeyboardMappingId, TuningId},
    };
    let source = source();
    let id = instrument(&source).id;
    let (_registry, mut owner) = owner(false);
    let before = owner.snapshot();
    let mut candidate = before.document().candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let target = batch.allocate::<TuningId>().unwrap();
    let mapping = batch.allocate::<KeyboardMappingId>().unwrap();
    let mut definition = serde_json::to_value(&candidate.tunings[0]).unwrap();
    definition["id"] = serde_json::json!(target);
    definition["mapping"]["id"] = serde_json::json!(mapping);
    definition["name"] = serde_json::json!("Explicit destination tuning");
    candidate
        .tunings
        .push(serde_json::from_value(definition).unwrap());
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let prepared = owner
        .prepare(
            before.revision().expected(),
            candidate,
            before.assets().clone(),
        )
        .unwrap();
    let _publication = owner.commit(prepared).unwrap();
    assert_ne!(target, before.document().data().default_tuning);
    let plan = owner
        .plan_package_copy(Arc::clone(&source), roots(&source, false))
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    bindings
        .bind_default_tuning(id, DefaultTuningCopy::Definition(target))
        .unwrap();
    bindings
        .bind_inherited_glide(id, InheritedGlideCopy::FollowDestination)
        .unwrap();
    let prepared = owner
        .prepare_instrument_package_import(&plan, &bindings, limits())
        .unwrap();
    assert_eq!(
        prepared.report().imported_tuning,
        TuningSelection::Definition { tuning: target }
    );
    assert_eq!(
        prepared.report().default_tuning_resolution,
        Some(DefaultTuningResolution::ExistingDefinition(target))
    );
    assert_eq!(
        prepared.candidate().data().default_tuning,
        before.document().data().default_tuning
    );
    assert_eq!(
        prepared
            .candidate()
            .data()
            .instruments
            .last()
            .unwrap()
            .performance
            .tuning,
        TuningSelection::Definition { tuning: target }
    );
}
