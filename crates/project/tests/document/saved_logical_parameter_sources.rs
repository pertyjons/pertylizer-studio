use super::*;
use perty_project::{
    mod_matrix::ModulationParameterLayer,
    script_bindings::{
        ScriptBinding, ScriptBindingTable, ScriptBindingTarget, ScriptModuleInstance,
        ScriptModuleSelector, ScriptParameterAddress, ScriptParameterRepresentation,
    },
    script_parameters::{ScriptKnobValue, ScriptParameterState, ScriptStoredValue},
    scripts::{ScriptDefinition, ScriptDomain, ScriptParameterId},
};

fn put(candidate: &mut ProjectCandidate, root: NodeId, node: NodeId, definition: ScriptDefinition) {
    if root == node {
        replace_script(candidate, node, definition);
    } else {
        script_binding_targets::edit_child(candidate, node, |_| definition.clone());
    }
}

fn physical_parameter(
    map: &perty_engine::logical::LogicalNodeMap<'_>,
    namespace: perty_engine::logical::ProjectNamespace,
    target: &ScriptBindingTarget,
) -> Result<perty_engine::logical::LogicalScriptSource, String> {
    use perty_engine::{
        ir::ParameterId, logical::LogicalNodeIdentity as CoreLogical, script::ParameterRead,
    };
    let ScriptBindingTarget::Parameter {
        address: ScriptParameterAddress::Script { node, parameter },
        layer,
        representation: ScriptParameterRepresentation::Physical,
    } = target
    else {
        return Err("this saved probe qualifies physical Script parameters only".to_owned());
    };
    let read = match layer {
        ModulationParameterLayer::Base => ParameterRead::Base,
        ModulationParameterLayer::Automated => ParameterRead::Automated,
        ModulationParameterLayer::PreviousResolved => ParameterRead::PreviousResolved,
    };
    map.parameter_source(
        CoreLogical::new(namespace, node.as_u64()).map_err(|e| e.to_string())?,
        ParameterId::new(parameter.as_u16()),
        read,
    )
    .map_err(|e| e.to_string())
}

#[test]
fn reloaded_root_and_child_parameter_bindings_resolve_actual_local_ids_and_saved_values() {
    use perty_engine::{
        ir::{
            ExecutionScope, GraphIr, IrNodeKind, NodeId as CoreNode, ParameterId, PortId,
            SignalDomain,
        },
        logical::{
            LogicalNodeIdentity as CoreLogical, LogicalNodeMap, ProjectNamespace as CoreNamespace,
        },
        node::AMPLIFIER_CONTROL,
        quantities::{Amplitude, ChannelLayout},
    };
    for provider_is_child in [false, true] {
        let f = script_binding_targets::binding_fixture();
        let (provider, consumer, name) = if provider_is_child {
            (f.child, f.root, "active")
        } else {
            (f.root, f.child, "b")
        };
        let mut candidate = f.document.candidate();
        let old = saved_script_definition(&candidate, provider);
        let key = ParameterKey::try_from(name.to_owned()).unwrap();
        let history = old.parameters().reserve([key.clone()]).unwrap();
        assert_eq!(history.get(&key), Some(ScriptParameterId::new(1)));
        let definition = ScriptDefinition::new(
            ScriptDomain::Control,
            format!("param {name} = 0.125 [-1, 2]\nout = {name}").into(),
            old.state(),
            ScriptParameterState::new(
                history,
                vec![ScriptStoredValue {
                    id: ScriptParameterId::new(1),
                    value: ScriptKnobValue::try_from(0.375).unwrap(),
                }],
            )
            .unwrap(),
            ScriptBindingTable::empty(),
        );
        put(&mut candidate, f.root, provider, definition);
        let old = saved_script_definition(&candidate, consumer);
        let definition = ScriptDefinition::new(
            ScriptDomain::Control,
            "src p = alias.out\nout = p".to_owned().into(),
            old.state(),
            old.parameter_state().clone(),
            ScriptBindingTable::new(vec![ScriptBinding {
                selector: ScriptModuleSelector::new(
                    ParameterKey::try_from("alias".to_owned()).unwrap(),
                    ScriptModuleInstance::new(1),
                    ParameterKey::try_from("out".to_owned()).unwrap(),
                )
                .unwrap(),
                target: ScriptBindingTarget::Parameter {
                    address: ScriptParameterAddress::Script {
                        node: provider,
                        parameter: ScriptParameterId::new(1),
                    },
                    layer: ModulationParameterLayer::Base,
                    representation: ScriptParameterRepresentation::Physical,
                },
            }])
            .unwrap(),
        );
        put(&mut candidate, f.root, consumer, definition);
        let document = candidate.validate(&f.assets).unwrap();
        let bytes = serde_json::to_vec(&document).unwrap();
        let document = serde_json::from_slice::<ProjectCandidate>(&bytes)
            .unwrap()
            .validate(&f.assets)
            .unwrap();
        let core_provider = CoreNode::new(10);
        let core_consumer = CoreNode::new(20);
        let (_, provider_program) =
            compile_saved_script_probe(&document, provider, core_provider).unwrap();
        assert_eq!(provider_program.parameters()[0].id, ParameterId::new(1));
        let source_graph = GraphIr::builder()
            .script(provider_program.clone(), ExecutionScope::Global)
            .build()
            .unwrap();
        let namespace =
            CoreNamespace::from_bytes(*document.data().allocation.namespace().as_bytes());
        let map = LogicalNodeMap::new(
            &source_graph,
            ChannelLayout::Mono,
            [(
                CoreLogical::new(namespace, provider.as_u64()).unwrap(),
                core_provider,
            )],
        )
        .unwrap();
        let (_, consumer_program) = compile_saved_script_probe_with_provider(
            &document,
            consumer,
            core_consumer,
            |target| physical_parameter(&map, namespace, target),
        )
        .unwrap();
        let one = CoreNode::new(30);
        let amp = CoreNode::new(40);
        let out = CoreNode::new(50);
        let graph = GraphIr::builder()
            .script(consumer_program, ExecutionScope::Global)
            .script(provider_program, ExecutionScope::Global)
            .node(
                one,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(amp, IrNodeKind::Amplifier, ExecutionScope::Global)
            .node(out, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (one, PortId::FIRST),
                (amp, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (core_consumer, PortId::FIRST),
                (amp, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (amp, PortId::FIRST),
                (out, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .unwrap();
        let plan = perty_engine::compile::compile(
            &graph,
            &perty_engine::compile::RenderConfig::new(
                perty_engine::profile::HostProfile::harness(
                    perty_engine::quantities::SampleRate::new(48_000.0).unwrap(),
                    perty_engine::time::FrameCount::new(512),
                    ChannelLayout::Mono,
                )
                .unwrap(),
            ),
        )
        .into_plan()
        .unwrap();
        script_parameter_values_conformance::assert_render(&plan, 0.375);
        assert_eq!(serde_json::to_vec(&document).unwrap(), bytes);
        // Unsupported descriptor normalization must retain a source diagnostic,
        // rather than silently selecting the physical path.
        let mut normalized = document.candidate();
        let old = saved_script_definition(&normalized, consumer);
        let mut row = old.bindings().rows()[0].clone();
        let ScriptBindingTarget::Parameter { representation, .. } = &mut row.target else {
            panic!("parameter fixture")
        };
        *representation = ScriptParameterRepresentation::NormalizedDescriptor;
        let changed = old
            .clone()
            .with_bindings(ScriptBindingTable::new(vec![row]).unwrap());
        put(&mut normalized, f.root, consumer, changed);
        let normalized = normalized.validate(&f.assets).unwrap();
        let error = compile_saved_script_probe_with_provider(
            &normalized,
            consumer,
            core_consumer,
            |target| physical_parameter(&map, namespace, target),
        )
        .unwrap_err();
        assert!(error.contains("physical Script parameters only"), "{error}");
        assert!(
            error.contains(&format!("Script {consumer}, source Some(Span")),
            "{error}"
        );
    }
}
