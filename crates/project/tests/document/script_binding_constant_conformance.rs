use perty_project::{script_bindings::*, values::ParameterKey};
use perty_script::compile::{CompileOptions, compile};

fn constant(module: &str, instance: u32, member: &str, value: f32) -> ScriptBinding {
    ScriptBinding {
        selector: ScriptModuleSelector::new(
            ParameterKey::try_from(module.to_owned()).unwrap(),
            ScriptModuleInstance::new(instance),
            ParameterKey::try_from(member.to_owned()).unwrap(),
        )
        .unwrap(),
        target: ScriptBindingTarget::Constant(ScriptBindingConstant::try_from(value).unwrap()),
    }
}
// Constant-only test adapter. Production providers for parameter/signal reads
// and intrinsic inputs remain unqualified; no unsupported source becomes zero.
fn constant_plan(
    table: &ScriptBindingTable,
    audio: bool,
    stereo: bool,
) -> perty_engine::plan::CompiledPlan {
    use perty_engine::{
        compile::{RenderConfig, compile as compile_ir},
        ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId as CoreNode, PortId, SignalDomain},
        node::AMPLIFIER_CONTROL,
        profile::HostProfile,
        quantities::{Amplitude, ChannelLayout, ParameterValue, SampleRate},
        script::{
            ProjectSeed, ScriptBinding as CoreBinding, ScriptIdentity, ScriptSource, ScriptStateId,
        },
        time::FrameCount,
    };
    let header =
        "src a = beta-17.out\nsrc b = beta-0.state\nsrc c = z.param\nsrc unused = ghost.out\n";
    let source = if stereo {
        format!("{header}out.left = a + b * 0.5 + c\nout.right = a - b * 0.5 + c")
    } else {
        format!("{header}out = a + b * 0.5 + c")
    };
    let (compiled, diagnostics) = compile(
        &source,
        &CompileOptions {
            audio_rate: audio,
            control_ports: !audio,
            ..CompileOptions::default()
        },
    );
    let inputs = compiled.unwrap_or_else(|| panic!("{diagnostics:?}")).inputs;
    let bindings: Vec<_> = table
        .resolve_compiled_modules(&inputs)
        .unwrap()
        .into_iter()
        .map(|row| {
            let ScriptBindingTarget::Constant(value) = row.target else {
                panic!("constant-only test adapter")
            };
            CoreBinding {
                input: row.input.clone(),
                source: ScriptSource::Constant(ParameterValue::new(value.as_f32()).unwrap()),
            }
        })
        .collect();
    let script = CoreNode::new(10);
    let one = CoreNode::new(20);
    let amp = CoreNode::new(30);
    let output = CoreNode::new(100);
    let rate = SampleRate::new(48_000.0).unwrap();
    let layout = if stereo {
        ChannelLayout::Stereo
    } else {
        ChannelLayout::Mono
    };
    let mut identity = ScriptIdentity::new(script, ScriptStateId::new(53), ProjectSeed::new(91));
    let program = if audio {
        identity.compile_audio(&source, rate, layout, &bindings)
    } else {
        identity.compile_control(&source, rate, &bindings)
    }
    .unwrap();
    let mut builder = GraphIr::builder()
        .script(program, ExecutionScope::Global)
        .node(output, IrNodeKind::Output, ExecutionScope::Global);
    if audio {
        builder = builder.connect(
            (script, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        );
    } else {
        builder = builder
            .node(
                one,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(amp, IrNodeKind::Amplifier, ExecutionScope::Global)
            .connect(
                (one, PortId::FIRST),
                (amp, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (script, PortId::FIRST),
                (amp, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (amp, PortId::FIRST),
                (output, PortId::FIRST),
                SignalDomain::Audio,
            );
    }
    let ir = builder.build().unwrap();
    let profile = HostProfile::harness(rate, FrameCount::new(512), layout).unwrap();
    compile_ir(&ir, &RenderConfig::new(profile))
        .into_plan()
        .unwrap()
}

#[test]
fn reloaded_bindings_reach_actual_core_control_mono_and_asymmetric_stereo_output() {
    use perty_engine::{
        render::{AudioBlockMut, Renderer, TimedEvents},
        stream::StreamControl,
        time::{PlanPosition, SampleTime, StreamAnchor},
    };
    let table = ScriptBindingTable::new(vec![
        constant("z", 1, "param", -0.28125),
        constant("beta", 0, "state", 0.375),
        constant("beta", 17, "out", 0.625),
    ])
    .unwrap();
    let table: ScriptBindingTable =
        serde_json::from_slice(&serde_json::to_vec(&table).unwrap()).unwrap();
    for (audio, stereo) in [(false, false), (true, false), (true, true)] {
        let plan = constant_plan(&table, audio, stereo);
        let layout = plan.channel_layout();
        let expected: Vec<_> = (0..512)
            .flat_map(|frame| {
                (0..layout.channels()).map(move |channel| {
                    if frame < 64 {
                        0.0_f32.to_bits()
                    } else if channel == 0 {
                        0.53125_f32.to_bits()
                    } else {
                        0.15625_f32.to_bits()
                    }
                })
            })
            .collect();
        for blocks in [vec![512], vec![7, 59, 1, 128, 317], vec![1; 512]] {
            let (_, mut renderer) = StreamControl::open(
                plan.clone(),
                StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
            )
            .unwrap();
            let mut actual = vec![];
            for frames in blocks {
                let mut buffer = vec![0.0; frames * layout.channels()];
                renderer
                    .render(
                        AudioBlockMut::new(&mut buffer, frames, layout).unwrap(),
                        TimedEvents::EMPTY,
                    )
                    .unwrap();
                actual.extend(buffer.into_iter().map(f32::to_bits));
            }
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn full_saved_root_and_child_bindings_reload_into_canonical_core_rendering() {
    use super::script_parameter_values_conformance::{Mode, admit, assert_render};
    use super::{compile_saved_script_probe, replace_script, saved_script_definition};
    use perty_project::scripts::{ScriptDefinition, ScriptDomain};
    let header =
        "src a = beta-17.out\nsrc b = beta-0.state\nsrc c = z.param\nsrc unused = ghost.out\n";
    let table = ScriptBindingTable::new(vec![
        constant("z", 1, "param", -0.28125),
        constant("beta", 0, "state", 0.375),
        constant("beta", 17, "out", 0.625),
    ])
    .unwrap();
    for mode in [Mode::Control, Mode::Mono, Mode::Stereo] {
        let f = super::script_binding_targets::binding_fixture();
        let mut candidate = f.document.candidate();
        let old = saved_script_definition(&candidate, f.root);
        let source = match mode {
            Mode::Control | Mode::Mono => format!("{header}out = a + b * 0.5 + c"),
            Mode::Stereo => {
                format!("{header}out.left = a + b * 0.5 + c\nout.right = a + b * 0.5 + c")
            }
        };
        let domain = match mode {
            Mode::Control => ScriptDomain::Control,
            Mode::Mono => ScriptDomain::AudioMono,
            Mode::Stereo => ScriptDomain::AudioStereo,
        };
        let changed = ScriptDefinition::new(
            domain,
            source.into(),
            old.state(),
            old.parameter_state().clone(),
            table.clone(),
        );
        replace_script(&mut candidate, f.root, changed);
        super::script_binding_targets::edit_child(&mut candidate, f.child, |old| {
            ScriptDefinition::new(
                ScriptDomain::Control,
                format!("{header}out = a + b * 0.5 + c").into(),
                old.state(),
                old.parameter_state().clone(),
                table.clone(),
            )
        });
        let document = candidate.validate(&f.assets).unwrap();
        let bytes = serde_json::to_vec(&document).unwrap();
        let document = serde_json::from_slice::<perty_project::document::ProjectCandidate>(&bytes)
            .unwrap()
            .validate(&f.assets)
            .unwrap();
        for (node, render_mode) in [(f.root, mode), (f.child, Mode::Control)] {
            let (_, program) =
                compile_saved_script_probe(&document, node, perty_engine::ir::NodeId::new(10))
                    .unwrap();
            assert_eq!(
                program.canonical_identity().unwrap().node().ordinal(),
                node.as_u64()
            );
            assert_render(&admit(program, render_mode).unwrap(), 0.53125);
            assert_eq!(
                saved_script_definition(document.data(), node).bindings(),
                &table
            );
        }
        assert_eq!(serde_json::to_vec(&document).unwrap(), bytes);
    }
}
