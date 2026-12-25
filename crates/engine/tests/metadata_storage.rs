//! Public immutable metadata reads have no transient descriptor backing.
use perty_engine::{
    ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, ParameterId, PortId, SignalDomain},
    logical::{LogicalNodeIdentity, LogicalNodeMap, ProjectNamespace},
    quantities::{Amplitude, ChannelLayout, ParameterValue, SampleRate},
    script::{
        CanonicalScriptIdentity, ProjectSeed, ScriptIdentity, ScriptParameterHistory,
        ScriptParameterName, ScriptStateId,
    },
};
#[test]
fn installed_script_discovery_and_logical_output_read_without_allocation() {
    let node = NodeId::new(10);
    let logical = LogicalNodeIdentity::new(ProjectNamespace::from_bytes([37; 16]), 41).unwrap();
    for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
        let mut identity = ScriptIdentity::new_canonical_with_history(
            node,
            CanonicalScriptIdentity::new(logical, ScriptStateId::new(11)).unwrap(),
            ProjectSeed::new(12),
            ScriptParameterHistory::new(
                Some(ParameterId::new(1)),
                [(
                    ScriptParameterName::try_from("p".to_owned()).unwrap(),
                    ParameterId::new(0),
                )]
                .into_iter()
                .collect(),
            )
            .unwrap(),
        );
        let source = if layout == ChannelLayout::Stereo {
            "param p = 0.25 [0,1]\nout.left = p\nout.right = p"
        } else {
            "param p = 0.25 [0,1]\nout = p"
        };
        let program = identity
            .compile_audio(source, SampleRate::new(48_000.0).unwrap(), layout, &[])
            .unwrap();
        let parameter = program.parameters()[0].id;
        let program = program
            .with_initial_values(&[(parameter, ParameterValue::new(0.875).unwrap())])
            .unwrap();
        let graph = GraphIr::builder()
            .script(program, ExecutionScope::Global)
            .build()
            .unwrap();
        let map = LogicalNodeMap::new(&graph, layout, [(logical, node)]).unwrap();
        let expected = graph.parameter_description(node, parameter).unwrap();
        let expected_output = map
            .output(logical, PortId::FIRST, SignalDomain::Audio, layout)
            .unwrap();
        let expected_error = map
            .output(logical, PortId::FIRST, SignalDomain::Control, layout)
            .unwrap_err();
        let info = allocation_counter::measure(|| {
            assert_eq!(graph.parameter_description(node, parameter), Some(expected));
            assert_eq!(
                map.output(logical, PortId::FIRST, SignalDomain::Audio, layout)
                    .unwrap(),
                expected_output
            );
            assert_eq!(
                map.output(logical, PortId::FIRST, SignalDomain::Control, layout)
                    .unwrap_err(),
                expected_error
            );
        });
        assert_eq!(info.count_total, 0);
        assert_eq!(info.bytes_current, 0);
        assert_eq!(info.bytes_max, 0);
        assert_eq!(
            expected.script_initial(),
            Some(ParameterValue::new(0.875).unwrap())
        );
        assert_eq!(expected.declaration().default.as_f32(), 0.25);
        assert_eq!(
            graph.ports_of(graph.node(node).unwrap().kind(), layout),
            vec![expected_output.1]
        );
    }
}
#[test]
fn native_logical_output_and_wrong_port_refusal_have_no_metadata_allocation() {
    let node = NodeId::new(20);
    let logical = LogicalNodeIdentity::new(ProjectNamespace::from_bytes([43; 16]), 47).unwrap();
    let graph = GraphIr::builder()
        .node(
            node,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .build()
        .unwrap();
    let map = LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(logical, node)]).unwrap();
    let expected = map
        .output(
            logical,
            PortId::FIRST,
            SignalDomain::Audio,
            ChannelLayout::Mono,
        )
        .unwrap();
    let info = allocation_counter::measure(|| {
        assert_eq!(
            map.output(
                logical,
                PortId::FIRST,
                SignalDomain::Audio,
                ChannelLayout::Mono
            )
            .unwrap(),
            expected
        );
        assert!(
            map.output(
                logical,
                PortId::new(7),
                SignalDomain::Audio,
                ChannelLayout::Mono
            )
            .is_err()
        );
    });
    assert_eq!(info.count_total, 0);
    assert_eq!(info.bytes_max, 0);
}
