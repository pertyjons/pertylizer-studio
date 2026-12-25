//! Actual standalone body admission. No container/read/import claim.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/standalone_fixture.rs"]
mod fixture;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;

use perty_project::{
    assets::{AssetEncoding, CanonicalAsset, CanonicalAssets},
    authoring::AllocationAuthority,
    document::{AudioTap, AudioTapOwner, DocumentError},
    editor::EditorLayoutScope,
    graph::DspGraphRole,
    identity::{NodeId, SampleId, SampleMapId},
    sampling::{SampleAsset, SampleMap, SampleZone, SamplingData},
    standalone::{PackageValidationError as Error, PresetContent, TemplateOrigin},
    tuning::TuningSelection,
};

fn assets() -> CanonicalAssets {
    fixture::source_with_assets().1
}

#[test]
fn complete_instrument_bare_patch_and_root_template_admit_without_fake_project_entities() {
    let candidate = fixture::preset();
    let expected = candidate.clone();
    let admitted = candidate.validate(assets()).unwrap();
    assert_eq!(admitted.body(), &expected);
    let PresetContent::Instrument(instrument) = &admitted.body().content else {
        panic!("instrument");
    };
    admitted.identity_table().require(instrument.id).unwrap();
    assert_eq!(admitted.assets().iter().count(), 1);
    let source = fixture::source();
    let mut bare = expected;
    bare.content = PresetContent::Patch(Box::new(source.data().instruments[0].patch.clone()));
    bare.source_context = None;
    bare.resources.tunings.clear();
    let admitted = bare.validate(assets()).unwrap();
    admitted
        .identity_table()
        .require(source.data().instruments[0].patch.id)
        .unwrap();
    assert!(
        admitted
            .identity_table()
            .require(source.data().instruments[0].id)
            .is_err()
    );
    let template = fixture::template();
    let expected = template.clone();
    let admitted = template.validate(assets()).unwrap();
    assert_eq!(admitted.body(), &expected);
    admitted
        .identity_table()
        .require(admitted.body().graph.id)
        .unwrap();
    assert_eq!(admitted.assets().iter().count(), 1);
}

#[test]
fn context_requires_exact_conditional_tuning_and_glide_but_allows_explicit_unbound_defaults() {
    for field in ["tuning", "glide"] {
        let mut candidate = fixture::preset();
        let context = candidate.source_context.as_mut().unwrap();
        if field == "tuning" {
            context.inherited_tuning = None;
        } else {
            context.inherited_glide = None;
        }
        assert!(matches!(
            candidate.validate(assets()),
            Err(Error::Context(_))
        ));
    }
    let mut explicit = fixture::preset();
    let tuning = explicit.resources.tunings[0].id();
    let PresetContent::Instrument(instrument) = &mut explicit.content else {
        panic!("instrument");
    };
    instrument.performance.tuning = TuningSelection::Definition { tuning };
    instrument.performance.glide_override =
        explicit.source_context.as_ref().unwrap().inherited_glide;
    assert!(matches!(
        explicit.clone().validate(assets()),
        Err(Error::Context(_))
    ));
    let context = explicit.source_context.as_mut().unwrap();
    context.inherited_tuning = None;
    context.inherited_glide = None;
    let _admitted = explicit.validate(assets()).unwrap();
    let mut unbound = fixture::preset();
    unbound.source_context = None;
    unbound.resources.tunings.clear();
    let _admitted = unbound.validate(assets()).unwrap();
}

#[test]
fn missing_context_tuning_and_external_sidechain_refuse_with_actual_field_diagnostics() {
    let mut missing = fixture::preset();
    missing.resources.tunings.clear();
    assert!(matches!(
        missing.validate(assets()),
        Err(Error::Document(DocumentError::Reference {
            field: "standalone.inherited_tuning",
            ..
        }))
    ));
    let mut external = fixture::preset();
    let source = fixture::source();
    let PresetContent::Instrument(instrument) = &mut external.content else {
        panic!("instrument");
    };
    instrument.performance.sidechain = Some(AudioTap {
        owner: AudioTapOwner::Bus(source.data().master.id),
        position: perty_project::document::TapPosition::PostFader,
    });
    assert!(matches!(
        external.validate(assets()),
        Err(Error::Document(DocumentError::Reference {
            field: "sidechain.bus",
            ..
        }))
    ));
}

#[test]
fn unrelated_tuning_map_sample_and_asset_rows_are_not_selected_as_roots() {
    let mut candidate = fixture::template();
    candidate.resources.tunings = fixture::source().data().tunings.clone();
    assert!(matches!(
        candidate.validate(assets()),
        Err(Error::UnexpectedResource(_))
    ));
    let mut candidate = fixture::template();
    let authority = AllocationAuthority::open(candidate.resources.allocation.clone());
    let mut batch = authority.begin();
    let map = &candidate.resources.sampling.maps()[0];
    let extra = SampleMap::new(
        batch.allocate::<SampleMapId>().unwrap(),
        "Unrelated map".into(),
        map.selection(),
        vec![SampleZone::new(
            batch.allocate().unwrap(),
            map.zones()[0].sample(),
            map.zones()[0].settings(),
        )],
    )
    .unwrap();
    candidate.resources.sampling = SamplingData::new(
        candidate.resources.sampling.samples().to_vec(),
        vec![map.clone(), extra],
    )
    .unwrap();
    candidate.resources.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(matches!(
        candidate.validate(assets()),
        Err(Error::UnexpectedResource(_))
    ));
    let mut candidate = fixture::template();
    let authority = AllocationAuthority::open(candidate.resources.allocation.clone());
    let mut batch = authority.begin();
    let sample = &candidate.resources.sampling.samples()[0];
    let extra = SampleAsset::new(
        batch.allocate::<SampleId>().unwrap(),
        "Unrelated sample".into(),
        String::new(),
        sample.pcm(),
        sample.defaults(),
        sample.source().clone(),
    );
    candidate.resources.sampling = SamplingData::new(
        vec![sample.clone(), extra],
        candidate.resources.sampling.maps().to_vec(),
    )
    .unwrap();
    candidate.resources.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(matches!(
        candidate.validate(assets()),
        Err(Error::UnexpectedResource(_))
    ));
    let mut supplied = assets();
    let extra = supplied
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                b"not selected".to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(
        matches!(fixture::template().validate(supplied), Err(Error::UnexpectedAsset(id)) if id == extra)
    );
}

#[test]
fn missing_map_sample_and_canonical_bytes_refuse_before_a_body_is_admitted() {
    let mut no_map = fixture::template();
    no_map.resources.sampling =
        SamplingData::new(no_map.resources.sampling.samples().to_vec(), vec![]).unwrap();
    assert!(matches!(
        no_map.validate(assets()),
        Err(Error::Document(DocumentError::Reference { .. }))
    ));
    let mut no_sample = fixture::template();
    no_sample.resources.sampling =
        SamplingData::new(vec![], no_sample.resources.sampling.maps().to_vec()).unwrap();
    assert!(matches!(
        no_sample.validate(assets()),
        Err(Error::Document(DocumentError::Reference {
            field: "sample_zone.sample",
            ..
        }))
    ));
    assert!(matches!(
        fixture::template().validate(CanonicalAssets::default()),
        Err(Error::Sampling(_))
    ));
    let original = assets();
    let pcm = original.iter().next().unwrap();
    let mut wrong = CanonicalAssets::default();
    let id = wrong
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                pcm.bytes().to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(id, pcm.id());
    assert!(matches!(
        fixture::template().validate(wrong),
        Err(Error::Sampling(_))
    ));
}

#[test]
fn template_scope_members_and_order_obey_the_canonical_ownership_contract() {
    for case in 0..4 {
        let mut candidate = fixture::template();
        match case {
            0 => candidate.layout.groups.clear(),
            1 => {
                candidate.layout.scope = EditorLayoutScope::Instrument {
                    instrument: fixture::source().data().instruments[0].id,
                }
            }
            2 => candidate.layout.groups[0].members.clear(),
            _ => candidate.layout.groups[0]
                .members
                .push(candidate.graph.nodes[0].id),
        }
        assert!(candidate.validate(assets()).is_err());
    }
    for role in [
        DspGraphRole::Channel,
        DspGraphRole::Master,
        DspGraphRole::Return,
    ] {
        let mut candidate = fixture::template();
        candidate.origin = TemplateOrigin::Captured {
            role,
            processing_order: None,
        };
        assert!(matches!(
            candidate.clone().validate(assets()),
            Err(Error::TemplateOrder(_))
        ));
        candidate.origin = TemplateOrigin::Captured {
            role,
            processing_order: Some(vec![]),
        };
        assert!(candidate.clone().validate(assets()).is_err());
        candidate.origin = TemplateOrigin::Captured {
            role,
            processing_order: Some(candidate.graph.nodes.iter().map(|node| node.id).collect()),
        };
        let _admitted = candidate.validate(assets()).unwrap();
    }
    let mut patch = fixture::template();
    patch.origin = TemplateOrigin::Captured {
        role: DspGraphRole::Patch,
        processing_order: Some(patch.graph.nodes.iter().map(|node| node.id).collect()),
    };
    assert!(matches!(
        patch.validate(assets()),
        Err(Error::TemplateOrder(DspGraphRole::Patch))
    ));
}

#[test]
fn duplicate_and_foreign_graph_endpoints_cannot_hide_inside_a_package() {
    let mut duplicate = fixture::template();
    duplicate.graph.nodes.push(duplicate.graph.nodes[0].clone());
    assert!(matches!(
        duplicate.validate(assets()),
        Err(Error::Document(DocumentError::Identity(_)))
    ));
    let mut foreign = fixture::template();
    let authority = AllocationAuthority::open(foreign.resources.allocation.clone());
    let mut batch = authority.begin();
    foreign.graph.output.as_mut().unwrap().node = batch.allocate::<NodeId>().unwrap();
    foreign.resources.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(matches!(
        foreign.validate(assets()),
        Err(Error::Document(DocumentError::Reference { .. }))
    ));
}

#[test]
fn admitted_body_keeps_exact_source_bytes_through_a_body_round_trip() {
    let supplied = assets();
    let original = supplied.iter().next().unwrap();
    let id = original.id();
    let bytes = original.bytes().to_vec();
    let admitted = fixture::template().validate(supplied).unwrap();
    assert_eq!(
        admitted
            .assets()
            .get(id, AssetEncoding::PcmF32LeV1)
            .unwrap()
            .bytes(),
        bytes
    );
    let parsed: perty_project::standalone::TemplateCandidate =
        serde_json::from_str(&serde_json::to_string(admitted.body()).unwrap()).unwrap();
    let _admitted = parsed.validate(admitted.assets().clone()).unwrap();
}

#[test]
fn bare_patch_layouts_cannot_borrow_an_instrument_or_undeclared_graph_scope() {
    let source = fixture::source();
    let mut bare = fixture::preset();
    bare.content = PresetContent::Patch(Box::new(source.data().instruments[0].patch.clone()));
    bare.source_context = None;
    bare.resources.tunings.clear();
    let _valid = bare.clone().validate(assets()).unwrap();
    for scope in [
        EditorLayoutScope::Instrument {
            instrument: source.data().instruments[0].id,
        },
        EditorLayoutScope::Graph {
            graph: source.data().master.effects.id,
        },
    ] {
        let mut invalid = bare.clone();
        invalid.layouts[0].scope = scope;
        assert!(invalid.validate(assets()).is_err());
    }
}

#[test]
fn preset_channel_order_is_an_exact_permutation_of_its_own_nodes() {
    let mut preset = fixture::preset();
    let authority = AllocationAuthority::open(preset.resources.allocation.clone());
    let mut batch = authority.begin();
    let PresetContent::Instrument(instrument) = &mut preset.content else {
        panic!("instrument");
    };
    let mut node = instrument.patch.graph.nodes[0].clone();
    node.id = batch.allocate::<NodeId>().unwrap();
    let id = node.id;
    instrument.channel.inserts.nodes.push(node);
    instrument.channel.insert_order.push(id);
    preset.resources.allocation = batch.candidate_snapshot(&authority).unwrap();
    let _valid = preset.clone().validate(assets()).unwrap();
    for order in [
        vec![],
        vec![id, id],
        vec![fixture::template().graph.nodes[0].id],
    ] {
        let mut invalid = preset.clone();
        let PresetContent::Instrument(instrument) = &mut invalid.content else {
            panic!("instrument");
        };
        instrument.channel.insert_order = order;
        assert!(invalid.validate(assets()).is_err());
    }
}

#[test]
fn template_exposed_ports_must_name_actual_group_members() {
    use perty_project::editor::ExposedPort;
    let mut template = fixture::template();
    let exposed = ExposedPort {
        label: "Output".into(),
        node: template.graph.nodes[0].id,
        port: "out".to_owned().try_into().unwrap(),
    };
    template.layout.groups[0].outputs.push(exposed);
    let _valid = template.clone().validate(assets()).unwrap();
    let authority = AllocationAuthority::open(template.resources.allocation.clone());
    let mut batch = authority.begin();
    template.layout.groups[0].outputs[0].node = batch.allocate::<NodeId>().unwrap();
    template.resources.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(template.validate(assets()).is_err());
}

#[test]
fn matrix_parameter_selectors_share_native_script_kind_and_history_validation() {
    use perty_project::{
        graph::{GraphNode, NodeDefinition},
        identity::ScriptStateId,
        mod_matrix::{ModMatrixDefinition, ModMatrixPosition, ModMatrixSlot, ModulationParameter},
        parameter_reference::{ParameterReferenceError, ParameterSelector},
        script_bindings::ScriptBindingTable,
        script_parameters::ScriptParameterState,
        scripts::{
            ScriptDefinition, ScriptDomain, ScriptParameterHistory, ScriptParameterId,
            ScriptSourceText,
        },
    };
    for case in 0..4 {
        let mut candidate = fixture::template();
        let authority = AllocationAuthority::open(candidate.resources.allocation.clone());
        let mut batch = authority.begin();
        let sampler = candidate.graph.nodes[0].id;
        let script = GraphNode {
            id: batch.allocate::<NodeId>().unwrap(),
            description: String::new(),
            definition: NodeDefinition::Script(ScriptDefinition::new(
                ScriptDomain::Control,
                ScriptSourceText::from("out0 = 0.0;".to_owned()),
                batch.allocate::<ScriptStateId>().unwrap(),
                ScriptParameterState::new(ScriptParameterHistory::empty(), vec![]).unwrap(),
                ScriptBindingTable::new(vec![]).unwrap(),
            )),
        };
        let target = if case < 2 { sampler } else { script.id };
        let parameter = if case == 0 || case == 2 {
            ParameterSelector::Native("level".to_owned().try_into().unwrap())
        } else {
            ParameterSelector::Script(ScriptParameterId::new(0))
        };
        let slots = (0_u8..16)
            .map(|position| ModMatrixSlot {
                position: ModMatrixPosition::try_from(position).unwrap(),
                source: None,
                destination: if position == 0 {
                    Some(ModulationParameter {
                        node: target,
                        parameter: parameter.clone(),
                    })
                } else {
                    None
                },
                amount: serde_json::from_str("0.5").unwrap(),
                enabled: true,
                script: None,
            })
            .collect();
        let matrix = GraphNode {
            id: batch.allocate::<NodeId>().unwrap(),
            description: String::new(),
            definition: NodeDefinition::ModMatrix(Box::new(
                ModMatrixDefinition::new(perty_project::choices::ModMatrixGridSize::Grid4x4, slots)
                    .unwrap(),
            )),
        };
        candidate.layout.groups[0]
            .members
            .extend([script.id, matrix.id]);
        candidate.graph.nodes.extend([script, matrix]);
        candidate.resources.allocation = batch.candidate_snapshot(&authority).unwrap();
        let result = candidate.validate(assets());
        match case {
            0 => {
                let _admitted = result.unwrap();
            }
            1 => assert!(matches!(
                result,
                Err(Error::Document(DocumentError::ParameterReference {
                    cause: ParameterReferenceError::ScriptOnNative,
                    ..
                }))
            )),
            2 => assert!(matches!(
                result,
                Err(Error::Document(DocumentError::ParameterReference {
                    cause: ParameterReferenceError::NativeOnScript,
                    ..
                }))
            )),
            _ => assert!(matches!(
                result,
                Err(Error::Document(DocumentError::ParameterReference {
                    cause: ParameterReferenceError::Unreserved(_),
                    ..
                }))
            )),
        }
    }
}

#[test]
fn retained_script_bindings_cannot_cross_between_graphs_in_the_same_package() {
    use perty_project::{
        graph::{GraphNode, NodeDefinition},
        identity::ScriptStateId,
        script_bindings::{
            ScriptBinding, ScriptBindingTable, ScriptBindingTarget, ScriptModuleInstance,
            ScriptModuleSelector,
        },
        script_parameters::ScriptParameterState,
        scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory, ScriptSourceText},
    };
    for cross_graph in [false, true] {
        let mut candidate = fixture::preset();
        let authority = AllocationAuthority::open(candidate.resources.allocation.clone());
        let mut batch = authority.begin();
        let PresetContent::Instrument(instrument) = &mut candidate.content else {
            panic!("instrument");
        };
        let mut channel_node = instrument.patch.graph.nodes[0].clone();
        channel_node.id = batch.allocate::<NodeId>().unwrap();
        let target = if cross_graph {
            channel_node.id
        } else {
            instrument.patch.graph.nodes[0].id
        };
        instrument.channel.insert_order.push(channel_node.id);
        instrument.channel.inserts.nodes.push(channel_node);
        let binding = ScriptBinding {
            selector: ScriptModuleSelector::new(
                "source".to_owned().try_into().unwrap(),
                ScriptModuleInstance::new(0),
                "out".to_owned().try_into().unwrap(),
            )
            .unwrap(),
            target: ScriptBindingTarget::Signal {
                node: target,
                port: "out".to_owned().try_into().unwrap(),
            },
        };
        instrument.patch.graph.nodes.push(GraphNode {
            id: batch.allocate::<NodeId>().unwrap(),
            description: String::new(),
            definition: NodeDefinition::Script(ScriptDefinition::new(
                ScriptDomain::Control,
                ScriptSourceText::from("out0 = 0.0;".to_owned()),
                batch.allocate::<ScriptStateId>().unwrap(),
                ScriptParameterState::new(ScriptParameterHistory::empty(), vec![]).unwrap(),
                ScriptBindingTable::new(vec![binding]).unwrap(),
            )),
        });
        candidate.resources.allocation = batch.candidate_snapshot(&authority).unwrap();
        let result = candidate.validate(assets());
        if cross_graph {
            assert!(matches!(
                result,
                Err(Error::Document(DocumentError::ScriptBinding { .. }))
            ));
        } else {
            let _admitted = result.unwrap();
        }
    }
}
