//! Independent instrument forks.
use super::*;

#[test]
fn instrument_fork_copies_owned_nodes_and_layouts_and_rebinds_selected_track_in_one_commit() {
    let f = routed();
    let mut candidate = f.core.snapshot().document().candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let node = batch.allocate().unwrap();
    let layout: perty_project::identity::EditorLayoutId = batch.allocate().unwrap();
    candidate.instruments[0].patch.graph.nodes.push(GraphNode {
        id: node,
        description: "Copied native node".into(),
        definition: candidate.master.effects.nodes[0].definition.clone(),
    });
    let graph = candidate.instruments[0].patch.graph.id;
    candidate.instruments[0].patch.graph.output = Some(GraphEndpoint {
        node,
        port: port("out"),
    });
    candidate.editor.layouts.push(serde_json::from_value(serde_json::json!({"id":layout,"version":2,"scope":{"kind":"graph","graph":graph},"nodes":[{"node":node,"position":{"x":13.0,"y":21.0}}],"groups":[],"viewport":null})).unwrap());
    let Track::Instrument(track) = &mut candidate.tracks[0] else {
        panic!()
    };
    track.instrument = Some(f.instrument);
    let track_id = track.id;
    let selected_before = track.clone();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, f.core.snapshot().assets().clone())
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let before = core.snapshot();
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::ForkInstrument(ForkInstrument {
                source: f.instrument,
                rebind_tracks: vec![track_id],
            })),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
    assert_eq!(core.history().len(), 1);
    let after = core.snapshot();
    let copy = after
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| {
            !before
                .document()
                .data()
                .instruments
                .iter()
                .any(|old| old.id == i.id)
        })
        .unwrap();
    let source = &before.document().data().instruments[0];
    assert_ne!(copy.id, source.id);
    assert_ne!(copy.patch.id, source.patch.id);
    assert_ne!(copy.patch.graph.id, source.patch.graph.id);
    assert_ne!(copy.channel.id, source.channel.id);
    assert_ne!(copy.channel.inserts.id, source.channel.inserts.id);
    assert_ne!(copy.patch.graph.nodes[0].id, node);
    assert_eq!(
        copy.patch.graph.nodes[0].definition,
        source.patch.graph.nodes[0].definition
    );
    assert_eq!(copy.performance, source.performance);
    assert_eq!(copy.trim, source.trim);
    assert_eq!(copy.channel.mix, source.channel.mix);
    assert_eq!(
        after
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == source.id),
        Some(source)
    );
    let Track::Instrument(selected_after) = &after.document().data().tracks[0] else {
        panic!()
    };
    let mut expected = selected_before;
    expected.instrument = Some(copy.id);
    assert_eq!(selected_after, &expected);
    let new_layout = after.document().data().editor.layouts.iter().find(|l| l.id != layout && matches!(l.scope,perty_project::editor::EditorLayoutScope::Graph {graph} if graph == copy.patch.graph.id)).unwrap();
    assert_eq!(new_layout.nodes[0].node, copy.patch.graph.nodes[0].id);
    assert_eq!(
        new_layout.nodes[0].position,
        before
            .document()
            .data()
            .editor
            .layouts
            .iter()
            .find(|l| l.id == layout)
            .unwrap()
            .nodes[0]
            .position
    );
    for id in result.created() {
        assert!(id.ordinal().as_u64() > before.document().data().allocation.high_water().as_u64());
    }
    assert!(
        result
            .affected()
            .contains(&AffectedReference::Entity(EntityIdentity::of(track_id)))
    );
    assert!(
        result
            .created()
            .iter()
            .all(|id| result.affected().contains(&AffectedReference::Entity(*id)))
    );
    assert_compound_history_round_trip(&mut core, &before, &after);
}
#[test]
fn standalone_fork_repeated_empty_selection_duplicates_and_mixed_compounds_refuse_atomically() {
    let mut f = routed();
    let before = f.core.snapshot();
    let fork = ProjectOperation::ForkInstrument(ForkInstrument {
        source: f.instrument,
        rebind_tracks: vec![],
    });
    let denied = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![create_track(), fork.clone()]),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &denied);
    assert_eq!(
        denied.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
    let first = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(fork.clone()),
        )
        .unwrap();
    assert_eq!(first.effect(), OperationEffect::Complete);
    let first_after = f.core.snapshot();
    assert_eq!(
        first_after.document().data().tracks,
        before.document().data().tracks
    );
    let second = f
        .core
        .execute(first_after.revision().expected(), AtomicEdit::single(fork))
        .unwrap();
    assert_eq!(second.effect(), OperationEffect::Complete);
    assert!(
        first
            .created()
            .iter()
            .all(|id| !second.created().contains(id))
    );
    assert_eq!(f.core.history().len(), 2);
}
#[test]
fn fork_refuses_unbound_or_duplicate_track_selection_without_allocating_or_publishing() {
    let mut f = routed();
    let before = f.core.snapshot();
    let track = before.document().data().tracks[0].id();
    let denied = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::ForkInstrument(ForkInstrument {
                source: f.instrument,
                rebind_tracks: vec![track],
            })),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &denied);
    assert_eq!(
        denied.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    let bound = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Track(TrackEdit::BindInstrument {
                track,
                instrument: Some(f.instrument),
            })),
        )
        .unwrap();
    assert_eq!(bound.effect(), OperationEffect::Complete);
    let before = f.core.snapshot();
    let denied = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::ForkInstrument(ForkInstrument {
                source: f.instrument,
                rebind_tracks: vec![track, track],
            })),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &denied);
    assert_eq!(
        denied.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
}
#[test]
fn fork_host_budgets_and_stale_revision_refuse_the_complete_prepared_copy() {
    let f = routed();
    for limits in [
        ApplicationLimits {
            copy_entities: perty_project::authoring::copy::CopyEntityCount::new(0),
            ..limits()
        },
        ApplicationLimits {
            history_units: HistoryUnitCount::new(0),
            history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
            restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
            ..limits()
        },
        ApplicationLimits {
            preparation_bytes: PreparationByteCount::new(0),
            copy_entities: perty_project::authoring::copy::CopyEntityCount::new(4096),
            copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(4096),
            ..limits()
        },
    ] {
        let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
            .open(
                f.core.snapshot().document().candidate(),
                f.core.snapshot().assets().clone(),
            )
            .unwrap();
        let mut core = ApplicationCore::new(owner, limits).unwrap();
        let before = core.snapshot();
        let denied = core
            .execute(
                before.revision().expected(),
                AtomicEdit::single(ProjectOperation::ForkInstrument(ForkInstrument {
                    source: f.instrument,
                    rebind_tracks: vec![],
                })),
            )
            .unwrap();
        assert_unchanged(&core, &before, &denied);
        assert_eq!(denied.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
        assert_eq!(core.history().len(), 0);
    }
    let mut core = f.core;
    let before = core.snapshot();
    let changed = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    assert_eq!(changed.effect(), OperationEffect::Complete);
    let after = core.snapshot();
    let denied = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::ForkInstrument(ForkInstrument {
                source: f.instrument,
                rebind_tracks: vec![],
            })),
        )
        .unwrap();
    assert_unchanged(&core, &after, &denied);
    assert_eq!(denied.diagnostics()[0].code, DiagnosticCode::StaleRevision);
}
