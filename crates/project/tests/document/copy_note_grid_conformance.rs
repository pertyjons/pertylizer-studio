use super::*;
use perty_project::{
    authoring::{
        copy::{CopyIdentityPlan, CopyModelError, CopyReferenceError},
        revision::{
            DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect,
        },
    },
    note_grid::{NoteGrid, NoteGridOutput},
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
fn rich() -> (ProjectCandidate, CanonicalAssets) {
    let (mut candidate, assets) = note_grid_fixture();
    let perty_project::note_grid::NoteGridConfig::Chord {
        intervals,
        selection,
        ..
    } = &mut candidate.note_graphs[0].nodes[1].config
    else {
        panic!()
    };
    intervals.extend([127, -128, 42, -99, 7].map(perty_project::note_grid::ChromaticInterval::new));
    *selection = perty_project::note_grid::ChordSelection::Prefix(
        perty_project::note_grid::ChordPrefixCount::new(2),
    );

    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let graph = &candidate.note_graphs[0];
    let layout = candidate
        .editor
        .layouts
        .iter_mut()
        .find(|l| l.scope.graph() == Some(graph.id))
        .unwrap();
    layout.groups.push(ModuleGroup {
        id: mint(&mut batch),
        name: "Processor group".into(),
        color: Some(color()),
        position: position(-15.0),
        collapsed: true,
        members: vec![graph.nodes[1].id, graph.nodes[0].id],
        inputs: vec![ExposedPort {
            label: "Notes".into(),
            node: graph.nodes[0].id,
            port: port("notes"),
        }],
        outputs: vec![ExposedPort {
            label: "Transformed".into(),
            node: graph.nodes[1].id,
            port: port("out"),
        }],
    });
    layout.viewport = Some(Viewport {
        origin: position(22.0),
        zoom: ViewZoom::try_from(0.75).unwrap(),
    });
    candidate.note_graphs.push(NoteGrid {
        id: mint(&mut batch),
        name: "Empty source".into(),
        description: "Source terminal".into(),
        color: None,
        nodes: vec![],
        edges: vec![],
        output: NoteGridOutput::Source,
    });
    candidate.editor.layouts.push(GraphLayout {
        version: perty_project::editor::EditorLayoutVersion,
        id: mint(&mut batch),
        scope: perty_project::editor::EditorLayoutScope::Graph {
            graph: candidate.note_graphs[1].id,
        },
        nodes: vec![],
        groups: vec![],
        viewport: None,
    });
    // Deliberately differ from canonical graph order.
    candidate.editor.layouts.reverse();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
fn selected(data: &ProjectCandidate) -> Vec<EntityIdentity> {
    data.note_graphs
        .iter()
        .map(|g| EntityIdentity::of(g.id))
        .chain(
            data.editor
                .layouts
                .iter()
                .filter(|l| {
                    data.note_graphs
                        .iter()
                        .any(|g| Some(g.id) == l.scope.graph())
                })
                .map(|l| EntityIdentity::of(l.id)),
        )
        .chain([EntityIdentity::of(data.patterns[0].id)])
        .collect()
}
#[test]
fn saved_graphs_layouts_and_pattern_references_publish_from_one_map() {
    for in_document in [true, false] {
        let (candidate, assets) = rich();
        let mut registry = registry();
        let mut source_owner = open(&mut registry, 1, candidate, assets);
        let source = source_owner.snapshot();
        let data = source.document().data();
        let original = serde_json::to_vec(source.document()).unwrap();
        let mut other = if in_document {
            None
        } else {
            let authority = AllocationAuthority::open(AllocationState::new(
                ProjectNamespace::from_bytes([9; 16]),
            ));
            let mut batch = authority.begin();
            for _ in 0..256 {
                let _padding: NoteId = mint(&mut batch);
            }
            let (candidate, assets) =
                fixture_with_allocation(batch.candidate_snapshot(&authority).unwrap());
            Some(open(&mut registry, 2, candidate, assets))
        };
        let destination = other.as_mut().unwrap_or(&mut source_owner);
        let before = destination.snapshot();
        let plan = destination
            .plan_copy_identities(source.clone(), selected(data))
            .unwrap();
        let bindings = plan.model_bindings().unwrap();
        let copied = plan.copy_note_grids(&bindings).unwrap();
        let timeline = plan.copy_timeline(&bindings).unwrap();
        let mut candidate = before.document().candidate();
        candidate.allocation = plan.candidate_allocation().clone();
        candidate.note_graphs = copied.graphs;
        candidate.editor.layouts.extend(copied.layouts);
        candidate.patterns = timeline.patterns;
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
        assert_eq!(
            current.data().note_graphs.len(),
            before.document().data().note_graphs.len() + 2
        );
        assert_eq!(
            current.data().patterns.len(),
            before.document().data().patterns.len() + 1
        );
        assert_eq!(
            current.data().instruments,
            before.document().data().instruments
        );
        assert_eq!(
            current.data().editor.note_lanes,
            before.document().data().editor.note_lanes
        );
        assert_eq!(
            &current.data().editor.layouts[..before.document().data().editor.layouts.len()],
            &before.document().data().editor.layouts
        );
        let appended =
            &current.data().editor.layouts[before.document().data().editor.layouts.len()..];
        assert_eq!(
            appended.iter().map(|l| l.id).collect::<Vec<_>>(),
            data.editor
                .layouts
                .iter()
                .filter(|l| data
                    .note_graphs
                    .iter()
                    .any(|g| Some(g.id) == l.scope.graph()))
                .map(|l| mapped(&plan, l.id))
                .collect::<Vec<_>>()
        );
        for old in &before.document().data().patterns {
            assert_eq!(
                current
                    .data()
                    .patterns
                    .iter()
                    .find(|p| p.id == old.id)
                    .unwrap(),
                old
            );
        }
        for old in data.editor.layouts.iter().filter(|l| {
            data.note_graphs
                .iter()
                .any(|g| Some(g.id) == l.scope.graph())
        }) {
            let copied = current
                .data()
                .editor
                .layouts
                .iter()
                .find(|l| l.id == mapped(&plan, old.id))
                .unwrap();
            assert_ne!(copied.id, old.id);
            assert_eq!(
                copied.scope.graph(),
                Some(mapped(&plan, old.scope.graph().unwrap()))
            );
        }
        for old in &before.document().data().note_graphs {
            assert_eq!(
                current
                    .data()
                    .note_graphs
                    .iter()
                    .find(|g| g.id == old.id)
                    .unwrap(),
                old
            );
        }
        for old in &data.note_graphs {
            let graph = current
                .data()
                .note_graphs
                .iter()
                .find(|g| g.id == mapped(&plan, old.id))
                .unwrap();
            assert_ne!(graph.id, old.id);
            assert_eq!(graph.name, old.name);
            assert_eq!(graph.description, old.description);
            assert_eq!(graph.color, old.color);
            assert_eq!(graph.nodes.len(), old.nodes.len());
            assert_eq!(graph.edges.len(), old.edges.len());
            for old in &old.nodes {
                let node = graph
                    .nodes
                    .iter()
                    .find(|n| n.id == mapped(&plan, old.id))
                    .unwrap();
                assert_ne!(node.id, old.id);
                assert_eq!(node.description, old.description);
                assert_eq!(
                    serde_json::to_vec(&node.config).unwrap(),
                    serde_json::to_vec(&old.config).unwrap()
                );
                current
                    .identity_table()
                    .unwrap()
                    .require_owner(node.id, EntityOwner::Entity(EntityIdentity::of(graph.id)))
                    .unwrap();
            }
            for old in &old.edges {
                let edge = graph
                    .edges
                    .iter()
                    .find(|e| e.id == mapped(&plan, old.id))
                    .unwrap();
                assert_ne!(edge.id, old.id);
                assert_eq!(edge.from, mapped(&plan, old.from));
                assert_eq!(edge.to, mapped(&plan, old.to));
                assert_eq!(edge.signal, old.signal);
                assert_eq!(edge.input, old.input);
            }
            let terminal = match old.output {
                NoteGridOutput::Source => NoteGridOutput::Source,
                NoteGridOutput::Node(id) => NoteGridOutput::Node(mapped(&plan, id)),
            };
            assert_eq!(graph.output, terminal);
        }
        let original_layout = data
            .editor
            .layouts
            .iter()
            .find(|l| l.scope.graph() == Some(data.note_graphs[0].id))
            .unwrap();
        let layout = current
            .data()
            .editor
            .layouts
            .iter()
            .find(|l| l.id == mapped(&plan, original_layout.id))
            .unwrap();
        assert_eq!(
            layout.scope.graph(),
            Some(mapped(&plan, original_layout.scope.graph().unwrap()))
        );
        assert_eq!(layout.viewport, original_layout.viewport);
        assert_eq!(layout.nodes.len(), original_layout.nodes.len());
        for (a, b) in original_layout.nodes.iter().zip(&layout.nodes) {
            assert_eq!(b.node, mapped(&plan, a.node));
            assert_eq!(b.position, a.position);
        }
        let a = &original_layout.groups[0];
        let b = &layout.groups[0];
        assert_eq!(b.id, mapped(&plan, a.id));
        assert_ne!(b.id, a.id);
        assert_eq!(b.name, a.name);
        assert_eq!(b.color, a.color);
        assert_eq!(b.position, a.position);
        assert_eq!(b.collapsed, a.collapsed);
        assert_eq!(
            b.members,
            a.members
                .iter()
                .map(|id| mapped(&plan, *id))
                .collect::<Vec<_>>()
        );
        for (original, copied) in [(&a.inputs, &b.inputs), (&a.outputs, &b.outputs)] {
            assert_eq!(copied.len(), original.len());
            for (a, b) in original.iter().zip(copied) {
                assert_eq!(b.node, mapped(&plan, a.node));
                assert_eq!(b.label, a.label);
                assert_eq!(b.port, a.port);
            }
        }
        let pattern = current
            .data()
            .patterns
            .iter()
            .find(|p| p.id == mapped(&plan, data.patterns[0].id))
            .unwrap();
        assert_eq!(
            pattern.note_graph,
            Some(mapped(&plan, data.note_graphs[0].id))
        );
        for note in &data.patterns[0].notes {
            assert_eq!(
                pattern
                    .notes
                    .iter()
                    .find(|n| n.id == mapped(&plan, note.id))
                    .unwrap()
                    .note_graph,
                note.note_graph.map(|id| mapped(&plan, id))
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
        assert_eq!(serde_json::to_vec(source.document()).unwrap(), original);
    }
}
#[test]
fn missing_layout_or_orphan_graph_children_refuse_without_changing_destination() {
    let (candidate, assets) = rich();
    let mut registry = registry();
    let owner = open(&mut registry, 3, candidate, assets);
    let source = owner.snapshot();
    let data = source.document().data();
    let graph = &data.note_graphs[0];
    let plan = owner
        .plan_copy_identities(source.clone(), [EntityIdentity::of(graph.id)])
        .unwrap();
    assert!(
        matches!(plan.copy_note_grids(&plan.model_bindings().unwrap()),Err(CopyModelError::LayoutNotSelected(id)) if id==data.editor.layouts.iter().find(|l|l.scope.graph()==Some(graph.id)).unwrap().id)
    );
    let layout = data
        .editor
        .layouts
        .iter()
        .find(|l| l.scope.graph() == Some(graph.id))
        .unwrap();
    for id in [
        EntityIdentity::of(graph.nodes[0].id),
        EntityIdentity::of(graph.edges[0].id),
        EntityIdentity::of(layout.id),
        EntityIdentity::of(layout.groups[0].id),
    ] {
        let plan = owner.plan_copy_identities(source.clone(), [id]).unwrap();
        assert!(
            matches!(plan.copy_note_grids(&plan.model_bindings().unwrap()),Err(CopyModelError::NoteGridCoverage(found)) if plan.mappings().any(|(_,target)|target==found))
        );
    }
    assert!(owner.is_current(&source));
}
#[test]
fn empty_and_foreign_note_grid_copy_contexts_are_explicit() {
    let (candidate, assets) = rich();
    let mut registry = registry();
    let mut owner = open(&mut registry, 4, candidate, assets);
    let source = owner.snapshot();
    let plan = owner.plan_copy_identities(source.clone(), []).unwrap();
    let other = owner.plan_copy_identities(source.clone(), []).unwrap();
    assert!(matches!(
        plan.copy_note_grids(&other.model_bindings().unwrap()),
        Err(CopyModelError::Reference(
            CopyReferenceError::ForeignBindings
        ))
    ));
    let copy = plan
        .copy_note_grids(&plan.model_bindings().unwrap())
        .unwrap();
    assert_eq!(copy.graphs, source.document().data().note_graphs);
    assert!(copy.layouts.is_empty());
    assert_eq!(
        plan.candidate_allocation(),
        &source.document().data().allocation
    );
    let mut candidate = source.document().candidate();
    candidate.note_graphs = copy.graphs;
    candidate.editor.layouts.extend(copy.layouts);
    candidate.allocation = plan.candidate_allocation().clone();
    plan.check_destination(&owner).unwrap();
    let prepared = owner
        .prepare(
            source.revision().expected(),
            candidate,
            source.assets().clone(),
        )
        .unwrap();
    assert_eq!(
        owner.commit(prepared).unwrap().effect(),
        SnapshotEffect::Unchanged
    );
}
