//! Copy Mod Grids with explicit bindings.
use super::*;

fn bind_external(
    bindings: &mut CopyModelBindings<'_>,
    source: &ProjectCandidate,
    target: &ProjectCandidate,
) {
    for (a, b) in source
        .tracks
        .iter()
        .filter(|t| matches!(t, Track::Instrument(_)))
        .zip(
            target
                .tracks
                .iter()
                .filter(|t| matches!(t, Track::Instrument(_))),
        )
    {
        bindings.bind(a.id(), b.id()).unwrap();
    }
    bindings
        .bind(source.instruments[0].id, target.instruments[0].id)
        .unwrap();
    bindings
        .bind(
            source.instruments[0].patch.id,
            target.instruments[0].patch.id,
        )
        .unwrap();
    bindings
        .bind(
            source.instruments[0].channel.id,
            target.instruments[0].channel.id,
        )
        .unwrap();
    bindings
        .bind(patch_sampler(source), patch_sampler(target))
        .unwrap();
    bindings.bind(source.master.id, target.master.id).unwrap();
    bindings
        .bind(source.returns[0].id, target.returns[0].id)
        .unwrap();
    bindings
        .bind(
            source.sampling.maps()[0].id(),
            target.sampling.maps()[0].id(),
        )
        .unwrap();
}
// Independent serialization oracle. Only declared identity-valued fields may
// change; names, seed strings and all physical/scalar values remain exact.
fn remap_serialized_ids(
    value: &mut Value,
    key: &str,
    mapping: &std::collections::BTreeMap<String, String>,
) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                remap_serialized_ids(value, name, mapping);
            }
        }
        Value::Array(values) => {
            for value in values {
                remap_serialized_ids(value, key, mapping);
            }
        }
        Value::String(id)
            if [
                "id",
                "node",
                "track",
                "channel",
                "bus",
                "instance",
                "patch",
                "map",
                "assigned_tracks",
            ]
            .contains(&key) =>
        {
            *id = mapping
                .get(id)
                .unwrap_or_else(|| panic!("unmapped identity field {key}: {id}"))
                .clone();
        }
        Value::String(_) | Value::Number(_) | Value::Null | Value::Bool(_) => {}
    }
}
#[test]
fn version_two_pool_node_cable_and_repeated_assignment_order_survives_reload_and_copy() {
    let (candidate, assets) = grid_fixture();
    let (mut candidate, assets) = enrich(candidate, assets);
    let tracks: Vec<_> = candidate
        .tracks
        .iter()
        .filter_map(|t| match t {
            Track::Instrument(t) => Some(t.id),
            Track::Automation(_) => None,
        })
        .collect();
    for (index, grid) in candidate.mod_grids.iter_mut().enumerate() {
        let mut data = grid.candidate();
        data.name = format!("Graph {index}");
        data.assigned_tracks = vec![tracks[1], tracks[0], tracks[1]];
        for (index, node) in data.nodes.iter_mut().enumerate() {
            node.description = format!("Node {index}");
        }
        data.nodes.reverse();
        data.edges.reverse();
        *grid = ModGridDefinition::try_from(data).unwrap();
    }
    candidate.mod_grids.reverse();
    let mut registry = registry();
    let source_owner = open(&mut registry, 1, candidate, assets.clone());
    let source = source_owner.snapshot();
    let old = source.document().data();
    assert!(old.mod_grids[0].data().id > old.mod_grids[1].data().id);
    assert!(old.mod_grids[0].data().nodes[0].id > old.mod_grids[0].data().nodes[1].id);
    assert!(old.mod_grids[0].data().edges[0].id > old.mod_grids[0].data().edges[1].id);
    let text = serde_json::to_string(source.document()).unwrap();
    let restored = ProjectDocument::decode_json(
        &text,
        &assets,
        perty_project::json::CanonicalJsonLimits {
            bytes: perty_project::json::CanonicalJsonBytes::new(text.len()),
            depth: perty_project::json::CanonicalJsonDepth::MAX,
        },
    )
    .unwrap();
    assert_eq!(restored.data(), old);
    let copied = registry
        .copy_independent_with(
            source.clone(),
            &[],
            limits(),
            |b| {
                b.fill(42);
                Ok(())
            },
            |b| {
                b.fill(2);
                Ok(())
            },
        )
        .unwrap();
    let after = copied.snapshot();
    let new = after.document().data();
    let new_tracks: Vec<_> = new
        .tracks
        .iter()
        .filter_map(|t| match t {
            Track::Instrument(t) => Some(t.id),
            Track::Automation(_) => None,
        })
        .collect();
    assert_eq!(new.mod_grids.len(), 2);
    for (old, new) in old.mod_grids.iter().zip(&new.mod_grids) {
        let old = old.data();
        let new = new.data();
        assert_eq!(new.name, old.name);
        assert_eq!(
            new.assigned_tracks,
            vec![new_tracks[1], new_tracks[0], new_tracks[1]]
        );
        assert_eq!(
            old.nodes.iter().map(|n| &n.description).collect::<Vec<_>>(),
            new.nodes.iter().map(|n| &n.description).collect::<Vec<_>>()
        );
        let endpoint_order = |grid: &ModGridCandidate| {
            grid.edges
                .iter()
                .map(|edge| {
                    (
                        grid.nodes
                            .iter()
                            .find(|n| n.id == edge.from.node)
                            .unwrap()
                            .description
                            .clone(),
                        grid.nodes
                            .iter()
                            .find(|n| n.id == edge.to.node)
                            .unwrap()
                            .description
                            .clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(endpoint_order(old), endpoint_order(new));
    }
    let mut old_input: Value = serde_json::from_str(&text).unwrap();
    old_input["mod_grids"][0]
        .as_object_mut()
        .unwrap()
        .remove("version");
    assert!(
        serde_json::from_str::<ProjectCandidate>(&old_input.to_string())
            .unwrap_err()
            .to_string()
            .contains("missing field `version`")
    );
}

#[test]
fn ordinary_selected_copy_appends_source_order_after_existing_destination_grids() {
    let (candidate, assets) = grid_fixture();
    let (mut candidate, assets) = enrich(candidate, assets);
    let tracks: Vec<_> = candidate
        .tracks
        .iter()
        .filter_map(|track| match track {
            Track::Instrument(track) => Some(track.id),
            Track::Automation(_) => None,
        })
        .collect();
    for grid in &mut candidate.mod_grids {
        let mut ordered = grid.candidate();
        ordered.nodes.reverse();
        ordered.edges.reverse();
        ordered.assigned_tracks = vec![tracks[1], tracks[0], tracks[1]];
        *grid = ModGridDefinition::try_from(ordered).unwrap();
    }
    candidate.mod_grids.reverse();
    let mut registry = registry();
    let mut destination = open(&mut registry, 1, candidate, assets);
    let source = destination.snapshot();
    let before = destination.snapshot();
    let data = source.document().data();
    let original = serde_json::to_vec(source.document()).unwrap();
    assert_eq!(data.mod_grids.len(), 2);
    assert!(data.mod_grids[0].data().id > data.mod_grids[1].data().id);
    for grid in &data.mod_grids {
        assert!(grid.data().nodes[0].id > grid.data().nodes[1].id);
        assert!(grid.data().edges[0].id > grid.data().edges[1].id);
    }
    let selected: Vec<_> = data
        .mod_grids
        .iter()
        .flat_map(|grid| {
            let layout = data
                .editor
                .layouts
                .iter()
                .find(|layout| layout.scope.graph() == Some(grid.data().id))
                .unwrap();
            [
                EntityIdentity::of(grid.data().id),
                EntityIdentity::of(layout.id),
            ]
        })
        .collect();
    let plan = destination
        .plan_copy_identities(source.clone(), selected)
        .unwrap();
    let bindings = plan.model_bindings().unwrap();
    let prepared = destination
        .prepare_copy(&plan, &bindings, policies(), limits())
        .unwrap();
    assert!(destination.is_current(&before));
    assert_eq!(
        serde_json::to_vec(destination.snapshot().document()).unwrap(),
        original
    );
    assert_eq!(
        destination.commit(prepared).unwrap().effect(),
        SnapshotEffect::Published
    );
    let after = destination.snapshot();
    let pool = &after.document().data().mod_grids;
    assert_eq!(pool.len(), 4);
    assert_eq!(&pool[..2], data.mod_grids.as_slice());
    assert_eq!(
        pool[2..]
            .iter()
            .map(|grid| grid.data().id)
            .collect::<Vec<_>>(),
        data.mod_grids
            .iter()
            .map(|grid| mapped(&plan, grid.data().id))
            .collect::<Vec<_>>()
    );
    // Identity-valued fields are rewritten through the actual copy plan;
    // retained references remain the same concrete owners in this root.
    let mut mapping = std::collections::BTreeMap::new();
    for retained in [
        tracks[0].as_u64(),
        tracks[1].as_u64(),
        data.instruments[0].id.as_u64(),
        data.instruments[0].patch.id.as_u64(),
        data.instruments[0].channel.id.as_u64(),
        patch_sampler(data).as_u64(),
        data.master.id.as_u64(),
        data.returns[0].id.as_u64(),
        data.sampling.maps()[0].id().as_u64(),
    ] {
        let text = retained.to_string();
        mapping.insert(text.clone(), text);
    }
    for (src, dst) in plan.mappings() {
        mapping.insert(
            src.ordinal().as_u64().to_string(),
            dst.ordinal().as_u64().to_string(),
        );
    }
    for (source, copied) in data.mod_grids.iter().zip(&pool[2..]) {
        let mut expected = serde_json::to_value(source).unwrap();
        remap_serialized_ids(&mut expected, "", &mapping);
        assert_eq!(serde_json::to_value(copied).unwrap(), expected);
        assert_eq!(
            copied.data().assigned_tracks,
            vec![tracks[1], tracks[0], tracks[1]]
        );
        for (old, new) in source.data().nodes.iter().zip(&copied.data().nodes) {
            assert_eq!(new.id, mapped(&plan, old.id));
        }
        for (old, new) in source.data().edges.iter().zip(&copied.data().edges) {
            assert_eq!(new.id, mapped(&plan, old.id));
            assert_eq!(new.from.node, mapped(&plan, old.from.node));
            assert_eq!(new.to.node, mapped(&plan, old.to.node));
        }
    }
    let text = serde_json::to_string(after.document()).unwrap();
    let restored = ProjectDocument::decode_json(
        &text,
        after.assets(),
        perty_project::json::CanonicalJsonLimits {
            bytes: perty_project::json::CanonicalJsonBytes::new(text.len()),
            depth: perty_project::json::CanonicalJsonDepth::MAX,
        },
    )
    .unwrap();
    assert_eq!(restored.data(), after.document().data());
    assert_eq!(serde_json::to_vec(source.document()).unwrap(), original);
}

#[test]
fn selected_graph_copy_requires_deliberate_bindings_and_atomically_rewrites_owned_and_editor_ids() {
    let (candidate, assets) = grid_fixture();
    let mut registry = registry();
    let source_owner = open(&mut registry, 1, candidate, assets);
    let source = source_owner.snapshot();
    let authority =
        AllocationAuthority::open(AllocationState::new(ProjectNamespace::from_bytes([9; 16])));
    let (candidate, assets) = fixture_with_allocation(authority.snapshot().clone());
    let mut destination = open(&mut registry, 2, candidate, assets);
    let before = destination.snapshot();
    let data = source.document().data();
    let graph = &data.mod_grids[0];
    let layout = data
        .editor
        .layouts
        .iter()
        .find(|l| l.scope.graph() == Some(graph.data().id))
        .unwrap();
    let plan = destination
        .plan_copy_identities(
            source.clone(),
            [
                EntityIdentity::of(graph.data().id),
                EntityIdentity::of(layout.id),
            ],
        )
        .unwrap();
    assert!(
        matches!(destination.prepare_copy(&plan, &plan.model_bindings().unwrap(), policies(), limits()),
        Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(id)))
            if id == EntityIdentity::of(data.tracks[0].id()))
    );
    assert!(destination.is_current(&before));
    assert_eq!(destination.snapshot().document(), before.document());
    let mut bindings = plan.model_bindings().unwrap();
    bind_external(&mut bindings, data, before.document().data());
    let incomplete = destination
        .plan_copy_identities(source.clone(), [EntityIdentity::of(graph.data().id)])
        .unwrap();
    let mut complete_bindings = incomplete.model_bindings().unwrap();
    bind_external(&mut complete_bindings, data, before.document().data());
    assert!(matches!(
        destination.prepare_copy(&incomplete, &complete_bindings, policies(), limits()),
        Err(CopyModelError::LayoutNotSelected(_))
    ));
    let partial = destination
        .plan_copy_identities(
            source.clone(),
            [EntityIdentity::of(graph.data().nodes[0].id)],
        )
        .unwrap();
    assert!(matches!(
        destination.prepare_copy(
            &partial,
            &partial.model_bindings().unwrap(),
            policies(),
            limits()
        ),
        Err(CopyModelError::ModGridCoverage(_))
    ));
    let mut unused = plan.model_bindings().unwrap();
    bind_external(&mut unused, data, before.document().data());
    unused
        .bind(data.default_tuning, before.document().data().default_tuning)
        .unwrap();
    assert!(
        matches!(destination.prepare_copy(&plan, &unused, policies(), limits()), Err(CopyModelError::UnusedReferenceBinding(id)) if id == EntityIdentity::of(data.default_tuning))
    );
    let cap = CopyLimits {
        selected_entities: CopyEntityCount::new(0),
        ..limits()
    };
    assert!(matches!(
        destination.prepare_copy(&plan, &bindings, policies(), cap),
        Err(CopyModelError::Admission(
            CopyAdmissionError::SelectedEntities { .. }
        ))
    ));
    assert!(destination.is_current(&before));
    assert_eq!(
        destination.snapshot().document().data().allocation,
        before.document().data().allocation
    );
    let prepared = destination
        .prepare_copy(&plan, &bindings, policies(), limits())
        .unwrap();
    assert_eq!(
        destination.commit(prepared).unwrap().effect(),
        SnapshotEffect::Published
    );
    let current = destination.snapshot();
    let copied = &current.document().data().mod_grids[0];
    assert_eq!(copied.data().id, mapped(&plan, graph.data().id));
    let mut id_map: std::collections::BTreeMap<_, _> = plan
        .mappings()
        .map(|(src, dst)| {
            (
                src.ordinal().as_u64().to_string(),
                dst.ordinal().as_u64().to_string(),
            )
        })
        .collect();
    let target = before.document().data();
    for (src, dst) in [
        (data.tracks[0].id().as_u64(), target.tracks[0].id().as_u64()),
        (data.tracks[1].id().as_u64(), target.tracks[1].id().as_u64()),
        (
            data.instruments[0].id.as_u64(),
            target.instruments[0].id.as_u64(),
        ),
        (
            data.instruments[0].patch.id.as_u64(),
            target.instruments[0].patch.id.as_u64(),
        ),
        (
            data.instruments[0].channel.id.as_u64(),
            target.instruments[0].channel.id.as_u64(),
        ),
        (patch_sampler(data).as_u64(), patch_sampler(target).as_u64()),
        (data.master.id.as_u64(), target.master.id.as_u64()),
        (data.returns[0].id.as_u64(), target.returns[0].id.as_u64()),
        (
            data.sampling.maps()[0].id().as_u64(),
            target.sampling.maps()[0].id().as_u64(),
        ),
    ] {
        id_map.insert(src.to_string(), dst.to_string());
    }
    let mut expected = serde_json::to_value(graph).unwrap();
    remap_serialized_ids(&mut expected, "", &id_map);
    assert_eq!(serde_json::to_value(copied).unwrap(), expected);

    assert_eq!(
        copied.data().assigned_tracks,
        vec![before.document().data().tracks[0].id()]
    );
    for (old, new) in graph.data().nodes.iter().zip(&copied.data().nodes) {
        assert_eq!(new.id, mapped(&plan, old.id));
        assert_eq!(new.description, old.description);
    }
    for (old, new) in graph.data().edges.iter().zip(&copied.data().edges) {
        assert_eq!(new.id, mapped(&plan, old.id));
        assert_eq!(new.from.node, mapped(&plan, old.from.node));
        assert_eq!(new.to.node, mapped(&plan, old.to.node));
        assert_eq!(new.from.port, old.from.port);
        assert_eq!(new.to.port, old.to.port);
    }
    let ModGridConfig::Target {
        target: ModGridTarget::Absolute(target),
        ..
    } = &copied.data().nodes[8].config
    else {
        panic!()
    };
    assert_eq!(
        target.owner,
        TargetOwner::Node(patch_sampler(before.document().data()))
    );
    let copied_layout = current
        .document()
        .data()
        .editor
        .layouts
        .iter()
        .find(|l| l.scope.graph() == Some(copied.data().id))
        .unwrap();
    assert_eq!(copied_layout.id, mapped(&plan, layout.id));
    for (old, new) in layout.nodes.iter().zip(&copied_layout.nodes) {
        assert_eq!(new.node, mapped(&plan, old.node));
        assert_eq!(new.position, old.position);
    }
    assert!(source_owner.is_current(&source));
}
#[test]
fn independent_copy_rebinds_every_pool_reference_into_the_new_namespace() {
    let (candidate, assets) = grid_fixture();
    let mut registry = registry();
    let source_owner = open(&mut registry, 1, candidate, assets);
    let source = source_owner.snapshot();
    let copied = registry
        .copy_independent_with(
            source.clone(),
            &[],
            limits(),
            |b| {
                b.fill(42);
                Ok(())
            },
            |b| {
                b.fill(2);
                Ok(())
            },
        )
        .unwrap();
    let target = copied.snapshot();
    let data = target.document().data();
    assert_ne!(
        data.allocation.namespace(),
        source.document().data().allocation.namespace()
    );
    let graph = &data.mod_grids[0];
    let original = &source.document().data().mod_grids[0];
    assert_eq!(graph.data().name, original.data().name);
    let track0 = data
        .tracks
        .iter()
        .find(|t| matches!(t, Track::Instrument(_)))
        .unwrap()
        .id();
    let track1 = data
        .tracks
        .iter()
        .filter(|t| matches!(t, Track::Instrument(_)))
        .nth(1)
        .unwrap()
        .id();
    assert_eq!(graph.data().assigned_tracks, vec![track0]);
    assert!(
        matches!(graph.data().nodes[5].config,ModGridConfig::AudioTap {source:ModGridAudioTap::TrackSourceChannel {track,..}} if track==track1)
    );
    assert!(
        matches!(graph.data().nodes[6].config,ModGridConfig::AudioTap {source:ModGridAudioTap::Point(AudioTap {owner:AudioTapOwner::Channel(channel),..})} if channel==data.instruments[0].channel.id)
    );
    assert!(
        matches!(graph.data().nodes[7].config,ModGridConfig::AudioTap {source:ModGridAudioTap::Point(AudioTap {owner:AudioTapOwner::Bus(bus),..})} if bus==data.returns[0].id)
    );
    let ModGridConfig::Module { definition, seed } = &graph.data().nodes[1].config else {
        panic!()
    };
    assert!(seed.is_none());
    let NodeDefinition::Sampler(sampler) = definition.as_ref() else {
        panic!()
    };
    assert_eq!(sampler.map, data.sampling.maps()[0].id());
    for (index, owner) in [
        (8, TargetOwner::Node(patch_sampler(data))),
        (9, TargetOwner::Track(track1)),
        (10, TargetOwner::Instance(data.instruments[0].id)),
        (11, TargetOwner::Patch(data.instruments[0].patch.id)),
        (12, TargetOwner::Bus(data.master.id)),
    ] {
        let ModGridConfig::Target {
            target: ModGridTarget::Absolute(target),
            ..
        } = &graph.data().nodes[index].config
        else {
            panic!()
        };
        assert_eq!(target.owner, owner);
    }
    let ModGridConfig::Module {
        seed: Some(seed), ..
    } = graph.data().nodes[0].config
    else {
        panic!()
    };
    assert_eq!(seed.as_u64(), u64::MAX);
    assert_eq!(
        graph.data().nodes[13].config,
        original.data().nodes[13].config
    );
    let layout = data
        .editor
        .layouts
        .iter()
        .find(|l| l.scope.graph() == Some(graph.data().id))
        .unwrap();
    assert_eq!(layout.nodes.len(), graph.data().nodes.len());
    for (position, node) in layout.nodes.iter().zip(&graph.data().nodes) {
        assert_eq!(position.node, node.id);
        let old_position = source
            .document()
            .data()
            .editor
            .layouts
            .iter()
            .find(|layout| layout.scope.graph() == Some(original.data().id))
            .unwrap()
            .nodes
            .iter()
            .find(|old| old.position == position.position)
            .unwrap();
        let old_index = original
            .data()
            .nodes
            .iter()
            .position(|old| old.id == old_position.node)
            .unwrap();
        assert_eq!(position.node, graph.data().nodes[old_index].id);
    }
    let census = target.document().identity_table().unwrap();
    assert_eq!(census.namespace(), data.allocation.namespace());
    census.require(graph.data().id).unwrap();
    assert!(source_owner.is_current(&source));
}
