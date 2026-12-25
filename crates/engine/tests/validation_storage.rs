//! Actual structural-validator peak and returned backing; input graph stays borrowed.
use perty_engine::{
    ir::{
        AuthoredSourceDeclaration, ExecutionScope, GraphIr, IrNodeKind, ModulationDepth,
        ModulationUnit, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId, SignalDomain,
    },
    quantities::{Amplitude, ChannelLayout, EventCount, Gain, HeldNoteCount, Hertz, SampleRate},
    script::{ProjectSeed, ScriptIdentity, ScriptStateId},
    validate::{ValidationEntries, ValidationStorageQuote, ValidationStorageShape, validate},
};
fn chain(count: u32) -> GraphIr {
    let mut builder = GraphIr::builder().node(
        NodeId::new(0),
        IrNodeKind::Constant {
            level: Amplitude::UNITY,
        },
        ExecutionScope::Global,
    );
    for i in 1..=count {
        builder = builder
            .node(
                NodeId::new(i),
                IrNodeKind::Gain {
                    factor: Gain::new(1.0).unwrap(),
                },
                ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(i - 1), PortId::FIRST),
                (NodeId::new(i), PortId::FIRST),
                SignalDomain::Audio,
            );
    }
    builder
        .node(
            NodeId::new(count + 1),
            IrNodeKind::Output,
            ExecutionScope::Global,
        )
        .connect(
            (NodeId::new(count), PortId::FIRST),
            (NodeId::new(count + 1), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap()
}
fn rich() -> GraphIr {
    let program = ScriptIdentity::new(NodeId::new(3), ScriptStateId::new(11), ProjectSeed::new(12))
        .compile_control("out = 0.25", SampleRate::new(48_000.0).unwrap(), &[])
        .unwrap();
    GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Amplifier,
            ExecutionScope::Global,
        )
        .script(program, ExecutionScope::Global)
        .node(NodeId::new(4), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (NodeId::new(3), PortId::FIRST),
            (NodeId::new(1), perty_engine::ir::parameters::SINE_AMPLITUDE),
            ModulationDepth::new(ModulationUnit::Decibels, 1.0).unwrap(),
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: false,
                simultaneous_notes: HeldNoteCount::measured(3),
                simultaneous_holds: EventCount::measured(2),
            }],
            authored_sources: vec![AuthoredSourceDeclaration {
                producer: perty_engine::identity::ProducerId::new(0),
                destination_occupancy: EventCount::measured(1),
                retained_future: EventCount::measured(1),
                simultaneous_holds: EventCount::measured(1),
            }],
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap()
}
#[test]
fn actual_validator_backing_fits_quote_for_empty_and_long_borrowed_graphs() {
    for graph in [
        GraphIr::empty(),
        chain(0),
        chain(1),
        chain(16),
        chain(1024),
        rich(),
    ] {
        for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
            let mut quote = None;
            let info = allocation_counter::measure(|| {
                quote = Some(ValidationStorageQuote::for_graph(&graph).unwrap())
            });
            assert_eq!(info.count_total, 0);
            let quote = quote.unwrap();
            let mut result = None;
            let info =
                allocation_counter::measure(|| result = Some(validate(&graph, layout).unwrap()));
            let result = result.unwrap();
            let retained = result.storage_backing_bytes().unwrap();
            assert!(info.bytes_max <= quote.construction_backing_bound().get());
            assert_eq!(u64::try_from(info.bytes_current).unwrap(), retained.get());
            assert!(retained.get() <= quote.retained_backing_bound().get());
            assert_eq!(result.order().len(), graph.nodes().len());
            assert_eq!(quote.shape().nodes.get(), graph.nodes().len());
        }
    }
}
#[test]
fn semantic_refusal_releases_component_buffers_and_layout_refusal_allocates_nothing() {
    let graph = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Gain {
                factor: Gain::new(1.0).unwrap(),
            },
            ExecutionScope::Global,
        )
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(1), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    let quote = ValidationStorageQuote::for_graph(&graph).unwrap();
    let info = allocation_counter::measure(|| {
        assert!(validate(&graph, ChannelLayout::Mono).is_err());
    });
    assert_eq!(info.bytes_current, 0);
    assert!(info.bytes_max <= quote.construction_backing_bound().get());
    let info = allocation_counter::measure(|| {
        assert!(
            ValidationStorageQuote::for_shape(ValidationStorageShape {
                nodes: ValidationEntries::new(usize::MAX),
                ..ValidationStorageShape::default()
            })
            .is_err()
        );
    });
    assert_eq!(info.count_total, 0);
}
