//! Script sources, bindings and parameter values.
use super::*;

#[test]
fn script_bindings_replace_the_table_and_must_name_nodes_of_the_scripts_graph() {
    use perty_project::{
        authoring::presentation,
        script_bindings::{
            ScriptBinding, ScriptBindingTable, ScriptBindingTarget, ScriptModuleInstance,
            ScriptModuleSelector,
        },
        scripts::ScriptDomain,
        values::{ParameterKey, PortKey},
    };
    let mut f = routed();
    let before = f.core.snapshot();
    let data = before.document().data();
    let voice = data.instruments[0].patch.graph.id;
    let elsewhere = data.master.effects.nodes[0].id;
    let add = |factory| ProjectOperation::AddNode {
        graph: GraphTarget::Existing(voice),
        draft: NodeDraft {
            description: String::new(),
            factory,
        },
    };
    let created = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                add(NativeNodeFactory::Lfo(
                    presentation::lfo::creation_preset().unwrap(),
                )),
                add(NativeNodeFactory::Script {
                    domain: ScriptDomain::Control,
                    source: "src wobble = lfo-1.out\nout1 = wobble".to_owned().into(),
                    reserve_names: Vec::new(),
                }),
            ]),
        )
        .unwrap();
    assert_eq!(created.effect(), OperationEffect::Complete);
    let snapshot = f.core.snapshot();
    let nodes = &snapshot.document().data().instruments[0].patch.graph.nodes;
    let find =
        |wanted: fn(&NodeDefinition) -> bool| nodes.iter().find(|n| wanted(&n.definition)).unwrap();
    let lfo = find(|d| matches!(d, NodeDefinition::Lfo(_))).id;
    let script = find(|d| matches!(d, NodeDefinition::Script(_))).id;
    let table = |node: NodeId| {
        ScriptBindingTable::new(vec![ScriptBinding {
            selector: ScriptModuleSelector::new(
                ParameterKey::try_from("lfo".to_owned()).unwrap(),
                ScriptModuleInstance::new(1),
                ParameterKey::try_from("out".to_owned()).unwrap(),
            )
            .unwrap(),
            target: ScriptBindingTarget::Signal {
                node,
                port: PortKey::try_from("out".to_owned()).unwrap(),
            },
        }])
        .unwrap()
    };
    let bind = |node: NodeId, target: NodeId| ProjectOperation::SetScriptBindings {
        graph: GraphTarget::Existing(voice),
        node: NodeTarget::Existing(node),
        bindings: table(target),
    };
    // Source and bindings change together in one edit.
    let bound = f
        .core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::SetScriptSource {
                    graph: GraphTarget::Existing(voice),
                    node: NodeTarget::Existing(script),
                    source: "src wobble = lfo-1.out\nout1 = wobble * 0.5"
                        .to_owned()
                        .into(),
                    reserve_names: Vec::new(),
                },
                bind(script, lfo),
            ]),
        )
        .unwrap();
    assert_eq!(bound.effect(), OperationEffect::Complete);
    let current = f.core.snapshot();
    let NodeDefinition::Script(definition) = &current.document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| n.id == script)
        .unwrap()
        .definition
    else {
        unreachable!()
    };
    assert_eq!(definition.bindings(), &table(lfo));
    assert!(definition.source().as_str().ends_with("* 0.5"));
    // A target in another graph, or a node that is no Script, refuses the edit.
    for operation in [bind(script, elsewhere), bind(lfo, lfo)] {
        let refused = f
            .core
            .execute(current.revision().expected(), AtomicEdit::single(operation))
            .unwrap();
        assert_unchanged(&f.core, &current, &refused);
    }
}

#[test]
fn set_script_bindings_validates_target_ports_and_parameter_keys() {
    use perty_project::{
        authoring::{parameter_fields::FieldChange, presentation},
        mod_matrix::ModulationParameterLayer,
        script_bindings::{
            ScriptAudioChannel, ScriptAudioLayout, ScriptBinding, ScriptBindingTable,
            ScriptBindingTarget, ScriptModuleInstance, ScriptModuleSelector,
            ScriptParameterAddress, ScriptParameterRepresentation,
        },
        scripts::ScriptDomain,
        values::{ParameterKey, PortKey},
    };

    let mut f = routed();
    let before = f.core.snapshot();
    let voice = before.document().data().instruments[0].patch.graph.id;
    let add = |factory| ProjectOperation::AddNode {
        graph: GraphTarget::Existing(voice),
        draft: NodeDraft {
            description: String::new(),
            factory,
        },
    };
    let created = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                add(NativeNodeFactory::Script {
                    domain: ScriptDomain::Control,
                    source: "out1 = 0".to_owned().into(),
                    reserve_names: Vec::new(),
                }),
                add(NativeNodeFactory::Script {
                    domain: ScriptDomain::AudioStereo,
                    source: "out_l = 0\nout_r = 0".to_owned().into(),
                    reserve_names: Vec::new(),
                }),
                add(NativeNodeFactory::Lfo(
                    presentation::lfo::creation_preset().unwrap(),
                )),
                add(NativeNodeFactory::Filter(
                    presentation::filter::creation_preset().unwrap(),
                )),
                add(NativeNodeFactory::Oscillator(
                    presentation::oscillator_preset().unwrap(),
                )),
                add(NativeNodeFactory::ModMatrix),
            ]),
        )
        .unwrap();
    assert_eq!(created.effect(), OperationEffect::Complete);

    let snap = f.core.snapshot();
    let nodes = &snap.document().data().instruments[0].patch.graph.nodes;
    let matrix = (nodes.iter()).find(|n| matches!(n.definition, NodeDefinition::ModMatrix(_)));
    let matrix = matrix.unwrap().id;
    let rows = (0..4).map(|row| ProjectOperation::SetParameterField {
        node: matrix,
        change: FieldChange::new(&format!("/slots/{row}/amount"), "0.5").unwrap(),
    });
    let edit = AtomicEdit::new(rows.collect());
    let rows = f.core.execute(snap.revision().expected(), edit).unwrap();
    assert_eq!(rows.effect(), OperationEffect::Complete);
    let snap = f.core.snapshot();
    let nodes = &snap.document().data().instruments[0].patch.graph.nodes;
    let find =
        |pred: fn(&NodeDefinition) -> bool| nodes.iter().find(|n| pred(&n.definition)).unwrap().id;
    let script =
        find(|d| matches!(d, NodeDefinition::Script(s) if s.domain() == ScriptDomain::Control));
    let audio_script =
        find(|d| matches!(d, NodeDefinition::Script(s) if s.domain() == ScriptDomain::AudioStereo));
    let lfo = find(|d| matches!(d, NodeDefinition::Lfo(_)));
    let filter = find(|d| matches!(d, NodeDefinition::Filter(_)));
    let osc = find(|d| matches!(d, NodeDefinition::Oscillator(_)));

    let selector = |m: &str, k: &str| {
        ScriptModuleSelector::new(
            ParameterKey::try_from(m.to_owned()).unwrap(),
            ScriptModuleInstance::new(1),
            ParameterKey::try_from(k.to_owned()).unwrap(),
        )
        .unwrap()
    };
    let bind_target = |sel: ScriptModuleSelector, target: ScriptBindingTarget| {
        ProjectOperation::SetScriptBindings {
            graph: GraphTarget::Existing(voice),
            node: NodeTarget::Existing(script),
            bindings: ScriptBindingTable::new(vec![ScriptBinding {
                selector: sel,
                target,
            }])
            .unwrap(),
        }
    };
    let param = |node: NodeId, key: &str| ScriptBindingTarget::Parameter {
        address: ScriptParameterAddress::Native {
            node,
            parameter: ParameterKey::try_from(key.to_owned()).unwrap(),
        },
        layer: ModulationParameterLayer::Base,
        representation: ScriptParameterRepresentation::NormalizedDescriptor,
    };

    // Valid output ports, audio output ports, Script domain ports, static fields, and
    // the keys of the rows in use (`slot_1_amount..slot_4_amount`) succeed.
    let valid_table = ScriptBindingTable::new(vec![
        ScriptBinding {
            selector: selector("lfo", "out"),
            target: ScriptBindingTarget::Signal {
                node: lfo,
                port: PortKey::try_from("out".to_owned()).unwrap(),
            },
        },
        ScriptBinding {
            selector: selector("osc", "out"),
            target: ScriptBindingTarget::AudioSignal {
                node: osc,
                port: PortKey::try_from("out".to_owned()).unwrap(),
                layout: ScriptAudioLayout::Mono,
                channel: ScriptAudioChannel::Mono,
            },
        },
        ScriptBinding {
            selector: selector("scr", "out_l"),
            target: ScriptBindingTarget::AudioSignal {
                node: audio_script,
                port: PortKey::try_from("out_l".to_owned()).unwrap(),
                layout: ScriptAudioLayout::Stereo,
                channel: ScriptAudioChannel::Left,
            },
        },
        ScriptBinding {
            selector: selector("flt", "cutoff"),
            target: param(filter, "cutoff"),
        },
        ScriptBinding {
            selector: selector("mm", "slot_4_amount"),
            target: param(matrix, "slot_4_amount"),
        },
    ])
    .unwrap();
    let accepted = f
        .core
        .execute(
            snap.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetScriptBindings {
                graph: GraphTarget::Existing(voice),
                node: NodeTarget::Existing(script),
                bindings: valid_table,
            }),
        )
        .unwrap();
    assert_eq!(accepted.effect(), OperationEffect::Complete);
    let current = f.core.snapshot();
    let missing_node = NodeId::try_from(999_999).unwrap();

    // Invalid ports, wrong Script domain ports, Native address on Script node, missing target
    // node, and ModMatrix rows that are not there (`slot_0_amount`, `slot_5_amount`, `slot_17_amount`)
    // must all be refused cleanly.
    let invalid_cases = vec![
        bind_target(
            selector("lfo", "bogus"),
            ScriptBindingTarget::Signal {
                node: lfo,
                port: PortKey::try_from("bogus_port".to_owned()).unwrap(),
            },
        ),
        bind_target(
            selector("flt", "in"),
            ScriptBindingTarget::Signal {
                node: filter,
                port: PortKey::try_from("in".to_owned()).unwrap(),
            },
        ),
        bind_target(
            selector("lfo", "out"),
            ScriptBindingTarget::AudioSignal {
                node: lfo,
                port: PortKey::try_from("out".to_owned()).unwrap(),
                layout: ScriptAudioLayout::Mono,
                channel: ScriptAudioChannel::Mono,
            },
        ),
        bind_target(
            selector("scr", "out1"),
            ScriptBindingTarget::AudioSignal {
                node: script,
                port: PortKey::try_from("out1".to_owned()).unwrap(),
                layout: ScriptAudioLayout::Mono,
                channel: ScriptAudioChannel::Mono,
            },
        ),
        bind_target(
            selector("scr", "out1"),
            ScriptBindingTarget::Signal {
                node: audio_script,
                port: PortKey::try_from("out1".to_owned()).unwrap(),
            },
        ),
        bind_target(selector("scr", "cutoff"), param(script, "cutoff")),
        bind_target(
            selector("ghost", "out"),
            ScriptBindingTarget::Signal {
                node: missing_node,
                port: PortKey::try_from("out".to_owned()).unwrap(),
            },
        ),
        bind_target(selector("flt", "nonexistent"), param(filter, "nonexistent")),
        bind_target(
            selector("mm", "slot_0_amount"),
            param(matrix, "slot_0_amount"),
        ),
        bind_target(
            selector("mm", "slot_5_amount"),
            param(matrix, "slot_5_amount"),
        ),
        bind_target(
            selector("mm", "slot_17_amount"),
            param(matrix, "slot_17_amount"),
        ),
    ];
    for op in invalid_cases {
        let refused = f
            .core
            .execute(current.revision().expected(), AtomicEdit::single(op))
            .unwrap();
        assert_unchanged(&f.core, &current, &refused);
    }
}

#[test]
fn an_added_mod_matrix_starts_empty_and_its_routes_must_name_nodes_of_its_graph() {
    use perty_project::authoring::{parameter_fields::FieldChange, presentation};
    let mut f = routed();
    let before = f.core.snapshot();
    let data = before.document().data();
    let voice = data.instruments[0].patch.graph.id;
    let elsewhere = data.master.effects.nodes[0].id;
    let add = |factory| ProjectOperation::AddNode {
        graph: GraphTarget::Existing(voice),
        draft: NodeDraft {
            description: String::new(),
            factory,
        },
    };
    let created = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                add(NativeNodeFactory::Lfo(
                    presentation::lfo::creation_preset().unwrap(),
                )),
                add(NativeNodeFactory::Filter(
                    presentation::filter::creation_preset().unwrap(),
                )),
                add(NativeNodeFactory::ModMatrix),
            ]),
        )
        .unwrap();
    assert_eq!(created.effect(), OperationEffect::Complete);
    let snapshot = f.core.snapshot();
    let nodes = &snapshot.document().data().instruments[0].patch.graph.nodes;
    let find =
        |wanted: fn(&NodeDefinition) -> bool| nodes.iter().find(|n| wanted(&n.definition)).unwrap();
    let lfo = find(|d| matches!(d, NodeDefinition::Lfo(_))).id;
    let filter = find(|d| matches!(d, NodeDefinition::Filter(_))).id;
    let matrix = find(|d| matches!(d, NodeDefinition::ModMatrix(_)));
    let NodeDefinition::ModMatrix(definition) = &matrix.definition else {
        unreachable!()
    };
    assert!(definition.slots().is_empty());
    let matrix = matrix.id;
    let write = |path: &str, token: String| ProjectOperation::SetParameterField {
        node: matrix,
        change: FieldChange::new(path, &token).unwrap(),
    };
    let source = |node: NodeId| {
        format!(
            r#"{{"signal":{{"node":"{}","port":"out"}}}}"#,
            node.as_u64()
        )
    };
    let destination = |node: NodeId| {
        format!(
            r#"{{"node":"{}","parameter":{{"native":"cutoff"}}}}"#,
            node.as_u64()
        )
    };
    let routed = f
        .core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::new(vec![
                write("/slots/3/source", source(lfo)),
                write("/slots/3/destination", destination(filter)),
            ]),
        )
        .unwrap();
    assert_eq!(routed.effect(), OperationEffect::Complete);
    // A node of another graph, or of none, refuses the whole edit.
    let current = f.core.snapshot();
    let missing =
        NodeId::try_from(current.document().data().allocation.high_water().as_u64() + 7).unwrap();
    for operation in [elsewhere, missing].into_iter().flat_map(|node| {
        [
            write("/slots/4/source", source(node)),
            write("/slots/4/destination", destination(node)),
        ]
    }) {
        let refused = f
            .core
            .execute(current.revision().expected(), AtomicEdit::single(operation))
            .unwrap();
        assert_unchanged(&f.core, &current, &refused);
    }
}
#[test]
fn script_factory_and_source_commit_preserve_invalid_text_state_and_reservation_history() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let graph = before.document().data().master.effects.id;
    let invalid = "syntax error { never compile";
    let first = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::AddNode {
                graph: GraphTarget::Existing(graph),
                draft: NodeDraft {
                    description: "Script authoring".into(),
                    factory: NativeNodeFactory::Script {
                        domain: perty_project::scripts::ScriptDomain::AudioMono,
                        source: invalid.to_owned().into(),
                        reserve_names: vec![key("alpha")],
                    },
                },
            }),
        )
        .unwrap();
    assert_eq!(first.effect(), OperationEffect::Complete);
    assert_eq!(first.created().len(), 2);
    let after = core.snapshot();
    let node = after
        .document()
        .data()
        .master
        .effects
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Script(_)))
        .unwrap();
    let id = node.id;
    let NodeDefinition::Script(original) = &node.definition else {
        panic!()
    };
    assert_eq!(original.source().as_str(), invalid);
    let changed = "also invalid source ???";
    let operation = ProjectOperation::SetScriptSource {
        graph: GraphTarget::Existing(graph),
        node: NodeTarget::Existing(id),
        source: changed.to_owned().into(),
        reserve_names: vec![key("beta")],
    };
    let result = core
        .execute(
            after.revision().expected(),
            AtomicEdit::single(operation.clone()),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.created().len(), 0);
    let snapshot = core.snapshot();
    let node = snapshot
        .document()
        .data()
        .master
        .effects
        .nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap();
    let NodeDefinition::Script(actual) = &node.definition else {
        panic!()
    };
    assert_eq!(actual.source().as_str(), changed);
    assert_eq!(actual.state(), original.state());
    assert_eq!(actual.bindings(), original.bindings());
    assert_eq!(
        actual.parameters().get(&key("alpha")),
        original.parameters().get(&key("alpha"))
    );
    assert!(actual.parameters().get(&key("beta")).is_some());
    let noop = core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::single(operation),
        )
        .unwrap();
    assert_unchanged(&core, &snapshot, &noop);
    assert!(noop.diagnostics().is_empty());
    let old_order = before.document().data().master.effect_order.clone();
    let deleted = core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Graph(GraphEdit::SetEffectOrder {
                    graph,
                    order: old_order,
                }),
                ProjectOperation::Delete(DeleteEntity::Node { graph, node: id }),
            ]),
        )
        .unwrap();
    assert_eq!(deleted.effect(), OperationEffect::Complete);
    assert!(
        deleted
            .affected()
            .contains(&AffectedReference::Entity(EntityIdentity::of(
                actual.state()
            )))
    );
}

/// A Mod Matrix row gets a Script, which is edited like one that is a module, and loses it
/// together with the row. Undo and redo bring back each step.
#[test]
fn a_matrix_row_gets_a_script_and_is_removed_with_it() {
    use perty_project::{
        mod_matrix::{ModMatrixDefinition, ModMatrixPosition},
        script_bindings::ScriptBindingTable,
        values::BipolarAmount,
    };
    let mut f = routed();
    let graph = (f.core.snapshot().document().data().instruments[0]
        .patch
        .graph)
        .id;
    let at = GraphTarget::Existing(graph);
    let matrix = |core: &ApplicationCore| -> (NodeId, ModMatrixDefinition) {
        let snapshot = core.snapshot();
        let nodes = &snapshot.document().data().instruments[0].patch.graph.nodes;
        nodes
            .iter()
            .find_map(|node| match &node.definition {
                NodeDefinition::ModMatrix(matrix) => Some((node.id, (**matrix).clone())),
                _ => None,
            })
            .unwrap()
    };
    let run = |core: &mut ApplicationCore, operation| {
        let revision = core.snapshot().revision().expected();
        core.execute(revision, AtomicEdit::single(operation))
            .unwrap()
    };
    let added = ProjectOperation::AddNode {
        graph: at,
        draft: NodeDraft {
            description: String::new(),
            factory: NativeNodeFactory::ModMatrix,
        },
    };
    assert_eq!(run(&mut f.core, added).effect(), OperationEffect::Complete);
    let (id, empty) = matrix(&f.core);
    let row = empty.free_slot().unwrap();
    let add = |row: ModMatrixPosition| ProjectOperation::AddRowScript {
        graph: at,
        matrix: NodeTarget::Existing(id),
        row,
        source: "out = 1".to_owned().into(),
        reserve_names: Vec::new(),
    };
    let before = f.core.snapshot();
    let result = run(&mut f.core, add(row));
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.created().len(), 2);
    let after = f.core.snapshot();
    assert_compound_history_round_trip(&mut f.core, &before, &after);
    let (_, filled) = matrix(&f.core);
    let slot = filled.slot(row).unwrap();
    let script = slot.script.as_ref().unwrap().id();
    assert_eq!(slot.amount, BipolarAmount::FULL);

    let source = ProjectOperation::SetScriptSource {
        graph: at,
        node: NodeTarget::Existing(script),
        source: "out = gate".to_owned().into(),
        reserve_names: Vec::new(),
    };
    let applied = run(&mut f.core, source);
    assert_eq!(
        applied.effect(),
        OperationEffect::Complete,
        "{:?}",
        applied.diagnostics()
    );
    let edited = f.core.snapshot();
    let edited_graph = &edited.document().data().instruments[0].patch.graph;
    let found = edited_graph.script(script).unwrap();
    assert_eq!(found.source().as_str(), "out = gate");
    assert_eq!(found.bindings(), &ScriptBindingTable::empty());

    let again = run(&mut f.core, add(row));
    assert_unchanged(&f.core, &edited, &again);
    let remove = ProjectOperation::RemoveRow {
        graph: at,
        matrix: NodeTarget::Existing(id),
        row,
    };
    assert_eq!(
        run(&mut f.core, remove.clone()).effect(),
        OperationEffect::Complete
    );
    let (_, emptied) = matrix(&f.core);
    assert!(emptied.slots().is_empty() && emptied.free_slot() > Some(row));
    let gone = f.core.snapshot();
    let refused = run(&mut f.core, remove);
    assert_unchanged(&f.core, &gone, &refused);

    assert_compound_history_round_trip(&mut f.core, &edited, &gone);
}
