//! Saved native LFO sources and layer selection.
use super::*;
use perty_core::modulation::LfoWaveform;

#[test]
fn saved_layer_selection_survives_actual_automation_with_previous_quantum_timing() {
    use perty_engine::{
        schedule::{CompiledPayload, PlanEvent},
        time::PlanPosition,
    };
    for layer in [
        ModulationParameterLayer::Base,
        ModulationParameterLayer::Automated,
        ModulationParameterLayer::PreviousResolved,
    ] {
        let (f, (source, sink)) = fixture_with(|batch| {
            let graph = mint(batch);
            let source = mint(batch);
            let sink = mint(batch);
            let source_definition = definition(
                batch,
                ScriptDomain::AudioMono,
                "param knob = 0.125 [0,1]\nout = knob",
                &["retired", "knob"],
                &[(1, 0.375)],
                vec![],
            );
            let sink_definition = definition(
                batch,
                ScriptDomain::AudioMono,
                "src p = alias.out\nout = p",
                &[],
                &[],
                vec![row("alias", parameter(source, layer))],
            );
            (
                GraphDefinition {
                    id: graph,
                    nodes: vec![node(sink, sink_definition), node(source, source_definition)],
                    edges: vec![],
                    output: Some(GraphEndpoint {
                        node: sink,
                        port: port("out"),
                    }),
                },
                (source, sink),
            )
        });
        let document = reload(&f, f.document.candidate());
        let result = prepare(
            &document,
            f.graph,
            &[(sink, CoreNode::new(30)), (source, CoreNode::new(10))],
            CoreNode::new(44),
            profile(48_000.0, ChannelLayout::Mono),
        )
        .unwrap();
        let events = [PlanEvent::new(
            PlanPosition::new(64),
            CompiledPayload::SetParameter {
                slot: result
                    .plan
                    .resolve_parameter(CoreNode::new(10), ParameterId::new(1))
                    .unwrap(),
                value: ParameterValue::new(0.75).unwrap(),
            },
        )];
        let expected: Vec<_> = (0..256)
            .map(|frame| {
                if frame < 64 {
                    return 0_u32;
                }
                let changed = match layer {
                    ModulationParameterLayer::Base => false,
                    ModulationParameterLayer::Automated => frame >= 128,
                    ModulationParameterLayer::PreviousResolved => frame >= 192,
                };
                if changed {
                    0.75_f32.to_bits()
                } else {
                    0.375_f32.to_bits()
                }
            })
            .collect();
        for blocks in [vec![256], vec![7, 59, 1, 128, 61], vec![1; 256]] {
            assert_eq!(
                render_events(&result.plan, &events, &blocks),
                expected,
                "{layer:?}"
            );
        }
    }
}

fn lfo_definition() -> perty_project::native::LfoDefinition {
    use perty_project::native::{AuthoredBeatDivision, PhaseCycle};
    perty_project::native::LfoDefinition {
        waveform: LfoWaveform::Square,
        rate: ModulationRate::try_from(Hertz::new(375.0).unwrap()).unwrap(),
        depth: UnitValue::try_from(0.25).unwrap(),
        phase: PhaseCycle::try_from(0.125).unwrap(),
        tempo_sync: false,
        sync_division: AuthoredBeatDivision::try_from(0.25).unwrap(),
        retrigger: false,
        seed: perty_project::native::GateSeed::new(42),
    }
}
fn native_target(node: NodeId, name: &str, layer: ModulationParameterLayer) -> ScriptBindingTarget {
    ScriptBindingTarget::Parameter {
        address: ScriptParameterAddress::Native {
            node,
            parameter: ParameterKey::try_from(name.to_owned()).unwrap(),
        },
        layer,
        representation: ScriptParameterRepresentation::Physical,
    }
}
fn lfo_fixture(
    lfo: perty_project::native::LfoDefinition,
    source: &str,
    layer: ModulationParameterLayer,
) -> (Fixture, (NodeId, NodeId)) {
    fixture_with(|batch| {
        let graph = mint(batch);
        let native = mint(batch);
        let sink = mint(batch);
        let script = definition(
            batch,
            ScriptDomain::AudioMono,
            source,
            &[],
            &[],
            vec![
                row(
                    "wave",
                    ScriptBindingTarget::Signal {
                        node: native,
                        port: port("out"),
                    },
                ),
                row("speed", native_target(native, "rate", layer)),
                row("peak", native_target(native, "depth", layer)),
            ],
        );
        (
            GraphDefinition {
                id: graph,
                nodes: vec![
                    node(sink, script),
                    GraphNode {
                        id: native,
                        description: "Same display label".to_owned(),
                        definition: NodeDefinition::Lfo(lfo),
                    },
                ],
                edges: vec![],
                output: Some(GraphEndpoint {
                    node: sink,
                    port: port("out"),
                }),
            },
            (native, sink),
        )
    })
}
#[test]
fn saved_native_lfo_shapes_phase_depth_and_rate_survive_reload_address_order_and_callbacks() {
    for shape in [
        LfoWaveform::Sine,
        LfoWaveform::Triangle,
        LfoWaveform::Sawtooth,
        LfoWaveform::Square,
    ] {
        let mut lfo = lfo_definition();
        lfo.waveform = shape;
        let (f, (native, sink)) = lfo_fixture(
            lfo,
            "src s = wave.out\nout = s",
            ModulationParameterLayer::Base,
        );
        for rate in [48_000.0, 96_000.0] {
            // The bridge adds one quantum. The native shape is sampled at
            // canonical phase + elapsed quantum time, independently of node order.
            let expected: Vec<_> = (0..256_u16)
                .map(|frame| {
                    if frame < 64 {
                        return 0_u32;
                    }
                    let elapsed = f64::from((frame - 64) / 64) * 64.0 / f64::from(rate);
                    let phase = (0.125 + 375.0 * elapsed).fract();
                    let raw = match shape {
                        LfoWaveform::Sine => (std::f64::consts::TAU * phase).sin(),
                        LfoWaveform::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
                        LfoWaveform::Sawtooth => 2.0 * phase - 1.0,
                        LfoWaveform::Square => {
                            if phase < 0.5 {
                                1.0
                            } else {
                                -1.0
                            }
                        }
                        LfoWaveform::SampleAndHold | LfoWaveform::SmoothRandom => unreachable!(),
                    };
                    // A bounded waveform times a unit depth fits binary32.
                    #[allow(clippy::cast_possible_truncation)]
                    let sample = (raw * 0.25) as f32;
                    sample.to_bits()
                })
                .collect();
            let mut reference = None;
            for reverse in [false, true] {
                let mut candidate = f.document.candidate();
                if reverse {
                    graph_mut(&mut candidate, f.graph).nodes.reverse();
                }
                let document = reload(&f, candidate);
                let before = serde_json::to_vec(&document).unwrap();
                for [n, s] in [[10, 20], [u32::MAX, 0]] {
                    let result = prepare(
                        &document,
                        f.graph,
                        &[(native, CoreNode::new(n)), (sink, CoreNode::new(s))],
                        CoreNode::new(44),
                        profile(rate, ChannelLayout::Mono),
                    )
                    .unwrap();
                    // Analytic sine/phase arithmetic may differ by a final rounding bit.
                    let actual = render(&result.plan, &[256]);
                    assert_eq!(actual.len(), expected.len());
                    for (actual, expected) in actual.iter().zip(&expected) {
                        assert!(
                            (f32::from_bits(*actual) - f32::from_bits(*expected)).abs() <= 1e-6,
                            "{shape:?} at {rate}: {actual:?} versus {expected:?}"
                        );
                    }
                    if let Some(reference) = &reference {
                        assert_eq!(&actual, reference);
                    } else {
                        reference = Some(actual.clone());
                    }
                    partitions(&result.plan, &actual);
                }
                assert_eq!(serde_json::to_vec(&document).unwrap(), before);
            }
        }
    }
}
#[test]
fn saved_native_static_keys_use_authored_bases_and_preserve_all_three_automation_layers() {
    use perty_engine::{
        schedule::{CompiledPayload, PlanEvent},
        time::PlanPosition,
    };
    for layer in [
        ModulationParameterLayer::Base,
        ModulationParameterLayer::Automated,
        ModulationParameterLayer::PreviousResolved,
    ] {
        let (f, (native, sink)) = lfo_fixture(
            lfo_definition(),
            "src r = speed.out\nsrc d = peak.out\nout = r / 1000 + d",
            layer,
        );
        let document = reload(&f, f.document.candidate());
        for rate in [48_000.0, 96_000.0] {
            let result = prepare(
                &document,
                f.graph,
                &[(native, CoreNode::new(u32::MAX)), (sink, CoreNode::new(0))],
                CoreNode::new(44),
                profile(rate, ChannelLayout::Mono),
            )
            .unwrap();
            let events = [PlanEvent::new(
                PlanPosition::new(64),
                CompiledPayload::SetParameter {
                    slot: result
                        .plan
                        .resolve_parameter(CoreNode::new(u32::MAX), lfo_setting("depth").unwrap())
                        .unwrap(),
                    value: ParameterValue::new(0.75).unwrap(),
                },
            )];
            let expected: Vec<_> = (0..256)
                .map(|frame| {
                    if frame < 64 {
                        return 0_u32;
                    }
                    let changed = match layer {
                        ModulationParameterLayer::Base => false,
                        ModulationParameterLayer::Automated => frame >= 128,
                        ModulationParameterLayer::PreviousResolved => frame >= 192,
                    };
                    if changed {
                        1.125_f32.to_bits()
                    } else {
                        0.625_f32.to_bits()
                    }
                })
                .collect();
            for blocks in [vec![256], vec![7, 59, 1, 128, 61], vec![1; 256]] {
                assert_eq!(
                    render_events(&result.plan, &events, &blocks),
                    expected,
                    "{layer:?}"
                );
            }
        }
    }
}
#[test]
fn saved_native_invalid_keys_ports_and_domains_keep_exact_reasons_owners_and_active_spans() {
    let (f, (native, sink)) = lfo_fixture(
        lfo_definition(),
        "src s = wave.out\nout = s",
        ModulationParameterLayer::Base,
    );
    for (target, expected) in [
        (
            native_target(native, "missing", ModulationParameterLayer::Base),
            "unqualified native parameter key ParameterKey(\"missing\")",
        ),
        (
            native_target(native, "phase", ModulationParameterLayer::Base),
            "unqualified native parameter key ParameterKey(\"phase\")",
        ),
        (
            ScriptBindingTarget::Signal {
                node: native,
                port: port("missing"),
            },
            "unqualified Script output key",
        ),
        (
            ScriptBindingTarget::AudioSignal {
                node: native,
                port: port("out"),
                layout: ScriptAudioLayout::Mono,
                channel: ScriptAudioChannel::Mono,
            },
            "must output Audio/Mono",
        ),
    ] {
        for active in [false, true] {
            let alias = if active { "wave" } else { "unused" };
            let mut candidate = f.document.candidate();
            change_script(&mut candidate, f.graph, sink, |old| {
                let mut rows: Vec<_> = old
                    .bindings()
                    .rows()
                    .iter()
                    .filter(|row| row.selector.module().as_str() != alias)
                    .cloned()
                    .collect();
                rows.push(row(alias, target.clone()));
                old.clone()
                    .with_bindings(ScriptBindingTable::new(rows).unwrap())
            });
            let document = reload(&f, candidate);
            let error = prepare(
                &document,
                f.graph,
                &[(native, CoreNode::new(10)), (sink, CoreNode::new(20))],
                CoreNode::new(44),
                profile(48_000.0, ChannelLayout::Mono),
            )
            .unwrap_err();
            assert!(
                matches!(&error, Fault::Node { owner, span, reason }
                if owner.node() == sink && span.is_some() == active
                && reason.contains(alias) && reason.contains(expected)),
                "{error:?}"
            );
            if let Fault::Node {
                span: Some(span), ..
            } = error
            {
                assert!(span.end > span.start);
            }
        }
    }
}
#[test]
fn saved_native_zero_rate_freezes_the_authored_phase_without_v1_minimum_substitution() {
    let mut lfo = lfo_definition();
    lfo.waveform = LfoWaveform::Sawtooth;
    lfo.rate = ModulationRate::try_from(Hertz::new(0.0).unwrap()).unwrap();
    let (f, (native, sink)) = lfo_fixture(
        lfo,
        "src s = wave.out\nout = s",
        ModulationParameterLayer::Base,
    );
    let document = reload(&f, f.document.candidate());
    for rate in [48_000.0, 96_000.0] {
        let result = prepare(
            &document,
            f.graph,
            &[(native, CoreNode::new(10)), (sink, CoreNode::new(20))],
            CoreNode::new(44),
            profile(rate, ChannelLayout::Mono),
        )
        .unwrap();
        let expected: Vec<_> = (0..256)
            .map(|frame| {
                if frame < 64 {
                    0_u32
                } else {
                    (-0.1875_f32).to_bits()
                }
            })
            .collect();
        partitions(&result.plan, &expected);
    }
}
#[test]
fn saved_native_lfo_unqualified_modes_refuse_with_native_owner_even_when_unused() {
    for mode in 0..4 {
        let mut lfo = lfo_definition();
        let reason = match mode {
            0 => {
                lfo.tempo_sync = true;
                "tempo-synced"
            }
            1 => {
                lfo.retrigger = true;
                "retrigger-enabled"
            }
            2 => {
                lfo.waveform = LfoWaveform::SampleAndHold;
                "random LFO seed"
            }
            _ => {
                lfo.waveform = LfoWaveform::SmoothRandom;
                "random LFO seed"
            }
        };
        let (f, (native, sink)) = lfo_fixture(lfo, "out = 0.375", ModulationParameterLayer::Base);
        let error = prepare(
            &f.document,
            f.graph,
            &[(native, CoreNode::new(10)), (sink, CoreNode::new(20))],
            CoreNode::new(44),
            profile(48_000.0, ChannelLayout::Mono),
        )
        .unwrap_err();
        assert!(
            matches!(error, Fault::Node { owner, span: None, reason: actual } if owner.node() == native && actual.contains(reason))
        );
    }
}
