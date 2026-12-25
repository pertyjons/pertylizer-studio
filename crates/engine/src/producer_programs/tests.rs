use super::*;
use crate::{
    compile::{RenderConfig, compile},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PortId,
        RuntimeParameterEntry, RuntimeProgramId, SignalDomain, parameters,
    },
    profile::HostProfile,
    quantities::{
        Amplitude, ChannelLayout, HeldNoteCount, Hertz, NormalizedValue, ParameterValue,
        SampleRate, Seconds,
    },
    time::FrameCount,
};
#[test]
fn a_global_trim_that_feeds_a_voice_is_not_a_downstream_target() {
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .unwrap();
    let source = NodeId::new(1);
    let trim = NodeId::new(2);
    let gate = NodeId::new(3);
    let amp = NodeId::new(4);
    let output = NodeId::new(5);
    let fold = NodeId::new(6);
    let program = RuntimeParameterProgram::new(
        RuntimeProgramId::new(1),
        FrameCount::new(128),
        vec![RuntimeParameterEntry::new(
            trim,
            parameters::TRIM_LEVEL,
            FrameCount::new(0),
            ParameterValue::ONE,
        )],
    )
    .unwrap();
    let graph = |programs| {
        GraphIr::builder()
            .node(
                source,
                IrNodeKind::Sine {
                    frequency: Hertz::new(317.0).unwrap(),
                    amplitude: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(
                trim,
                IrNodeKind::Trim {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(
                gate,
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::ZERO,
                    velocity_sensitivity: NormalizedValue::ZERO,
                    shaping: crate::voice::EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(amp, IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(output, IrNodeKind::Output, ExecutionScope::Global)
            .node(fold, IrNodeKind::StereoToMono, ExecutionScope::Global)
            .connect(
                (source, PortId::FIRST),
                (trim, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (trim, PortId::FIRST),
                (fold, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (fold, PortId::FIRST),
                (amp, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (gate, PortId::FIRST),
                (amp, crate::node::AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (amp, PortId::FIRST),
                (output, PortId::FIRST),
                SignalDomain::Audio,
            )
            .declaring(PlanDeclarations {
                runtime_parameters: programs,
                note_producers: vec![
                    NoteProducerDeclaration {
                        compiled: true,
                        simultaneous_notes: HeldNoteCount::measured(2),
                        simultaneous_holds: EventCount::NONE,
                    },
                    NoteProducerDeclaration {
                        compiled: false,
                        simultaneous_notes: HeldNoteCount::measured(2),
                        simultaneous_holds: EventCount::measured(2),
                    },
                ],
                held_notes: HeldNoteCount::measured(4),
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap()
    };
    let baseline = compile(&graph(vec![]), &RenderConfig::new(profile))
        .into_plan()
        .unwrap();
    let with_program = graph(vec![program.clone()]);
    let expected = ProducerPrograms::prepare_original(with_program.declarations(), &baseline);
    assert!(matches!(
        expected,
        Err(CompileError::ProducerProgram {
            reason: "producer can influence a voice or shared sum"
        })
    ));
    assert_eq!(
        ProducerPrograms::prepare(with_program.declarations(), &baseline),
        expected
    );
    assert!(matches!(
        compile(&graph(vec![program]), &RenderConfig::new(profile)).into_plan(),
        Err(CompileError::ProducerProgram {
            reason: "producer can influence a voice or shared sum"
        })
    ));
}
