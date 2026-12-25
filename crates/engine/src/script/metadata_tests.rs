use super::*;
use crate::{
    node::NodeDescriptor,
    quantities::{ChannelLayout, ParameterValue, SampleRate},
};
fn compare(new: NodeDescriptor<'_>, old: &crate::node::metadata_original::OriginalDescriptor) {
    assert!(new.kernel.is_same(old.kernel));
    assert_eq!(new.in_place_safe, old.in_place_safe);
    assert_eq!(new.note_control, old.note_control);
    assert_eq!(new.ports.iter().collect::<Vec<_>>(), old.ports);
    assert_eq!(new.controls.iter().collect::<Vec<_>>(), old.controls);
    let mut ports = new.ports.iter();
    for (i, expected) in old.ports.iter().enumerate() {
        assert_eq!(ports.len(), old.ports.len() - i);
        assert_eq!(ports.next(), Some(*expected));
    }
    assert_eq!(ports.len(), 0);
    assert_eq!(ports.next(), None);
    assert_eq!(ports.next(), None);
}
fn program(domain: ScriptDomain) -> ScriptProgram {
    let mut identity = ScriptIdentity::new(
        NodeId::new(10),
        ScriptStateId::new(11),
        ProjectSeed::new(12),
    );
    let source = "param p = 0.25 [0,1]\nparam q = 0.5 [0,1]\nout = p + q";
    let rate = SampleRate::new(48_000.0).unwrap();
    match domain {
        ScriptDomain::Control => identity.compile_control(source, rate, &[]),
        ScriptDomain::Audio(ChannelLayout::Mono) => {
            identity.compile_audio(source, rate, ChannelLayout::Mono, &[])
        }
        ScriptDomain::Audio(ChannelLayout::Stereo) => identity.compile_audio(
            "param p = 0.25 [0,1]\nparam q = 0.5 [0,1]\nout.left = p\nout.right = q",
            rate,
            ChannelLayout::Stereo,
            &[],
        ),
        ScriptDomain::Note => identity.compile_note("out.pitch = note_pitch", rate, &[]),
    }
    .unwrap()
}
#[test]
fn compiled_script_metadata_preserves_domains_and_installed_initial_values_without_allocation() {
    for domain in [
        ScriptDomain::Control,
        ScriptDomain::Audio(ChannelLayout::Mono),
        ScriptDomain::Audio(ChannelLayout::Stereo),
        ScriptDomain::Note,
    ] {
        let mut program = program(domain);
        if let Some(parameter) = program.parameters().first() {
            let id = parameter.id;
            program = program
                .with_initial_values(&[(id, ParameterValue::new(0.875).unwrap())])
                .unwrap();
        }
        let old = program.descriptor_original();
        compare(program.descriptor(), &old);
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                let new = program.descriptor();
                assert!(new.ports.iter().eq(old.ports.iter().copied()));
                assert!(new.controls.iter().eq(old.controls.iter().copied()));
                let _copy = new.clone();
            }),
            0
        );
    }
}
#[test]
fn metadata_only_generated_inputs_keep_filtered_numbering_and_linear_iteration() {
    for count in [0, 1, 2, 17, 128, 1024] {
        let mut program = program(ScriptDomain::Audio(ChannelLayout::Stereo));
        program.inputs.clear();
        for i in 0..count {
            program.inputs.extend([
                ProgramInput::SampleRate,
                ProgramInput::Local(crate::node::kernels::ControlIndex::new(0)),
                ProgramInput::External(ScriptSource::Constant(ParameterValue::new(0.5).unwrap())),
                ProgramInput::External(ScriptSource::Signal {
                    node: NodeId::new(20),
                    port: crate::ir::PortId::FIRST,
                }),
                ProgramInput::ControlRate,
                ProgramInput::External(ScriptSource::AudioSignal {
                    node: NodeId::new(30),
                    port: crate::ir::PortId::new(1),
                    layout: if i % 2 == 0 {
                        ChannelLayout::Mono
                    } else {
                        ChannelLayout::Stereo
                    },
                    channel: ScriptChannel::Left,
                }),
            ]);
        }
        let old = program.descriptor_original();
        compare(program.descriptor(), &old);
        assert_eq!(old.ports.len(), 1 + count * 2);
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                assert!(
                    program
                        .descriptor()
                        .ports
                        .into_iter()
                        .eq(old.ports.iter().copied())
                );
            }),
            0
        );
        let mut position = 0;
        let mut emitted = 0;
        while program
            .next_descriptor_port(&mut position, &mut emitted)
            .is_some()
        {}
        assert_eq!(position, program.inputs.len());
        assert_eq!(emitted, old.ports.len());
    }
}

#[test]
fn actual_compiled_binding_validation_reads_port_metadata_without_allocation() {
    use crate::ir::{ExecutionScope, GraphIr, IrNodeKind, PortId};
    let rate = SampleRate::new(48_000.0).unwrap();
    for audio in [false, true] {
        let mut identity = ScriptIdentity::new(
            NodeId::new(10),
            ScriptStateId::new(11),
            ProjectSeed::new(12),
        );
        let source = if audio {
            ScriptSource::AudioSignal {
                node: NodeId::new(20),
                port: PortId::FIRST,
                layout: ChannelLayout::Mono,
                channel: ScriptChannel::Left,
            }
        } else {
            ScriptSource::Signal {
                node: NodeId::new(20),
                port: PortId::FIRST,
            }
        };
        let binding = ScriptBinding {
            input: perty_script::compile::SourceInput::Module {
                module: "input".to_owned(),
                instance: 1,
                member: "out".to_owned(),
            },
            source,
        };
        let program = if audio {
            identity.compile_audio(
                "src x = input.out\nout = x",
                rate,
                ChannelLayout::Mono,
                &[binding],
            )
        } else {
            identity.compile_control("src x = input.out\nout = x", rate, &[binding])
        }
        .unwrap();
        let kind = if audio {
            IrNodeKind::Constant {
                level: crate::quantities::Amplitude::UNITY,
            }
        } else {
            IrNodeKind::Controller {
                kind: crate::controller::ControllerKind::ModWheel,
            }
        };
        let graph = GraphIr::builder()
            .script(program, ExecutionScope::Global)
            .node(NodeId::new(20), kind, ExecutionScope::Global)
            .build()
            .unwrap();
        let program = &graph.scripts()[0];
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                program
                    .validate_bindings(&graph, ChannelLayout::Mono)
                    .unwrap();
            }),
            0
        );
    }
}
