//! Cross-family conformance of the application-owned editing vocabulary.
mod instrument_cases;
use super::*;
use perty_project::{
    automation::{AbsoluteTarget, AutomationCurve, AutomationPoint, TargetOwner, TrackLaneTarget},
    graph::GraphEndpoint,
    parameter_reference::ParameterSelector,
    timeline::{ClipPoint, RelativeTarget},
    values::{ParameterKey, PortKey},
};
use std::collections::BTreeSet;

mod automation;
mod factories;
use factories::*;
mod graphs;
use graphs::*;
mod node_slots;
mod notes;
mod recorded_notes;
mod routing;
use routing::*;
mod scripts;
mod seed;
mod song;
mod tracks;

fn key(value: &str) -> ParameterKey {
    ParameterKey::try_from(value.to_owned()).unwrap()
}
fn port(value: &str) -> PortKey {
    PortKey::try_from(value.to_owned()).unwrap()
}
fn pair() -> (ApplicationCore, GraphId, NodeId, NodeId) {
    let (mut candidate, assets, first, _) = fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let second = batch.allocate().unwrap();
    let definition = candidate.master.effects.effects[0].node.definition.clone();
    candidate
        .master
        .effects
        .effects
        .push(perty_project::graph::Effect {
            node: GraphNode {
                id: second,
                description: "Second amplifier".into(),
                definition,
            },
            bypassed: false,
        });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let graph = candidate.master.effects.id;
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    (
        ApplicationCore::new(owner, limits()).unwrap(),
        graph,
        first,
        second,
    )
}
fn patch_pair() -> (ApplicationCore, GraphId, NodeId, NodeId) {
    let f = routed();
    let before = f.core.snapshot();
    let graph = before.document().data().instruments[0].patch.graph.id;
    let amp = NodeDraft {
        description: "Patch amplifier".into(),
        factory: NativeNodeFactory::Amplifier(AmplifierDefinition {
            level: LinearGain::try_from(Gain::UNITY).unwrap(),
            pan: Pan::CENTER,
            cv_bipolar: false,
        }),
    };
    let mut candidate = before.document().candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let first: NodeId = batch.allocate().unwrap();
    let second: NodeId = batch.allocate().unwrap();
    let definition = NodeDefinition::Amplifier(AmplifierDefinition {
        level: LinearGain::try_from(Gain::UNITY).unwrap(),
        pan: Pan::CENTER,
        cv_bipolar: false,
    });
    candidate.instruments[0].patch.graph.nodes.extend([
        GraphNode {
            id: first,
            description: amp.description.clone(),
            definition: definition.clone(),
        },
        GraphNode {
            id: second,
            description: "Second patch amplifier".into(),
            definition,
        },
    ]);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, before.assets().clone())
        .unwrap();
    (
        ApplicationCore::new(owner, limits()).unwrap(),
        graph,
        first,
        second,
    )
}
fn absolute(node: NodeId) -> AbsoluteTarget {
    AbsoluteTarget {
        owner: TargetOwner::Node(node),
        parameter: ParameterSelector::Native(key("level")),
    }
}
fn points() -> Vec<AutomationPoint> {
    vec![
        AutomationPoint {
            at: SongTick::new(0),
            value: UnitValue::try_from(0.25).unwrap(),
            curve: AutomationCurve::Linear,
        },
        AutomationPoint {
            at: SongTick::new(960),
            value: UnitValue::try_from(0.75).unwrap(),
            curve: AutomationCurve::Step,
        },
    ]
}
fn clip_points() -> Vec<ClipPoint> {
    vec![ClipPoint {
        at: perty_project::notes::ClipTick::new(0),
        value: UnitValue::try_from(0.25).unwrap(),
        curve: AutomationCurve::Linear,
    }]
}

struct RoutingFixture {
    core: ApplicationCore,
    instrument: InstrumentId,
    other_instrument: InstrumentId,
    patch: PatchId,
    channel: ChannelId,
    other_channel: ChannelId,
    bus: BusId,
    other_bus: BusId,
}
