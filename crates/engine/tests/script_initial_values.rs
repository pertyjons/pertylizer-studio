//! Authored bases stay separate from source defaults and parameter identity.
mod common;

use perty_engine::{
    compile::{RenderConfig, compile},
    ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, ParameterId, PortId, SignalDomain},
    logical::{LogicalNodeIdentity, ProjectNamespace},
    node::AMPLIFIER_CONTROL,
    plan::CompiledPlan,
    quantities::{Amplitude, ChannelLayout, ParameterValue},
    render::{AudioBlockMut, Renderer, TimedEvents},
    script::{
        CanonicalScriptIdentity, ParameterRead, ProjectSeed, ScriptBinding, ScriptIdentity,
        ScriptInitialValueError, ScriptParameterHistory, ScriptParameterName, ScriptProgram,
        ScriptSource, ScriptStateId,
    },
    stream::StreamControl,
    time::{PlanPosition, SampleTime, StreamAnchor},
};

const SCRIPT: NodeId = NodeId::new(10);
const ONE: NodeId = NodeId::new(20);
const AMP: NodeId = NodeId::new(30);
const OUTPUT: NodeId = NodeId::new(100);
const FRAMES: usize = 512;

#[derive(Clone, Copy)]
enum Mode {
    Control,
    Mono,
    Stereo,
}
impl Mode {
    fn layout(self) -> ChannelLayout {
        match self {
            Self::Control | Self::Mono => ChannelLayout::Mono,
            Self::Stereo => ChannelLayout::Stereo,
        }
    }
}
const MODES: [Mode; 3] = [Mode::Control, Mode::Mono, Mode::Stereo];
fn value(v: f32) -> ParameterValue {
    ParameterValue::new(v).unwrap()
}
fn identity() -> ScriptIdentity {
    ScriptIdentity::new_canonical_with_history(
        SCRIPT,
        CanonicalScriptIdentity::new(
            LogicalNodeIdentity::new(ProjectNamespace::from_bytes([7; 16]), 16).unwrap(),
            ScriptStateId::new(32),
        )
        .unwrap(),
        ProjectSeed::new(42),
        ScriptParameterHistory::new(
            Some(ParameterId::new(3)),
            [("knob", 0), ("other", 1), ("retired", 2)]
                .into_iter()
                .map(|(name, id)| {
                    (
                        ScriptParameterName::try_from(name.to_owned()).unwrap(),
                        ParameterId::new(id),
                    )
                })
                .collect(),
        )
        .unwrap(),
    )
}
fn program(mode: Mode, two: bool) -> ScriptProgram {
    let mut identity = identity();
    let before = identity.parameter_history();
    let mut source = "param knob = 0.25 [0, 1]\n".to_owned();
    let expression = if two {
        source.push_str("param other = 0.5 [0, 1]\n");
        "knob + other"
    } else {
        "knob"
    };
    match mode {
        Mode::Stereo => source.push_str(&format!(
            "out.left = {expression}\nout.right = {expression}"
        )),
        Mode::Control | Mode::Mono => source.push_str(&format!("out = {expression}")),
    }
    let rate = common::rate(48_000.0);
    let result = match mode {
        Mode::Control => identity.compile_control(&source, rate, &[]),
        Mode::Mono | Mode::Stereo => identity.compile_audio(&source, rate, mode.layout(), &[]),
    }
    .unwrap();
    assert_eq!(identity.parameter_history(), before);
    result
}
fn graph(program: ScriptProgram, mode: Mode) -> GraphIr {
    let mut builder = GraphIr::builder()
        .script(program, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global);
    if matches!(mode, Mode::Control) {
        builder = builder
            .node(
                ONE,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Global)
            .connect(
                (ONE, PortId::FIRST),
                (AMP, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (SCRIPT, PortId::FIRST),
                (AMP, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (AMP, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            );
    } else {
        builder = builder.connect(
            (SCRIPT, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    builder.build().unwrap()
}
fn render(plan: &CompiledPlan, blocks: &[usize]) -> Vec<u32> {
    assert_eq!(blocks.iter().sum::<usize>(), FRAMES);
    let layout = plan.channel_layout();
    let (_, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut result = Vec::new();
    for &frames in blocks {
        let mut block = vec![0.0; frames * layout.channels()];
        renderer
            .render(
                AudioBlockMut::new(&mut block, frames, layout).unwrap(),
                TimedEvents::EMPTY,
            )
            .unwrap();
        result.extend(block.into_iter().map(f32::to_bits));
    }
    result
}
fn expected(layout: ChannelLayout, initial: f32) -> Vec<u32> {
    (0..FRAMES)
        .flat_map(|frame| {
            std::iter::repeat_n(
                if frame < 64 { 0 } else { initial.to_bits() },
                layout.channels(),
            )
        })
        .collect()
}

#[test]
fn initial_values_preserve_source_defaults_and_full_identity_and_reject_bad_tables() {
    for mode in MODES {
        let original = program(mode, false);
        let changed = original
            .clone()
            .with_initial_values(&[(ParameterId::FIRST, value(0.75))])
            .unwrap();
        assert_eq!(changed.canonical_identity(), original.canonical_identity());
        assert_eq!(changed.parameters(), original.parameters());
        assert_eq!(changed.source(), original.source());
        assert_eq!(changed.warnings(), original.warnings());
        assert_eq!(changed.parameters()[0].default.value().as_f32(), 0.25);
        assert_eq!(changed.parameters()[0].declaration.default, 0.25);
        assert_eq!(
            changed
                .initial_value(ParameterId::FIRST)
                .unwrap()
                .value()
                .as_f32(),
            0.75
        );
        assert_eq!(changed.clone().with_initial_values(&[]).unwrap(), original);
        for id in [
            ParameterId::new(1),
            ParameterId::new(2),
            ParameterId::new(u16::MAX),
        ] {
            assert_eq!(changed.initial_value(id), None);
            assert!(
                matches!(changed.clone().with_initial_values(&[(ParameterId::FIRST,value(0.5)),(id,value(0.5))]),Err(ScriptInitialValueError::Inactive {node:SCRIPT,parameter}) if parameter==id)
            );
        }
        assert!(matches!(
            changed.clone().with_initial_values(&[
                (ParameterId::FIRST, value(0.5)),
                (ParameterId::FIRST, value(0.5))
            ]),
            Err(ScriptInitialValueError::Duplicate {
                node: SCRIPT,
                parameter: ParameterId::FIRST
            })
        ));
        for bad in [-0.25, 1.25] {
            assert!(matches!(
                changed
                    .clone()
                    .with_initial_values(&[(ParameterId::FIRST, value(bad))]),
                Err(ScriptInitialValueError::OutsideRange {
                    node: SCRIPT,
                    parameter: ParameterId::FIRST
                })
            ));
        }
        for boundary in [0.0, 1.0] {
            assert_eq!(
                changed
                    .clone()
                    .with_initial_values(&[(ParameterId::FIRST, value(boundary))])
                    .unwrap()
                    .initial_value(ParameterId::FIRST)
                    .unwrap()
                    .value()
                    .as_f32(),
                boundary
            );
        }
        assert_eq!(
            changed
                .initial_value(ParameterId::FIRST)
                .unwrap()
                .value()
                .as_f32(),
            0.75
        );
    }
}

#[test]
fn sparse_replacement_reaches_control_and_both_audio_layouts_under_every_partition() {
    for mode in MODES {
        let original = program(mode, true);
        let first = original
            .clone()
            .with_initial_values(&[(ParameterId::FIRST, value(0.75))])
            .unwrap();
        let replaced = first
            .clone()
            .with_initial_values(&[(ParameterId::new(1), value(0.875))])
            .unwrap();
        assert_eq!(
            replaced
                .initial_value(ParameterId::FIRST)
                .unwrap()
                .value()
                .as_f32(),
            0.25
        );
        for (program, want) in [(original, 0.75), (first, 1.25), (replaced, 1.125)] {
            let plan = common::admit(
                &graph(program, mode),
                common::profile(FRAMES as u64, mode.layout()),
            );
            let want = expected(mode.layout(), want);
            assert_eq!(render(&plan, &[FRAMES]), want);
            assert_eq!(render(&plan, &[7, 59, 1, 128, 317]), want);
            assert_eq!(render(&plan, &vec![1; FRAMES]), want);
        }
    }
}

#[test]
fn initial_values_change_no_prepared_resource_charge() {
    for mode in MODES {
        let original = program(mode, false);
        let changed = original
            .clone()
            .with_initial_values(&[(ParameterId::FIRST, value(0.75))])
            .unwrap();
        let config = RenderConfig::new(common::profile(FRAMES as u64, mode.layout()));
        let before = compile(&graph(original, mode), &config);
        let after = compile(&graph(changed, mode), &config);
        assert!(before.plan().is_ok());
        assert!(after.plan().is_ok());
        assert_eq!(before.report(), after.report());
    }
}

#[test]
fn retained_parameter_ids_select_values_after_declaration_reordering() {
    for mode in MODES {
        let mut identity = identity();
        let mut source = "param other = 0.5 [0, 1]\nparam knob = 0.25 [0, 1]\n".to_owned();
        match mode {
            Mode::Stereo => {
                source.push_str("out.left = knob + 0.25 * other\nout.right = knob + 0.25 * other")
            }
            Mode::Control | Mode::Mono => source.push_str("out = knob + 0.25 * other"),
        }
        let rate = common::rate(48_000.0);
        let program = match mode {
            Mode::Control => identity.compile_control(&source, rate, &[]),
            Mode::Mono | Mode::Stereo => identity.compile_audio(&source, rate, mode.layout(), &[]),
        }
        .unwrap();
        assert_eq!(program.parameters()[0].id, ParameterId::new(1));
        assert_eq!(program.parameters()[1].id, ParameterId::FIRST);
        let changed = program
            .with_initial_values(&[
                (ParameterId::FIRST, value(0.75)),
                (ParameterId::new(1), value(0.375)),
            ])
            .unwrap();
        let plan = common::admit(
            &graph(changed, mode),
            common::profile(FRAMES as u64, mode.layout()),
        );
        assert_eq!(
            render(&plan, &[7, 59, 1, 128, 317]),
            expected(mode.layout(), 0.84375)
        );
    }
}

#[test]
fn explicit_parameter_layers_start_from_the_selected_initial_base() {
    for mode in MODES {
        for read in [
            ParameterRead::Base,
            ParameterRead::Automated,
            ParameterRead::PreviousResolved,
        ] {
            let primary = program(mode, false)
                .with_initial_values(&[(ParameterId::FIRST, value(0.75))])
                .unwrap();
            let observer = NodeId::new(11);
            let mut identity =
                ScriptIdentity::new(observer, ScriptStateId::new(1), ProjectSeed::new(2));
            let observed = identity
                .compile_control(
                    "src x = scr-1.knob\nout = x",
                    common::rate(48_000.0),
                    &[ScriptBinding {
                        input: perty_script::compile::SourceInput::Module {
                            module: "scr".into(),
                            instance: 1,
                            member: "knob".into(),
                        },
                        source: ScriptSource::Parameter {
                            node: SCRIPT,
                            parameter: ParameterId::FIRST,
                            read,
                        },
                    }],
                )
                .unwrap();
            let ir = GraphIr::builder()
                .script(primary, ExecutionScope::Global)
                .script(observed, ExecutionScope::Global)
                .node(
                    ONE,
                    IrNodeKind::Constant {
                        level: Amplitude::UNITY,
                    },
                    ExecutionScope::Global,
                )
                .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Global)
                .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (ONE, PortId::FIRST),
                    (AMP, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (observer, PortId::FIRST),
                    (AMP, AMPLIFIER_CONTROL),
                    SignalDomain::Control,
                )
                .connect(
                    (AMP, PortId::FIRST),
                    (OUTPUT, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .build()
                .unwrap();
            let plan = common::admit(&ir, common::profile(FRAMES as u64, ChannelLayout::Mono));
            assert_eq!(
                render(&plan, &[FRAMES]),
                expected(ChannelLayout::Mono, 0.75)
            );
        }
    }
}
