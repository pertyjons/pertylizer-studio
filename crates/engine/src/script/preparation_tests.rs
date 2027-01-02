use super::*;
use crate::{
    compile::{RenderConfig, compile},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, PlanDeclarations, PortId, SignalDomain,
        parameters,
    },
    profile::HostProfile,
    quantities::{
        Amplitude, ChannelLayout, EventCount, HeldNoteCount, NormalizedValue, ParameterValue,
        SampleRate, Seconds,
    },
    time::FrameCount,
};
fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
}
fn fixture() -> GraphIr {
    let declarations = PlanDeclarations {
        note_producers: vec![
            crate::ir::NoteProducerDeclaration {
                compiled: false,
                simultaneous_notes: HeldNoteCount::measured(2),
                simultaneous_holds: if false {
                    EventCount::NONE
                } else {
                    EventCount::measured(2)
                },
            },
            crate::ir::NoteProducerDeclaration {
                compiled: !false,
                simultaneous_notes: HeldNoteCount::measured(3),
                simultaneous_holds: if false {
                    EventCount::measured(3)
                } else {
                    EventCount::NONE
                },
            },
        ],
        held_notes: HeldNoteCount::measured(5),
        ..PlanDeclarations::default()
    };
    let global = ExecutionScope::Global;
    let mut builder = GraphIr::builder().declaring(declarations).node(
        NodeId::new(1),
        IrNodeKind::Constant {
            level: Amplitude::UNITY,
        },
        global,
    );
    for id in 2..=4 {
        builder = builder.node(
            NodeId::new(id),
            IrNodeKind::Trim {
                level: Amplitude::UNITY,
            },
            global,
        );
    }
    builder = builder
        .node(
            NodeId::new(5),
            IrNodeKind::Delay {
                sync_division: None,
                mode: crate::inserts::DelayMode::Mono,
                settings: crate::inserts::DelaySettings {
                    time_left: Seconds::new(0.001).unwrap(),
                    time_right: Seconds::new(0.002).unwrap(),
                    feedback: NormalizedValue::new(0.3).unwrap(),
                    mix: NormalizedValue::FULL,
                    high_cut: crate::quantities::Hertz::AUDIBLE_MAX,
                },
            },
            global,
        )
        .node(NodeId::new(6), IrNodeKind::Output, global);
    for a in 1..6 {
        builder = builder.connect(
            (NodeId::new(a), PortId::FIRST),
            (NodeId::new(a + 1), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    builder.build().unwrap()
}
#[test]
fn all_binding_forms_full_records_and_first_span_errors_match_parent() {
    let ir = fixture();
    let plan = compile(&ir, &RenderConfig::new(profile()))
        .into_plan()
        .unwrap();
    for domain in [
        ScriptDomain::Control,
        ScriptDomain::Audio(ChannelLayout::Mono),
        ScriptDomain::Audio(ChannelLayout::Stereo),
    ] {
        let mut identity = ScriptIdentity::new(
            NodeId::new(100),
            ScriptStateId::new(9),
            ProjectSeed::new(11),
        );
        let mut program = match domain {
            ScriptDomain::Control => identity.compile_control(
                "out = sr * 0.25",
                profile().capabilities().sample_rate(),
                &[],
            ),
            ScriptDomain::Audio(layout) => identity.compile_audio(
                "out = sr * 0.25",
                profile().capabilities().sample_rate(),
                layout,
                &[],
            ),
        }
        .unwrap();
        program.inputs = vec![
            ProgramInput::FirstSample,
            ProgramInput::SampleRate,
            ProgramInput::ControlRate,
            ProgramInput::External(ScriptSource::Constant(ParameterValue::ONE)),
            ProgramInput::External(ScriptSource::Signal {
                node: NodeId::new(1),
                port: crate::ir::PortId::FIRST,
            }),
            ProgramInput::External(ScriptSource::AudioSignal {
                node: NodeId::new(1),
                port: crate::ir::PortId::FIRST,
                layout: ChannelLayout::Mono,
                channel: ScriptChannel::Left,
            }),
            ProgramInput::External(ScriptSource::Parameter {
                node: NodeId::new(2),
                parameter: parameters::TRIM_LEVEL,
                read: ParameterRead::Base,
            }),
        ];
        program.inputs.extend([ProgramInput::Local(
            crate::node::kernels::ControlIndex::new(0),
        )]);
        program.spans = (0..u32::try_from(program.inputs.len()).unwrap())
            .map(|n| perty_script::span::Span::new(n, n + 1))
            .collect();
        assert!(program.prepare(&ir, &plan).is_ok());
        for (index, node) in [(1, 777), (3, 888)] {
            program.inputs[index] = ProgramInput::External(ScriptSource::Parameter {
                node: NodeId::new(node),
                parameter: parameters::TRIM_LEVEL,
                read: ParameterRead::PreviousResolved,
            });
        }
        assert!(
            matches!(program.prepare(&ir,&plan),Err(crate::diagnostics::CompileError::ScriptBinding {span,reason:ScriptBindingFault::MissingParameter {source_node,..},..}) if span==program.spans[1] && source_node==NodeId::new(777))
        );
    }
}
