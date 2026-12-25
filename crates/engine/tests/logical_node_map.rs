//! Explicit full-width authoring identities resolve only in their borrowed graph.
mod common;

use perty_engine::{
    ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain},
    logical::{LogicalNodeIdentity, LogicalNodeMap, LogicalNodeMapError, ProjectNamespace},
    quantities::{Amplitude, ChannelLayout},
    script::{CanonicalScriptIdentity, ProjectSeed, ScriptIdentity, ScriptStateId},
};

fn logical(namespace: [u8; 16], ordinal: u64) -> LogicalNodeIdentity {
    LogicalNodeIdentity::new(ProjectNamespace::from_bytes(namespace), ordinal).unwrap()
}
fn graph(first: NodeId, second: NodeId) -> GraphIr {
    GraphIr::builder()
        .node(
            first,
            IrNodeKind::Constant {
                level: Amplitude::new(0.25).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(second, IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap()
}

#[test]
fn full_identity_survives_reordering_and_compact_address_changes() {
    let first = logical([0; 16], 1);
    let high = logical([0; 16], (1 << 63) | 1);
    let mut namespace = [0; 16];
    namespace[15] = 1;
    let foreign = logical(namespace, 1);
    let ids = [first, high, foreign];
    for slots in [[1, 2, 3], [u32::MAX, 57, 0]] {
        let mut builder = GraphIr::builder();
        for index in (0..ids.len()).rev() {
            builder = builder.node(
                NodeId::new(slots[index]),
                IrNodeKind::Constant {
                    level: Amplitude::new(0.25).unwrap(),
                },
                ExecutionScope::Global,
            );
        }
        let graph = builder.build().unwrap();
        let map = LogicalNodeMap::new(
            &graph,
            ChannelLayout::Mono,
            ids.into_iter().zip(slots.map(NodeId::new)),
        )
        .unwrap();
        for (id, slot) in ids.into_iter().zip(slots) {
            assert_eq!(map.node(id).unwrap().id(), NodeId::new(slot));
        }
        assert_eq!(
            map.node(logical([255; 16], u64::MAX)).unwrap_err(),
            LogicalNodeMapError::UnmappedNode {
                logical: logical([255; 16], u64::MAX)
            },
        );
    }
}

#[test]
fn duplicate_and_missing_associations_fail_without_constructing_a_partial_map() {
    let a = logical([1; 16], 1);
    let b = logical([1; 16], 2);
    let first = NodeId::new(10);
    let second = NodeId::new(20);
    let graph = graph(first, second);
    for (rows, expected) in [
        (
            vec![(a, first), (a, second)],
            LogicalNodeMapError::DuplicateLogicalNode { logical: a },
        ),
        (
            vec![(a, first), (b, first)],
            LogicalNodeMapError::DuplicateIrNode { slot: first },
        ),
        (
            vec![(a, NodeId::new(30))],
            LogicalNodeMapError::MissingIrNode {
                slot: NodeId::new(30),
            },
        ),
    ] {
        assert_eq!(
            LogicalNodeMap::new(&graph, ChannelLayout::Mono, rows).unwrap_err(),
            expected
        );
    }
    let empty = LogicalNodeMap::new(&graph, ChannelLayout::Mono, []).unwrap();
    assert_eq!(
        empty.node(a).unwrap_err(),
        LogicalNodeMapError::UnmappedNode { logical: a }
    );
}

#[test]
fn output_resolution_checks_actual_direction_domain_layout_and_port() {
    let source = logical([2; 16], 1);
    let output = logical([2; 16], 2);
    let graph = graph(NodeId::new(1), NodeId::new(2));
    let map = LogicalNodeMap::new(
        &graph,
        ChannelLayout::Stereo,
        [(source, NodeId::new(1)), (output, NodeId::new(2))],
    )
    .unwrap();
    assert_eq!(
        map.output(
            source,
            PortId::FIRST,
            SignalDomain::Audio,
            ChannelLayout::Mono
        )
        .unwrap()
        .0,
        NodeId::new(1)
    );
    for (id, domain, layout) in [
        (source, SignalDomain::Control, ChannelLayout::Mono),
        (source, SignalDomain::Audio, ChannelLayout::Stereo),
    ] {
        assert!(matches!(
            map.output(id, PortId::FIRST, domain, layout),
            Err(LogicalNodeMapError::OutputMismatch { .. })
        ));
    }
    assert_eq!(
        map.output(
            output,
            PortId::FIRST,
            SignalDomain::Audio,
            ChannelLayout::Stereo
        )
        .unwrap_err(),
        LogicalNodeMapError::MissingPort {
            logical: output,
            port: PortId::FIRST
        },
    );
    assert_eq!(
        map.output(
            source,
            PortId::new(99),
            SignalDomain::Audio,
            ChannelLayout::Mono
        )
        .unwrap_err(),
        LogicalNodeMapError::MissingPort {
            logical: source,
            port: PortId::new(99)
        }
    );
}

#[test]
fn canonical_script_mapping_must_agree_with_the_installed_program() {
    let id = logical([3; 16], u64::MAX);
    let other = logical([3; 16], 1);
    let slot = NodeId::new(17);
    let canonical = CanonicalScriptIdentity::new(id, ScriptStateId::new(5)).unwrap();
    let mut identity = ScriptIdentity::new_canonical(slot, canonical, ProjectSeed::new(7));
    let program = identity
        .compile_audio(
            "out.left = 0.25\nout.right = -0.5",
            common::rate(48_000.0),
            ChannelLayout::Stereo,
            &[],
        )
        .unwrap();
    let graph = GraphIr::builder()
        .script(program, ExecutionScope::Global)
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: Amplitude::new(0.25).unwrap(),
            },
            ExecutionScope::Global,
        )
        .build()
        .unwrap();
    assert_eq!(
        LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(other, slot)]).unwrap_err(),
        LogicalNodeMapError::ScriptIdentityMismatch {
            logical: other,
            slot,
            actual: Some(id)
        }
    );
    assert_eq!(
        LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(id, NodeId::new(1))]).unwrap_err(),
        LogicalNodeMapError::ScriptSlotMismatch {
            logical: id,
            slot: NodeId::new(1),
            actual: slot
        },
    );
    let map = LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(id, slot)]).unwrap();
    let (_, port) = map
        .output(
            id,
            PortId::FIRST,
            SignalDomain::Audio,
            ChannelLayout::Stereo,
        )
        .unwrap();
    assert_eq!(port.layout(), ChannelLayout::Stereo);
    assert!(matches!(
        map.output(id, PortId::FIRST, SignalDomain::Audio, ChannelLayout::Mono),
        Err(LogicalNodeMapError::OutputMismatch { .. })
    ));

    let mut legacy = ScriptIdentity::new(slot, ScriptStateId::new(5), ProjectSeed::new(7));
    let program = legacy
        .compile_control("out = 0.5", common::rate(48_000.0), &[])
        .unwrap();
    let graph = GraphIr::builder()
        .script(program, ExecutionScope::Global)
        .build()
        .unwrap();
    assert_eq!(
        LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(id, slot)]).unwrap_err(),
        LogicalNodeMapError::ScriptIdentityMismatch {
            logical: id,
            slot,
            actual: None
        }
    );
}

#[test]
fn native_effect_output_is_found_when_input_uses_the_same_port_id() {
    use perty_engine::quantities::Gain;
    use perty_engine::validate::PortDirection;
    let id = logical([4; 16], 1);
    let slot = NodeId::new(5);
    let graph = GraphIr::builder()
        .node(
            slot,
            IrNodeKind::Gain {
                factor: Gain::new(0.5).unwrap(),
            },
            ExecutionScope::Global,
        )
        .build()
        .unwrap();
    let ports = graph.ports_of(graph.node(slot).unwrap().kind(), ChannelLayout::Mono);
    assert!(
        ports
            .iter()
            .any(|p| p.id() == PortId::FIRST && p.direction() == PortDirection::Input)
    );
    assert!(
        ports
            .iter()
            .any(|p| p.id() == PortId::FIRST && p.direction() == PortDirection::Output)
    );
    let map = LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(id, slot)]).unwrap();
    let (actual_slot, port) = map
        .output(id, PortId::FIRST, SignalDomain::Audio, ChannelLayout::Mono)
        .unwrap();
    assert_eq!(actual_slot, slot);
    assert_eq!(port.direction(), PortDirection::Output);
}
