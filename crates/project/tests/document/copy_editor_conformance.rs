use super::*;
use perty_project::authoring::{
    copy::{CopyIdentityPlan, CopyModelError, CopyReferenceError, EditorProjectIntentCopy},
    revision::{DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect},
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
fn source_fixture() -> (ProjectCandidate, CanonicalAssets, NoteId) {
    let (mut candidate, assets) = note_grid_fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let mut note = candidate.patterns[0].notes[0].clone();
    note.id = mint(&mut batch);
    note.note_graph = None;
    let unassigned = note.id;
    candidate.patterns[0].note_order.push(note.id);
    candidate.patterns[0].notes.push(note);
    candidate.editor.row_grid = EditorRowGrid {
        rows: 32.try_into().unwrap(),
        ticks_per_row: 120.try_into().unwrap(),
    };
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets, unassigned)
}
#[test]
fn aggregate_composes_instrument_note_grid_pattern_and_editor_intent_once() {
    for imported in [false, true] {
        for policy in [
            EditorProjectIntentCopy::KeepDestination,
            EditorProjectIntentCopy::CopySource,
        ] {
            let (candidate, assets, unassigned) = source_fixture();
            let mut registry = registry();
            let mut source_owner = open(&mut registry, 1, candidate, assets);
            let source = source_owner.snapshot();
            let data = source.document().data();
            let mut other = if imported {
                let (candidate, assets) = destination_fixture();
                Some(open(&mut registry, 2, candidate, assets))
            } else {
                None
            };
            let destination = other.as_mut().unwrap_or(&mut source_owner);
            let before = destination.snapshot();
            let roots = [
                EntityIdentity::of(data.instruments[0].id),
                EntityIdentity::of(data.patterns[0].id),
                EntityIdentity::of(data.note_graphs[0].id),
            ]
            .into_iter()
            .chain(data.editor.layouts.iter().map(|l| EntityIdentity::of(l.id)));
            let plan = destination
                .plan_copy_identities(source.clone(), roots)
                .unwrap();
            let mut bindings = plan.model_bindings().unwrap();
            if imported {
                bindings
                    .bind(data.default_tuning, before.document().data().default_tuning)
                    .unwrap();
                bindings
                    .bind(data.returns[0].id, before.document().data().returns[0].id)
                    .unwrap();
                bindings
                    .bind(
                        data.sampling.maps()[0].id(),
                        before.document().data().sampling.maps()[0].id(),
                    )
                    .unwrap();
            }
            let instrument = plan
                .copy_instrument(data.instruments[0].id, &bindings)
                .unwrap();
            let grids = plan.copy_note_grids(&bindings).unwrap();
            let timeline = plan.copy_timeline(&bindings).unwrap();
            let editor = plan.copy_editor(&bindings, policy).unwrap();
            let expected_layouts = instrument
                .layouts()
                .iter()
                .chain(&grids.layouts)
                .cloned()
                .collect::<Vec<_>>();
            let (instrument, _associated_layout_delta) = instrument.into_parts();
            // The aggregate alone owns this shared section; do not append either delta.
            let mut candidate = before.document().candidate();
            candidate.allocation = plan.candidate_allocation().clone();
            candidate.instruments.push(instrument);
            candidate.note_graphs = grids.graphs;
            candidate.patterns = timeline.patterns;
            candidate.editor = editor;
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
            let editor = &current.data().editor;
            assert_eq!(
                editor.layouts.len(),
                before.document().data().editor.layouts.len() + data.editor.layouts.len()
            );
            assert_eq!(
                &editor.layouts[..before.document().data().editor.layouts.len()],
                &before.document().data().editor.layouts
            );
            assert_eq!(
                editor.layouts[before.document().data().editor.layouts.len()..]
                    .iter()
                    .map(|l| l.id)
                    .collect::<Vec<_>>(),
                data.editor
                    .layouts
                    .iter()
                    .map(|l| mapped(&plan, l.id))
                    .collect::<Vec<_>>()
            );
            for expected in &expected_layouts {
                assert_eq!(
                    editor.layouts.iter().find(|l| l.id == expected.id).unwrap(),
                    expected
                );
            }
            match policy {
                EditorProjectIntentCopy::KeepDestination => {
                    assert_eq!(
                        editor.focused_instrument,
                        before.document().data().editor.focused_instrument
                    );
                    assert_eq!(editor.row_grid, before.document().data().editor.row_grid);
                }
                EditorProjectIntentCopy::CopySource => {
                    assert_eq!(
                        editor.focused_instrument,
                        Some(mapped(&plan, data.instruments[0].id))
                    );
                    assert_eq!(editor.row_grid, data.editor.row_grid);
                }
            }
            assert_eq!(
                editor.note_lanes.len(),
                before.document().data().editor.note_lanes.len() + 2
            );
            for old in &before.document().data().editor.note_lanes {
                assert!(editor.note_lanes.contains(old));
            }
            for old in &data.editor.note_lanes {
                assert!(editor.note_lanes.contains(&NoteLaneIntent {
                    note: mapped(&plan, old.note),
                    lane: old.lane
                }));
            }
            assert!(data.editor.note_lanes.iter().any(|i| i.lane.as_u8() == 0));
            assert!(data.editor.note_lanes.iter().any(|i| i.lane.as_u8() == 255));
            assert!(
                editor
                    .note_lanes
                    .iter()
                    .all(|i| i.note != mapped(&plan, unassigned))
            );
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
        }
    }
}
#[test]
fn source_project_intent_requires_explicit_some_focus_binding_and_preserves_null() {
    for has_focus in [false, true] {
        let (mut candidate, assets) = fixture();
        candidate.editor.row_grid = EditorRowGrid {
            rows: 32.try_into().unwrap(),
            ticks_per_row: 120.try_into().unwrap(),
        };
        if !has_focus {
            candidate.editor.focused_instrument = None;
        }
        let mut registry = registry();
        let source_owner = open(&mut registry, 3, candidate, assets);
        let source = source_owner.snapshot();
        let data = source.document().data();
        let (candidate, assets) = destination_fixture();
        let mut destination = open(&mut registry, 4, candidate, assets);
        let before = destination.snapshot();
        let target = before.document().data();
        let plan = destination
            .plan_copy_identities(source.clone(), [EntityIdentity::of(data.patterns[0].id)])
            .unwrap();
        let mut bindings = plan.model_bindings().unwrap();
        let retained = plan
            .copy_editor(&bindings, EditorProjectIntentCopy::KeepDestination)
            .unwrap();
        assert_eq!(
            retained.focused_instrument,
            target.editor.focused_instrument
        );
        assert_eq!(retained.row_grid, target.editor.row_grid);
        if has_focus {
            assert!(
                matches!(plan.copy_editor(&bindings,EditorProjectIntentCopy::CopySource),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(id)))if id==EntityIdentity::of(data.instruments[0].id))
            );
            assert!(destination.is_current(&before));
            assert_ne!(data.instruments[0].id, target.instruments[0].id);
            bindings
                .bind(data.instruments[0].id, target.instruments[0].id)
                .unwrap();
        }
        let editor = plan
            .copy_editor(&bindings, EditorProjectIntentCopy::CopySource)
            .unwrap();
        assert_eq!(
            editor.focused_instrument,
            has_focus.then_some(target.instruments[0].id)
        );
        assert_eq!(editor.row_grid, data.editor.row_grid);
        assert_ne!(editor.row_grid, target.editor.row_grid);
        let timeline = plan.copy_timeline(&bindings).unwrap();
        let mut candidate = before.document().candidate();
        candidate.allocation = plan.candidate_allocation().clone();
        candidate.patterns = timeline.patterns;
        candidate.editor = editor;
        plan.check_destination(&destination).unwrap();
        let prepared = destination
            .prepare(
                before.revision().expected(),
                candidate,
                before.assets().clone(),
            )
            .unwrap();
        let publication = destination.commit(prepared).unwrap();
        assert_eq!(publication.effect(), SnapshotEffect::Published);
        assert_eq!(
            publication
                .snapshot()
                .document()
                .data()
                .editor
                .focused_instrument,
            has_focus.then_some(target.instruments[0].id)
        );
        assert!(source_owner.is_current(&source));
    }
}
#[test]
fn layout_coverage_reattachment_and_context_refusals_are_explicit() {
    let (candidate, assets) = note_grid_fixture();
    let mut registry = registry();
    let mut owner = open(&mut registry, 5, candidate, assets);
    let source = owner.snapshot();
    let data = source.document().data();
    let layout = &data.editor.layouts[0];
    let group = layout.groups[0].id;
    let orphan = owner
        .plan_copy_identities(source.clone(), [EntityIdentity::of(group)])
        .unwrap();
    assert!(
        matches!(orphan.copy_editor(&orphan.model_bindings().unwrap(),EditorProjectIntentCopy::KeepDestination),Err(CopyModelError::EditorCoverage(id))if id==EntityIdentity::of(mapped(&orphan,group)))
    );
    let reattach = owner
        .plan_copy_identities(source.clone(), [EntityIdentity::of(layout.id)])
        .unwrap();
    assert!(
        matches!(reattach.copy_editor(&reattach.model_bindings().unwrap(),EditorProjectIntentCopy::KeepDestination),Err(CopyModelError::EditorGraphNotSelected{layout:id,graph})if id==layout.id&&Some(graph)==layout.scope.graph())
    );
    let missing = owner
        .plan_copy_identities(
            source.clone(),
            [EntityIdentity::of(layout.scope.graph().unwrap())],
        )
        .unwrap();
    assert!(
        matches!(missing.copy_editor(&missing.model_bindings().unwrap(),EditorProjectIntentCopy::KeepDestination),Err(CopyModelError::LayoutNotSelected(id))if id==layout.id)
    );
    let empty = owner.plan_copy_identities(source.clone(), []).unwrap();
    let foreign = owner.plan_copy_identities(source.clone(), []).unwrap();
    assert!(matches!(
        empty.copy_editor(
            &foreign.model_bindings().unwrap(),
            EditorProjectIntentCopy::KeepDestination
        ),
        Err(CopyModelError::Reference(
            CopyReferenceError::ForeignBindings
        ))
    ));
    let editor = empty
        .copy_editor(
            &empty.model_bindings().unwrap(),
            EditorProjectIntentCopy::KeepDestination,
        )
        .unwrap();
    assert_eq!(editor, data.editor);
    let mut candidate = source.document().candidate();
    candidate.editor = editor;
    candidate.allocation = empty.candidate_allocation().clone();
    empty.check_destination(&owner).unwrap();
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
