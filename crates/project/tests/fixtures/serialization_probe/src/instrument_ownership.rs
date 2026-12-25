//! Public normal-consumer instrument copy and shared-track authoring witnesses.
use perty_project::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority, AllocationBatch,
        copy::{CopyIdentityPlan, CopyModelError, CopyReferenceError},
        revision::{
            DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect,
        },
    },
    automation::{
        AbsoluteTarget, AutomationCurve, AutomationPoint, SongTick, TargetOwner,
        TrackAutomationLane, TrackLaneTarget,
    },
    document::{InstrumentTrack, ProjectCandidate, ProjectDocument, Track, TrackSendBinding},
    editor::GraphLayout,
    graph::{GraphEdge, GraphEndpoint, GraphNode, NodeDefinition},
    identity::{BusId, EditorLayoutId, GraphId, InstrumentId, PersistentId},
    identity_table::{EntityIdentity, EntityOwner},
    sampling::UnitValue,
    timeline::Placement,
    values::ParameterKey,
};
use serde_json::json;
use std::collections::BTreeSet;
fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
    batch.allocate().unwrap()
}
fn key(value: &str) -> perty_project::parameter_reference::ParameterSelector {
    ParameterKey::try_from(value.to_owned()).unwrap().into()
}
fn points(value: f32) -> Vec<AutomationPoint> {
    vec![
        AutomationPoint {
            at: SongTick::new(0),
            value: UnitValue::try_from(value).unwrap(),
            curve: AutomationCurve::Step,
        },
        AutomationPoint {
            at: SongTick::new(960),
            value: UnitValue::try_from(1.0 - value).unwrap(),
            curve: AutomationCurve::SCurve,
        },
    ]
}
pub(super) fn fixture() -> (ProjectDocument, CanonicalAssets) {
    let (base, assets) = super::asset_boundaries::fixture();
    let mut data = base.candidate();
    data.instruments.truncate(1);
    let instance = &mut data.instruments[0];
    data.editor
        .layouts
        .retain(|layout| layout.scope.graph() == Some(instance.patch.graph.id));
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    instance.patch.output_trim = serde_json::from_value(json!(0.3)).unwrap();
    instance.trim = serde_json::from_value(json!(0.6)).unwrap();
    instance.channel.mix.volume = serde_json::from_value(json!(0.7)).unwrap();
    instance.channel.mix.pan = serde_json::from_value(json!(-0.4)).unwrap();
    let distortion = data
        .master
        .effects
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Distortion(_)))
        .unwrap()
        .definition
        .clone();
    let nodes: Vec<_> = (0..2)
        .map(|_| GraphNode {
            id: mint(&mut batch),
            description: "Same insert name".into(),
            definition: distortion.clone(),
        })
        .collect();
    instance.channel.insert_order = nodes.iter().map(|node| node.id).rev().collect();
    instance.channel.inserts.nodes = nodes;
    instance.channel.inserts.edges = vec![GraphEdge {
        id: mint(&mut batch),
        from: GraphEndpoint {
            node: instance.channel.inserts.nodes[1].id,
            port: "out".to_owned().try_into().unwrap(),
        },
        to: GraphEndpoint {
            node: instance.channel.inserts.nodes[0].id,
            port: "in".to_owned().try_into().unwrap(),
        },
    }];
    instance.channel.inserts.output = Some(GraphEndpoint {
        node: instance.channel.inserts.nodes[0].id,
        port: "out".to_owned().try_into().unwrap(),
    });
    let layout: GraphLayout = serde_json::from_value(json!({"id":mint::<EditorLayoutId>(&mut batch),"version":2,"scope":{"kind":"graph","graph":instance.channel.inserts.id},"nodes":instance.channel.inserts.nodes.iter().map(|node|json!({"node":node.id,"position":{"x":11.0,"y":23.0}})).collect::<Vec<_>>(),"groups":[],"viewport":null})).unwrap();
    data.editor.layouts.push(layout);
    let source_id = instance.id;
    let channel = instance.channel.id;
    let mut buses = Vec::new();
    for _ in 0..2 {
        let id = mint::<BusId>(&mut batch);
        buses.push(id);
        data.returns.push(serde_json::from_value(json!({"id":id,"metadata":{"name":"Same bus name","description":"Distinct bus identity","color":[1,2,3,255]},"mix":{"volume":1.0,"pan":0.0,"mute":false},"effects":{"id":mint::<GraphId>(&mut batch),"nodes":[],"edges":[],"output":null},"effect_order":[],"sends":[]})).unwrap());
    }
    let Track::Instrument(first) = &data.tracks[0] else {
        panic!("instrument track");
    };
    let mut first = first.clone();
    first.instrument = Some(source_id);
    first.metadata.name = "Same track name".into();
    let mut second = first.clone();
    second.id = mint(&mut batch);
    for (track, value, pan, mute, order) in [
        (&mut first, 0.2_f32, -0.25, false, [0, 1]),
        (&mut second, 0.8_f32, 0.75, true, [1, 0]),
    ] {
        track.mix = serde_json::from_value(json!({"volume":value,"pan":pan,"mute":mute})).unwrap();
        track.sends = order
            .into_iter()
            .enumerate()
            .map(|(offset, index)| TrackSendBinding {
                target: buses[index],
                level: UnitValue::try_from(if offset == 0 { value } else { 1.0 - value }).unwrap(),
                pre_fader: offset == 0,
                enabled: !mute,
            })
            .collect();
        track.automation = vec![
            TrackAutomationLane {
                id: mint(&mut batch),
                target: TrackLaneTarget::Absolute(AbsoluteTarget {
                    owner: TargetOwner::Track(track.id),
                    parameter: key("volume"),
                }),
                points: points(value),
            },
            TrackAutomationLane {
                id: mint(&mut batch),
                target: TrackLaneTarget::Absolute(AbsoluteTarget {
                    owner: TargetOwner::Instance(source_id),
                    parameter: key("trim"),
                }),
                points: points(1.0 - value),
            },
            TrackAutomationLane {
                id: mint(&mut batch),
                target: TrackLaneTarget::Absolute(AbsoluteTarget {
                    owner: TargetOwner::Channel(channel),
                    parameter: key("volume"),
                }),
                points: points(0.375),
            },
        ];
    }
    let mut placement = data.placements[0].clone();
    let Placement::Pattern(p) = &mut placement else {
        panic!("pattern placement");
    };
    p.id = mint(&mut batch);
    p.track = second.id;
    data.placements.push(placement);
    data.tracks = vec![Track::Instrument(first), Track::Instrument(second)];
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let expected_instruments = data.instruments.clone();
    let expected_tracks = data.tracks.clone();
    let document = data.validate(&assets).unwrap();
    assert_eq!(document.data().instruments, expected_instruments);
    assert_eq!(document.data().tracks, expected_tracks);
    (document, assets)
}
fn mapped<I: PersistentId>(plan: &CopyIdentityPlan, id: I) -> I {
    plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap()
}
fn open(
    document: ProjectDocument,
    assets: CanonicalAssets,
) -> (OpenInstanceRegistry, DocumentRevisionOwner) {
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(2));
    let owner = registry
        .open_with(document.candidate(), assets, |bytes| {
            bytes.fill(51);
            Ok(())
        })
        .unwrap();
    (registry, owner)
}
fn duplicate(owner: &mut DocumentRevisionOwner) -> InstrumentId {
    let before = owner.snapshot();
    let original = &before.document().data().instruments[0];
    let original_bytes = serde_json::to_vec(original).unwrap();
    let plan = owner
        .plan_instrument_copy(before.clone(), original.id)
        .unwrap();
    let foreign = owner
        .plan_instrument_copy(before.clone(), original.id)
        .unwrap();
    let foreign_bindings = foreign.model_bindings().unwrap();
    assert!(matches!(
        plan.copy_instrument(original.id, &foreign_bindings),
        Err(CopyModelError::Reference(
            CopyReferenceError::ForeignBindings
        ))
    ));
    assert_eq!(owner.snapshot().revision(), before.revision());
    assert_eq!(
        serde_json::to_vec(owner.snapshot().document()).unwrap(),
        serde_json::to_vec(before.document()).unwrap()
    );
    let bindings = plan.model_bindings().unwrap();
    let copy = plan.copy_instrument(original.id, &bindings).unwrap();
    let copied = copy.instrument();
    assert_eq!(copied.id, mapped(&plan, original.id));
    assert_eq!(copied.patch.id, mapped(&plan, original.patch.id));
    assert_eq!(copied.channel.id, mapped(&plan, original.channel.id));
    assert_eq!(
        copied.patch.graph.id,
        mapped(&plan, original.patch.graph.id)
    );
    assert_eq!(
        copied.channel.inserts.id,
        mapped(&plan, original.channel.inserts.id)
    );
    assert_eq!(
        copied.patch.graph.output.as_ref().unwrap().node,
        mapped(&plan, original.patch.graph.output.as_ref().unwrap().node)
    );
    assert_eq!(
        copied.channel.inserts.output.as_ref().unwrap().node,
        mapped(
            &plan,
            original.channel.inserts.output.as_ref().unwrap().node
        )
    );
    assert_eq!(
        copied.channel.insert_order,
        original
            .channel
            .insert_order
            .iter()
            .map(|id| mapped(&plan, *id))
            .collect::<Vec<_>>()
    );
    for (source_graph, copied_graph) in [
        (&original.patch.graph, &copied.patch.graph),
        (&original.channel.inserts, &copied.channel.inserts),
    ] {
        for source in &source_graph.nodes {
            let target = copied_graph
                .nodes
                .iter()
                .find(|node| node.id == mapped(&plan, source.id))
                .unwrap();
            assert_eq!(target.definition, source.definition);
            assert_eq!(target.description, source.description);
        }
    }
    assert_eq!(
        copied.channel.inserts.edges.len(),
        original.channel.inserts.edges.len()
    );
    for (old, new) in original
        .channel
        .inserts
        .edges
        .iter()
        .zip(&copied.channel.inserts.edges)
    {
        assert_eq!(new.id, mapped(&plan, old.id));
        assert_eq!(new.from.node, mapped(&plan, old.from.node));
        assert_eq!(new.to.node, mapped(&plan, old.to.node));
        assert_eq!(new.from.port, old.from.port);
        assert_eq!(new.to.port, old.to.port);
    }
    assert_eq!(copied.name, original.name);
    assert_eq!(copied.description, original.description);
    assert_eq!(copied.category, original.category);
    assert_eq!(copied.color, original.color);
    assert_eq!(
        copied.patch.graph.nodes.len(),
        original.patch.graph.nodes.len()
    );
    assert_eq!(
        copied.channel.inserts.nodes.len(),
        original.channel.inserts.nodes.len()
    );
    assert_eq!(
        copied.patch.graph.edges.len(),
        original.patch.graph.edges.len()
    );
    assert_eq!(
        copied.patch.graph.output.as_ref().unwrap().port,
        original.patch.graph.output.as_ref().unwrap().port
    );
    assert_eq!(
        copied.channel.inserts.output.as_ref().unwrap().port,
        original.channel.inserts.output.as_ref().unwrap().port
    );
    assert_eq!(copied.performance, original.performance);
    assert_eq!(copied.patch.metadata, original.patch.metadata);
    assert_eq!(copied.patch.output_trim, original.patch.output_trim);
    assert_eq!(copied.trim, original.trim);
    assert_eq!(copied.channel.mix, original.channel.mix);
    assert_eq!(copy.layouts().len(), 2);
    for layout in &before.document().data().editor.layouts {
        let new = copy
            .layouts()
            .iter()
            .find(|new| new.id == mapped(&plan, layout.id))
            .unwrap();
        assert_eq!(
            new.scope.graph(),
            Some(mapped(&plan, layout.scope.graph().unwrap()))
        );
        assert_eq!(layout.nodes.len(), new.nodes.len());
        for old in &layout.nodes {
            let copied_node = new
                .nodes
                .iter()
                .find(|node| node.node == mapped(&plan, old.node))
                .unwrap();
            assert_eq!(copied_node.position, old.position);
        }
    }
    let new_id = copied.id;
    let (copy, layouts) = copy.into_parts();
    let mut candidate = before.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.instruments.push(copy);
    candidate.editor.layouts.extend(layouts);
    plan.check_destination(owner).unwrap();
    let expected_candidate = candidate.clone();
    let publication = owner
        .commit(
            owner
                .prepare(
                    before.revision().expected(),
                    candidate,
                    before.assets().clone(),
                )
                .unwrap(),
        )
        .unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let current = publication.snapshot();
    assert_eq!(current.document().candidate(), expected_candidate);
    assert_eq!(current.document().data().instruments.len(), 2);
    let table = current.document().identity_table().unwrap();
    let old: BTreeSet<_> = table
        .owned_closure([EntityIdentity::of(original.id)])
        .unwrap()
        .entities()
        .collect();
    let new: BTreeSet<_> = table
        .owned_closure([EntityIdentity::of(new_id)])
        .unwrap()
        .entities()
        .collect();
    assert_eq!(old.len(), new.len());
    assert!(old.is_disjoint(&new));
    let copied = current
        .document()
        .data()
        .instruments
        .iter()
        .find(|item| item.id == new_id)
        .unwrap();
    table
        .require_owner(
            copied.patch.id,
            EntityOwner::Entity(EntityIdentity::of(new_id)),
        )
        .unwrap();
    table
        .require_owner(
            copied.channel.id,
            EntityOwner::Entity(EntityIdentity::of(new_id)),
        )
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&current.document().data().instruments[0]).unwrap(),
        original_bytes
    );
    assert_eq!(
        serde_json::to_vec(&before.document().data().instruments[0]).unwrap(),
        original_bytes
    );
    assert_eq!(
        current.document().data().tracks,
        before.document().data().tracks
    );
    new_id
}
fn assert_tracks(document: &ProjectDocument, expected: &[Track], source: InstrumentId) {
    assert_eq!(document.data().tracks, expected);
    let tracks: Vec<&InstrumentTrack> = document
        .data()
        .tracks
        .iter()
        .map(|track| {
            let Track::Instrument(track) = track else {
                panic!("instrument track")
            };
            track
        })
        .collect();
    assert_eq!(tracks.len(), 2);
    assert_ne!(tracks[0].id, tracks[1].id);
    let table = document.identity_table().unwrap();
    let source_channel = document
        .data()
        .instruments
        .iter()
        .find(|instrument| instrument.id == source)
        .unwrap()
        .channel
        .id;
    for track in &tracks {
        let closure = table.owned_closure([EntityIdentity::of(track.id)]).unwrap();
        assert!(!closure.contains(source));
        assert!(!closure.contains(source_channel));
        assert_eq!(track.instrument, Some(source));
        assert_eq!(track.sends.len(), 2);
        assert_eq!(track.automation.len(), 3);
    }
    assert_ne!(tracks[0].mix, tracks[1].mix);
    assert_ne!(tracks[0].sends, tracks[1].sends);
    assert_ne!(tracks[0].automation[0].id, tracks[1].automation[0].id);
    assert_ne!(
        tracks[0].automation[1].points,
        tracks[1].automation[1].points
    );
    for track in tracks {
        assert_eq!(
            track.automation[0].target,
            TrackLaneTarget::Absolute(AbsoluteTarget {
                owner: TargetOwner::Track(track.id),
                parameter: key("volume")
            })
        );
        assert_eq!(
            track.automation[1].target,
            TrackLaneTarget::Absolute(AbsoluteTarget {
                owner: TargetOwner::Instance(source),
                parameter: key("trim")
            })
        );
    }
}
#[test]
fn actual_copy_owns_remapped_patch_channel_and_layouts() {
    let (document, assets) = fixture();
    let (_registry, mut owner) = open(document, assets);
    let copied = duplicate(&mut owner);
    owner
        .snapshot()
        .document()
        .identity_table()
        .unwrap()
        .require(copied)
        .unwrap();
}
#[test]
fn shared_track_controls_and_automation_survive_copy_edit_and_reload() {
    let (document, assets) = fixture();
    let expected = document.data().tracks.clone();
    let original = document.data().instruments[0].clone();
    assert_tracks(&document, &expected, original.id);
    let (mut registry, mut owner) = open(document, assets);
    let copy = duplicate(&mut owner);
    let snapshot = owner.snapshot();
    let captured_bytes = serde_json::to_vec(snapshot.document()).unwrap();
    let mut candidate = snapshot.document().candidate();
    let copied = candidate
        .instruments
        .iter_mut()
        .find(|instance| instance.id == copy)
        .unwrap();
    copied.patch.output_trim = serde_json::from_value(json!(0.9)).unwrap();
    copied.trim = serde_json::from_value(json!(0.8)).unwrap();
    copied.channel.mix.volume = serde_json::from_value(json!(0.4)).unwrap();
    let NodeDefinition::Sampler(definition) = &mut copied.patch.graph.nodes[0].definition else {
        panic!("sampler fixture");
    };
    assert!(definition.pitch_tracking);
    definition.pitch_tracking = false;
    copied.channel.inserts.nodes[0].description = "Copy-only insert description".into();
    let expected_copy = copied.clone();
    let prepared = owner
        .prepare(
            snapshot.revision().expected(),
            candidate,
            snapshot.assets().clone(),
        )
        .unwrap();
    let publication = owner.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let current = publication.snapshot();
    assert_eq!(
        serde_json::to_vec(snapshot.document()).unwrap(),
        captured_bytes
    );
    assert_tracks(current.document(), &expected, original.id);
    assert_eq!(
        current
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == original.id)
            .unwrap(),
        &original
    );
    let bytes = serde_json::to_vec(current.document()).unwrap();
    let decoded: ProjectCandidate = serde_json::from_slice(&bytes).unwrap();
    let reloaded = decoded.validate(current.assets()).unwrap();
    assert_eq!(serde_json::to_vec(&reloaded).unwrap(), bytes);
    assert_tracks(&reloaded, &expected, original.id);
    let restored_copy = reloaded
        .data()
        .instruments
        .iter()
        .find(|i| i.id == copy)
        .unwrap();
    assert_eq!(restored_copy, &expected_copy);
    assert_ne!(restored_copy.patch.output_trim, original.patch.output_trim);
    assert_ne!(restored_copy.trim, original.trim);
    assert_ne!(
        restored_copy.channel.mix.volume,
        original.channel.mix.volume
    );
    let reopened = registry
        .open_with(reloaded.candidate(), current.assets().clone(), |bytes| {
            bytes.fill(52);
            Ok(())
        })
        .unwrap();
    assert_tracks(reopened.snapshot().document(), &expected, original.id);
    assert_eq!(
        serde_json::to_vec(reopened.snapshot().document()).unwrap(),
        bytes
    );
}
