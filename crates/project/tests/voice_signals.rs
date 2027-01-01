//! Voice mixer transport is determined by wiring, including disconnected islands.
use perty_project::{
    authoring::presentation::{lfo, oscillator_preset},
    graph::{GraphDefinition, GraphEdge, GraphEndpoint, GraphNode, NodeDefinition},
    identity::NodeId,
    voice_signals::{control_mixers, is_intrinsic_control_source},
};
use std::collections::BTreeSet;

fn node(id: u64, definition: NodeDefinition) -> GraphNode {
    GraphNode {
        id: id.try_into().unwrap(),
        definition,
        description: String::new(),
    }
}

fn cable(id: u64, from: u64, to: u64, port: &str) -> GraphEdge {
    GraphEdge {
        id: id.try_into().unwrap(),
        from: GraphEndpoint {
            node: from.try_into().unwrap(),
            port: "out".to_owned().try_into().unwrap(),
        },
        to: GraphEndpoint {
            node: to.try_into().unwrap(),
            port: port.to_owned().try_into().unwrap(),
        },
    }
}

#[test]
fn promotion_follows_chains_and_circles_and_never_guesses_at_a_missing_source() {
    let mut graph = chain();
    let both = BTreeSet::from([NodeId::try_from(2).unwrap(), NodeId::try_from(3).unwrap()]);
    assert_eq!(control_mixers(&graph), both);
    assert!(!is_intrinsic_control_source(&graph.nodes[0].definition));
    graph.nodes.reverse();
    graph.edges.reverse();
    assert_eq!(control_mixers(&graph), both);
    for (other, expected) in [
        (2, both.clone()),
        (5, BTreeSet::new()),
        (99, BTreeSet::new()),
    ] {
        graph.edges.push(cable(8, other, 3, "in2"));
        assert_eq!(control_mixers(&graph), expected);
        graph.edges.retain(|e| e.id.as_u64() != 8);
        assert_eq!(control_mixers(&graph), both);
    }
    graph.edges.retain(|e| e.id.as_u64() != 7);
    assert!(control_mixers(&graph).is_empty());
    // A circle that nothing drives carries audio, which is silence.
    graph.edges.push(cable(8, 2, 3, "in1"));
    assert!(control_mixers(&graph).is_empty());
}

fn chain() -> GraphDefinition {
    let mixer: NodeDefinition = serde_json::from_str(r#"{"mixer":{"input_levels":[1,1,1,1,1,1,1,1],"master":1,"mute":false,"limiter_enabled":false}}"#).unwrap();
    GraphDefinition {
        id: 1.try_into().unwrap(),
        nodes: vec![
            node(2, mixer.clone()),
            node(3, mixer),
            node(4, NodeDefinition::Lfo(lfo::creation_preset().unwrap())),
            node(5, NodeDefinition::Oscillator(oscillator_preset().unwrap())),
        ],
        edges: vec![cable(6, 3, 2, "in1"), cable(7, 4, 3, "in1")],
        output: None,
    }
}

#[test]
fn script_transport_follows_the_declared_domain() {
    use perty_project::{
        identity::ScriptStateId,
        script_bindings::ScriptBindingTable,
        script_parameters::ScriptParameterState,
        scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory},
    };
    let mut graph = chain();
    for (domain, expected) in [
        (ScriptDomain::Control, 2),
        (ScriptDomain::AudioMono, 0),
        (ScriptDomain::AudioStereo, 0),
    ] {
        graph.nodes[2].definition = NodeDefinition::Script(ScriptDefinition::new(
            domain,
            "out = 1".to_owned().into(),
            ScriptStateId::try_from(9).unwrap(),
            ScriptParameterState::new(ScriptParameterHistory::empty(), Vec::new()).unwrap(),
            ScriptBindingTable::empty(),
        ));
        assert_eq!(control_mixers(&graph).len(), expected);
    }
}

#[test]
fn a_failed_promotion_aborts_resolution() {
    use perty_project::voice_signals::{ControlMixers, resolve_control_mixers};
    struct Full;
    impl ControlMixers for Full {
        type Error = NodeId;
        fn contains_control_mixer(&self, _: NodeId) -> bool {
            false
        }
        fn promote(&mut self, id: NodeId) -> Result<(), NodeId> {
            Err(id)
        }
    }
    let graph = chain();
    let result = resolve_control_mixers(
        graph.nodes.iter(),
        |id| {
            graph
                .edges
                .iter()
                .filter(move |edge| edge.to.node == id)
                .map(|edge| graph.nodes.iter().find(|node| node.id == edge.from.node))
        },
        &mut Full,
    );
    assert_eq!(result, Err(NodeId::try_from(3).unwrap()));
}
