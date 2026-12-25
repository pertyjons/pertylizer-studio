//! Real create-new-instrument results from a bare package, without a source instrument.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/standalone_fixture.rs"]
mod fixture;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;

use perty_project::{
    authoring::{
        copy::{
            BarePatchCreationSettings, CopyAdmissionError, CopyByteCount, CopyChoiceCount,
            CopyEntityCount, CopyIdentityError, CopyLimits, CopyModelError, PresetImportSource,
        },
        revision::{DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry},
    },
    document::{ChannelMix, InstrumentCategory, PatchDefinition},
    format::{
        FormatReadLimits,
        package::{DecodedPackage, ValidatedPackage},
    },
    graph::NodeDefinition,
    identity::{AllocationError, EntityKind, ProjectNamespace, TuningId},
    identity_table::EntityIdentity,
    standalone::PresetContent,
    tuning::TuningSelection,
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
fn source() -> Arc<ValidatedPackage> {
    let mut candidate = fixture::preset();
    let PresetContent::Instrument(instrument) = candidate.content else {
        panic!("instrument");
    };
    let mut patch = instrument.patch;
    patch.output_trim = serde_json::from_str("0.625").unwrap();
    candidate.content = PresetContent::Patch(Box::new(patch));
    candidate.source_context = None;
    candidate.resources.tunings.clear();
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
fn patch(package: &ValidatedPackage) -> &PatchDefinition {
    let ValidatedPackage::Preset(preset) = package else {
        panic!("preset");
    };
    let PresetContent::Patch(patch) = &preset.body().content else {
        panic!("patch");
    };
    patch
}
fn roots(package: &ValidatedPackage) -> Vec<EntityIdentity> {
    let ValidatedPackage::Preset(preset) = package else {
        panic!("preset");
    };
    let body = preset.body();
    std::iter::once(EntityIdentity::of(patch(package).id))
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
        .collect()
}
fn settings() -> BarePatchCreationSettings {
    let source = fixture::source();
    let performance = source.data().instruments[0].performance.clone();
    BarePatchCreationSettings {
        name: "Created instrument".into(),
        description: "Explicit destination intent".into(),
        category: InstrumentCategory::Keys,
        color: Some(serde_json::from_str("[10,20,30,255]").unwrap()),
        performance,
        trim: serde_json::from_str("0.75").unwrap(),
        channel_mix: ChannelMix {
            volume: serde_json::from_str("0.4").unwrap(),
            pan: serde_json::from_str("-0.2").unwrap(),
            mute: true,
        },
    }
}
fn open(
    candidate: perty_project::document::ProjectCandidate,
    assets: perty_project::assets::CanonicalAssets,
) -> (OpenInstanceRegistry, DocumentRevisionOwner) {
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(83);
            Ok(())
        })
        .unwrap();
    (registry, owner)
}
fn empty_owner() -> (OpenInstanceRegistry, DocumentRevisionOwner) {
    let (candidate, assets) = canonical_fixture::fixture();
    open(candidate, assets)
}

#[test]
fn bare_patch_creates_one_real_instrument_channel_and_graph_with_explicit_settings() {
    let source = source();
    let original = patch(&source);
    let (registry, mut owner) = empty_owner();
    let before = owner.snapshot();
    let plan = owner
        .plan_bare_patch_package_import(Arc::clone(&source), roots(&source))
        .unwrap();
    let copy = plan.copy_plan();
    assert!(copy.qualify_owned(plan.instrument()).is_err());
    assert!(copy.qualify_owned(plan.channel()).is_err());
    assert!(copy.qualify_owned(plan.inserts()).is_err());
    let creation = settings();
    let prepared = owner
        .prepare_bare_patch_package_import(
            &plan,
            &copy.model_bindings().unwrap(),
            &creation,
            limits(),
        )
        .unwrap();
    assert!(owner.is_current(&before));
    assert_eq!(registry.registered_count().get(), 1);
    assert_eq!(
        prepared.report().source,
        PresetImportSource::Patch(original.id)
    );
    assert_eq!(prepared.report().destination_instrument, plan.instrument());
    assert_eq!(prepared.report().source_context, None);
    assert_eq!(prepared.report().default_tuning_resolution, None);
    assert_eq!(prepared.report().inherited_glide_policy, None);
    let instrument = &prepared.candidate().data().instruments[0];
    assert_eq!(instrument.id, plan.instrument());
    assert_eq!(instrument.channel.id, plan.channel());
    assert_eq!(instrument.channel.inserts.id, plan.inserts());
    assert!(instrument.channel.inserts.nodes.is_empty());
    assert!(instrument.channel.inserts.edges.is_empty());
    assert_eq!(instrument.channel.inserts.output, None);
    assert!(instrument.channel.insert_order.is_empty());
    assert_eq!(instrument.name, creation.name);
    assert_eq!(instrument.description, creation.description);
    assert_eq!(instrument.category, creation.category);
    assert_eq!(instrument.color, creation.color);
    assert_eq!(instrument.performance, creation.performance);
    assert_eq!(instrument.channel.mix, creation.channel_mix);
    assert_eq!(instrument.trim, creation.trim);
    assert_eq!(instrument.patch.metadata, original.metadata);
    assert_eq!(instrument.patch.output_trim, original.output_trim);
    assert_eq!(
        instrument.patch.graph.nodes.len(),
        original.graph.nodes.len()
    );
    let graph = copy
        .remap_owned(&copy.qualify_owned(original.graph.id).unwrap())
        .unwrap();
    assert_eq!(instrument.patch.graph.id, graph);
    assert_eq!(
        prepared.candidate().data().editor.layouts[0].scope.graph(),
        Some(graph)
    );
    assert_eq!(
        &prepared.candidate().data().allocation,
        copy.candidate_allocation()
    );
    assert_eq!(
        prepared.candidate().data().tracks,
        before.document().data().tracks
    );
    assert_eq!(
        prepared.candidate().data().seed,
        before.document().data().seed
    );
    assert_eq!(
        prepared.candidate().data().default_glide,
        before.document().data().default_glide
    );
    assert_eq!(
        prepared.candidate().data().default_tuning,
        before.document().data().default_tuning
    );
    assert_eq!(
        prepared.candidate().data().metadata,
        before.document().data().metadata
    );
    assert_eq!(
        prepared.candidate().data().transport,
        before.document().data().transport
    );
    assert_eq!(
        prepared.candidate().data().master,
        before.document().data().master
    );
    assert_eq!(
        prepared.candidate().data().returns,
        before.document().data().returns
    );
    assert_eq!(
        prepared.candidate().data().automation,
        before.document().data().automation
    );
    assert_eq!(
        prepared.candidate().data().patterns,
        before.document().data().patterns
    );
    let (prepared, _report) = prepared.into_parts();
    let publication = owner.commit(prepared).unwrap();
    assert_eq!(
        publication.snapshot().revision().ordinal().as_u64(),
        before.revision().ordinal().as_u64() + 1
    );
    for asset in source.assets().iter() {
        assert_eq!(
            publication
                .snapshot()
                .assets()
                .get(asset.id(), asset.encoding())
                .unwrap()
                .bytes(),
            asset.bytes()
        );
    }
    let snapshot = publication.snapshot();
    let encoded = perty_project::format::encode_envelope(
        snapshot.document(),
        snapshot.assets(),
        perty_project::format::PublicationId::from([7; 32]),
        FormatReadLimits::DEFAULT,
    )
    .unwrap();
    let decoded =
        perty_project::format::DecodedEnvelope::decode(&encoded, FormatReadLimits::DEFAULT)
            .unwrap()
            .validate(snapshot.assets())
            .unwrap();
    assert_eq!(&decoded, snapshot.document());
    assert_eq!(
        perty_project::format::SemanticProjectDigest::of(&decoded).unwrap(),
        perty_project::format::SemanticProjectDigest::of(snapshot.document()).unwrap()
    );
}

#[test]
fn wrong_package_shape_and_missing_patch_selection_refuse_before_creation() {
    let (_registry, owner) = empty_owner();
    let before = owner.snapshot();
    let instrument = Arc::new(ValidatedPackage::Preset(Box::new(
        fixture::preset()
            .validate(fixture::source_with_assets().1)
            .unwrap(),
    )));
    let template = Arc::new(ValidatedPackage::Template(Box::new(
        fixture::template()
            .validate(fixture::source_with_assets().1)
            .unwrap(),
    )));
    for package in [instrument, template] {
        assert!(matches!(
            owner.plan_bare_patch_package_import(package, []),
            Err(CopyModelError::BarePatchPackageRequired)
        ));
    }
    let source = source();
    assert!(
        matches!(owner.plan_bare_patch_package_import(Arc::clone(&source), []), Err(CopyModelError::Plan(CopyIdentityError::External(actual))) if actual == EntityIdentity::of(patch(&source).id))
    );
    assert!(owner.is_current(&before));
}

#[test]
fn omitted_layout_and_invalid_creation_references_never_publish_an_instrument() {
    let source = source();
    let (_registry, owner) = empty_owner();
    let before = owner.snapshot();
    let selected = roots(&source)
        .into_iter()
        .filter(|identity| identity.kind() != EntityKind::EditorLayout);
    let plan = owner
        .plan_bare_patch_package_import(Arc::clone(&source), selected)
        .unwrap();
    assert!(matches!(
        owner.prepare_bare_patch_package_import(
            &plan,
            &plan.copy_plan().model_bindings().unwrap(),
            &settings(),
            limits()
        ),
        Err(CopyModelError::LayoutNotSelected(_))
    ));
    let plan = owner
        .plan_bare_patch_package_import(Arc::clone(&source), roots(&source))
        .unwrap();
    let mut creation = settings();
    creation.performance.tuning = TuningSelection::Definition {
        tuning: TuningId::try_from(u64::MAX).unwrap(),
    };
    let error = owner
        .prepare_bare_patch_package_import(
            &plan,
            &plan.copy_plan().model_bindings().unwrap(),
            &creation,
            limits(),
        )
        .err()
        .unwrap();
    let CopyModelError::Publication(error) = error else {
        panic!("whole-candidate validation");
    };
    let perty_project::authoring::revision::RevisionError::Document(error) = *error else {
        panic!("document validation");
    };
    assert!(matches!(
        *error,
        perty_project::document::DocumentError::Reference {
            field: "instrument.tuning",
            ..
        }
    ));
    let prepared = owner
        .prepare_bare_patch_package_import(
            &plan,
            &plan.copy_plan().model_bindings().unwrap(),
            &settings(),
            limits(),
        )
        .unwrap();
    drop(prepared);
    assert!(owner.is_current(&before));
    assert!(owner.snapshot().document().data().instruments.is_empty());
    let mut self_tap = settings();
    self_tap.performance.sidechain = Some(perty_project::document::AudioTap {
        owner: perty_project::document::AudioTapOwner::Channel(plan.channel()),
        position: perty_project::document::TapPosition::PostFader,
    });
    let prepared = owner
        .prepare_bare_patch_package_import(
            &plan,
            &plan.copy_plan().model_bindings().unwrap(),
            &self_tap,
            limits(),
        )
        .unwrap();
    assert_eq!(
        prepared.candidate().data().instruments[0]
            .performance
            .sidechain,
        self_tap.performance.sidechain
    );
}

#[test]
fn existing_instruments_and_resources_are_preserved_with_explicit_destination_map_binding() {
    use perty_project::authoring::copy::CopyReferenceError;
    let source = source();
    let (document, assets) = fixture::source_with_assets();
    let (_registry, owner) = open(document.candidate(), assets);
    let before = owner.snapshot();
    let selected = roots(&source)
        .into_iter()
        .filter(|identity| !matches!(identity.kind(), EntityKind::Sample | EntityKind::SampleMap));
    let plan = owner
        .plan_bare_patch_package_import(Arc::clone(&source), selected)
        .unwrap();
    let mut bindings = plan.copy_plan().model_bindings().unwrap();
    let NodeDefinition::Sampler(sampler) = &patch(&source).graph.nodes[0].definition else {
        panic!("sampler");
    };
    assert!(
        matches!(owner.prepare_bare_patch_package_import(&plan, &bindings, &settings(), limits()), Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(actual))) if actual == EntityIdentity::of(sampler.map))
    );
    let target = before.document().data().sampling.maps()[0].id();
    bindings.bind(sampler.map, target).unwrap();
    let prepared = owner
        .prepare_bare_patch_package_import(&plan, &bindings, &settings(), limits())
        .unwrap();
    let data = prepared.candidate().data();
    assert_eq!(data.instruments.len(), 2);
    assert_eq!(data.instruments[0], before.document().data().instruments[0]);
    assert_eq!(data.sampling, before.document().data().sampling);
    assert_eq!(data.tunings, before.document().data().tunings);
    let NodeDefinition::Sampler(sampler) = &data.instruments[1].patch.graph.nodes[0].definition
    else {
        panic!("sampler");
    };
    assert_eq!(sampler.map, target);
}

#[test]
fn destination_creation_exhaustion_after_source_remapping_leaves_allocation_unchanged() {
    let source = source();
    let (_registry, owner) = empty_owner();
    let selected_count = owner
        .plan_package_copy(Arc::clone(&source), roots(&source))
        .unwrap()
        .mappings()
        .count();
    let (mut candidate, assets) = canonical_fixture::fixture();
    let high_water = u64::MAX - u64::try_from(selected_count).unwrap() - 2;
    candidate.allocation = serde_json::from_value(serde_json::json!({"namespace":ProjectNamespace::from_bytes([23;16]),"high_water":high_water.to_string()})).unwrap();
    let (_registry, owner) = open(candidate, assets);
    let before = owner.snapshot();
    assert!(matches!(
        owner.plan_bare_patch_package_import(Arc::clone(&source), roots(&source)),
        Err(CopyModelError::Plan(CopyIdentityError::Allocation(
            AllocationError::Exhausted
        )))
    ));
    assert!(owner.is_current(&before));
    assert_eq!(
        owner
            .snapshot()
            .document()
            .data()
            .allocation
            .high_water()
            .as_u64(),
        high_water
    );
    let mut candidate = before.document().candidate();
    let high_water = u64::MAX - u64::try_from(selected_count).unwrap() - 3;
    candidate.allocation = serde_json::from_value(serde_json::json!({"namespace":ProjectNamespace::from_bytes([23;16]),"high_water":high_water.to_string()})).unwrap();
    let (_registry, owner) = open(candidate, before.assets().clone());
    let plan = owner
        .plan_bare_patch_package_import(Arc::clone(&source), roots(&source))
        .unwrap();
    assert_eq!(
        plan.copy_plan()
            .candidate_allocation()
            .high_water()
            .as_u64(),
        u64::MAX
    );
    let _prepared = owner
        .prepare_bare_patch_package_import(
            &plan,
            &plan.copy_plan().model_bindings().unwrap(),
            &settings(),
            limits(),
        )
        .unwrap();
}

#[test]
fn source_binding_and_stale_destination_guards_apply_to_the_creation_operation() {
    let source = source();
    let (_registry, mut owner) = empty_owner();
    let first = owner
        .plan_bare_patch_package_import(Arc::clone(&source), roots(&source))
        .unwrap();
    let second = owner
        .plan_bare_patch_package_import(Arc::clone(&source), roots(&source))
        .unwrap();
    assert!(matches!(
        owner.prepare_bare_patch_package_import(
            &second,
            &first.copy_plan().model_bindings().unwrap(),
            &settings(),
            limits()
        ),
        Err(CopyModelError::Reference(
            perty_project::authoring::copy::CopyReferenceError::ForeignBindings
        ))
    ));
    let prepared = owner
        .prepare_bare_patch_package_import(
            &first,
            &first.copy_plan().model_bindings().unwrap(),
            &settings(),
            limits(),
        )
        .unwrap();
    let (prepared, _report) = prepared.into_parts();
    let _publication = owner.commit(prepared).unwrap();
    let before = owner.snapshot();
    assert!(matches!(
        owner.prepare_bare_patch_package_import(
            &second,
            &second.copy_plan().model_bindings().unwrap(),
            &settings(),
            limits()
        ),
        Err(CopyModelError::Plan(
            CopyIdentityError::DestinationNotCurrent
        ))
    ));
    assert!(owner.is_current(&before));
}

#[test]
fn exact_result_budget_includes_the_three_created_entities_and_refuses_one_byte_short() {
    let source = source();
    let (_registry, owner) = empty_owner();
    let before = owner.snapshot();
    let plan = owner
        .plan_bare_patch_package_import(Arc::clone(&source), roots(&source))
        .unwrap();
    let bindings = plan.copy_plan().model_bindings().unwrap();
    let prepared = owner
        .prepare_bare_patch_package_import(&plan, &bindings, &settings(), limits())
        .unwrap();
    let exact = CopyLimits {
        selected_entities: CopyEntityCount::new(plan.copy_plan().mappings().count()),
        binding_choices: CopyChoiceCount::new(0),
        prepared_document_bytes: CopyByteCount::new(
            u64::try_from(serde_json::to_vec(prepared.candidate()).unwrap().len()).unwrap(),
        ),
        ..limits()
    };
    let _prepared = owner
        .prepare_bare_patch_package_import(&plan, &bindings, &settings(), exact)
        .unwrap();
    let short = CopyLimits {
        prepared_document_bytes: CopyByteCount::new(exact.prepared_document_bytes.as_u64() - 1),
        ..exact
    };
    assert!(matches!(
        owner.prepare_bare_patch_package_import(&plan, &bindings, &settings(), short),
        Err(CopyModelError::Admission(
            CopyAdmissionError::PreparedDocumentBytes { .. }
        ))
    ));
    let short_selection = CopyLimits {
        selected_entities: CopyEntityCount::new(exact.selected_entities.as_usize() - 1),
        ..exact
    };
    assert!(
        matches!(owner.prepare_bare_patch_package_import(&plan, &bindings, &settings(), short_selection), Err(CopyModelError::Admission(CopyAdmissionError::SelectedEntities { actual, .. })) if actual == exact.selected_entities)
    );
    assert!(owner.is_current(&before));
}
