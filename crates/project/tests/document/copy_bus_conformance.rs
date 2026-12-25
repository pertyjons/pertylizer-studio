use super::*;
use perty_project::{
    authoring::{
        copy::{
            CopiedBus, CopyIdentityError, CopyIdentityPlan, CopyModelError, CopyReferenceError,
        },
        revision::{
            DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, RevisionError,
            SnapshotEffect,
        },
    },
    scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory},
};
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(16))
}
fn open(
    registry: &mut OpenInstanceRegistry,
    token: u8,
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> DocumentRevisionOwner {
    registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(token);
            Ok(())
        })
        .unwrap()
}
fn mapped<I: PersistentId>(plan: &CopyIdentityPlan, id: I) -> I {
    plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap()
}
fn destination_fixture() -> (ProjectCandidate, CanonicalAssets) {
    let authority =
        AllocationAuthority::open(AllocationState::new(ProjectNamespace::from_bytes([9; 16])));
    let mut batch = authority.begin();
    for _ in 0..512 {
        let _padding: NoteId = mint(&mut batch);
    }
    fixture_with_allocation(batch.candidate_snapshot(&authority).unwrap())
}
fn rich() -> (ProjectCandidate, CanonicalAssets) {
    let (candidate, assets) = fixture();
    enrich(candidate, assets)
}
pub(super) fn enrich(
    mut candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> (ProjectCandidate, CanonicalAssets) {
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    for _ in 0..2 {
        let effects = graph(&mut batch);
        let effect_order = effects.nodes.iter().map(|n| n.id).collect();
        candidate.returns.push(ReturnBus {
            id: mint(&mut batch),
            metadata: metadata(),
            mix: TrackPerformanceMix {
                volume: unit(0.6),
                pan: Pan::try_from(-0.25).unwrap(),
                mute: true,
            },
            effects,
            effect_order,
            sends: vec![],
        });
    }
    candidate.returns[0].sends = vec![
        ReturnSend {
            target: candidate.returns[1].id,
            level: unit(0.3),
            enabled: false,
        },
        ReturnSend {
            target: candidate.returns[2].id,
            level: unit(0.8),
            enabled: true,
        },
    ];
    let script = GraphNode {
        id: mint(&mut batch),
        description: "Editable uncompiled bus Script".into(),
        definition: NodeDefinition::Script(ScriptDefinition::new(
            ScriptDomain::AudioStereo,
            "invalid saved Script, reserved names stay"
                .to_owned()
                .into(),
            mint(&mut batch),
            perty_project::script_parameters::ScriptParameterState::new(
                ScriptParameterHistory::empty()
                    .reserve([key("removed"), key("retained")])
                    .unwrap(),
                vec![
                    script_parameter_values_conformance::row(0, -0.0),
                    script_parameter_values_conformance::row(1, -42.5),
                ],
            )
            .unwrap(),
            perty_project::script_bindings::ScriptBindingTable::empty(),
        )),
    };
    let bus = &mut candidate.returns[0];
    let first = bus.effects.nodes[0].id;
    bus.effect_order = vec![script.id, first];
    bus.effects.edges.push(GraphEdge {
        id: mint(&mut batch),
        from: GraphEndpoint {
            node: first,
            port: port("out"),
        },
        to: GraphEndpoint {
            node: script.id,
            port: port("in1"),
        },
    });
    bus.effects.output = Some(GraphEndpoint {
        node: script.id,
        port: port("out"),
    });
    bus.effects.nodes.push(script);
    let node = amplifier(&mut batch);
    candidate.master.effect_order.insert(0, node.id);
    candidate.master.effects.nodes.push(node);
    for graph in [&candidate.returns[0].effects, &candidate.master.effects] {
        candidate.editor.layouts.push(GraphLayout {
            version: perty_project::editor::EditorLayoutVersion,
            id: mint(&mut batch),
            scope: perty_project::editor::EditorLayoutScope::Graph { graph: graph.id },
            nodes: graph
                .nodes
                .iter()
                .map(|n| NodeLayout {
                    node: n.id,
                    position: position(9.0),
                })
                .collect(),
            groups: vec![],
            viewport: Some(Viewport {
                origin: position(18.0),
                zoom: ViewZoom::try_from(1.5).unwrap(),
            }),
        });
    }
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
fn selection(data: &ProjectCandidate, bus: BusId) -> Vec<EntityIdentity> {
    let graph = if data.master.id == bus {
        data.master.effects.id
    } else {
        data.returns
            .iter()
            .find(|b| b.id == bus)
            .unwrap()
            .effects
            .id
    };
    std::iter::once(EntityIdentity::of(bus))
        .chain(
            data.editor
                .layouts
                .iter()
                .filter(|l| l.scope.graph() == Some(graph))
                .map(|l| EntityIdentity::of(l.id)),
        )
        .collect()
}
fn graph_preserved(
    plan: &CopyIdentityPlan,
    old: &GraphDefinition,
    new: &GraphDefinition,
    old_order: &[NodeId],
    new_order: &[NodeId],
) {
    assert_eq!(new.id, mapped(plan, old.id));
    assert_ne!(new.id, old.id);
    assert_eq!(
        new_order,
        old_order
            .iter()
            .map(|id| mapped(plan, *id))
            .collect::<Vec<_>>()
    );
    assert_eq!(new.nodes.len(), old.nodes.len());
    assert_eq!(new.edges.len(), old.edges.len());
    for old in &old.nodes {
        let node = new
            .nodes
            .iter()
            .find(|n| n.id == mapped(plan, old.id))
            .unwrap();
        assert_ne!(node.id, old.id);
        assert_eq!(node.description, old.description);
        match (&old.definition, &node.definition) {
            (NodeDefinition::Script(a), NodeDefinition::Script(b)) => {
                assert_eq!(b.state(), mapped(plan, a.state()));
                assert_ne!(b.state(), a.state());
                assert_eq!(b.domain(), a.domain());
                assert_eq!(b.source(), a.source());
                assert_eq!(b.parameter_state(), a.parameter_state());
            }
            (a, b) => assert_eq!(a, b),
        }
    }
    for old in &old.edges {
        let edge = new
            .edges
            .iter()
            .find(|e| e.id == mapped(plan, old.id))
            .unwrap();
        assert_ne!(edge.id, old.id);
        assert_eq!(edge.from.node, mapped(plan, old.from.node));
        assert_eq!(edge.to.node, mapped(plan, old.to.node));
        assert_eq!(edge.from.port, old.from.port);
        assert_eq!(edge.to.port, old.to.port);
    }
    assert_eq!(
        new.output.as_ref().map(|p| (p.node, &p.port)),
        old.output.as_ref().map(|p| (mapped(plan, p.node), &p.port))
    );
}
fn layouts_preserved(
    plan: &CopyIdentityPlan,
    data: &ProjectCandidate,
    layouts: &[GraphLayout],
    graph: GraphId,
) {
    let source = data
        .editor
        .layouts
        .iter()
        .filter(|l| l.scope.graph() == Some(graph))
        .collect::<Vec<_>>();
    assert_eq!(source.len(), layouts.len());
    for (old, new) in source.into_iter().zip(layouts) {
        assert_eq!(new.id, mapped(plan, old.id));
        assert_ne!(new.id, old.id);
        assert_eq!(
            new.scope.graph(),
            Some(mapped(plan, old.scope.graph().unwrap()))
        );
        assert_eq!(new.viewport, old.viewport);
        assert_eq!(new.nodes.len(), old.nodes.len());
        for (a, b) in old.nodes.iter().zip(&new.nodes) {
            assert_eq!(b.node, mapped(plan, a.node));
            assert_eq!(b.position, a.position);
        }
    }
}
#[test]
fn returns_and_track_send_publish_with_copied_and_explicit_external_bus_targets() {
    for in_document in [true, false] {
        let (candidate, assets) = rich();
        let mut registry = registry();
        let mut source_owner = open(&mut registry, 1, candidate, assets);
        let source = source_owner.snapshot();
        let data = source.document().data();
        let encoded = serde_json::to_vec(source.document()).unwrap();
        let mut other = if in_document {
            None
        } else {
            let (candidate, assets) = destination_fixture();
            Some(open(&mut registry, 2, candidate, assets))
        };
        let destination = other.as_mut().unwrap_or(&mut source_owner);
        let before = destination.snapshot();
        let mut roots = selection(data, data.returns[0].id);
        roots.extend(selection(data, data.returns[1].id));
        roots.push(EntityIdentity::of(data.tracks[0].id()));
        let plan = destination
            .plan_copy_identities(source.clone(), roots)
            .unwrap();
        let mut bindings = plan.model_bindings().unwrap();
        let external = if in_document {
            data.returns[2].id
        } else {
            let bus = before.document().data().returns[0].id;
            assert_ne!(bus, data.returns[2].id);
            bindings.bind(data.returns[2].id, bus).unwrap();
            bindings
                .bind(
                    data.instruments[0].id,
                    before.document().data().instruments[0].id,
                )
                .unwrap();
            bus
        };
        let mut candidate = before.document().candidate();
        candidate.allocation = plan.candidate_allocation().clone();
        let timeline = plan.copy_timeline(&bindings).unwrap();
        candidate.tracks = timeline.tracks;
        for original in &data.returns[..2] {
            let CopiedBus::Return { bus, layouts } = plan.copy_bus(original.id, &bindings).unwrap()
            else {
                panic!()
            };
            assert_eq!(bus.id, mapped(&plan, original.id));
            assert_ne!(bus.id, original.id);
            assert_eq!(bus.metadata, original.metadata);
            assert_eq!(bus.mix, original.mix);
            graph_preserved(
                &plan,
                &original.effects,
                &bus.effects,
                &original.effect_order,
                &bus.effect_order,
            );
            layouts_preserved(&plan, data, &layouts, original.effects.id);
            candidate.returns.push(bus);
            candidate.editor.layouts.extend(layouts);
        }
        plan.check_destination(destination).unwrap();
        let prepared = destination
            .prepare(
                before.revision().expected(),
                candidate,
                before.assets().clone(),
            )
            .unwrap();
        let publication = destination.commit(prepared).unwrap();
        assert_eq!(publication.effect(), SnapshotEffect::Published);
        let current = publication.snapshot().document();
        let added = &current.data().returns[before.document().data().returns.len()..];
        assert_eq!(added.len(), 2);
        assert_eq!(
            added[0].sends,
            vec![
                ReturnSend {
                    target: mapped(&plan, data.returns[1].id),
                    level: data.returns[0].sends[0].level,
                    enabled: data.returns[0].sends[0].enabled
                },
                ReturnSend {
                    target: external,
                    level: data.returns[0].sends[1].level,
                    enabled: data.returns[0].sends[1].enabled
                }
            ]
        );
        assert!(added[1].sends.is_empty());
        assert_eq!(
            &current.data().returns[..before.document().data().returns.len()],
            &before.document().data().returns
        );
        assert_eq!(current.data().master, before.document().data().master);
        let Track::Instrument(track) = current.data().tracks.last().unwrap() else {
            panic!()
        };
        let Track::Instrument(old) = &data.tracks[0] else {
            panic!()
        };
        assert_eq!(track.id, mapped(&plan, old.id));
        assert_eq!(
            track.instrument,
            Some(before.document().data().instruments[0].id)
        );
        assert_eq!(track.mix, old.mix);
        let mut sends = old.sends.clone();
        sends[0].target = mapped(&plan, data.returns[0].id);
        assert_eq!(track.sends, sends);
        for old in &data.returns[..2] {
            let new = current
                .data()
                .returns
                .iter()
                .find(|b| b.id == mapped(&plan, old.id))
                .unwrap();
            graph_preserved(
                &plan,
                &old.effects,
                &new.effects,
                &old.effect_order,
                &new.effect_order,
            );
        }
        let census = current.identity_table().unwrap();
        for (_, id) in plan.mappings() {
            assert!(
                census
                    .owned_closure([id])
                    .unwrap()
                    .entities()
                    .any(|found| found == id)
            );
        }
        assert_eq!(serde_json::to_vec(source.document()).unwrap(), encoded);
    }
}
#[test]
fn master_replacement_is_explicit_and_preserves_graph_order_and_values() {
    let (candidate, assets) = rich();
    let mut registry = registry();
    let mut owner = open(&mut registry, 3, candidate, assets);
    let source = owner.snapshot();
    let data = source.document().data();
    let plan = owner
        .plan_copy_identities(source.clone(), selection(data, data.master.id))
        .unwrap();
    let CopiedBus::Master { bus, layouts } = plan
        .copy_bus(data.master.id, &plan.model_bindings().unwrap())
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(bus.id, mapped(&plan, data.master.id));
    assert_eq!(bus.volume, data.master.volume);
    graph_preserved(
        &plan,
        &data.master.effects,
        &bus.effects,
        &data.master.effect_order,
        &bus.effect_order,
    );
    layouts_preserved(&plan, data, &layouts, data.master.effects.id);
    let mut candidate = source.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.master = bus;
    // Explicitly remove old-role layout intent before deleting its graph.
    candidate
        .editor
        .layouts
        .retain(|l| l.scope.graph() != Some(data.master.effects.id));
    candidate.editor.layouts.extend(layouts);
    plan.check_destination(&owner).unwrap();
    let prepared = owner
        .prepare(
            source.revision().expected(),
            candidate,
            source.assets().clone(),
        )
        .unwrap();
    let publication = owner.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let current = publication.snapshot().document();
    assert_eq!(current.data().master.id, mapped(&plan, data.master.id));
    assert_eq!(current.data().returns, data.returns);
    assert_eq!(current.data().tracks, data.tracks);
    assert_eq!(current.data().instruments, data.instruments);
}
#[test]
fn send_binding_failures_and_invalid_roles_refuse_without_publication() {
    let (candidate, assets) = rich();
    let mut registry = registry();
    let source_owner = open(&mut registry, 4, candidate, assets);
    let source = source_owner.snapshot();
    let data = source.document().data();
    let (candidate, assets) = destination_fixture();
    let destination = open(&mut registry, 5, candidate, assets);
    let before = destination.snapshot();
    let target = before.document().data();
    let plan = destination
        .plan_copy_identities(source.clone(), selection(data, data.returns[0].id))
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    assert!(
        matches!(plan.copy_bus(data.returns[0].id,&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(id)))if id==EntityIdentity::of(data.returns[1].id))
    );
    bindings
        .bind(data.returns[1].id, target.returns[0].id)
        .unwrap();
    assert!(
        matches!(plan.copy_bus(data.returns[0].id,&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(id)))if id==EntityIdentity::of(data.returns[2].id))
    );
    let missing_layout = destination
        .plan_copy_identities(source.clone(), [EntityIdentity::of(data.returns[0].id)])
        .unwrap();
    assert!(matches!(
        missing_layout.copy_bus(
            data.returns[0].id,
            &missing_layout.model_bindings().unwrap()
        ),
        Err(CopyModelError::LayoutNotSelected(_))
    ));
    let empty = destination
        .plan_copy_identities(source.clone(), [])
        .unwrap();
    assert!(matches!(
        empty.copy_bus(data.returns[0].id, &empty.model_bindings().unwrap()),
        Err(CopyModelError::Plan(CopyIdentityError::External(_)))
    ));
    assert!(matches!(
        plan.copy_bus(data.returns[0].id, &empty.model_bindings().unwrap()),
        Err(CopyModelError::Reference(
            CopyReferenceError::ForeignBindings
        ))
    ));
    for duplicate in [false, true] {
        let mut bindings = plan.model_bindings().unwrap();
        bindings
            .bind(
                data.returns[1].id,
                if duplicate {
                    target.returns[0].id
                } else {
                    target.master.id
                },
            )
            .unwrap();
        bindings
            .bind(data.returns[2].id, target.returns[0].id)
            .unwrap();
        let CopiedBus::Return { bus, layouts } =
            plan.copy_bus(data.returns[0].id, &bindings).unwrap()
        else {
            panic!()
        };
        let mut candidate = before.document().candidate();
        candidate.allocation = plan.candidate_allocation().clone();
        candidate.returns.push(bus);
        candidate.editor.layouts.extend(layouts);
        plan.check_destination(&destination).unwrap();
        let RevisionError::Document(error) = destination
            .prepare(
                before.revision().expected(),
                candidate,
                before.assets().clone(),
            )
            .unwrap_err()
        else {
            panic!()
        };
        if duplicate {
            assert!(
                matches!(*error,DocumentError::DuplicateSend{target:bus,..}if bus==target.returns[0].id)
            );
        } else {
            assert!(matches!(*error,DocumentError::SendRole(bus)if bus==target.master.id));
        }
        assert!(destination.is_current(&before));
    }
}
#[test]
fn replacing_master_does_not_retarget_existing_incoming_references() {
    let (mut candidate, assets) = rich();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let old_master = candidate.master.id;
    candidate.automation.push(ProjectAutomationLane {
        id: mint(&mut batch),
        target: AbsoluteTarget {
            owner: TargetOwner::Bus(old_master),
            parameter: key("volume").into(),
        },
        points: points(),
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let mut registry = registry();
    let owner = open(&mut registry, 6, candidate, assets);
    let source = owner.snapshot();
    let data = source.document().data();
    let plan = owner
        .plan_copy_identities(source.clone(), selection(data, old_master))
        .unwrap();
    let CopiedBus::Master { bus, layouts } = plan
        .copy_bus(old_master, &plan.model_bindings().unwrap())
        .unwrap()
    else {
        panic!()
    };
    let mut candidate = source.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.master = bus;
    candidate
        .editor
        .layouts
        .retain(|l| l.scope.graph() != Some(data.master.effects.id));
    candidate.editor.layouts.extend(layouts);
    plan.check_destination(&owner).unwrap();
    let RevisionError::Document(error) = owner
        .prepare(
            source.revision().expected(),
            candidate,
            source.assets().clone(),
        )
        .unwrap_err()
    else {
        panic!()
    };
    assert!(
        matches!(*error,DocumentError::Reference{field:"target.bus",error:IdentityTableError::Missing(id)}if id==EntityIdentity::of(old_master))
    );
    assert!(owner.is_current(&source));
}
