//! An instrument with two tracks, automation and layouts.
use perty_project::{
    assets::CanonicalAssets,
    authoring::{AllocationAuthority, AllocationBatch},
    automation::{
        AbsoluteTarget, AutomationCurve, AutomationPoint, SongTick, TargetOwner,
        TrackAutomationLane, TrackLaneTarget,
    },
    document::{ProjectDocument, Track, TrackSendBinding},
    editor::GraphLayout,
    graph::{GraphEdge, GraphEndpoint, GraphNode, NodeDefinition},
    identity::{BusId, EditorLayoutId, GraphId, PersistentId},
    sampling::UnitValue,
    timeline::Placement,
    values::ParameterKey,
};
use serde_json::json;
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
