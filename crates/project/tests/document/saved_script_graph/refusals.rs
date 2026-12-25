//! Refused bindings, layouts and resources.
use super::*;

#[test]
fn compact_associations_must_be_exact_and_bijective_and_output_is_separate() {
    let (f, (control, audio, sink)) = full_fixture();
    let base = vec![
        (control, CoreNode::new(10)),
        (audio, CoreNode::new(20)),
        (sink, CoreNode::new(30)),
    ];
    let extra = f.document.data().master.effects.nodes[0].id;
    for (rows, output, message) in [
        (base[..2].to_vec(), CoreNode::new(44), "missing compact"),
        (
            [base.clone(), vec![(extra, CoreNode::new(40))]].concat(),
            CoreNode::new(44),
            "extra compact",
        ),
        (
            [base.clone(), vec![base[0]]].concat(),
            CoreNode::new(44),
            "duplicate canonical",
        ),
        (
            vec![base[0], (audio, CoreNode::new(10)), base[2]],
            CoreNode::new(44),
            "duplicate compact",
        ),
        (base.clone(), CoreNode::new(10), "renderer output collides"),
    ] {
        let error = prepare(
            &f.document,
            f.graph,
            &rows,
            output,
            profile(48_000.0, ChannelLayout::Stereo),
        )
        .unwrap_err();
        assert!(
            matches!(error, Fault::Graph { reason, .. } if reason.contains(message)),
            "{error:?}"
        );
    }
    assert!(matches!(
        prepare(
            &f.document,
            GraphId::try_from(u64::MAX).unwrap(),
            &base,
            CoreNode::new(44),
            profile(48_000.0, ChannelLayout::Stereo)
        ),
        Err(Fault::Graph {
            reason: "requested graph is not captured",
            ..
        })
    ));
}

#[test]
fn active_and_unused_bad_rows_and_missing_selectors_keep_owners_and_available_spans() {
    let (f, (control, audio, sink)) = full_fixture();
    let rows = [
        (control, CoreNode::new(10)),
        (audio, CoreNode::new(20)),
        (sink, CoreNode::new(30)),
    ];
    for (alias, unused) in [("left", false), ("future", true)] {
        let mut candidate = f.document.candidate();
        change_script(&mut candidate, f.graph, sink, |old| {
            let mut bindings: Vec<_> = old
                .bindings()
                .rows()
                .iter()
                .filter(|row| row.selector.module().as_str() != alias)
                .cloned()
                .collect();
            bindings.push(row(
                alias,
                ScriptBindingTarget::Signal {
                    node: control,
                    port: port("absent"),
                },
            ));
            old.clone()
                .with_bindings(ScriptBindingTable::new(bindings).unwrap())
        });
        let document = reload(&f, candidate);
        let error = prepare(
            &document,
            f.graph,
            &rows,
            CoreNode::new(44),
            profile(48_000.0, ChannelLayout::Stereo),
        )
        .unwrap_err();
        assert!(
            matches!(&error, Fault::Node { owner, span, reason } if owner.node() == sink && span.is_none() == unused && reason.contains(alias)),
            "{error:?}"
        );
    }
    let mut candidate = f.document.candidate();
    change_script(&mut candidate, f.graph, sink, |old| {
        old.clone().with_bindings(
            ScriptBindingTable::new(
                old.bindings()
                    .rows()
                    .iter()
                    .filter(|row| row.selector.module().as_str() != "pulse")
                    .cloned()
                    .collect(),
            )
            .unwrap(),
        )
    });
    let document = reload(&f, candidate);
    assert!(
        matches!(prepare(&document, f.graph, &rows, CoreNode::new(44), profile(48_000.0, ChannelLayout::Stereo)), Err(Fault::Node { owner, span: Some(span), .. }) if owner.node() == sink && span.start > 0 && span.end > span.start)
    );
}

#[test]
fn unqualified_intrinsics_native_nodes_normalization_and_cables_are_named_refusals() {
    for (domain, source) in [
        (ScriptDomain::AudioMono, "out = tempo"),
        (ScriptDomain::AudioMono, "out = in"),
        (ScriptDomain::Control, "out = in1"),
        (ScriptDomain::Control, "out = velocity"),
    ] {
        let (f, id) = single(domain, source);
        let error = prepare(
            &f.document,
            f.graph,
            &[(id, CoreNode::new(10))],
            CoreNode::new(44),
            profile(48_000.0, ChannelLayout::Mono),
        )
        .unwrap_err();
        assert!(
            matches!(error, Fault::Node { reason, .. } if reason.contains("intrinsic provider is unqualified"))
        );
    }
    let (f, id) = single(ScriptDomain::AudioMono, "out = 0.375");
    let mut candidate = f.document.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let native = amplifier(&mut batch);
    let native_id = native.id;
    graph_mut(&mut candidate, f.graph).nodes.push(native);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let document = reload(&f, candidate);
    assert!(
        matches!(prepare(&document, f.graph, &[(id, CoreNode::new(10)), (native_id, CoreNode::new(20))], CoreNode::new(44), profile(48_000.0, ChannelLayout::Mono)), Err(Fault::Node { reason, .. }) if reason.contains("amplifier execution is unqualified"))
    );
    let (f, (control, audio, sink)) = full_fixture();
    let mut candidate = f.document.candidate();
    change_script(&mut candidate, f.graph, sink, |old| {
        let mut rows = old.bindings().rows().to_vec();
        let target = &mut rows
            .iter_mut()
            .find(|row| row.selector.module().as_str() == "knob")
            .unwrap()
            .target;
        let ScriptBindingTarget::Parameter { representation, .. } = target else {
            panic!("parameter row")
        };
        *representation = ScriptParameterRepresentation::NormalizedDescriptor;
        old.clone()
            .with_bindings(ScriptBindingTable::new(rows).unwrap())
    });
    let document = reload(&f, candidate);
    assert!(
        matches!(prepare(&document, f.graph, &[(control, CoreNode::new(10)), (audio, CoreNode::new(20)), (sink, CoreNode::new(30))], CoreNode::new(44), profile(48_000.0, ChannelLayout::Stereo)), Err(Fault::Node { reason, .. }) if reason.contains("descriptor normalization is unqualified"))
    );
    let (f, id) = single(ScriptDomain::AudioMono, "out = 0.375");
    let mut candidate = f.document.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let edge = mint(&mut batch);
    graph_mut(&mut candidate, f.graph).edges.push(GraphEdge {
        id: edge,
        from: GraphEndpoint {
            node: id,
            port: port("out"),
        },
        to: GraphEndpoint {
            node: id,
            port: port("in1"),
        },
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let document = reload(&f, candidate);
    assert!(
        matches!(prepare(&document, f.graph, &[(id, CoreNode::new(10))], CoreNode::new(44), profile(48_000.0, ChannelLayout::Mono)), Err(Fault::Cable { edge: actual, .. }) if actual == edge)
    );
}

#[test]
fn output_absence_key_domain_layout_and_seed_fail_explicitly_while_empty_is_silent() {
    let (f, id) = single(
        ScriptDomain::AudioStereo,
        "out.left = 0.25\nout.right = -0.5",
    );
    assert!(matches!(
        prepare(
            &f.document,
            f.graph,
            &[(id, CoreNode::new(10))],
            CoreNode::new(44),
            profile(48_000.0, ChannelLayout::Mono)
        ),
        Err(Fault::Core { .. })
    ));
    for missing in [false, true] {
        let mut candidate = f.document.candidate();
        graph_mut(&mut candidate, f.graph).output = if missing {
            None
        } else {
            Some(GraphEndpoint {
                node: id,
                port: port("wrong"),
            })
        };
        let document = reload(&f, candidate);
        let error = prepare(
            &document,
            f.graph,
            &[(id, CoreNode::new(10))],
            CoreNode::new(44),
            profile(48_000.0, ChannelLayout::Stereo),
        )
        .unwrap_err();
        if missing {
            assert!(
                matches!(error, Fault::Graph { graph, reason: "nonempty graph has no explicit output" } if graph == f.graph)
            );
        } else {
            assert!(
                matches!(error, Fault::Node { owner, span: None, reason } if owner.node() == id && reason == "unqualified Script graph output key")
            );
        }
    }
    let mut candidate = f.document.candidate();
    candidate.seed = None;
    let document = reload(&f, candidate);
    assert!(matches!(
        prepare(
            &document,
            f.graph,
            &[(id, CoreNode::new(10))],
            CoreNode::new(44),
            profile(48_000.0, ChannelLayout::Stereo)
        ),
        Err(Fault::Preparation {
            error: SavedScriptProbeError::MissingSeed,
            ..
        })
    ));
    let (f, id) = single(ScriptDomain::Control, "out = 0.375");
    assert!(
        matches!(prepare(&f.document, f.graph, &[(id, CoreNode::new(10))], CoreNode::new(44), profile(48_000.0, ChannelLayout::Mono)), Err(Fault::Node { reason, .. }) if reason.contains("not audio"))
    );
    let (f, ()) = fixture_with(|batch| {
        (
            GraphDefinition {
                id: mint(batch),
                nodes: vec![],
                edges: vec![],
                output: None,
            },
            (),
        )
    });
    let plan = prepare(
        &f.document,
        f.graph,
        &[],
        CoreNode::new(44),
        profile(48_000.0, ChannelLayout::Stereo),
    )
    .unwrap();
    partitions(&plan.plan, &vec![0; 512]);
}

#[test]
fn actual_signal_cycles_and_actual_plan_resource_limits_keep_core_diagnostics_and_report() {
    use perty_engine::{
        diagnostics::CompileError,
        profile::{GraphLimits, RenderLimits},
        quantities::NodeCount,
        report::{ResourceAmount, ResourceField},
        script::ScriptBindingFault,
    };
    let (f, (control, audio, sink)) = full_fixture();
    let rows = [
        (control, CoreNode::new(10)),
        (audio, CoreNode::new(20)),
        (sink, CoreNode::new(30)),
    ];
    let mut candidate = f.document.candidate();
    change_script(&mut candidate, f.graph, control, |old| {
        ScriptDefinition::new(
            ScriptDomain::Control,
            "param knob = 0.125 [0,1]\nsrc self = alias.out\nout = self"
                .to_owned()
                .into(),
            old.state(),
            old.parameter_state().clone(),
            ScriptBindingTable::new(vec![row(
                "alias",
                ScriptBindingTarget::Signal {
                    node: control,
                    port: port("out"),
                },
            )])
            .unwrap(),
        )
    });
    let document = reload(&f, candidate);
    let error = prepare(
        &document,
        f.graph,
        &rows,
        CoreNode::new(44),
        profile(48_000.0, ChannelLayout::Stereo),
    )
    .unwrap_err();
    assert!(
        matches!(error, Fault::Core { error: CompileError::ScriptBinding { reason: ScriptBindingFault::Cycle { .. }, span, .. }, .. } if span.start > 0)
    );
    let baseline = profile(48_000.0, ChannelLayout::Stereo);
    let limits = baseline.limits();
    let graph = limits.graph();
    let limits = RenderLimits::new(
        limits.stream(),
        GraphLimits::new(
            NodeCount::limit(1).unwrap(),
            graph.max_edges(),
            graph.max_fan_out_per_port(),
            graph.max_mod_graph_nodes(),
            graph.max_note_graph_nodes(),
        )
        .unwrap(),
        limits.voices(),
        limits.events(),
        limits.observation(),
        limits.mixing(),
        limits.memory(),
        limits.script(),
        limits.recording(),
        limits.cost(),
    )
    .unwrap();
    let constrained = HostProfile::new(baseline.capabilities(), limits).unwrap();
    let error = prepare(&f.document, f.graph, &rows, CoreNode::new(44), constrained).unwrap_err();
    let Fault::Core {
        graph,
        error:
            CompileError::LimitExceeded {
                field: ResourceField::MaxNodes,
                requested: ResourceAmount::Nodes(count),
                ..
            },
        report,
        warnings,
    } = error
    else {
        panic!("{error:?}")
    };
    assert_eq!(graph, f.graph);
    assert_eq!(
        count.get(),
        4,
        "the final actual graph includes the renderer boundary"
    );
    assert_eq!(report.rows().len(), ResourceField::COUNT);
    assert!(warnings.source.is_empty());
    let warned: BTreeSet<_> = warnings
        .core
        .iter()
        .filter_map(|warning| {
            if let perty_engine::diagnostics::CompileWarning::AudioScriptWork { estimate } = warning
            {
                assert!(estimate.per_quantum.get() > estimate.warning_threshold.get());
                assert_eq!(estimate.voices.get(), 1);
                Some(estimate.node)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        warned,
        BTreeSet::from([CoreNode::new(20), CoreNode::new(30)])
    );
}
#[test]
fn retired_targets_and_active_values_outside_source_ranges_refuse_without_mutating_content() {
    let (f, (control, audio, sink)) = full_fixture();
    let rows = [
        (control, CoreNode::new(10)),
        (audio, CoreNode::new(20)),
        (sink, CoreNode::new(30)),
    ];
    for unused in [false, true] {
        let mut candidate = f.document.candidate();
        change_script(&mut candidate, f.graph, sink, |old| {
            let mut bindings = old.bindings().rows().to_vec();
            let retired = ScriptBindingTarget::Parameter {
                address: ScriptParameterAddress::Script {
                    node: control,
                    parameter: ScriptParameterId::new(0),
                },
                layer: ModulationParameterLayer::Base,
                representation: ScriptParameterRepresentation::Physical,
            };
            if unused {
                bindings.push(row("future", retired));
            } else {
                bindings
                    .iter_mut()
                    .find(|binding| binding.selector.module().as_str() == "knob")
                    .unwrap()
                    .target = retired;
            }
            old.clone()
                .with_bindings(ScriptBindingTable::new(bindings).unwrap())
        });
        let document = reload(&f, candidate);
        assert!(
            matches!(prepare(&document, f.graph, &rows, CoreNode::new(44), profile(48_000.0, ChannelLayout::Stereo)),
            Err(Fault::Node { owner, span, reason }) if owner.node() == sink && span.is_none() == unused && reason.contains("no addressable installed parameter"))
        );
    }
    let mut candidate = f.document.candidate();
    change_script(&mut candidate, f.graph, control, |old| {
        old.clone()
            .with_values(vec![ScriptStoredValue {
                id: ScriptParameterId::new(1),
                value: ScriptKnobValue::try_from(2.0).unwrap(),
            }])
            .unwrap()
    });
    let document = reload(&f, candidate);
    let before = serde_json::to_vec(&document).unwrap();
    assert!(
        matches!(prepare(&document, f.graph, &rows, CoreNode::new(44), profile(48_000.0, ChannelLayout::Stereo)),
        Err(Fault::Preparation { owner, error: SavedScriptProbeError::Initial(perty_engine::script::ScriptInitialValueError::OutsideRange { parameter, .. }) })
            if owner.node() == control && parameter == ParameterId::new(1))
    );
    assert_eq!(serde_json::to_vec(&document).unwrap(), before);
}
#[test]
fn every_ordered_owner_role_refuses_before_any_processing_order_can_be_dropped() {
    let (f, _) = full_fixture();
    let data = f.document.data();
    let ordered: Vec<_> = data
        .instruments
        .iter()
        .map(|instance| &instance.channel.inserts)
        .chain([&data.master.effects])
        .chain(data.returns.iter().map(|bus| &bus.effects))
        .collect();
    let mut roles = Vec::new();
    for graph in ordered {
        let capture = f.document.dsp_graph_capture(graph.id).unwrap();
        assert!(capture.processing_order().is_some());
        let mut next = 100_u32;
        let rows: Vec<_> = graph
            .nodes
            .iter()
            .map(|node| {
                let address = CoreNode::new(next);
                next += 17;
                (node.id, address)
            })
            .collect();
        let error = prepare(
            &f.document,
            graph.id,
            &rows,
            CoreNode::new(99),
            profile(48_000.0, ChannelLayout::Stereo),
        )
        .unwrap_err();
        assert!(
            matches!(error, Fault::Ordered { graph: id, role } if id == graph.id && role == capture.role())
        );
        roles.push(capture.role());
    }
    for role in [
        DspGraphRole::Channel,
        DspGraphRole::Master,
        DspGraphRole::Return,
    ] {
        assert!(roles.contains(&role));
    }
    assert!(!roles.contains(&DspGraphRole::Patch));
}

#[test]
fn unused_valid_output_keys_still_check_actual_signal_domain_and_audio_layout() {
    let (f, (control, audio, sink)) = full_fixture();
    let rows = [
        (control, CoreNode::new(10)),
        (audio, CoreNode::new(20)),
        (sink, CoreNode::new(30)),
    ];
    for target in [
        ScriptBindingTarget::Signal {
            node: audio,
            port: port("out"),
        },
        ScriptBindingTarget::AudioSignal {
            node: control,
            port: port("out"),
            layout: ScriptAudioLayout::Mono,
            channel: ScriptAudioChannel::Mono,
        },
        ScriptBindingTarget::AudioSignal {
            node: audio,
            port: port("out"),
            layout: ScriptAudioLayout::Mono,
            channel: ScriptAudioChannel::Mono,
        },
    ] {
        let mut candidate = f.document.candidate();
        change_script(&mut candidate, f.graph, sink, |old| {
            let mut bindings = old.bindings().rows().to_vec();
            bindings.push(row("future", target));
            old.clone()
                .with_bindings(ScriptBindingTable::new(bindings).unwrap())
        });
        let document = reload(&f, candidate);
        assert!(
            matches!(prepare(&document, f.graph, &rows, CoreNode::new(44), profile(48_000.0, ChannelLayout::Stereo)),
            Err(Fault::Node { owner, span: None, reason }) if owner.node() == sink && reason.contains("must output") && reason.contains("future"))
        );
    }
}
