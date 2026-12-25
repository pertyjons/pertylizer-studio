use crate::quantities::EventCount;
use crate::{
    compile::{RenderConfig, compile},
    ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain},
    profile::HostProfile,
    quantities::{Amplitude, ChannelLayout, Hertz, ParameterValue, SampleRate},
    stream::StreamControl,
    time::{FrameCount, PlanPosition, QuantumOffset, SampleTime, StreamAnchor},
};

fn renderer() -> super::PreparedRenderer {
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).expect("rate"),
        FrameCount::new(64),
        ChannelLayout::Mono,
    )
    .expect("profile");
    let ir = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Sine {
                frequency: Hertz::A4,
                amplitude: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("graph");
    let plan = compile(&ir, &RenderConfig::new(profile))
        .into_plan()
        .expect("plan");
    let (_control, renderer) = StreamControl::open(
        plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("renderer");
    renderer
}

#[test]
fn undersized_timed_scratch_preserves_required_and_rejected_writes() {
    let mut renderer = renderer();
    let target = *renderer
        .plan
        .parameter_targets()
        .first()
        .expect("sample control");
    let node = target.node.index();
    renderer.timed_controls.truncate(1);
    renderer.control_starts.fill(0);
    renderer.control_starts[node + 1..].fill(2);
    renderer.control_fill.fill(0);
    renderer.rehearsal_usage.begin_controls();
    renderer.push_node_control(
        node,
        QuantumOffset::ZERO,
        target.control,
        ParameterValue::ZERO,
    );
    renderer.push_node_control(
        node,
        QuantumOffset::ZERO,
        target.control,
        ParameterValue::ONE,
    );
    let usage = renderer.rehearsal_usage().expect("observations");
    assert_eq!(usage.timed_controls_required, EventCount::measured(2));
    assert_eq!(usage.timed_controls_written, EventCount::measured(1));
    assert_eq!(usage.rejected_control_writes, EventCount::measured(1));
    assert_eq!(renderer.control_fill.get(node).copied(), Some(1));
    assert_eq!(
        renderer.timed_controls[0].scalar().unwrap().value,
        ParameterValue::ZERO
    );
    renderer.rehearsal_usage.begin_controls();
    assert_eq!(renderer.rehearsal_usage().expect("retained peaks"), usage);
    renderer
        .rehearsal_usage
        .require_representable_add(u32::MAX, 1);
    assert!(matches!(
        renderer.rehearsal_usage(),
        Err(crate::render::RehearsalUsageError::Counter(
            "renderer internal counter"
        ))
    ));
}

#[test]
fn a_full_node_run_cannot_overwrite_the_next_nodes_reserved_storage() {
    let mut renderer = renderer();
    let target = *renderer.plan.parameter_targets().first().unwrap();
    let node = target.node.index();
    renderer.timed_controls.truncate(2);
    renderer.control_starts.fill(0);
    renderer.control_starts[node + 1] = 1;
    renderer.control_starts[node + 2..].fill(2);
    renderer.control_fill.fill(0);
    let sentinel = ParameterValue::new(0.625).unwrap();
    renderer.timed_controls[1] = crate::node::kernels::TimedControl::parameter(
        QuantumOffset::ZERO,
        target.control,
        sentinel,
    );
    renderer.rehearsal_usage.begin_controls();
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        renderer.push_node_control(
            node,
            QuantumOffset::ZERO,
            target.control,
            ParameterValue::ZERO,
        );
        renderer.push_node_control(
            node,
            QuantumOffset::ZERO,
            target.control,
            ParameterValue::ONE,
        );
    });
    assert_eq!(allocations, 0);
    let usage = renderer.rehearsal_usage().unwrap();
    assert_eq!(usage.timed_controls_required, EventCount::measured(2));
    assert_eq!(usage.timed_controls_written, EventCount::measured(1));
    assert_eq!(usage.rejected_control_writes, EventCount::measured(1));
    assert_eq!(renderer.control_fill[node], 1);
    assert_eq!(
        renderer.timed_controls[0].scalar().unwrap().value,
        ParameterValue::ZERO
    );
    assert_eq!(renderer.timed_controls[1].scalar().unwrap().value, sentinel);
}
