//! Output nodes, ports and node identities.
use super::*;

#[test]
fn an_output_port_this_phase_does_not_render_is_refused_rather_than_dropped() {
    // Lowering reads the first port only, so an edge into any other one used to compile
    // and render silence with nothing said. Phase 2 checks it against the node's
    // declared port table instead, which is why the refusal now names a direction.
    let host = profile(256, ChannelLayout::Mono);
    let ir = GraphIr::builder()
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::new(3)),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");

    match compile(&ir, &RenderConfig::new(host)).plan() {
        Err(CompileError::UnknownPort {
            node, port, needed, ..
        }) => {
            assert_eq!(*node, OUTPUT);
            assert_eq!(*port, PortId::new(3));
            assert_eq!(*needed, PortDirection::Input);
        }
        other => panic!("expected an unknown-port refusal, got {other:?}"),
    }
}

#[test]
fn a_second_output_node_is_refused_rather_than_ignored() {
    let host = profile(256, ChannelLayout::Mono);
    let ir = GraphIr::builder()
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .node(NodeId::new(9), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .expect("readable plan");
    match compile(&ir, &RenderConfig::new(host)).plan() {
        Err(CompileError::MultipleOutputs { outputs }) => assert_eq!(outputs.get(), 2),
        other => panic!("expected a multiple-output refusal, got {other:?}"),
    }
}

#[test]
fn an_output_declared_in_the_voice_scope_is_refused() {
    // `SOUND-INV-025`: the output is scheduled once, whatever the polyphony. Declared inside
    // the voice scope it would be lowered against one instance's buffer and drop the other
    // voices without a word — four unity voices rendering as one — so the combination is
    // refused by name rather than read. The same plan with the output global is admitted.
    let host = profile(256, ChannelLayout::Mono);
    let with_output_in = |scope: ExecutionScope| {
        GraphIr::builder()
            .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Voice)
            .node(OUTPUT, IrNodeKind::Output, scope)
            .connect(
                (SOURCE, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .declaring(declared())
            .build()
            .expect("readable plan")
    };
    match compile(
        &with_output_in(ExecutionScope::Voice),
        &RenderConfig::new(host),
    )
    .plan()
    {
        Err(CompileError::OutputInVoiceScope { output }) => assert_eq!(*output, OUTPUT),
        other => panic!("expected a voice-scope output refusal, got {other:?}"),
    }
    assert!(
        compile(
            &with_output_in(ExecutionScope::Global),
            &RenderConfig::new(host)
        )
        .plan()
        .is_ok(),
        "the global output is the admitted shape"
    );
}

#[test]
fn a_node_id_is_an_identity_and_not_a_position() {
    // Reordering the node list must not change what a report or a diagnostic names.
    let host = profile(256, ChannelLayout::Mono);
    let forward = GraphIr::builder()
        .node(
            NodeId::new(42),
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).expect("finite"),
                amplitude: Amplitude::new(0.5).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(NodeId::new(7), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .expect("readable plan");
    let reversed = GraphIr::builder()
        .node(NodeId::new(7), IrNodeKind::Output, ExecutionScope::Global)
        .node(
            NodeId::new(42),
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).expect("finite"),
                amplitude: Amplitude::new(0.5).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .build()
        .expect("readable plan");

    let of = |ir: &GraphIr| {
        compile(ir, &RenderConfig::new(host))
            .report()
            .row(ResourceField::MutableStateBytes)
            .map(|row| row.contributor())
    };
    assert_eq!(of(&forward), of(&reversed));
    assert_eq!(of(&forward), Some(IrObject::Node(NodeId::new(42))));
}
