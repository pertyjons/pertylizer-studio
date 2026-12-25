//! Playable sampling transactions retain source semantics and historical budgets.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/sample_map_fixture.rs"]
mod sampling_fixture;
use perty_core::{DeviceSampleRate, MidiNote};
use perty_project::{
    assets::{
        AssetEncoding, CanonicalAsset, CanonicalAssets, PcmShape, SourceChannelCount,
        SourceFrameCount, SourceSampleRate,
    },
    authoring::{
        operations::*,
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    },
    document::ProjectCandidate,
    graph::NodeDefinition,
    sampling::{SampleDefaults, SampleFrame, SampleOrigin, SampleRegion, SampleSource},
};
fn limits() -> ApplicationLimits {
    ApplicationLimits {
        operations: OperationCount::new(16),
        document_bytes: DocumentByteCount::new(1_000_000),
        history_units: HistoryUnitCount::new(16),
        history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
        restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
        retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
        preparation_bytes: PreparationByteCount::new(4_000_000),
        copy_entities: perty_project::authoring::copy::CopyEntityCount::new(4096),
        copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(4096),
    }
}
fn open(
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
    limits: ApplicationLimits,
) -> ApplicationCore {
    ApplicationCore::new(
        OpenInstanceRegistry::new(OpenInstanceCount::new(1))
            .open(candidate, assets)
            .unwrap(),
        limits,
    )
    .unwrap()
}
fn pcm(value: f32) -> CanonicalAsset {
    CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
            SourceChannelCount::try_from(1).unwrap(),
            SourceFrameCount::try_from(8).unwrap(),
        ),
        &[value; 8],
    )
    .unwrap()
}
fn metadata() -> SampleImportMetadata {
    SampleImportMetadata {
        name: "Fresh sample".into(),
        description: "Keep authored defaults".into(),
        defaults: SampleDefaults::new(
            Some(MidiNote::A4),
            Some(SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap()),
            None,
        )
        .unwrap(),
        source: SampleSource::new(
            SampleOrigin::Imported {
                path_hint: Some("source.wav".into()),
            },
            None,
        ),
    }
}
fn import(value: f32) -> PcmSampleImport {
    PcmSampleImport::new(pcm(value), None, metadata(), None).unwrap()
}
fn execute(core: &mut ApplicationCore, edit: AtomicEdit) -> OperationResult {
    core.execute(core.snapshot().revision().expected(), edit)
        .unwrap()
}
#[test]
fn import_materializes_metadata_and_repeated_import_is_a_fresh_entity_with_shared_bytes() {
    let (candidate, assets) = canonical_fixture::fixture();
    let mut core = open(candidate, assets, limits());
    let first = execute(
        &mut core,
        AtomicEdit::single(ProjectOperation::ImportPcmSample(import(0.25))),
    );
    assert_eq!(first.effect(), OperationEffect::Complete);
    assert_eq!(first.compile_impact(), CompileImpact::Plan);
    assert_eq!(first.created().len(), 1);
    let snapshot = core.snapshot();
    let sample = &snapshot.document().data().sampling.samples()[0];
    assert_eq!(sample.name(), metadata().name);
    assert_eq!(sample.description(), metadata().description);
    assert_eq!(sample.defaults(), metadata().defaults);
    assert_eq!(sample.source(), &metadata().source);
    assert_eq!(snapshot.assets().iter().count(), 1);
    let second = execute(
        &mut core,
        AtomicEdit::single(ProjectOperation::ImportPcmSample(import(0.25))),
    );
    assert_eq!(second.effect(), OperationEffect::Complete);
    assert_ne!(first.created(), second.created());
    assert_eq!(core.snapshot().assets().iter().count(), 1);
    assert_eq!(core.history().len(), 2);
}
#[test]
fn mapped_import_and_created_by_sampler_binding_publish_once_and_preserve_every_sampler_setting() {
    let (candidate, assets) = sampling_fixture::fixture();
    let settings = candidate.sampling.maps()[0].zones()[0].settings();
    let node = candidate
        .master
        .effects
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Sampler(_)))
        .unwrap();
    let id = node.id;
    let old = node.definition.clone();
    let graph = candidate.master.effects.id;
    let mut core = open(candidate, assets, limits());
    let imported = PcmSampleImport::new(
        pcm(0.75),
        None,
        metadata(),
        Some(OneZoneMapDraft {
            name: "Imported map".into(),
            selection: perty_project::sampling::ZoneSelection::FirstMatch,
            settings,
        }),
    )
    .unwrap();
    let result = execute(
        &mut core,
        AtomicEdit::new(vec![
            ProjectOperation::ImportPcmSample(imported),
            ProjectOperation::BindSamplerMap {
                graph,
                node: id,
                map: SampleMapTarget::CreatedBy(OperationPosition::new(0)),
            },
        ]),
    );
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.created().len(), 3);
    assert_eq!(core.history().len(), 1);
    let snapshot = core.snapshot();
    let new = snapshot
        .document()
        .data()
        .master
        .effects
        .nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap();
    let NodeDefinition::Sampler(mut expected) = old else {
        panic!()
    };
    let NodeDefinition::Sampler(actual) = &new.definition else {
        panic!()
    };
    assert_ne!(expected.map, actual.map);
    expected.map = actual.map;
    assert_eq!(&expected, actual);
    let map = snapshot
        .document()
        .data()
        .sampling
        .maps()
        .iter()
        .find(|m| m.id() == actual.map)
        .unwrap();
    assert_eq!(map.zones()[0].settings(), settings);
    assert_eq!(map.name(), "Imported map");
}
#[test]
fn bare_import_cannot_satisfy_created_map_dependency_and_rolls_back_assets_and_allocation() {
    let (candidate, assets) = sampling_fixture::fixture();
    let graph = candidate.master.effects.id;
    let node = candidate
        .master
        .effects
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Sampler(_)))
        .unwrap()
        .id;
    let mut core = open(candidate, assets, limits());
    let before = core.snapshot();
    let result = execute(
        &mut core,
        AtomicEdit::new(vec![
            ProjectOperation::ImportPcmSample(import(0.75)),
            ProjectOperation::BindSamplerMap {
                graph,
                node,
                map: SampleMapTarget::CreatedBy(OperationPosition::new(0)),
            },
        ]),
    );
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(
        core.snapshot().document().data().allocation,
        before.document().data().allocation
    );
    assert_eq!(
        core.snapshot().assets().iter().count(),
        before.assets().iter().count()
    );
}
#[test]
fn deleted_payloads_still_count_against_retained_budget_but_identical_bytes_can_be_reattached() {
    let bytes = u64::try_from(pcm(0.25).bytes().len()).unwrap();
    let (candidate, assets) = canonical_fixture::fixture();
    let mut core = open(
        candidate,
        assets,
        ApplicationLimits {
            retained_asset_bytes: RetainedAssetByteCount::new(bytes),
            ..limits()
        },
    );
    assert_eq!(
        execute(
            &mut core,
            AtomicEdit::single(ProjectOperation::ImportPcmSample(import(0.25))),
        )
        .effect(),
        OperationEffect::Complete
    );
    let id = core.snapshot().document().data().sampling.samples()[0].id();
    let removed = execute(
        &mut core,
        AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Sample(id))),
    );
    assert_eq!(removed.effect(), OperationEffect::Complete);
    assert_eq!(core.snapshot().assets().iter().count(), 0);
    let denied = execute(
        &mut core,
        AtomicEdit::single(ProjectOperation::ImportPcmSample(import(0.5))),
    );
    assert_eq!(denied.effect(), OperationEffect::None);
    assert_eq!(denied.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(core.history().len(), 2);
    let reattached = execute(
        &mut core,
        AtomicEdit::single(ProjectOperation::ImportPcmSample(import(0.25))),
    );
    assert_eq!(reattached.effect(), OperationEffect::Complete);
    assert_ne!(
        AffectedReference::Entity(reattached.created()[0]),
        removed.affected()[0]
    );
}
#[test]
fn source_payload_is_preserved_and_unreferenced_payloads_are_rejected_before_submission() {
    let original = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        vec![1, 2, 3].into_boxed_slice(),
    )
    .unwrap();
    assert!(PcmSampleImport::new(pcm(0.25), Some(original), metadata(), None).is_err());
    let original = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        vec![1, 2, 3].into_boxed_slice(),
    )
    .unwrap();
    let source_id = original.id();
    let mut metadata = metadata();
    metadata.source = SampleSource::new(
        SampleOrigin::Imported {
            path_hint: Some("original.flac".into()),
        },
        Some(source_id),
    );
    let import = PcmSampleImport::new(pcm(0.25), Some(original), metadata.clone(), None).unwrap();
    let (candidate, assets) = canonical_fixture::fixture();
    let mut core = open(candidate, assets, limits());
    assert_eq!(
        execute(
            &mut core,
            AtomicEdit::single(ProjectOperation::ImportPcmSample(import))
        )
        .effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.snapshot().assets().iter().count(), 2);
    assert_eq!(
        core.snapshot().document().data().sampling.samples()[0].source(),
        &metadata.source
    );
}
#[test]
fn preparation_budget_counts_documents_even_for_noop_and_initial_assets_are_bounded() {
    let (candidate, assets) = canonical_fixture::fixture();
    let mut core = open(
        candidate,
        assets,
        ApplicationLimits {
            preparation_bytes: PreparationByteCount::new(0),
            copy_entities: perty_project::authoring::copy::CopyEntityCount::new(4096),
            copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(4096),
            ..limits()
        },
    );
    let result = execute(&mut core, AtomicEdit::new(vec![]));
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    let (candidate, assets) = sampling_fixture::fixture();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    assert!(matches!(
        ApplicationCore::new(
            owner,
            ApplicationLimits {
                retained_asset_bytes: RetainedAssetByteCount::new(0),
                ..limits()
            }
        ),
        Err(OperationAdmissionError::InitialAssetLimit)
    ));
}

#[test]
fn sample_and_map_deletion_refuse_live_references_and_explicit_cleanup_is_atomic() {
    let (candidate, assets) = sampling_fixture::fixture();
    let sample = candidate.sampling.samples()[0].id();
    let map = candidate.sampling.maps()[0].id();
    let graph = candidate.master.effects.id;
    let node = candidate
        .master
        .effects
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Sampler(_)))
        .unwrap()
        .id;
    let mut core = open(candidate, assets, limits());
    let before = core.snapshot();
    for entity in [DeleteEntity::Sample(sample), DeleteEntity::SampleMap(map)] {
        let denied = execute(
            &mut core,
            AtomicEdit::single(ProjectOperation::Delete(entity)),
        );
        assert_eq!(denied.effect(), OperationEffect::None);
        assert_eq!(denied.diagnostics()[0].code, DiagnosticCode::ReferenceInUse);
        assert_eq!(core.snapshot().revision(), before.revision());
    }
    // Bind the live sampler to an explicitly imported map, then remove the old
    // owned map/zones and old sample together in the same final candidate.
    let settings = before.document().data().sampling.maps()[0].zones()[0].settings();
    let import = PcmSampleImport::new(
        pcm(0.75),
        None,
        metadata(),
        Some(OneZoneMapDraft {
            name: "Replacement".into(),
            selection: perty_project::sampling::ZoneSelection::FirstMatch,
            settings,
        }),
    )
    .unwrap();
    let result = execute(
        &mut core,
        AtomicEdit::new(vec![
            ProjectOperation::ImportPcmSample(import),
            ProjectOperation::BindSamplerMap {
                graph,
                node,
                map: SampleMapTarget::CreatedBy(OperationPosition::new(0)),
            },
            ProjectOperation::Delete(DeleteEntity::SampleMap(map)),
            ProjectOperation::Delete(DeleteEntity::Sample(sample)),
        ]),
    );
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(core.history().len(), 1);
    assert_eq!(
        core.snapshot().document().data().sampling.samples().len(),
        1
    );
    assert_eq!(core.snapshot().document().data().sampling.maps().len(), 1);
}
#[test]
fn preparation_budget_counts_incoming_bytes_even_when_the_payload_was_already_admitted() {
    let (candidate, assets) = canonical_fixture::fixture();
    let mut measuring = open(candidate.clone(), assets.clone(), limits());
    let before = u64::try_from(
        serde_json::to_vec(measuring.snapshot().document())
            .unwrap()
            .len(),
    )
    .unwrap();
    let result = execute(
        &mut measuring,
        AtomicEdit::single(ProjectOperation::ImportPcmSample(import(0.25))),
    );
    assert_eq!(result.effect(), OperationEffect::Complete);
    let after = u64::try_from(
        serde_json::to_vec(measuring.snapshot().document())
            .unwrap()
            .len(),
    )
    .unwrap();
    let payload = u64::try_from(pcm(0.25).bytes().len()).unwrap();
    let mut denied = open(
        candidate.clone(),
        assets.clone(),
        ApplicationLimits {
            preparation_bytes: PreparationByteCount::new(before + after + payload - 1),
            ..limits()
        },
    );
    let result = execute(
        &mut denied,
        AtomicEdit::single(ProjectOperation::ImportPcmSample(import(0.25))),
    );
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    let mut admitted = open(
        candidate,
        assets,
        ApplicationLimits {
            preparation_bytes: PreparationByteCount::new(before + after + payload),
            ..limits()
        },
    );
    assert_eq!(
        execute(
            &mut admitted,
            AtomicEdit::single(ProjectOperation::ImportPcmSample(import(0.25)))
        )
        .effect(),
        OperationEffect::Complete
    );
    // The second request shares a retained payload but still carries its full
    // incoming logical volume, rather than being charged zero bytes.
    let next_before = u64::try_from(
        serde_json::to_vec(measuring.snapshot().document())
            .unwrap()
            .len(),
    )
    .unwrap();
    let before_second_candidate = measuring.snapshot().document().candidate();
    let before_second_assets = measuring.snapshot().assets().clone();
    assert_eq!(
        execute(
            &mut measuring,
            AtomicEdit::single(ProjectOperation::ImportPcmSample(import(0.25)))
        )
        .effect(),
        OperationEffect::Complete
    );
    let next_after = u64::try_from(
        serde_json::to_vec(measuring.snapshot().document())
            .unwrap()
            .len(),
    )
    .unwrap();
    let mut denied = open(
        before_second_candidate,
        before_second_assets,
        ApplicationLimits {
            preparation_bytes: PreparationByteCount::new(next_before + next_after),
            ..limits()
        },
    );
    let result = execute(
        &mut denied,
        AtomicEdit::single(ProjectOperation::ImportPcmSample(import(0.25))),
    );
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
}
#[test]
fn invalid_source_regions_roll_back_the_sample_payload_and_identity_floor() {
    let (candidate, assets) = canonical_fixture::fixture();
    let mut core = open(candidate, assets, limits());
    let before = core.snapshot();
    let mut metadata = metadata();
    metadata.defaults = SampleDefaults::new(
        None,
        Some(SampleRegion::new(SampleFrame::new(0), SampleFrame::new(9)).unwrap()),
        None,
    )
    .unwrap();
    let import = PcmSampleImport::new(pcm(0.25), None, metadata, None).unwrap();
    let denied = execute(
        &mut core,
        AtomicEdit::single(ProjectOperation::ImportPcmSample(import)),
    );
    assert_eq!(denied.effect(), OperationEffect::None);
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(
        core.snapshot().document().data().allocation,
        before.document().data().allocation
    );
    assert_eq!(core.snapshot().assets().iter().count(), 0);
    assert_eq!(core.history().len(), 0);
}

#[test]
fn map_dependencies_reject_guessed_ids_and_forward_references_without_publishing_imports() {
    use perty_project::identity::SampleMapId;
    let (candidate, assets) = sampling_fixture::fixture();
    let graph = candidate.master.effects.id;
    let node = candidate
        .master
        .effects
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Sampler(_)))
        .unwrap()
        .id;
    let settings = candidate.sampling.maps()[0].zones()[0].settings();
    let guessed_map =
        SampleMapId::try_from(candidate.allocation.high_water().as_u64() + 2).unwrap();
    let mut core = open(candidate, assets, limits());
    let before = core.snapshot();
    let import = PcmSampleImport::new(
        pcm(0.75),
        None,
        metadata(),
        Some(OneZoneMapDraft {
            name: "Local map".into(),
            selection: perty_project::sampling::ZoneSelection::FirstMatch,
            settings,
        }),
    )
    .unwrap();
    for operations in [
        vec![
            ProjectOperation::ImportPcmSample(import.clone()),
            ProjectOperation::BindSamplerMap {
                graph,
                node,
                map: SampleMapTarget::Existing(guessed_map),
            },
        ],
        vec![
            ProjectOperation::BindSamplerMap {
                graph,
                node,
                map: SampleMapTarget::CreatedBy(OperationPosition::new(1)),
            },
            ProjectOperation::ImportPcmSample(import.clone()),
        ],
    ] {
        let denied = execute(&mut core, AtomicEdit::new(operations));
        assert_eq!(denied.effect(), OperationEffect::None);
        assert_eq!(core.snapshot().revision(), before.revision());
        assert_eq!(
            core.snapshot().document().data().allocation,
            before.document().data().allocation
        );
        assert_eq!(core.history().len(), 0);
    }
}

#[test]
fn sampler_factory_consumes_explicit_created_map_and_retains_every_voice_parameter() {
    let (candidate, assets) = sampling_fixture::fixture();
    let graph = candidate.master.effects.id;
    let settings = candidate.sampling.maps()[0].zones()[0].settings();
    let mut voice = candidate
        .master
        .effects
        .nodes
        .iter()
        .find_map(|n| {
            if let NodeDefinition::Sampler(s) = &n.definition {
                Some(s.clone())
            } else {
                None
            }
        })
        .unwrap();
    let parameters = SamplerParameters {
        pitch_tracking: voice.pitch_tracking,
        level: voice.level,
        play_mode: voice.play_mode,
        direction: voice.direction,
        velocity_sensitivity: voice.velocity_sensitivity,
        fine_tune: voice.fine_tune,
        start_offset: voice.start_offset,
    };
    let import = PcmSampleImport::new(
        pcm(0.75),
        None,
        metadata(),
        Some(OneZoneMapDraft {
            name: "Factory map".into(),
            selection: perty_project::sampling::ZoneSelection::FirstMatch,
            settings,
        }),
    )
    .unwrap();
    let mut core = open(candidate, assets, limits());
    let before = core.snapshot();
    let guessed = perty_project::identity::SampleMapId::try_from(
        before.document().data().allocation.high_water().as_u64() + 2,
    )
    .unwrap();
    let denied = execute(
        &mut core,
        AtomicEdit::new(vec![
            ProjectOperation::ImportPcmSample(import.clone()),
            ProjectOperation::AddNode {
                graph: GraphTarget::Existing(graph),
                draft: NodeDraft {
                    description: "Denied guessed map".into(),
                    factory: NativeNodeFactory::Sampler {
                        map: SampleMapTarget::Existing(guessed),
                        parameters: parameters.clone(),
                    },
                },
            },
        ]),
    );
    assert_eq!(denied.effect(), OperationEffect::None);
    assert_eq!(core.snapshot().revision(), before.revision());
    let result = execute(
        &mut core,
        AtomicEdit::new(vec![
            ProjectOperation::ImportPcmSample(import),
            ProjectOperation::AddNode {
                graph: GraphTarget::Existing(graph),
                draft: NodeDraft {
                    description: "New sampler".into(),
                    factory: NativeNodeFactory::Sampler {
                        map: SampleMapTarget::CreatedBy(OperationPosition::new(0)),
                        parameters,
                    },
                },
            },
        ]),
    );
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(core.history().len(), 1);
    assert_eq!(result.created().len(), 4);
    let snapshot = core.snapshot();
    let sampler = snapshot
        .document()
        .data()
        .master
        .effects
        .nodes
        .iter()
        .find(|n| n.description == "New sampler")
        .unwrap();
    let NodeDefinition::Sampler(actual) = &sampler.definition else {
        panic!()
    };
    assert_ne!(actual.map, voice.map);
    voice.map = actual.map;
    assert_eq!(actual, &voice);
}

#[test]
fn sampler_configuration_replacement_retains_all_fields_and_preserves_node_identity() {
    let (candidate, assets) = sampling_fixture::fixture();
    let graph = candidate.master.effects.id;
    let node = candidate
        .master
        .effects
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Sampler(_)))
        .unwrap();
    let id = node.id;
    let description = node.description.clone();
    let NodeDefinition::Sampler(mut voice) = node.definition.clone() else {
        panic!()
    };
    voice.pitch_tracking = false;
    voice.level =
        perty_project::values::LinearGain::try_from(perty_core::Gain::new(0.5).unwrap()).unwrap();
    voice.direction = perty_project::choices::PlayDirection::Reverse;
    voice.velocity_sensitivity = perty_project::sampling::UnitValue::try_from(0.75).unwrap();
    voice.fine_tune =
        perty_project::values::AuthoredCents::try_from(perty_core::Cents::new(17.0).unwrap())
            .unwrap();
    voice.start_offset = perty_project::sampling::UnitValue::try_from(0.25).unwrap();
    let parameters = SamplerParameters {
        pitch_tracking: voice.pitch_tracking,
        level: voice.level,
        play_mode: voice.play_mode,
        direction: voice.direction,
        velocity_sensitivity: voice.velocity_sensitivity,
        fine_tune: voice.fine_tune,
        start_offset: voice.start_offset,
    };
    let mut core = open(candidate, assets, limits());
    let result = execute(
        &mut core,
        AtomicEdit::single(ProjectOperation::SetNodeConfiguration {
            graph: GraphTarget::Existing(graph),
            node: NodeTarget::Existing(id),
            configuration: NativeNodeFactory::Sampler {
                map: SampleMapTarget::Existing(voice.map),
                parameters,
            },
        }),
    );
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert!(result.created().is_empty());
    let after = core.snapshot();
    let actual = after
        .document()
        .data()
        .master
        .effects
        .nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap();
    assert_eq!(actual.description, description);
    assert_eq!(actual.definition, NodeDefinition::Sampler(voice));
    let denied = execute(
        &mut core,
        AtomicEdit::single(ProjectOperation::SetNodeConfiguration {
            graph: GraphTarget::Existing(graph),
            node: NodeTarget::Existing(id),
            configuration: NativeNodeFactory::Amplifier(
                perty_project::graph::AmplifierDefinition {
                    level: perty_project::values::LinearGain::try_from(perty_core::Gain::UNITY)
                        .unwrap(),
                    pan: perty_project::values::Pan::CENTER,
                    cv_bipolar: false,
                },
            ),
        }),
    );
    assert_eq!(denied.effect(), OperationEffect::None);
    assert_eq!(core.snapshot().revision(), after.revision());
    assert_eq!(
        denied.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
}

#[test]
fn sampling_edits_reject_guessed_sample_map_zone_and_order_targets() {
    use ProjectOperation::{EditSampleMap, ImportPcmSample, SetSampleDefaults};
    use perty_project::{
        authoring::sample_map_editor::SampleMapAction as Action,
        identity::{SampleId, SampleMapId, SampleZoneId},
    };
    let (candidate, assets) = sampling_fixture::fixture();
    let original = &candidate.sampling.maps()[0];
    let map = original.id();
    let zone = original.zones()[0];
    let settings = zone.settings();
    let floor = candidate.allocation.high_water().as_u64();
    let sample = SampleId::try_from(floor + 1).unwrap();
    let new_map = SampleMapId::try_from(floor + 2).unwrap();
    let new_zone = SampleZoneId::try_from(floor + 1).unwrap();
    let import = ImportPcmSample(
        PcmSampleImport::new(
            pcm(0.75),
            None,
            metadata(),
            Some(OneZoneMapDraft {
                name: "New map".into(),
                selection: original.selection(),
                settings,
            }),
        )
        .unwrap(),
    );
    let append = EditSampleMap {
        map,
        action: Action::Append {
            sample: zone.sample(),
            settings,
        },
    };
    let mut core = open(candidate, assets, limits());
    let before = core.snapshot();
    for (first, second) in [
        (
            import.clone(),
            SetSampleDefaults {
                sample,
                defaults: SampleDefaults::new(None, None, None).unwrap(),
            },
        ),
        (
            import.clone(),
            EditSampleMap {
                map: new_map,
                action: Action::Append {
                    sample: zone.sample(),
                    settings,
                },
            },
        ),
        (
            import.clone(),
            EditSampleMap {
                map,
                action: Action::Append { sample, settings },
            },
        ),
        (
            import,
            EditSampleMap {
                map,
                action: Action::SetZone {
                    zone: zone.id(),
                    sample,
                    settings,
                },
            },
        ),
        (
            append.clone(),
            EditSampleMap {
                map,
                action: Action::SetZone {
                    zone: new_zone,
                    sample: zone.sample(),
                    settings,
                },
            },
        ),
        (
            append.clone(),
            EditSampleMap {
                map,
                action: Action::Remove { zone: new_zone },
            },
        ),
        (
            append.clone(),
            EditSampleMap {
                map,
                action: Action::MoveBefore {
                    zone: new_zone,
                    before: None,
                },
            },
        ),
        (
            append,
            EditSampleMap {
                map,
                action: Action::MoveBefore {
                    zone: zone.id(),
                    before: Some(new_zone),
                },
            },
        ),
    ] {
        let denied = execute(&mut core, AtomicEdit::new(vec![first, second]));
        assert_eq!(denied.effect(), OperationEffect::None);
        assert_eq!(core.snapshot().revision(), before.revision());
        assert_eq!(core.snapshot().document(), before.document());
        assert_eq!(
            core.snapshot().assets().iter().count(),
            before.assets().iter().count()
        );
        assert_eq!(core.history().len(), 0);
    }
}
