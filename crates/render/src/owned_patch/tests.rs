use super::*;

#[test]
fn audition_omits_exactly_the_track_stage() {
    use crate::tests::owned_patch_cases::{capture, fixture, limits, profile};
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let instance = &snapshot.document().data().instruments[0];
    let track = bind_instance(&snapshot, instance.id).unwrap();
    let preview = GraphRoute::Audition(instance);
    let lower = |route| lower_graph_ir(&snapshot, route, profile(), &limits()).unwrap();
    let full = lower(GraphRoute::Arrangement(&track));
    let live = lower(preview);
    assert_eq!(live.ir.voice_instances(), preview.voices());
    assert_eq!(live.ir.nodes().len() + 1, full.ir.nodes().len());
    assert_eq!(live.ir.edges().len() + 1, full.ir.edges().len());
}

#[test]
fn direct_cable_checks_agree_with_native_compilation() {
    use crate::tests::owned_patch_cases::{capture, fixture, limits, profile, requests};
    use perty_project::{
        authoring::{AllocationAuthority, presentation::oscillator_preset},
        graph::{GraphEdge, GraphEndpoint, GraphNode},
    };

    for port in ["fm", "pm", "pwm", "cross_mod", "in_l", "pan_cv"] {
        let (mut data, assets) = fixture();
        let authority = AllocationAuthority::open(data.allocation.clone());
        let mut batch = authority.begin();
        let graph = &mut data.instruments[0].patch.graph;
        let sampler = graph.edges[0].from.clone();
        let envelope = graph.edges[1].from.clone();
        let amp = graph.edges[0].to.node;
        let endpoint = |node, port: &str| GraphEndpoint {
            node,
            port: port.to_owned().try_into().unwrap(),
        };
        let allowed = !matches!(port, "in_l" | "pan_cv");
        if allowed {
            let osc = batch.allocate().unwrap();
            graph.nodes.push(GraphNode {
                id: osc,
                description: String::new(),
                definition: NodeDefinition::Oscillator(oscillator_preset().unwrap()),
            });
            graph.edges[0].from = endpoint(osc, "out");
            for from in [envelope, sampler] {
                let to = endpoint(osc, port);
                assert!(VoiceCables::new(graph).compatible(&from, &to));
                graph.edges.push(GraphEdge {
                    id: batch.allocate().unwrap(),
                    from,
                    to,
                });
            }
        } else {
            // Mono and stereo audio cannot coexist on this amplifier.
            // Pan CV is declared but has no direct engine inlet.
            let from = if port == "in_l" { sampler } else { envelope };
            let to = endpoint(amp, port);
            assert!(!VoiceCables::new(graph).compatible(&from, &to));
            graph.edges.push(GraphEdge {
                id: batch.allocate().unwrap(),
                from,
                to,
            });
        }
        data.allocation = batch.candidate_snapshot(&authority).unwrap();
        let snapshot = capture(data, assets);
        let result = compile(&snapshot, &requests(&snapshot), profile(), limits());
        if allowed {
            result.unwrap();
        } else {
            let reason = if port == "in_l" {
                "mixed mono and stereo amplifier inputs"
            } else {
                "target port/domain"
            };
            assert!(matches!(result,Err(Fault::Unsupported{field,..}) if field==reason));
        }
    }
}

#[test]
fn instrument_destinations_agree_with_native_insert_lowering() {
    use perty_project::authoring::{operations::InstrumentGraph, presentation};
    use perty_project::test_fixtures::module_cases;
    let (data, assets) = crate::tests::owned_patch_cases::fixture();
    let mut registry = perty_project::authoring::revision::OpenInstanceRegistry::new(
        perty_project::authoring::revision::OpenInstanceCount::new(1),
    );
    let owner = registry
        .open_with(data.clone(), assets, |bytes| {
            bytes.fill(7);
            Ok(())
        })
        .unwrap();
    let snapshot = owner.snapshot();
    let host = HostProfile::harness(
        perty_engine::quantities::SampleRate::DVD_QUALITY,
        perty_engine::time::FrameCount::new(64),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let mut bank = SamplerResourceBank::new(&snapshot, PreparedBytes::measured(1024));
    let mut node = data.instruments[0].patch.graph.nodes[0].clone();
    let mut checked = std::collections::BTreeSet::new();
    for (kind, saved) in module_cases::serialized_cases() {
        let variant = saved.as_object().unwrap().keys().next().unwrap().as_str();
        checked.insert(variant.to_owned());
        node.definition = module_cases::defaulted(&kind, &saved);
        let placement = presentation::module(variant).unwrap().instrument_graph;
        match effects::kind(&node, &mut bank, host) {
            Ok(_) => {
                assert_eq!(placement, Some(InstrumentGraph::Channel), "{variant}");
                assert!(
                    matches!(
                        simple_kind(&node),
                        Err(Fault::Unsupported {
                            field: "node kind",
                            ..
                        })
                    ),
                    "{variant}"
                );
            }
            Err(Fault::Unsupported {
                field: "effect node kind",
                ..
            }) => {
                assert_eq!(placement, Some(InstrumentGraph::Patch), "{variant}");
                // A matrix owns routes, not an executable voice node. Sampler
                // and Script use their own lowering after simple dispatch.
                if !matches!(node.definition, NodeDefinition::ModMatrix(_)) {
                    let simple = simple_kind(&node).unwrap_or_else(|e| panic!("{variant}: {e:?}"));
                    assert_eq!(
                        simple.is_none(),
                        matches!(
                            node.definition,
                            NodeDefinition::Script(_) | NodeDefinition::Sampler(_)
                        ),
                        "{variant}"
                    );
                }
            }
            Err(error) => panic!("{variant}: {error:?}"),
        }
    }
    for module in presentation::modules() {
        assert!(checked.contains(module.variant), "{}", module.variant);
    }
    for module in presentation::note_grid::MODULES
        .iter()
        .chain(presentation::mod_grid::MODULES)
    {
        assert_eq!(module.instrument_graph, None);
    }
}

#[test]
fn script_field_offers_resolve_to_the_expected_core_parameters() {
    use perty_project::{
        authoring::parameter_domains,
        mod_matrix::ModulationParameterLayer,
        script_bindings::{
            ScriptBindingTarget, ScriptParameterAddress, ScriptParameterRepresentation,
        },
        values::ParameterKey,
    };
    let (data, _) = crate::tests::owned_patch_cases::fixture();
    let mut graph = data.instruments[0].patch.graph.clone();
    let cases = perty_project::test_fixtures::module_cases::serialized_cases();
    for (kind, saved) in &cases {
        let variant = saved.as_object().unwrap().keys().next().unwrap().as_str();
        graph.nodes[0].definition =
            perty_project::test_fixtures::module_cases::defaulted(kind, saved);
        let node = &graph.nodes[0];
        for field in parameter_domains::fields(variant) {
            let key = field.path.trim_start_matches('/');
            if key.contains('/') {
                continue;
            }
            let parameter = ParameterKey::try_from(key.to_owned()).unwrap();
            let offer = script_parameter_binding(node, parameter.clone());
            let Some((id, _)) = crate::owned_patch::driven::field(&node.definition, key) else {
                assert_eq!(offer, None, "{variant}.{key}");
                continue;
            };
            let address = ScriptParameterAddress::Native {
                node: node.id,
                parameter,
            };
            let (resolved, _, _) =
                modulation::resolve_parameter_target(&graph, node.id, &address.selector(), node.id)
                    .unwrap();
            assert_eq!(resolved, id, "{variant}.{key}");
            assert_eq!(
                offer,
                Some(ScriptBindingTarget::Parameter {
                    address,
                    layer: ModulationParameterLayer::Base,
                    representation: ScriptParameterRepresentation::Physical,
                })
            );
        }
    }
}

#[test]
fn preparation_preserves_every_warning_in_order() {
    let report = fault::playback_warnings(&[
        Disposition::LeftOut("a filter".into()),
        Disposition::UnqualifiedWholePerformance,
        Disposition::LeftOut("a send".into()),
    ]);
    assert_eq!(report, ["Plays without a filter", "Plays without a send"]);
    assert_eq!(missing(&[]), None);
}
