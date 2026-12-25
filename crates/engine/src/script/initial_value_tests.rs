use super::*;

#[test]
fn stored_base_initializes_vm_locals_and_the_central_parameter_together() {
    use crate::{
        compile::{RenderConfig, compile},
        ir::{ExecutionScope, GraphIr, IrNodeKind, PortId, SignalDomain},
        profile::HostProfile,
        quantities::{ChannelLayout, ParameterValue, SampleRate},
        time::FrameCount,
    };
    let node = NodeId::new(10);
    let rate = SampleRate::new(48_000.0).unwrap();
    let program = ScriptIdentity::new(node, ScriptStateId::new(1), ProjectSeed::new(2))
        .compile_audio(
            "param knob = 0.25 [0, 1]\nout = knob",
            rate,
            ChannelLayout::Mono,
            &[],
        )
        .unwrap()
        .with_initial_values(&[(ParameterId::FIRST, ParameterValue::new(0.75).unwrap())])
        .unwrap();
    let output = NodeId::new(100);
    let ir = GraphIr::builder()
        .script(program, ExecutionScope::Global)
        .node(output, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (node, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    let profile = HostProfile::harness(rate, FrameCount::new(512), ChannelLayout::Mono).unwrap();
    let plan = compile(&ir, &RenderConfig::new(profile))
        .into_plan()
        .unwrap();
    assert_eq!(plan.parameter_targets().len(), 1);
    assert_eq!(plan.parameter_targets()[0].base.as_f32(), 0.75);
    assert_eq!(plan.prepared_scripts().len(), 1);
    let script = &plan.prepared_scripts()[0];
    assert_eq!(script.inputs.len(), 1);
    assert_eq!(script.initial_sources[0], 0.75);
}
