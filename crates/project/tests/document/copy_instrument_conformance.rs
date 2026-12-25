use super::*;
use perty_project::authoring::{
    copy::{
        CopyIdentityPlan, CopyModelBindings, CopyModelError, CopyReferenceError, DefaultTuningCopy,
    },
    revision::{DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect},
};
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(32))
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
fn rich_fixture() -> (ProjectCandidate, CanonicalAssets) {
    let (mut candidate, assets, _) = saved_script_fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let channel = &mut candidate.instruments[0].channel;
    channel.inserts.nodes.push(amplifier(&mut batch));
    channel.insert_order = channel
        .inserts
        .nodes
        .iter()
        .rev()
        .map(|node| node.id)
        .collect();
    let node = channel.inserts.nodes[0].id;
    let mut layout = candidate.editor.layouts[0].clone();
    layout.id = mint(&mut batch);
    layout.scope = perty_project::editor::EditorLayoutScope::Graph {
        graph: channel.inserts.id,
    };
    layout.nodes = vec![NodeLayout {
        node,
        position: position(222.0),
    }];
    for group in &mut layout.groups {
        group.id = mint(&mut batch);
        group.members = vec![node];
        for port in group.inputs.iter_mut().chain(&mut group.outputs) {
            port.node = node;
        }
    }
    candidate.editor.layouts.push(layout);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
fn extra_tuning(mut candidate: ProjectCandidate) -> (ProjectCandidate, TuningId) {
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let tuning: TuningId = mint(&mut batch);
    let mapping: KeyboardMappingId = mint(&mut batch);
    let mut value = serde_json::to_value(&candidate.tunings[0]).unwrap();
    value["id"] = json!(tuning);
    value["mapping"]["id"] = json!(mapping);
    value["name"] = json!("Destination-only tuning");
    candidate
        .tunings
        .push(serde_json::from_value(value).unwrap());
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, tuning)
}
fn bind_map(
    bindings: &mut CopyModelBindings<'_>,
    source: &ProjectCandidate,
    destination: &ProjectCandidate,
) {
    bindings
        .bind(
            source.sampling.maps()[0].id(),
            destination.sampling.maps()[0].id(),
        )
        .unwrap();
}

#[test]
fn independent_instrument_and_both_layouts_publish_without_mutating_source_or_global_intent() {
    let (candidate, assets) = rich_fixture();
    let mut registry = registry();
    let mut owner = open(&mut registry, 1, candidate, assets);
    let source = owner.snapshot();
    let data = source.document().data();
    let original = &data.instruments[0];
    let original_bytes = serde_json::to_vec(original).unwrap();
    let plan = owner
        .plan_instrument_copy(source.clone(), original.id)
        .unwrap();
    let copied = plan
        .copy_instrument(original.id, &plan.model_bindings().unwrap())
        .unwrap();
    let new_id = copied.instrument().id;
    assert_ne!(new_id, original.id);
    assert_eq!(copied.instrument().name, original.name);
    assert_eq!(copied.instrument().description, original.description);
    assert_eq!(copied.instrument().category, original.category);
    assert_eq!(copied.instrument().color, original.color);
    assert_ne!(copied.instrument().patch.id, original.patch.id);
    assert_ne!(copied.instrument().channel.id, original.channel.id);
    assert_eq!(copied.instrument().performance, original.performance);
    assert_eq!(copied.instrument().patch.metadata, original.patch.metadata);
    assert_eq!(copied.instrument().trim, original.trim);
    assert_eq!(
        copied.instrument().patch.output_trim,
        original.patch.output_trim
    );
    assert_eq!(copied.instrument().channel.mix, original.channel.mix);
    let expected_layout_ids: Vec<_> = data
        .editor
        .layouts
        .iter()
        .map(|layout| mapped(&plan, layout.id))
        .collect();
    let (instance, layouts) = copied.into_parts();
    let mut candidate = source.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.instruments.push(instance);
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
    let current = publication.snapshot();
    let published = current.document().data();
    let copy = published
        .instruments
        .iter()
        .find(|instance| instance.id == new_id)
        .unwrap();
    assert_eq!(published.instruments.last().unwrap().id, new_id);
    assert_eq!(
        published.editor.layouts[data.editor.layouts.len()..]
            .iter()
            .map(|layout| layout.id)
            .collect::<Vec<_>>(),
        expected_layout_ids
    );
    assert_eq!(
        published.editor.focused_instrument,
        data.editor.focused_instrument
    );
    assert_eq!(published.editor.row_grid, data.editor.row_grid);
    assert_eq!(published.editor.note_lanes, data.editor.note_lanes);
    assert_eq!(
        published.editor.layouts[..data.editor.layouts.len()],
        data.editor.layouts
    );
    assert_eq!(published.tracks, data.tracks);
    assert_eq!(
        copy.channel.insert_order,
        original
            .channel
            .insert_order
            .iter()
            .map(|node| mapped(&plan, *node))
            .collect::<Vec<_>>()
    );
    let table = current.document().identity_table().unwrap();
    table
        .require_owner(
            copy.patch.id,
            EntityOwner::Entity(EntityIdentity::of(new_id)),
        )
        .unwrap();
    table
        .require_owner(
            copy.channel.id,
            EntityOwner::Entity(EntityIdentity::of(new_id)),
        )
        .unwrap();
    table
        .require_owner(
            copy.patch.graph.id,
            EntityOwner::Entity(EntityIdentity::of(copy.patch.id)),
        )
        .unwrap();
    table
        .require_owner(
            copy.channel.inserts.id,
            EntityOwner::Entity(EntityIdentity::of(copy.channel.id)),
        )
        .unwrap();
    for old in &data.editor.layouts {
        let layout = published
            .editor
            .layouts
            .iter()
            .find(|layout| layout.id == mapped(&plan, old.id))
            .unwrap();
        assert_eq!(
            layout.scope.graph(),
            Some(mapped(&plan, old.scope.graph().unwrap()))
        );
        assert_eq!(layout.viewport, old.viewport);
        assert_eq!(layout.nodes.len(), old.nodes.len());
        assert_eq!(layout.groups.len(), old.groups.len());
        for position in &old.nodes {
            let copied = layout
                .nodes
                .iter()
                .find(|node| node.node == mapped(&plan, position.node))
                .unwrap();
            assert_eq!(copied.position, position.position);
        }
        for group in &old.groups {
            let copied = layout
                .groups
                .iter()
                .find(|candidate| candidate.id == mapped(&plan, group.id))
                .unwrap();
            table
                .require_owner(
                    copied.id,
                    EntityOwner::Entity(EntityIdentity::of(layout.id)),
                )
                .unwrap();
            assert_eq!(copied.name, group.name);
            assert_eq!(copied.inputs.len(), group.inputs.len());
            assert_eq!(copied.outputs.len(), group.outputs.len());
            assert_eq!(copied.color, group.color);
            assert_eq!(copied.position, group.position);
            assert_eq!(copied.collapsed, group.collapsed);
            assert_eq!(
                copied.members,
                group
                    .members
                    .iter()
                    .map(|node| mapped(&plan, *node))
                    .collect::<Vec<_>>()
            );
            for (old, new) in group
                .inputs
                .iter()
                .chain(&group.outputs)
                .zip(copied.inputs.iter().chain(&copied.outputs))
            {
                assert_eq!(new.node, mapped(&plan, old.node));
                assert_eq!(new.label, old.label);
                assert_eq!(new.port, old.port);
            }
        }
    }
    for old in &original.patch.graph.nodes {
        if let NodeDefinition::Script(script) = &old.definition {
            let node = mapped(&plan, old.id);
            table
                .require_owner(
                    mapped(&plan, script.state()),
                    EntityOwner::Entity(EntityIdentity::of(node)),
                )
                .unwrap();
        }
    }
    assert_eq!(
        serde_json::to_vec(
            published
                .instruments
                .iter()
                .find(|instance| instance.id == original.id)
                .unwrap()
        )
        .unwrap(),
        original_bytes
    );
    let mut edit = current.document().candidate();
    let changed = edit
        .instruments
        .iter_mut()
        .find(|instance| instance.id == new_id)
        .unwrap();
    changed.name = "Independent edit".into();
    changed.patch.metadata.notes = Some("Only the copy".into());
    let prepared = owner
        .prepare(
            current.revision().expected(),
            edit,
            current.assets().clone(),
        )
        .unwrap();
    let edited = owner.commit(prepared).unwrap();
    assert_eq!(edited.effect(), SnapshotEffect::Published);
    assert_eq!(
        serde_json::to_vec(
            edited
                .snapshot()
                .document()
                .data()
                .instruments
                .iter()
                .find(|instance| instance.id == original.id)
                .unwrap()
        )
        .unwrap(),
        original_bytes
    );
}

#[test]
fn symbolic_default_import_requires_per_instrument_explicit_destination_meaning() {
    for follow_default in [false, true] {
        let (mut candidate, assets) = rich_fixture();
        candidate.instruments[0].performance.tuning = TuningSelection::ProjectDefault {};
        let mut sources = registry();
        let source_owner = open(&mut sources, 3, candidate, assets);
        let source = source_owner.snapshot();
        let instrument = source.document().data().instruments[0].id;
        let (candidate, assets) = fixture();
        let (candidate, target) = extra_tuning(candidate);
        let mut destinations = registry();
        let mut destination = open(&mut destinations, 3, candidate, assets);
        let before = destination.snapshot();
        assert_eq!(source.revision(), before.revision());
        let plan = destination
            .plan_instrument_copy(source.clone(), instrument)
            .unwrap();
        let mut bindings = plan.model_bindings().unwrap();
        bind_map(
            &mut bindings,
            source.document().data(),
            before.document().data(),
        );
        bindings.omit_sidechain(instrument).unwrap();
        assert!(
            matches!(plan.copy_instrument(instrument,&bindings),Err(CopyModelError::MissingDefaultTuning(found)) if found==instrument)
        );
        let wrong = TuningId::try_from(before.document().data().master.id.as_u64()).unwrap();
        assert!(matches!(
            bindings.bind_default_tuning(instrument, DefaultTuningCopy::Definition(wrong)),
            Err(CopyModelError::Reference(
                CopyReferenceError::DestinationTarget {
                    error: IdentityTableError::KindMismatch { .. },
                    ..
                }
            ))
        ));
        assert!(matches!(
            plan.copy_instrument(instrument, &bindings),
            Err(CopyModelError::MissingDefaultTuning(_))
        ));
        let choice = if follow_default {
            DefaultTuningCopy::FollowDestinationDefault
        } else {
            DefaultTuningCopy::Definition(target)
        };
        bindings.bind_default_tuning(instrument, choice).unwrap();
        assert!(matches!(
            bindings.bind_default_tuning(instrument, DefaultTuningCopy::FollowDestinationDefault),
            Err(CopyModelError::DuplicateDefaultTuning(_))
        ));
        assert!(matches!(
            bindings.omit_sidechain(instrument),
            Err(CopyModelError::DuplicateSidechainOmission(_))
        ));
        let copied = plan.copy_instrument(instrument, &bindings).unwrap();
        assert!(copied.instrument().performance.sidechain.is_none());
        let expected = if follow_default {
            TuningSelection::ProjectDefault {}
        } else {
            TuningSelection::Definition { tuning: target }
        };
        assert_eq!(copied.instrument().performance.tuning, expected);
        let new_id = copied.instrument().id;
        let (instance, layouts) = copied.into_parts();
        let mut candidate = before.document().candidate();
        candidate.allocation = plan.candidate_allocation().clone();
        candidate.instruments.push(instance);
        candidate.editor.layouts.extend(layouts);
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
                .instruments
                .iter()
                .find(|instance| instance.id == new_id)
                .unwrap()
                .performance
                .tuning,
            expected
        );
    }
}

#[test]
fn omission_and_default_policies_are_scoped_per_instrument_not_shared_target() {
    let (mut candidate, assets) = rich_fixture();
    candidate.instruments[0].performance.tuning = TuningSelection::ProjectDefault {};
    let mut sources = registry();
    let mut source_owner = open(&mut sources, 5, candidate, assets);
    let original = source_owner.snapshot();
    let first = original.document().data().instruments[0].id;
    let duplication = source_owner
        .plan_instrument_copy(original.clone(), first)
        .unwrap();
    let second = duplication
        .copy_instrument(first, &duplication.model_bindings().unwrap())
        .unwrap();
    let second_id = second.instrument().id;
    let (instance, layouts) = second.into_parts();
    let mut candidate = original.document().candidate();
    candidate.allocation = duplication.candidate_allocation().clone();
    candidate.instruments.push(instance);
    candidate.editor.layouts.extend(layouts);
    duplication.check_destination(&source_owner).unwrap();
    let prepared = source_owner
        .prepare(
            original.revision().expected(),
            candidate,
            original.assets().clone(),
        )
        .unwrap();
    let publication = source_owner.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let source = publication.snapshot();
    let (candidate, assets) = fixture();
    let (candidate, target_tuning) = extra_tuning(candidate);
    let mut destinations = registry();
    let mut destination = open(&mut destinations, 6, candidate, assets);
    let before = destination.snapshot();
    let selected = source
        .document()
        .data()
        .instruments
        .iter()
        .map(|instance| EntityIdentity::of(instance.id))
        .chain(
            source
                .document()
                .data()
                .editor
                .layouts
                .iter()
                .map(|layout| EntityIdentity::of(layout.id)),
        )
        .collect::<Vec<_>>();
    let plan = destination
        .plan_copy_identities(source.clone(), selected)
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    bind_map(
        &mut bindings,
        source.document().data(),
        before.document().data(),
    );
    let source_bus = source.document().data().returns[0].id;
    let target_bus = before.document().data().master.id;
    bindings.bind(source_bus, target_bus).unwrap();
    bindings.omit_sidechain(first).unwrap();
    bindings
        .bind_default_tuning(first, DefaultTuningCopy::FollowDestinationDefault)
        .unwrap();
    bindings
        .bind_default_tuning(second_id, DefaultTuningCopy::Definition(target_tuning))
        .unwrap();
    let first_copy = plan.copy_instrument(first, &bindings).unwrap();
    let second_copy = plan.copy_instrument(second_id, &bindings).unwrap();
    assert!(first_copy.instrument().performance.sidechain.is_none());
    assert_eq!(
        second_copy
            .instrument()
            .performance
            .sidechain
            .unwrap()
            .owner,
        AudioTapOwner::Bus(target_bus)
    );
    assert_eq!(
        first_copy.instrument().performance.tuning,
        TuningSelection::ProjectDefault {}
    );
    assert_eq!(
        second_copy.instrument().performance.tuning,
        TuningSelection::Definition {
            tuning: target_tuning
        }
    );
    let mut candidate = before.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    let expected = [first_copy.instrument().id, second_copy.instrument().id];
    for copy in [first_copy, second_copy] {
        let (instance, layouts) = copy.into_parts();
        candidate.instruments.push(instance);
        candidate.editor.layouts.extend(layouts);
    }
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
        publication.snapshot().document().data().instruments
            [before.document().data().instruments.len()..]
            .iter()
            .map(|instance| instance.id)
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn absent_and_owned_sidechains_never_need_or_accept_external_omission() {
    for owned_sidechain in [false, true] {
        let (mut candidate, assets) = rich_fixture();
        let id = candidate.instruments[0].id;
        candidate.instruments[0].performance.sidechain = if owned_sidechain {
            Some(AudioTap {
                owner: AudioTapOwner::Channel(candidate.instruments[0].channel.id),
                position: TapPosition::PreFader,
            })
        } else {
            None
        };
        let mut sources = registry();
        let source_owner = open(&mut sources, 8, candidate, assets);
        let source = source_owner.snapshot();
        let (candidate, assets) = fixture();
        let mut destinations = registry();
        let destination = open(&mut destinations, 9, candidate, assets);
        let before = destination.snapshot();
        let plan = destination
            .plan_instrument_copy(source.clone(), id)
            .unwrap();
        let mut bindings = plan.model_bindings().unwrap();
        bind_map(
            &mut bindings,
            source.document().data(),
            before.document().data(),
        );
        bindings
            .bind(
                source.document().data().default_tuning,
                before.document().data().default_tuning,
            )
            .unwrap();
        assert!(matches!(
            bindings.bind_default_tuning(id, DefaultTuningCopy::FollowDestinationDefault),
            Err(CopyModelError::NotProjectDefault(_))
        ));
        if owned_sidechain {
            assert!(matches!(
                bindings.omit_sidechain(id),
                Err(CopyModelError::OwnedSidechainOmission { .. })
            ));
        } else {
            assert!(matches!(
                bindings.omit_sidechain(id),
                Err(CopyModelError::NoSidechain(_))
            ));
        }
        let copy = plan.copy_instrument(id, &bindings).unwrap();
        assert_eq!(
            copy.instrument().performance.sidechain,
            if owned_sidechain {
                Some(AudioTap {
                    owner: AudioTapOwner::Channel(copy.instrument().channel.id),
                    position: TapPosition::PreFader,
                })
            } else {
                None
            }
        );
        assert!(destination.is_current(&before));
    }
}

#[test]
fn unselected_layouts_sources_and_foreign_policy_sets_refuse_without_silent_data_loss() {
    let (candidate, assets) = rich_fixture();
    let mut registry = registry();
    let owner = open(&mut registry, 11, candidate, assets);
    let source = owner.snapshot();
    let id = source.document().data().instruments[0].id;
    let incomplete = owner
        .plan_copy_identities(source.clone(), [EntityIdentity::of(id)])
        .unwrap();
    assert!(matches!(
        incomplete.copy_instrument(id, &incomplete.model_bindings().unwrap()),
        Err(CopyModelError::LayoutNotSelected(_))
    ));
    let plan = owner.plan_instrument_copy(source.clone(), id).unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    assert!(matches!(
        bindings.omit_sidechain(id),
        Err(CopyModelError::InDocumentPolicy(_))
    ));
    assert!(matches!(
        bindings.bind_default_tuning(id, DefaultTuningCopy::FollowDestinationDefault),
        Err(CopyModelError::InDocumentPolicy(_))
    ));
    let other = owner.plan_instrument_copy(source.clone(), id).unwrap();
    assert!(matches!(
        plan.copy_instrument(id, &other.model_bindings().unwrap()),
        Err(CopyModelError::Reference(
            CopyReferenceError::ForeignBindings
        ))
    ));
    let empty = owner.plan_copy_identities(source.clone(), []).unwrap();
    assert!(empty.model_bindings().unwrap().omit_sidechain(id).is_err());
    assert!(
        empty
            .copy_instrument(id, &empty.model_bindings().unwrap())
            .is_err()
    );
    assert_eq!(
        plan.copy_instrument(id, &bindings).unwrap().layouts().len(),
        source.document().data().editor.layouts.len()
    );
    assert!(owner.is_current(&source));
}

#[test]
fn in_document_symbolic_default_is_preserved_and_cannot_be_rebound() {
    let (mut candidate, assets) = rich_fixture();
    candidate.instruments[0].performance.tuning = TuningSelection::ProjectDefault {};
    let mut registry = registry();
    let owner = open(&mut registry, 12, candidate, assets);
    let source = owner.snapshot();
    let id = source.document().data().instruments[0].id;
    let plan = owner.plan_instrument_copy(source, id).unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    assert!(matches!(
        bindings.bind_default_tuning(id, DefaultTuningCopy::FollowDestinationDefault),
        Err(CopyModelError::InDocumentPolicy(_))
    ));
    assert_eq!(
        plan.copy_instrument(id, &bindings)
            .unwrap()
            .instrument()
            .performance
            .tuning,
        TuningSelection::ProjectDefault {}
    );
}
#[test]
fn missing_import_tuning_sidechain_and_sampler_bindings_each_refuse_before_publication() {
    let (candidate, assets) = rich_fixture();
    let mut sources = registry();
    let source_owner = open(&mut sources, 14, candidate, assets);
    let source = source_owner.snapshot();
    let id = source.document().data().instruments[0].id;
    let (candidate, assets) = fixture();
    let (candidate, tuning) = extra_tuning(candidate);
    let mut destinations = registry();
    let mut destination = open(&mut destinations, 15, candidate, assets);
    let before = destination.snapshot();
    let plan = destination
        .plan_instrument_copy(source.clone(), id)
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    let source_tuning = source.document().data().default_tuning;
    let source_bus = source.document().data().returns[0].id;
    let source_map = source.document().data().sampling.maps()[0].id();
    assert!(
        matches!(plan.copy_instrument(id,&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(found))) if found==EntityIdentity::of(source_tuning))
    );
    bindings.bind(source_tuning, tuning).unwrap();
    assert!(
        matches!(plan.copy_instrument(id,&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(found))) if found==EntityIdentity::of(source_bus))
    );
    bindings
        .bind(source_bus, before.document().data().master.id)
        .unwrap();
    assert!(
        matches!(plan.copy_instrument(id,&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(found))) if found==EntityIdentity::of(source_map))
    );
    bind_map(
        &mut bindings,
        source.document().data(),
        before.document().data(),
    );
    let copied = plan.copy_instrument(id, &bindings).unwrap();
    assert_eq!(
        copied.instrument().performance.tuning,
        TuningSelection::Definition { tuning }
    );
    assert_eq!(
        copied.instrument().performance.sidechain,
        Some(AudioTap {
            owner: AudioTapOwner::Bus(before.document().data().master.id),
            position: TapPosition::PostFader
        })
    );
    assert!(destination.is_current(&before));
    let new_id = copied.instrument().id;
    let (instance, layouts) = copied.into_parts();
    let mut candidate = before.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.instruments.push(instance);
    candidate.editor.layouts.extend(layouts);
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
            .instruments
            .iter()
            .find(|instance| instance.id == new_id)
            .unwrap()
            .performance
            .sidechain
            .unwrap()
            .owner,
        AudioTapOwner::Bus(before.document().data().master.id)
    );
}

#[test]
fn missing_and_unselected_import_policy_sources_refuse_and_keep_prior_choices() {
    use perty_project::authoring::copy::CopyIdentityError;
    let (mut candidate, assets) = rich_fixture();
    candidate.instruments[0].performance.tuning = TuningSelection::ProjectDefault {};
    let mut sources = registry();
    let mut source_owner = open(&mut sources, 17, candidate, assets);
    let original = source_owner.snapshot();
    let first = original.document().data().instruments[0].id;
    let duplication = source_owner
        .plan_instrument_copy(original.clone(), first)
        .unwrap();
    let copied = duplication
        .copy_instrument(first, &duplication.model_bindings().unwrap())
        .unwrap();
    let unselected = copied.instrument().id;
    let (instance, layouts) = copied.into_parts();
    let mut candidate = original.document().candidate();
    candidate.allocation = duplication.candidate_allocation().clone();
    candidate.instruments.push(instance);
    candidate.editor.layouts.extend(layouts);
    duplication.check_destination(&source_owner).unwrap();
    let prepared = source_owner
        .prepare(
            original.revision().expected(),
            candidate,
            original.assets().clone(),
        )
        .unwrap();
    let publication = source_owner.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let source = publication.snapshot();
    let (candidate, assets) = fixture();
    let mut destinations = registry();
    let destination = open(&mut destinations, 18, candidate, assets);
    let before = destination.snapshot();
    let plan = destination
        .plan_instrument_copy(source.clone(), first)
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    bind_map(
        &mut bindings,
        source.document().data(),
        before.document().data(),
    );
    bindings
        .bind_default_tuning(first, DefaultTuningCopy::FollowDestinationDefault)
        .unwrap();
    bindings.omit_sidechain(first).unwrap();
    let expected = plan
        .copy_instrument(first, &bindings)
        .unwrap()
        .instrument()
        .performance
        .clone();
    assert!(
        matches!(bindings.omit_sidechain(unselected),Err(CopyModelError::Plan(CopyIdentityError::External(found))) if found==EntityIdentity::of(unselected))
    );
    assert!(
        matches!(bindings.bind_default_tuning(unselected,DefaultTuningCopy::FollowDestinationDefault),Err(CopyModelError::Plan(CopyIdentityError::External(found))) if found==EntityIdentity::of(unselected))
    );
    let missing = InstrumentId::try_from(u64::MAX).unwrap();
    assert!(
        matches!(bindings.omit_sidechain(missing),Err(CopyModelError::Plan(CopyIdentityError::Identity(IdentityTableError::Missing(found)))) if found==EntityIdentity::of(missing))
    );
    assert!(
        matches!(bindings.bind_default_tuning(missing,DefaultTuningCopy::FollowDestinationDefault),Err(CopyModelError::Plan(CopyIdentityError::Identity(IdentityTableError::Missing(found)))) if found==EntityIdentity::of(missing))
    );
    assert_eq!(
        plan.copy_instrument(first, &bindings)
            .unwrap()
            .instrument()
            .performance,
        expected
    );
    plan.check_destination(&destination).unwrap();
    assert!(destination.is_current(&before));
}
