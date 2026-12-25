//! The resolver sees exactly the compilation that becomes executable.
mod common;

use perty_engine::{
    ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain},
    node::AMPLIFIER_CONTROL,
    offline::render_offline,
    quantities::{Amplitude, ChannelLayout, ParameterValue},
    script::{
        CanonicalScriptIdentity, PreparedScriptSource, ProjectSeed, ScriptBinding, ScriptDomain,
        ScriptIdentity, ScriptProgram, ScriptSource, ScriptStateId,
    },
    time::{FrameCount, PlanPosition},
};
use perty_script::compile::SourceInput;

fn identity() -> ScriptIdentity {
    ScriptIdentity::new(
        NodeId::new(10),
        ScriptStateId::new(11),
        ProjectSeed::new(12),
    )
}
fn binding(input: &SourceInput) -> ScriptBinding {
    ScriptBinding {
        input: input.clone(),
        source: ScriptSource::Constant(ParameterValue::new(0.25).unwrap()),
    }
}
fn module() -> SourceInput {
    SourceInput::Module {
        module: "lfo".to_owned(),
        instance: 1,
        member: "out".to_owned(),
    }
}

#[test]
fn actual_inputs_and_spans_remain_attached_to_owned_source_until_binding() {
    let mut text =
        "src active = lfo.out\nsrc unused = ghost.out\nparam p = 0.125 [0,1]\nout = active + p"
            .to_owned();
    let original = text.clone();
    let prepared = PreparedScriptSource::control(&text, common::rate(48_000.0)).unwrap();
    text.clear();
    text.push_str("out = 999");
    assert_eq!(prepared.source(), original);
    assert_eq!(prepared.domain(), ScriptDomain::Control);
    assert_eq!(prepared.sample_rate(), common::rate(48_000.0));
    let active = module();
    assert!(prepared.inputs().contains(&active));
    let span = prepared.input_span(&active).unwrap();
    assert_eq!(
        &prepared.source()
            [usize::try_from(span.start).unwrap()..usize::try_from(span.end).unwrap()],
        "lfo.out"
    );
    let foreign = SourceInput::Module {
        module: "ghost".to_owned(),
        instance: 1,
        member: "out".to_owned(),
    };
    assert!(!prepared.inputs().contains(&foreign));
    assert!(prepared.input_span(&foreign).is_none());
    let mut identity = identity();
    let before = identity.clone();
    let error = prepared.clone().bind(&mut identity, &[]).unwrap_err();
    assert!(
        error
            .iter()
            .any(|diagnostic| diagnostic.span == span && diagnostic.message.contains("unbound"))
    );
    assert_eq!(identity, before);
    let program = prepared.bind(&mut identity, &[binding(&active)]).unwrap();
    assert_eq!(program.source(), original);
    assert_eq!(program.parameters().len(), 1);
    assert_eq!(identity.parameter_history().entries().count(), 1);
}

#[test]
fn direct_and_prepared_paths_preserve_complete_program_and_identity_across_rates_and_domains() {
    for hz in [48_000.0, 96_000.0] {
        let rate = common::rate(hz);
        for domain in [
            ScriptDomain::Control,
            ScriptDomain::Audio(ChannelLayout::Mono),
            ScriptDomain::Audio(ChannelLayout::Stereo),
        ] {
            let out = if domain == ScriptDomain::Audio(ChannelLayout::Stereo) {
                "out.left = lag(external, 0.005) + p\nout.right = external - p"
            } else {
                "out = lag(external, 0.005) + p"
            };
            let source = format!("src external = lfo.out\nparam p = 0.125 [0,1]\n{out}");
            let mut direct = identity();
            let mut split = identity();
            let bindings = [binding(&module())];
            let (expected, prepared) = match domain {
                ScriptDomain::Control => (
                    direct.compile_control(&source, rate, &bindings).unwrap(),
                    PreparedScriptSource::control(&source, rate).unwrap(),
                ),
                ScriptDomain::Audio(layout) => (
                    direct
                        .compile_audio(&source, rate, layout, &bindings)
                        .unwrap(),
                    PreparedScriptSource::audio(&source, rate, layout).unwrap(),
                ),
                ScriptDomain::Note => unreachable!(),
            };
            let actual = prepared.bind(&mut split, &bindings).unwrap();
            assert_eq!(actual, expected);
            assert_eq!(split, direct);
        }
    }
}

#[test]
fn latent_layout_and_binding_errors_are_collected_without_consuming_identity() {
    let source = "src external = lfo.out\nparam p = 0.125 [0,1]\nout.left = external + p\nout.right = external - p";
    let prepared =
        PreparedScriptSource::audio(source, common::rate(48_000.0), ChannelLayout::Mono).unwrap();
    assert!(
        prepared
            .diagnostics()
            .iter()
            .any(perty_script::diag::Diagnostic::is_error)
    );
    let mut direct = identity();
    let mut split = identity();
    let before = split.clone();
    let old = direct
        .compile_audio(source, common::rate(48_000.0), ChannelLayout::Mono, &[])
        .unwrap_err();
    let errors = prepared.bind(&mut split, &[]).unwrap_err();
    assert_eq!(errors, old);
    assert!(
        errors
            .iter()
            .any(|diagnostic| diagnostic.message.contains("channel layout"))
    );
    assert!(
        errors
            .iter()
            .any(|diagnostic| diagnostic.message.contains("unbound"))
    );
    assert_eq!(split, before);
    assert_eq!(direct, before);
}

#[test]
fn canonical_binding_is_read_only_and_preparation_never_reserves_missing_knobs() {
    use perty_engine::logical::{LogicalNodeIdentity, ProjectNamespace};
    let canonical = CanonicalScriptIdentity::new(
        LogicalNodeIdentity::new(ProjectNamespace::from_bytes([7; 16]), 8).unwrap(),
        ScriptStateId::new(9),
    )
    .unwrap();
    let mut identity =
        ScriptIdentity::new_canonical(NodeId::new(10), canonical, ProjectSeed::new(11));
    let before = identity.clone();
    let prepared = PreparedScriptSource::control(
        "param unreserved = 0.5\nout = unreserved",
        common::rate(48_000.0),
    )
    .unwrap();
    assert_eq!(identity, before);
    let errors = prepared.bind(&mut identity, &[]).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|diagnostic| diagnostic.message.contains("no retained reservation"))
    );
    assert_eq!(identity, before);
}

fn render_program(program: ScriptProgram, layout: ChannelLayout, control: bool) -> Vec<f32> {
    let script = program.node();
    let one = NodeId::new(20);
    let amp = NodeId::new(30);
    let output = NodeId::new(100);
    let mut builder = GraphIr::builder()
        .script(program, ExecutionScope::Global)
        .node(output, IrNodeKind::Output, ExecutionScope::Global);
    if control {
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
    } else {
        builder = builder.connect(
            (script, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    let plan = common::admit(&builder.build().unwrap(), common::profile(512, layout));
    render_offline(plan, FrameCount::new(512), PlanPosition::ZERO, &[]).unwrap()
}

#[test]
fn prepared_control_and_audio_execute_the_same_bound_bytecode_with_asymmetric_stereo() {
    for domain in [
        ScriptDomain::Control,
        ScriptDomain::Audio(ChannelLayout::Mono),
        ScriptDomain::Audio(ChannelLayout::Stereo),
    ] {
        let (source, layout) = if domain == ScriptDomain::Audio(ChannelLayout::Stereo) {
            (
                "src external = lfo.out\nparam p = 0.125 [0,1]\nout.left = external + p\nout.right = external - p",
                ChannelLayout::Stereo,
            )
        } else {
            (
                "src external = lfo.out\nparam p = 0.125 [0,1]\nout = external + p",
                ChannelLayout::Mono,
            )
        };
        let prepared = match domain {
            ScriptDomain::Control => PreparedScriptSource::control(source, common::rate(48_000.0)),
            ScriptDomain::Audio(layout) => {
                PreparedScriptSource::audio(source, common::rate(48_000.0), layout)
            }
            ScriptDomain::Note => unreachable!(),
        }
        .unwrap();
        let bindings: Vec<_> = prepared
            .inputs()
            .iter()
            .filter(|input| matches!(input, SourceInput::Module { .. }))
            .map(binding)
            .collect();
        let program = prepared.bind(&mut identity(), &bindings).unwrap();
        let actual = render_program(program, layout, domain == ScriptDomain::Control);
        for frame in actual.chunks_exact(layout.channels()) {
            assert_eq!(frame[0].to_bits(), 0.375_f32.to_bits());
            if layout == ChannelLayout::Stereo {
                assert_eq!(frame[1].to_bits(), 0.125_f32.to_bits());
            }
        }
    }
}
