//! Graph connections, nodes and output edits.
use super::*;

pub(super) fn connection(graph: GraphId, from: NodeId, to: NodeId) -> GraphConnection {
    GraphConnection {
        graph,
        from: GraphEndpoint {
            node: from,
            port: port("out"),
        },
        to: GraphEndpoint {
            node: to,
            port: port("in"),
        },
    }
}
#[test]
fn connection_preview_and_real_admission_share_structural_ownership_and_revision_rules() {
    let (mut core, graph, first, second) = patch_pair();
    let before = core.snapshot();
    let intent = connection(graph, first, second);
    let preview = core
        .preview_connection(before.revision().expected(), intent.clone())
        .unwrap();
    assert_eq!(preview.revision(), before.revision());
    assert_eq!(preview.connection(), &intent);
    assert_eq!(core.snapshot().document(), before.document());
    assert!(core.history().is_empty());
    let mut missing = intent.clone();
    missing.to.node = NodeId::try_from(1_000_000).unwrap();
    let preview_error = core
        .preview_connection(before.revision().expected(), missing.clone())
        .unwrap_err();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Graph(GraphEdit::Connect(missing))),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(refused.diagnostics(), &[preview_error]);
    let committed = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Graph(GraphEdit::Connect(intent.clone()))),
        )
        .unwrap();
    assert_eq!(committed.effect(), OperationEffect::Complete);
    assert_eq!(committed.created().len(), 1);
    let after = core.snapshot();
    let edge = &after.document().data().instruments[0].patch.graph.edges[0];
    assert_eq!(edge.from, intent.from);
    assert_eq!(edge.to, intent.to);
    let mut affected = [EntityIdentity::of(graph), EntityIdentity::of(edge.id)];
    affected.sort();
    assert_eq!(
        committed.affected(),
        affected
            .iter()
            .copied()
            .map(AffectedReference::Entity)
            .collect::<Vec<_>>()
    );
    let stale = core
        .preview_connection(before.revision().expected(), intent)
        .unwrap_err();
    assert_eq!(stale.code, DiagnosticCode::StaleRevision);
}
#[test]
fn parallel_connections_keep_distinct_edge_identity_without_silent_deduplication() {
    let (mut core, graph, first, second) = patch_pair();
    let before = core.snapshot();
    let intent = connection(graph, first, second);
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Graph(GraphEdit::Connect(intent.clone())),
                ProjectOperation::Graph(GraphEdit::Connect(intent)),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.created().len(), 2);
    let after = core.snapshot();
    let edges = &after.document().data().instruments[0].patch.graph.edges;
    assert_eq!(edges.len(), 2);
    assert_ne!(edges[0].id, edges[1].id);
    assert_eq!(edges[0].from, edges[1].from);
    assert_eq!(edges[0].to, edges[1].to);
    assert_eq!(core.history().len(), 1);
}
#[test]
fn a_noop_graph_output_edit_does_not_hide_a_child_only_control_change() {
    let (mut core, graph, first, _) = patch_pair();
    let before = core.snapshot();
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Graph(GraphEdit::SetOutput {
                    graph,
                    output: None,
                }),
                level(first, 0.5),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(
        result.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(first))]
    );
}
#[test]
fn node_deletion_refuses_retained_references_and_explicit_compound_cleanup_is_atomic() {
    let (mut core, graph, first, second) = patch_pair();
    let initial = core.snapshot();
    let prepared = core
        .execute(
            initial.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Graph(GraphEdit::Connect(connection(graph, first, second))),
                ProjectOperation::Graph(GraphEdit::SetOutput {
                    graph,
                    output: Some(GraphEndpoint {
                        node: second,
                        port: port("out"),
                    }),
                }),
            ]),
        )
        .unwrap();
    assert_eq!(prepared.effect(), OperationEffect::Complete);
    let before = core.snapshot();
    let edge = before.document().data().instruments[0].patch.graph.edges[0].id;
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Node {
                graph,
                node: second,
            })),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceInUse
    );
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(second))
    );
    assert_eq!(core.history().len(), 1);
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Graph(GraphEdit::Disconnect { graph, edge }),
                ProjectOperation::Graph(GraphEdit::SetOutput {
                    graph,
                    output: None,
                }),
                ProjectOperation::Delete(DeleteEntity::Node {
                    graph,
                    node: second,
                }),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert!(result.created().is_empty());
    let after = core.snapshot();
    assert_eq!(
        after.document().data().instruments[0]
            .patch
            .graph
            .nodes
            .len(),
        1
    );
    assert!(
        after.document().data().instruments[0]
            .patch
            .graph
            .edges
            .is_empty()
    );
    assert_eq!(
        after.document().data().instruments[0].patch.graph.nodes[0].id,
        first
    );
    assert_eq!(
        after.document().data().allocation,
        before.document().data().allocation
    );
    let mut affected = [
        EntityIdentity::of(graph),
        EntityIdentity::of(edge),
        EntityIdentity::of(second),
    ];
    affected.sort();
    assert_eq!(
        result.affected(),
        affected
            .iter()
            .copied()
            .map(AffectedReference::Entity)
            .collect::<Vec<_>>()
    );
    assert_eq!(core.history().len(), 2);
    assert_compound_history_round_trip(&mut core, &before, &after);
}
#[test]
fn ordinary_node_deletion_never_silently_discards_editor_memberships_or_exposed_ports() {
    let (core, graph, _, second) = pair();
    let captured = core.snapshot();
    let mut candidate = captured.document().candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let layout: EditorLayoutId = batch.allocate().unwrap();
    let group: GroupId = batch.allocate().unwrap();
    candidate.editor.layouts.push(serde_json::from_value(serde_json::json!({
        "id":layout,"scope":{"kind":"graph","graph":graph},
        "nodes":[{"node":second,"position":{"x":0.0,"y":0.0}}],
        "groups":[{"id":group,"name":"Retained group","color":null,"position":{"x":0.0,"y":0.0},"collapsed":false,
            "members":[second],"inputs":[{"label":"Input","node":second,"port":"in"}],"outputs":[]}],"viewport":null
    })).unwrap());
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, captured.assets().clone())
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let before = core.snapshot();
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Node {
                graph,
                node: second,
            })),
        )
        .unwrap();
    assert_unchanged(&core, &before, &result);
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ReferenceInUse);
    assert!(core.history().is_empty());
    let repaired = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Editor(EditorEdit::RemoveNodeReferences {
                    layout,
                    node: second,
                }),
                ProjectOperation::Delete(DeleteEntity::Node {
                    graph,
                    node: second,
                }),
            ]),
        )
        .unwrap();
    assert_eq!(repaired.effect(), OperationEffect::Complete);
    let after = core.snapshot();
    let retained = after
        .document()
        .data()
        .editor
        .layouts
        .iter()
        .find(|l| l.id == layout)
        .unwrap();
    assert!(retained.nodes.is_empty());
    assert_eq!(retained.groups.len(), 1);
    assert_eq!(retained.groups[0].id, group);
    assert_eq!(retained.groups[0].name, "Retained group");
    assert!(retained.groups[0].members.is_empty());
    assert!(retained.groups[0].inputs.is_empty());
    assert!(
        repaired
            .affected()
            .contains(&AffectedReference::Entity(EntityIdentity::of(group)))
    );
    assert!(
        repaired
            .affected()
            .contains(&AffectedReference::Entity(EntityIdentity::of(layout)))
    );
    assert!(
        !repaired
            .affected()
            .contains(&AffectedReference::ProjectEditor)
    );
    assert_compound_history_round_trip(&mut core, &before, &after);
}

#[test]
fn effect_bypass_toggles_cleanly_with_undo_redo_and_chain_refuses_patch_ops() {
    let (mut core, graph, first, second) = pair();
    let before = core.snapshot();
    // Setting bypass to its current value is a no-op with no history step.
    let noop = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Graph(GraphEdit::SetEffectBypass {
                graph,
                node: first,
                bypassed: false,
            })),
        )
        .unwrap();
    assert_unchanged(&core, &before, &noop);
    assert!(core.history().is_empty());

    // Toggling bypass to true commits, affects the chain, and round-trips through undo/redo.
    let bypassed = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Graph(GraphEdit::SetEffectBypass {
                graph,
                node: first,
                bypassed: true,
            })),
        )
        .unwrap();
    assert_eq!(bypassed.effect(), OperationEffect::Complete);
    let after = core.snapshot();
    assert!(after.document().data().master.effects.effects[0].bypassed);
    assert!(!after.document().data().master.effects.effects[1].bypassed);
    assert_compound_history_round_trip(&mut core, &before, &after);

    // Patch-only cable/output edits on an effect chain are refused.
    for op in [
        ProjectOperation::Graph(GraphEdit::Connect(connection(graph, first, second))),
        ProjectOperation::Graph(GraphEdit::SetOutput {
            graph,
            output: Some(GraphEndpoint {
                node: first,
                port: port("out"),
            }),
        }),
    ] {
        let current = core.snapshot();
        let refused = core
            .execute(current.revision().expected(), AtomicEdit::single(op))
            .unwrap();
        assert_unchanged(&core, &current, &refused);
        assert_eq!(
            refused.diagnostics()[0].code,
            DiagnosticCode::InvalidOperation
        );
    }
}

#[test]
fn deleting_a_return_bus_referenced_by_a_compressor_detector_is_refused() {
    use perty_project::{
        authoring::parameter_fields::FieldChange,
        document::{AudioTap, AudioTapOwner, DetectorSource, TapPosition},
    };
    let mut f = routed();
    let before = f.core.snapshot();
    let master_graph = before.document().data().master.effects.id;
    let comp_def: perty_project::native::CompressorDefinition = serde_json::from_value(
        serde_json::json!({"threshold":-18.0,"ratio":4.0,"knee":0.0,"detector":"Peak","attack":5.0,"release":80.0,"makeup":0.0,"mix":1.0,"detector_source":"internal","sidechain_filter":120.0}),
    )
    .unwrap();
    let added = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::AddNode {
                graph: GraphTarget::Existing(master_graph),
                draft: NodeDraft {
                    description: "Master comp".into(),
                    factory: NativeNodeFactory::Compressor(comp_def),
                },
            }),
        )
        .unwrap();
    assert_eq!(added.effect(), OperationEffect::Complete);
    let after_add = f.core.snapshot();
    let comp_id = after_add
        .document()
        .data()
        .master
        .effects
        .effects
        .last()
        .unwrap()
        .node
        .id;
    let source = DetectorSource::External(AudioTap {
        owner: AudioTapOwner::Bus(f.bus),
        position: TapPosition::PostFader,
    });
    let wired = f
        .core
        .execute(
            after_add.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetParameterField {
                node: comp_id,
                change: FieldChange::new(
                    "/detector_source",
                    &serde_json::to_string(&source).unwrap(),
                )
                .unwrap(),
            }),
        )
        .unwrap();
    assert_eq!(wired.effect(), OperationEffect::Complete);
    let current = f.core.snapshot();
    let refused = f
        .core
        .execute(
            current.revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Return(f.bus))),
        )
        .unwrap();
    assert_unchanged(&f.core, &current, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceInUse
    );

    // Guessing a return bus allocated in the same atomic edit is refused in both factory
    // admission and SetParameterField (never leaks staged IDs).
    let prospective_bus =
        BusId::try_from(current.document().data().allocation.high_water().as_u64() + 1).unwrap();
    let guessed = DetectorSource::External(AudioTap {
        owner: AudioTapOwner::Bus(prospective_bus),
        position: TapPosition::PostFader,
    });
    let mut guessed_comp: perty_project::native::CompressorDefinition = serde_json::from_value(
        serde_json::json!({"threshold":-18.0,"ratio":4.0,"knee":0.0,"detector":"Peak","attack":5.0,"release":80.0,"makeup":0.0,"mix":1.0,"detector_source":"internal","sidechain_filter":120.0}),
    )
    .unwrap();
    guessed_comp.detector_source = guessed;
    let create_return = ProjectOperation::CreateReturn(ReturnDraft {
        metadata: metadata(),
        mix: TrackPerformanceMix {
            volume: UnitValue::try_from(1.0).unwrap(),
            pan: Pan::CENTER,
            mute: false,
        },
        effects: vec![],
    });
    for follow_up in [
        ProjectOperation::AddNode {
            graph: GraphTarget::Existing(master_graph),
            draft: NodeDraft {
                description: "Guessed detector comp".into(),
                factory: NativeNodeFactory::Compressor(guessed_comp),
            },
        },
        ProjectOperation::SetParameterField {
            node: comp_id,
            change: FieldChange::new(
                "/detector_source",
                &serde_json::to_string(&guessed).unwrap(),
            )
            .unwrap(),
        },
    ] {
        let refused = f
            .core
            .execute(
                current.revision().expected(),
                AtomicEdit::new(vec![create_return.clone(), follow_up]),
            )
            .unwrap();
        assert_unchanged(&f.core, &current, &refused);
        assert_eq!(
            refused.diagnostics()[0].code,
            DiagnosticCode::ReferenceMissing
        );
    }
}
