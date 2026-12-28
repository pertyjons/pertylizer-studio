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
mod forks;
mod graphs;
use graphs::*;
mod node_slots;
mod notes;
mod recorded_notes;
mod replacement;
mod routing;
use routing::*;
mod scripts;
mod seed;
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
    let definition = candidate.master.effects.nodes[0].definition.clone();
    candidate.master.effects.nodes.push(GraphNode {
        id: second,
        description: "Second amplifier".into(),
        definition,
    });
    candidate.master.effect_order.push(second);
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
