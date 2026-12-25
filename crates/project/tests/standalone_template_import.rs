//! Real template graph/layout insertion and guarded publication; no runtime claim.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/standalone_fixture.rs"]
mod fixture;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;
use perty_project::{
    authoring::{
        AllocationAuthority, AllocationBatch,
        copy::{
            ChainInsertionPoint as At, CopyByteCount, CopyChoiceCount, CopyEntityCount,
            CopyIdentityError, CopyLimits, CopyModelError, CopyReferenceError, PackageCopyPlan,
            TemplateDestination as Target, TemplateInsertionError as Error,
            TemplateInsertionOptions as Options, TemplateOutputPolicy as Output,
        },
        revision::{DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry},
    },
    document::{ProjectCandidate, ReturnBus},
    editor::{EditorLayoutScope, ExposedPort, ModuleGroup, NodeLayout},
    format::{
        FormatReadLimits,
        package::{DecodedPackage, ValidatedPackage},
    },
    graph::{
        AmplifierDefinition, DspGraphRole as Role, GraphDefinition, GraphEdge, GraphEndpoint,
        GraphNode, NodeDefinition,
    },
    identity::{GraphId, NodeId, PersistentId},
    identity_table::EntityIdentity,
    standalone::{TemplateCandidate, TemplateOrigin},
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
fn amp(batch: &mut AllocationBatch) -> GraphNode {
    GraphNode {
        id: batch.allocate().unwrap(),
        description: "Authored amplifier".into(),
        definition: NodeDefinition::Amplifier(AmplifierDefinition {
            level: serde_json::from_str("0.75").unwrap(),
            pan: serde_json::from_str("0.0").unwrap(),
            cv_bipolar: false,
        }),
    }
}
fn candidate(role: Option<Role>) -> TemplateCandidate {
    let mut candidate = fixture::template();
    let authority = AllocationAuthority::open(candidate.resources.allocation.clone());
    let mut batch = authority.begin();
    let amplifier = amp(&mut batch);
    let sampler = candidate.graph.nodes[0].id;
    let output = amplifier.id;
    candidate.graph.edges.push(GraphEdge {
        id: batch.allocate().unwrap(),
        from: GraphEndpoint {
            node: sampler,
            port: "out".to_owned().try_into().unwrap(),
        },
        to: GraphEndpoint {
            node: output,
            port: "in".to_owned().try_into().unwrap(),
        },
    });
    candidate.graph.output = Some(GraphEndpoint {
        node: output,
        port: "out".to_owned().try_into().unwrap(),
    });
    candidate.graph.nodes.push(amplifier);
    candidate.layout.nodes.push(NodeLayout {
        node: output,
        position: serde_json::from_str(r#"{"x":90.0,"y":30.0}"#).unwrap(),
    });
    candidate.layout.groups[0].members.push(output);
    candidate.layout.groups[0].inputs.push(ExposedPort {
        label: "Pitch".into(),
        node: sampler,
        port: "pitch".to_owned().try_into().unwrap(),
    });
    candidate.layout.groups[0].outputs.push(ExposedPort {
        label: "Audio".into(),
        node: output,
        port: "out".to_owned().try_into().unwrap(),
    });
    candidate.layout.viewport =
        Some(serde_json::from_str(r#"{"origin":{"x":12.0,"y":20.0},"zoom":1.5}"#).unwrap());
    candidate.origin = role.map_or(TemplateOrigin::Unhosted {}, |role| {
        TemplateOrigin::Captured {
            role,
            processing_order: if role == Role::Patch {
                None
            } else {
                Some(vec![output, sampler])
            },
        }
    });
    candidate.resources.allocation = batch.candidate_snapshot(&authority).unwrap();
    candidate
}
fn admit(candidate: TemplateCandidate) -> Arc<ValidatedPackage> {
    let package = ValidatedPackage::Template(Box::new(
        candidate.validate(fixture::source_with_assets().1).unwrap(),
    ));
    let text = package.encode(FormatReadLimits::DEFAULT).unwrap();
    Arc::new(
        DecodedPackage::decode(&text, FormatReadLimits::DEFAULT)
            .unwrap()
            .validate(package.assets().clone())
            .unwrap(),
    )
}
fn body(package: &ValidatedPackage) -> &TemplateCandidate {
    let ValidatedPackage::Template(template) = package else {
        panic!("template");
    };
    template.body()
}
fn resources(package: &ValidatedPackage) -> Vec<EntityIdentity> {
    let resources = &body(package).resources;
    resources
        .sampling
        .samples()
        .iter()
        .map(|sample| EntityIdentity::of(sample.id()))
        .chain(
            resources
                .sampling
                .maps()
                .iter()
                .map(|map| EntityIdentity::of(map.id())),
        )
        .collect()
}
fn chain(batch: &mut AllocationBatch, id: GraphId) -> (GraphDefinition, Vec<NodeId>) {
    let first = amp(batch);
    let second = amp(batch);
    let order = vec![second.id, first.id];
    let output = Some(GraphEndpoint {
        node: first.id,
        port: "out".to_owned().try_into().unwrap(),
    });
    (
        GraphDefinition {
            id,
            nodes: vec![first, second],
            edges: vec![],
            output,
        },
        order,
    )
}
fn open(
    candidate: ProjectCandidate,
    assets: perty_project::assets::CanonicalAssets,
) -> (OpenInstanceRegistry, DocumentRevisionOwner) {
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(84);
            Ok(())
        })
        .unwrap();
    (registry, owner)
}
fn owner(instrument_layout: bool) -> (OpenInstanceRegistry, DocumentRevisionOwner) {
    let (document, assets) = fixture::source_with_assets();
    let mut data = document.candidate();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let existing = data.instruments[0].patch.graph.nodes[0].id;
    let layout = &mut data.editor.layouts[0];
    if instrument_layout {
        layout.scope = EditorLayoutScope::Instrument {
            instrument: data.instruments[0].id,
        };
    }
    layout.viewport =
        Some(serde_json::from_str(r#"{"origin":{"x":100.0,"y":200.0},"zoom":0.75}"#).unwrap());
    layout.groups.push(ModuleGroup {
        id: batch.allocate().unwrap(),
        name: "Existing group".into(),
        color: None,
        position: layout.nodes[0].position,
        collapsed: false,
        members: vec![existing],
        inputs: vec![],
        outputs: vec![],
    });
    let (graph, order) = chain(&mut batch, data.instruments[0].channel.inserts.id);
    data.instruments[0].channel.inserts = graph;
    data.instruments[0].channel.insert_order = order;
    let (graph, order) = chain(&mut batch, data.master.effects.id);
    data.master.effects = graph;
    data.master.effect_order = order;
    let id = batch.allocate().unwrap();
    let graph_id = batch.allocate().unwrap();
    let (effects, effect_order) = chain(&mut batch, graph_id);
    data.returns.push(ReturnBus {
        id,
        metadata: serde_json::from_str(r#"{"name":"Return","description":"","color":[1,2,3,255]}"#)
            .unwrap(),
        mix: serde_json::from_str(r#"{"volume":0.9,"pan":0.0,"mute":false}"#).unwrap(),
        effects,
        effect_order,
        sends: vec![],
    });
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    open(data, assets)
}
fn target(owner: &DocumentRevisionOwner, role: Role, at: At) -> Target {
    let snapshot = owner.snapshot();
    let data = snapshot.document().data();
    match role {
        Role::Patch => Target::Patch {
            graph: data.instruments[0].patch.graph.id,
        },
        Role::Channel => Target::Channel {
            graph: data.instruments[0].channel.inserts.id,
            at,
        },
        Role::Master => Target::Master {
            graph: data.master.effects.id,
            at,
        },
        Role::Return => Target::Return {
            graph: data.returns[0].effects.id,
            at,
        },
    }
}
fn mapped<I: PersistentId>(plan: &PackageCopyPlan, id: I) -> I {
    plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap()
}

#[test]
fn captured_templates_insert_into_all_four_roles_without_copying_containers_or_changing_outputs() {
    for role in [Role::Patch, Role::Channel, Role::Master, Role::Return] {
        let source = admit(candidate(Some(role)));
        let (registry, mut owner) = owner(false);
        let before = owner.snapshot();
        let initial = target(&owner, role, At::End);
        let capture = before
            .document()
            .dsp_graph_capture(initial.graph())
            .unwrap();
        let binding = if let Some(order) = capture.processing_order() {
            target(&owner, role, At::Before(order[1]))
        } else {
            initial
        };
        let options = Options {
            destination: binding,
            unhosted_order: None,
            output: Output::KeepDestination,
        };
        let plan = owner
            .plan_template_insertion(Arc::clone(&source), options, resources(&source))
            .unwrap();
        assert!(matches!(
            plan.copy_plan().qualify_owned(body(&source).graph.id),
            Err(CopyIdentityError::External(_))
        ));
        assert!(matches!(
            plan.copy_plan().qualify_owned(body(&source).layout.id),
            Err(CopyIdentityError::External(_))
        ));
        assert_eq!(plan.creates_layout(), role != Role::Patch);
        let prepared = owner
            .prepare_template_insertion(
                &plan,
                &plan.copy_plan().model_bindings().unwrap(),
                limits(),
            )
            .unwrap();
        assert!(owner.is_current(&before));
        assert_eq!(registry.registered_count().get(), 1);
        let result = prepared
            .candidate()
            .dsp_graph_capture(binding.graph())
            .unwrap();
        assert_eq!(result.graph().nodes.len(), capture.graph().nodes.len() + 2);
        assert_eq!(result.graph().edges.len(), capture.graph().edges.len() + 1);
        assert_eq!(result.graph().output, capture.graph().output);
        let source_edge = &body(&source).graph.edges[0];
        let edge = result
            .graph()
            .edges
            .iter()
            .find(|edge| edge.id == mapped(plan.copy_plan(), source_edge.id))
            .unwrap();
        assert_eq!(
            edge.from.node,
            mapped(plan.copy_plan(), source_edge.from.node)
        );
        assert_eq!(edge.to.node, mapped(plan.copy_plan(), source_edge.to.node));
        if let Some(old_order) = capture.processing_order() {
            let TemplateOrigin::Captured {
                processing_order: Some(order),
                ..
            } = &body(&source).origin
            else {
                panic!("chain");
            };
            let inserted: Vec<_> = order
                .iter()
                .map(|id| mapped(plan.copy_plan(), *id))
                .collect();
            let mut expected = old_order.to_vec();
            expected.splice(1..1, inserted.iter().copied());
            assert_eq!(result.processing_order(), Some(expected.as_slice()));
            assert_eq!(prepared.report().inserted_order, Some(inserted));
        }
        let layout = prepared
            .candidate()
            .data()
            .editor
            .layouts
            .iter()
            .find(|layout| layout.id == plan.destination_layout())
            .unwrap();
        let group = layout
            .groups
            .iter()
            .find(|group| group.id == mapped(plan.copy_plan(), body(&source).layout.groups[0].id))
            .unwrap();
        assert_eq!(group.name, body(&source).layout.groups[0].name);
        assert_eq!(
            group.outputs[0].node,
            mapped(
                plan.copy_plan(),
                body(&source).layout.groups[0].outputs[0].node
            )
        );
        assert_eq!(group.inputs[0].label, "Pitch");
        assert_eq!(
            prepared.report().catalogue_metadata_not_written,
            body(&source).metadata
        );
        assert_eq!(
            prepared.report().source_viewport_not_applied,
            body(&source).layout.viewport
        );
        assert_eq!(
            prepared.candidate().data().seed,
            before.document().data().seed
        );
        assert_eq!(
            prepared.candidate().data().default_tuning,
            before.document().data().default_tuning
        );
        assert_eq!(
            prepared.candidate().data().default_glide,
            before.document().data().default_glide
        );
        assert_eq!(
            prepared.candidate().data().tracks,
            before.document().data().tracks
        );
        let (prepared, _report) = prepared.into_parts();
        let publication = owner.commit(prepared).unwrap();
        assert_eq!(
            publication.snapshot().revision().ordinal().as_u64(),
            before.revision().ordinal().as_u64() + 1
        );
    }
}

#[test]
fn unhosted_chain_order_and_every_insertion_point_are_explicit() {
    let source = admit(candidate(None));
    let order: Vec<_> = body(&source)
        .graph
        .nodes
        .iter()
        .rev()
        .map(|node| node.id)
        .collect();
    for role in [Role::Channel, Role::Master, Role::Return] {
        for position in 0..4 {
            let (_registry, owner) = owner(false);
            let before = owner.snapshot();
            let initial = target(&owner, role, At::End);
            let old = before
                .document()
                .dsp_graph_capture(initial.graph())
                .unwrap()
                .processing_order()
                .unwrap();
            let (at, index) = match position {
                0 => (At::Start, 0),
                1 => (At::End, old.len()),
                2 => (At::Before(old[1]), 1),
                _ => (At::After(old[0]), 1),
            };
            let plan = owner
                .plan_template_insertion(
                    Arc::clone(&source),
                    Options {
                        destination: target(&owner, role, at),
                        unhosted_order: Some(order.clone()),
                        output: Output::KeepDestination,
                    },
                    resources(&source),
                )
                .unwrap();
            let prepared = owner
                .prepare_template_insertion(
                    &plan,
                    &plan.copy_plan().model_bindings().unwrap(),
                    limits(),
                )
                .unwrap();
            let mut expected = old.to_vec();
            expected.splice(
                index..index,
                order.iter().map(|id| mapped(plan.copy_plan(), *id)),
            );
            assert_eq!(
                prepared
                    .candidate()
                    .dsp_graph_capture(initial.graph())
                    .unwrap()
                    .processing_order(),
                Some(expected.as_slice())
            );
        }
    }
}

#[test]
fn explicit_output_selection_uses_only_the_mapped_template_output() {
    for role in [Role::Patch, Role::Channel, Role::Master, Role::Return] {
        let source = admit(candidate(Some(role)));
        let (_registry, owner) = owner(false);
        let binding = target(&owner, role, At::End);
        let plan = owner
            .plan_template_insertion(
                Arc::clone(&source),
                Options {
                    destination: binding,
                    unhosted_order: None,
                    output: Output::UseTemplateOutput,
                },
                resources(&source),
            )
            .unwrap();
        let prepared = owner
            .prepare_template_insertion(
                &plan,
                &plan.copy_plan().model_bindings().unwrap(),
                limits(),
            )
            .unwrap();
        let expected = mapped(
            plan.copy_plan(),
            body(&source).graph.output.as_ref().unwrap().node,
        );
        assert_eq!(
            prepared
                .candidate()
                .dsp_graph(binding.graph())
                .unwrap()
                .output
                .as_ref()
                .unwrap()
                .node,
            expected
        );
        assert_eq!(
            prepared.report().output_after,
            prepared.report().available_template_output
        );
    }
    let mut no_output = candidate(None);
    no_output.graph.output = None;
    let source = admit(no_output);
    let (_registry, owner) = owner(false);
    assert!(matches!(
        owner.plan_template_insertion(
            Arc::clone(&source),
            Options {
                destination: target(&owner, Role::Patch, At::End),
                unhosted_order: None,
                output: Output::UseTemplateOutput
            },
            resources(&source)
        ),
        Err(Error::OutputUnavailable)
    ));
}

#[test]
fn shape_role_order_anchor_and_container_selection_errors_do_not_publish_or_allocate() {
    let (_registry, owner) = owner(false);
    let before = owner.snapshot();
    let source = admit(candidate(Some(Role::Patch)));
    assert!(matches!(
        owner.plan_template_insertion(
            Arc::clone(&source),
            Options {
                destination: target(&owner, Role::Channel, At::End),
                unhosted_order: None,
                output: Output::KeepDestination
            },
            resources(&source)
        ),
        Err(Error::CapturedRole { .. })
    ));
    let master = target(&owner, Role::Master, At::End).graph();
    assert!(matches!(
        owner.plan_template_insertion(
            Arc::clone(&source),
            Options {
                destination: Target::Patch { graph: master },
                unhosted_order: None,
                output: Output::KeepDestination
            },
            resources(&source)
        ),
        Err(Error::DestinationRole { .. })
    ));
    assert!(matches!(
        owner.plan_template_insertion(
            Arc::clone(&source),
            Options {
                destination: target(&owner, Role::Patch, At::End),
                unhosted_order: None,
                output: Output::KeepDestination
            },
            [EntityIdentity::of(body(&source).graph.id)]
        ),
        Err(Error::ResourceRoot(_))
    ));
    let unhosted = admit(candidate(None));
    for order in [
        None,
        Some(vec![]),
        Some(vec![body(&unhosted).graph.nodes[0].id; 2]),
    ] {
        assert!(matches!(
            owner.plan_template_insertion(
                Arc::clone(&unhosted),
                Options {
                    destination: target(&owner, Role::Master, At::End),
                    unhosted_order: order,
                    output: Output::KeepDestination
                },
                resources(&unhosted)
            ),
            Err(Error::OrderChoice | Error::SourceOrder(_))
        ));
    }
    let patch_node = before.document().data().instruments[0].patch.graph.nodes[0].id;
    assert!(
        matches!(owner.plan_template_insertion(Arc::clone(&unhosted), Options { destination: target(&owner,Role::Master,At::Before(patch_node)), unhosted_order: Some(body(&unhosted).graph.nodes.iter().map(|node| node.id).collect()), output: Output::KeepDestination }, resources(&unhosted)), Err(Error::Anchor { node, .. }) if node == patch_node)
    );
    let preset = Arc::new(ValidatedPackage::Preset(Box::new(
        fixture::preset()
            .validate(fixture::source_with_assets().1)
            .unwrap(),
    )));
    assert!(matches!(
        owner.plan_template_insertion(
            preset,
            Options {
                destination: target(&owner, Role::Patch, At::End),
                unhosted_order: None,
                output: Output::KeepDestination
            },
            []
        ),
        Err(Error::TemplateRequired)
    ));
    assert!(owner.is_current(&before));
}

#[test]
fn covering_instrument_layout_is_merged_without_changing_its_scope_viewport_or_existing_groups() {
    let source = admit(candidate(Some(Role::Channel)));
    let (_registry, mut owner) = owner(true);
    let before = owner.snapshot();
    let original = &before.document().data().editor.layouts[0];
    let binding = target(&owner, Role::Channel, At::End);
    let plan = owner
        .plan_template_insertion(
            Arc::clone(&source),
            Options {
                destination: binding,
                unhosted_order: None,
                output: Output::KeepDestination,
            },
            resources(&source),
        )
        .unwrap();
    assert!(!plan.creates_layout());
    assert_eq!(plan.destination_layout(), original.id);
    let prepared = owner
        .prepare_template_insertion(&plan, &plan.copy_plan().model_bindings().unwrap(), limits())
        .unwrap();
    let layouts = &prepared.candidate().data().editor.layouts;
    assert_eq!(layouts.len(), 1);
    assert_eq!(layouts[0].scope, original.scope);
    assert_eq!(layouts[0].viewport, original.viewport);
    assert_eq!(layouts[0].groups[0], original.groups[0]);
    assert_eq!(
        prepared.candidate().data().instruments[0].patch,
        before.document().data().instruments[0].patch
    );
    let (prepared, _report) = prepared.into_parts();
    let _publication = owner.commit(prepared).unwrap();
    let plan = owner
        .plan_template_insertion(
            Arc::clone(&source),
            Options {
                destination: binding,
                unhosted_order: None,
                output: Output::KeepDestination,
            },
            resources(&source),
        )
        .unwrap();
    let prepared = owner
        .prepare_template_insertion(&plan, &plan.copy_plan().model_bindings().unwrap(), limits())
        .unwrap();
    assert_eq!(prepared.candidate().data().editor.layouts.len(), 1);
    assert_eq!(
        prepared.candidate().data().editor.layouts[0].groups.len(),
        3
    );
}

#[test]
fn unselected_sample_maps_need_explicit_bindings_even_when_destination_ids_coincide() {
    let source = admit(candidate(Some(Role::Patch)));
    let (_registry, owner) = owner(false);
    let before = owner.snapshot();
    let plan = owner
        .plan_template_insertion(
            Arc::clone(&source),
            Options {
                destination: target(&owner, Role::Patch, At::End),
                unhosted_order: None,
                output: Output::KeepDestination,
            },
            [],
        )
        .unwrap();
    let mut bindings = plan.copy_plan().model_bindings().unwrap();
    let map = body(&source).resources.sampling.maps()[0].id();
    assert!(
        matches!(owner.prepare_template_insertion(&plan,&bindings,limits()), Err(Error::Model(CopyModelError::Reference(CopyReferenceError::MissingBinding(actual)))) if actual == EntityIdentity::of(map))
    );
    bindings
        .bind(map, before.document().data().sampling.maps()[0].id())
        .unwrap();
    let exact = CopyLimits {
        binding_choices: CopyChoiceCount::new(1),
        ..limits()
    };
    let short = CopyLimits {
        binding_choices: CopyChoiceCount::new(0),
        ..exact
    };
    assert!(
        matches!(owner.prepare_template_insertion(&plan, &bindings, short), Err(Error::Model(CopyModelError::Admission(perty_project::authoring::copy::CopyAdmissionError::BindingChoices { actual, .. }))) if actual == exact.binding_choices)
    );
    let prepared = owner
        .prepare_template_insertion(&plan, &bindings, exact)
        .unwrap();
    assert_eq!(
        prepared.candidate().data().sampling,
        before.document().data().sampling
    );
    assert!(owner.is_current(&before));
}

#[test]
fn created_layout_and_new_assets_survive_source_drop_and_use_exact_result_limits() {
    let source = admit(candidate(Some(Role::Master)));
    let (data, assets) = canonical_fixture::fixture();
    let (registry, mut owner) = open(data, assets);
    let before = owner.snapshot();
    let binding = Target::Master {
        graph: before.document().data().master.effects.id,
        at: At::End,
    };
    let plan = owner
        .plan_template_insertion(
            Arc::clone(&source),
            Options {
                destination: binding,
                unhosted_order: None,
                output: Output::UseTemplateOutput,
            },
            resources(&source),
        )
        .unwrap();
    assert!(plan.creates_layout());
    let layout_id = plan.destination_layout();
    let bindings = plan.copy_plan().model_bindings().unwrap();
    let prepared = owner
        .prepare_template_insertion(&plan, &bindings, limits())
        .unwrap();
    let exact = CopyLimits {
        selected_entities: CopyEntityCount::new(plan.copy_plan().mappings().count()),
        binding_choices: CopyChoiceCount::new(0),
        captured_document_bytes: CopyByteCount::new(
            u64::try_from(
                serde_json::to_vec(body(&source)).unwrap().len()
                    + serde_json::to_vec(before.document()).unwrap().len(),
            )
            .unwrap(),
        ),
        prepared_document_bytes: CopyByteCount::new(
            u64::try_from(serde_json::to_vec(prepared.candidate()).unwrap().len()).unwrap(),
        ),
        referenced_asset_bytes: CopyByteCount::new(
            u64::try_from(
                source
                    .assets()
                    .iter()
                    .map(|asset| asset.bytes().len())
                    .sum::<usize>(),
            )
            .unwrap(),
        ),
    };
    let prepared = owner
        .prepare_template_insertion(&plan, &bindings, exact)
        .unwrap();
    for limit in [
        CopyLimits {
            captured_document_bytes: CopyByteCount::new(exact.captured_document_bytes.as_u64() - 1),
            ..exact
        },
        CopyLimits {
            prepared_document_bytes: CopyByteCount::new(exact.prepared_document_bytes.as_u64() - 1),
            ..exact
        },
        CopyLimits {
            selected_entities: CopyEntityCount::new(exact.selected_entities.as_usize() - 1),
            ..exact
        },
        CopyLimits {
            referenced_asset_bytes: CopyByteCount::new(exact.referenced_asset_bytes.as_u64() - 1),
            ..exact
        },
    ] {
        assert!(matches!(
            owner.prepare_template_insertion(&plan, &bindings, limit),
            Err(Error::Model(CopyModelError::Admission(_)))
        ));
        assert!(owner.is_current(&before));
    }
    let asset = source.assets().iter().next().unwrap();
    let (id, encoding, bytes) = (asset.id(), asset.encoding(), asset.bytes().to_vec());
    assert_eq!(prepared.candidate().data().editor.layouts[0].viewport, None);
    drop(bindings);
    drop(plan);
    drop(source);
    let (prepared, report) = prepared.into_parts();
    assert_eq!(report.destination_layout, layout_id);
    assert!(report.created_layout);
    let publication = owner.commit(prepared).unwrap();
    assert_eq!(
        publication
            .snapshot()
            .assets()
            .get(id, encoding)
            .unwrap()
            .bytes(),
        bytes
    );
    assert_eq!(registry.registered_count().get(), 1);
    let text = perty_project::format::encode_envelope(
        publication.snapshot().document(),
        publication.snapshot().assets(),
        perty_project::format::PublicationId::from([7; 32]),
        FormatReadLimits::DEFAULT,
    )
    .unwrap();
    let decoded = perty_project::format::DecodedEnvelope::decode(&text, FormatReadLimits::DEFAULT)
        .unwrap()
        .validate(publication.snapshot().assets())
        .unwrap();
    assert_eq!(&decoded, publication.snapshot().document());
}

#[test]
fn foreign_bindings_unused_container_bindings_and_stale_plans_never_publish() {
    let source = admit(candidate(Some(Role::Patch)));
    let (_registry, mut owner) = owner(false);
    let options = Options {
        destination: target(&owner, Role::Patch, At::End),
        unhosted_order: None,
        output: Output::KeepDestination,
    };
    let first = owner
        .plan_template_insertion(Arc::clone(&source), options.clone(), resources(&source))
        .unwrap();
    let second = owner
        .plan_template_insertion(Arc::clone(&source), options, resources(&source))
        .unwrap();
    assert!(matches!(
        owner.prepare_template_insertion(
            &second,
            &first.copy_plan().model_bindings().unwrap(),
            limits()
        ),
        Err(Error::Model(CopyModelError::Reference(
            CopyReferenceError::ForeignBindings
        )))
    ));
    let mut unused = first.copy_plan().model_bindings().unwrap();
    unused
        .bind(body(&source).graph.id, first.destination_graph())
        .unwrap();
    assert!(
        matches!(owner.prepare_template_insertion(&first,&unused,limits()),Err(Error::Model(CopyModelError::UnusedReferenceBinding(actual))) if actual == EntityIdentity::of(body(&source).graph.id))
    );
    let prepared = owner
        .prepare_template_insertion(
            &first,
            &first.copy_plan().model_bindings().unwrap(),
            limits(),
        )
        .unwrap();
    let (prepared, _report) = prepared.into_parts();
    let _publication = owner.commit(prepared).unwrap();
    let before = owner.snapshot();
    assert!(matches!(
        owner.prepare_template_insertion(
            &second,
            &second.copy_plan().model_bindings().unwrap(),
            limits()
        ),
        Err(Error::Model(CopyModelError::Plan(
            CopyIdentityError::DestinationNotCurrent
        )))
    ));
    assert!(owner.is_current(&before));
}

#[test]
fn script_states_bindings_and_hidden_matrix_children_remap_with_the_component() {
    use perty_project::{
        identity::ScriptStateId,
        mod_matrix::{
            ControlScriptNode, ModMatrixDefinition, ModMatrixPosition, ModMatrixSlot,
            ModulationParameter,
        },
        parameter_reference::ParameterSelector,
        script_bindings::{
            ScriptBinding, ScriptBindingTable, ScriptBindingTarget, ScriptModuleInstance,
            ScriptModuleSelector,
        },
        script_parameters::ScriptParameterState,
        scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory, ScriptSourceText},
    };
    fn script(batch: &mut AllocationBatch, target: NodeId) -> ScriptDefinition {
        ScriptDefinition::new(
            ScriptDomain::Control,
            ScriptSourceText::from("out0 = 0.0;".to_owned()),
            batch.allocate::<ScriptStateId>().unwrap(),
            ScriptParameterState::new(ScriptParameterHistory::empty(), vec![]).unwrap(),
            ScriptBindingTable::new(vec![ScriptBinding {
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
            }])
            .unwrap(),
        )
    }
    let mut component = candidate(Some(Role::Patch));
    let authority = AllocationAuthority::open(component.resources.allocation.clone());
    let mut batch = authority.begin();
    let sampler = component.graph.nodes[0].id;
    let amplifier = component.graph.nodes[1].id;
    let definition = script(&mut batch, sampler);
    let state = definition.state();
    let root = GraphNode {
        id: batch.allocate().unwrap(),
        description: "Bound root Script".into(),
        definition: NodeDefinition::Script(definition),
    };
    let root_id = root.id;
    let child_definition = script(&mut batch, sampler);
    let child_state = child_definition.state();
    let child_id = batch.allocate().unwrap();
    let child = ControlScriptNode::new(child_id, "Hidden child".into(), child_definition).unwrap();
    let slots = (0_u8..16)
        .map(|position| ModMatrixSlot {
            position: ModMatrixPosition::try_from(position).unwrap(),
            source: None,
            destination: if position == 0 {
                Some(ModulationParameter {
                    node: amplifier,
                    parameter: ParameterSelector::Native("level".to_owned().try_into().unwrap()),
                })
            } else {
                None
            },
            amount: serde_json::from_str("0.5").unwrap(),
            enabled: true,
            script: if position == 0 {
                Some(child.clone())
            } else {
                None
            },
        })
        .collect();
    let matrix = GraphNode {
        id: batch.allocate().unwrap(),
        description: "Matrix".into(),
        definition: NodeDefinition::ModMatrix(Box::new(
            ModMatrixDefinition::new(perty_project::choices::ModMatrixGridSize::Grid4x4, slots)
                .unwrap(),
        )),
    };
    let matrix_id = matrix.id;
    component.layout.groups[0]
        .members
        .extend([root_id, matrix_id]);
    component.graph.nodes.extend([root, matrix]);
    component.resources.allocation = batch.candidate_snapshot(&authority).unwrap();
    let source = admit(component);
    let (_registry, owner) = owner(false);
    let binding = target(&owner, Role::Patch, At::End);
    let plan = owner
        .plan_template_insertion(
            Arc::clone(&source),
            Options {
                destination: binding,
                unhosted_order: None,
                output: Output::KeepDestination,
            },
            resources(&source),
        )
        .unwrap();
    let prepared = owner
        .prepare_template_insertion(&plan, &plan.copy_plan().model_bindings().unwrap(), limits())
        .unwrap();
    let graph = prepared.candidate().dsp_graph(binding.graph()).unwrap();
    let root = graph
        .nodes
        .iter()
        .find(|node| node.id == mapped(plan.copy_plan(), root_id))
        .unwrap();
    let NodeDefinition::Script(script) = &root.definition else {
        panic!("Script");
    };
    assert_eq!(script.state(), mapped(plan.copy_plan(), state));
    assert_ne!(script.state(), state);
    assert!(
        matches!(script.bindings().rows()[0].target,ScriptBindingTarget::Signal{node,..} if node==mapped(plan.copy_plan(),sampler))
    );
    let matrix = graph
        .nodes
        .iter()
        .find(|node| node.id == mapped(plan.copy_plan(), matrix_id))
        .unwrap();
    let NodeDefinition::ModMatrix(matrix) = &matrix.definition else {
        panic!("matrix");
    };
    let slot = &matrix.slots()[0];
    assert_eq!(
        slot.destination.as_ref().unwrap().node,
        mapped(plan.copy_plan(), amplifier)
    );
    let child = slot.script.as_ref().unwrap();
    assert_eq!(child.id(), mapped(plan.copy_plan(), child_id));
    assert_eq!(
        child.definition().state(),
        mapped(plan.copy_plan(), child_state)
    );
    assert!(
        matches!(child.definition().bindings().rows()[0].target,ScriptBindingTarget::Signal{node,..} if node==mapped(plan.copy_plan(),sampler))
    );
}

#[test]
fn empty_unhosted_chain_content_remains_editing_data_without_fabricated_nodes_or_graphs() {
    let mut source = candidate(None);
    source.graph.nodes.clear();
    source.graph.edges.clear();
    source.graph.output = None;
    source.layout.nodes.clear();
    source.layout.groups[0].members.clear();
    source.layout.groups[0].inputs.clear();
    source.layout.groups[0].outputs.clear();
    source.resources.sampling = perty_project::sampling::SamplingData::new(vec![], vec![]).unwrap();
    let source = Arc::new(ValidatedPackage::Template(Box::new(
        source
            .validate(perty_project::assets::CanonicalAssets::default())
            .unwrap(),
    )));
    let (candidate, assets) = canonical_fixture::fixture();
    let (_registry, owner) = open(candidate, assets);
    let before = owner.snapshot();
    let plan = owner
        .plan_template_insertion(
            Arc::clone(&source),
            Options {
                destination: Target::Master {
                    graph: before.document().data().master.effects.id,
                    at: At::End,
                },
                unhosted_order: Some(vec![]),
                output: Output::KeepDestination,
            },
            [],
        )
        .unwrap();
    assert_eq!(plan.copy_plan().mappings().count(), 1);
    let prepared = owner
        .prepare_template_insertion(&plan, &plan.copy_plan().model_bindings().unwrap(), limits())
        .unwrap();
    assert_eq!(
        prepared.candidate().data().master,
        before.document().data().master
    );
    assert_eq!(prepared.candidate().data().editor.layouts.len(), 1);
    assert!(
        prepared.candidate().data().editor.layouts[0].groups[0]
            .members
            .is_empty()
    );
    assert_eq!(prepared.report().inserted_order, Some(vec![]));
    assert!(owner.is_current(&before));
}

#[test]
fn unhosted_patch_uses_existing_graph_layout_without_order_or_viewport_inference() {
    let source = admit(candidate(None));
    let (_registry, owner) = owner(false);
    let before = owner.snapshot();
    let binding = target(&owner, Role::Patch, At::End);
    let options = Options {
        destination: binding,
        unhosted_order: None,
        output: Output::KeepDestination,
    };
    let plan = owner
        .plan_template_insertion(Arc::clone(&source), options.clone(), resources(&source))
        .unwrap();
    assert!(!plan.creates_layout());
    let prepared = owner
        .prepare_template_insertion(&plan, &plan.copy_plan().model_bindings().unwrap(), limits())
        .unwrap();
    let old = &before.document().data().editor.layouts[0];
    let new = &prepared.candidate().data().editor.layouts[0];
    assert_eq!(new.id, old.id);
    assert_eq!(new.scope, old.scope);
    assert_eq!(new.viewport, old.viewport);
    assert_eq!(new.groups[0], old.groups[0]);
    assert_eq!(prepared.report().inserted_order, None);
    let mut invalid = options;
    invalid.unhosted_order = Some(
        body(&source)
            .graph
            .nodes
            .iter()
            .map(|node| node.id)
            .collect(),
    );
    assert!(matches!(
        owner.plan_template_insertion(Arc::clone(&source), invalid, resources(&source)),
        Err(Error::OrderChoice)
    ));
    let captured = admit(candidate(Some(Role::Master)));
    assert!(matches!(
        owner.plan_template_insertion(
            Arc::clone(&captured),
            Options {
                destination: target(&owner, Role::Master, At::End),
                unhosted_order: Some(
                    body(&captured)
                        .graph
                        .nodes
                        .iter()
                        .map(|node| node.id)
                        .collect()
                ),
                output: Output::KeepDestination
            },
            resources(&captured)
        ),
        Err(Error::OrderChoice)
    ));
}

#[test]
fn layout_allocation_exhaustion_after_component_remapping_has_an_exact_success_pair() {
    use perty_project::identity::AllocationError;
    let source = admit(candidate(Some(Role::Master)));
    let (base, assets) = canonical_fixture::fixture();
    let (_registry, owner) = open(base.clone(), assets.clone());
    let options = Options {
        destination: Target::Master {
            graph: base.master.effects.id,
            at: At::End,
        },
        unhosted_order: None,
        output: Output::KeepDestination,
    };
    let count = owner
        .plan_template_insertion(Arc::clone(&source), options.clone(), resources(&source))
        .unwrap()
        .copy_plan()
        .mappings()
        .count();
    for extra in [0_u64, 1] {
        let mut candidate = base.clone();
        let high_water = u64::MAX - u64::try_from(count).unwrap() - extra;
        candidate.allocation=serde_json::from_value(serde_json::json!({"namespace":base.allocation.namespace(),"high_water":high_water.to_string()})).unwrap();
        let (_registry, owner) = open(candidate, assets.clone());
        let before = owner.snapshot();
        let result =
            owner.plan_template_insertion(Arc::clone(&source), options.clone(), resources(&source));
        if extra == 0 {
            assert!(matches!(
                result,
                Err(Error::Model(CopyModelError::Plan(
                    CopyIdentityError::Allocation(AllocationError::Exhausted)
                )))
            ));
        } else {
            let plan = result.unwrap();
            assert_eq!(
                plan.copy_plan()
                    .candidate_allocation()
                    .high_water()
                    .as_u64(),
                u64::MAX
            );
            let _prepared = owner
                .prepare_template_insertion(
                    &plan,
                    &plan.copy_plan().model_bindings().unwrap(),
                    limits(),
                )
                .unwrap();
        }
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
    }
}
