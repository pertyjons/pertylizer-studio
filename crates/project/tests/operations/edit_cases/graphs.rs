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
    let (mut core, graph, first, second) = pair();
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
    assert_eq!(committed.compile_impact(), CompileImpact::Plan);
    let after = core.snapshot();
    let edge = &after.document().data().master.effects.edges[0];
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
    let (mut core, graph, first, second) = pair();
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
    let edges = &after.document().data().master.effects.edges;
    assert_eq!(edges.len(), 2);
    assert_ne!(edges[0].id, edges[1].id);
    assert_eq!(edges[0].from, edges[1].from);
    assert_eq!(edges[0].to, edges[1].to);
    assert_eq!(core.history().len(), 1);
}
#[test]
fn a_noop_graph_output_edit_does_not_hide_a_child_only_control_change() {
    let (mut core, graph, first, _) = pair();
    let before = core.snapshot();
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Graph(GraphEdit::SetOutput {
                    graph,
                    output: None,
                }),
                level(&before, first, 0.5),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(
        result.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(first))]
    );
    assert_eq!(result.compile_impact(), CompileImpact::Controls);
}
#[test]
fn node_deletion_refuses_retained_references_and_explicit_compound_cleanup_is_atomic() {
    let (mut core, graph, first, second) = pair();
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
    let edge = before.document().data().master.effects.edges[0].id;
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
                ProjectOperation::Graph(GraphEdit::SetEffectOrder {
                    graph,
                    order: vec![first],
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
    assert_eq!(after.document().data().master.effects.nodes.len(), 1);
    assert!(after.document().data().master.effects.edges.is_empty());
    assert_eq!(after.document().data().master.effect_order, vec![first]);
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
        "id":layout,"version":2,"scope":{"kind":"graph","graph":graph},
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
            AtomicEdit::new(vec![
                ProjectOperation::Graph(GraphEdit::SetEffectOrder {
                    graph,
                    order: vec![before.document().data().master.effects.nodes[0].id],
                }),
                ProjectOperation::Delete(DeleteEntity::Node {
                    graph,
                    node: second,
                }),
            ]),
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
                ProjectOperation::Graph(GraphEdit::SetEffectOrder {
                    graph,
                    order: vec![before.document().data().master.effects.nodes[0].id],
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
