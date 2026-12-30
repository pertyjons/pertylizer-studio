use super::*;
use crate::{
    authoring::presentation::mod_grid::creation_presets as mod_presets,
    document::TapPosition,
    mod_grid::ModGridAudioTap,
    mod_matrix::ModulationParameterLayer,
    script_bindings::{
        ScriptBinding, ScriptBindingTarget, ScriptModuleInstance, ScriptModuleSelector,
        ScriptParameterAddress, ScriptParameterRepresentation,
    },
    scripts::ScriptParameterId,
};

fn setup() -> (ApplicationCore, GraphId) {
    let mut core = crate::authoring::operations::tests::core();
    let _created = apply_grid(&mut core, GridEdit::CreateMod);
    let graph = core
        .snapshot()
        .document()
        .data()
        .mod_grids
        .last()
        .unwrap()
        .data()
        .id;
    (core, graph)
}
fn add(graph: GraphId, config: ModGridConfig) -> GridEdit {
    GridEdit::AddMod {
        graph,
        position: None,
        config: Box::new(config),
    }
}
fn track() -> ProjectOperation {
    ProjectOperation::CreateTrack(CreateTrack::Instrument {
        metadata: TrackMetadata {
            name: "Later".into(),
            description: String::new(),
            color: crate::values::ProjectColor::new([0; 4]),
        },
        instrument: None,
        mix: TrackPerformanceMix {
            volume: crate::sampling::UnitValue::try_from(1.).unwrap(),
            pan: crate::values::Pan::try_from(0.).unwrap(),
            mute: false,
        },
        sends: vec![],
    })
}
#[test]
fn forward_guesses_fail_before_later_track_creation() {
    let (mut core, graph) = setup();
    let snapshot = core.snapshot();
    let source = |track| ModGridAudioTap::TrackSourceChannel {
        track,
        position: TapPosition::PostEffects,
    };
    let mut batch =
        AllocationAuthority::open(snapshot.document().data().allocation.clone()).begin();
    let _: NodeId = batch.allocate().unwrap();
    let later = batch.allocate().unwrap();
    let op = add(
        graph,
        ModGridConfig::AudioTap {
            source: source(later),
        },
    );
    assert_eq!(
        run(&mut core, vec![ProjectOperation::Grid(op), track()]).effect(),
        OperationEffect::None
    );
    assert_eq!(core.snapshot().revision(), snapshot.revision());
    let preset = mod_presets(snapshot.document().data().master.id)
        .unwrap()
        .into_iter()
        .find(|c| matches!(c, ModGridConfig::AudioTap { .. }))
        .unwrap();
    let _inserted = apply_grid(&mut core, add(graph, preset));
    let snapshot = core.snapshot();
    let node = snapshot
        .document()
        .data()
        .mod_grids
        .last()
        .unwrap()
        .data()
        .nodes[0]
        .id;
    let change =
        FieldChange::new("/source", &serde_json::to_string(&source(later)).unwrap()).unwrap();
    assert!(!GridSource::accepts(&snapshot, node, &change));
    let op = ProjectOperation::SetGridField { node, change };
    for edits in [vec![op.clone(), track()], vec![track(), op]] {
        assert_eq!(run(&mut core, edits).effect(), OperationEffect::None);
        assert_eq!(core.snapshot().revision(), snapshot.revision());
    }
}
#[test]
fn matrix_child_parameter_is_local_but_colliding_signal_is_external() {
    let (mut core, graph) = setup();
    let master = core.snapshot().document().data().master.id;
    let lfo = mod_presets(master)
        .unwrap()
        .into_iter()
        .find(|c| matches!(c, ModGridConfig::Module { .. }))
        .unwrap();
    let _lfo = apply_grid(&mut core, add(graph, lfo));
    let snapshot = core.snapshot();
    let root = snapshot
        .document()
        .data()
        .mod_grids
        .last()
        .unwrap()
        .data()
        .nodes[0]
        .id;
    let definition = |bindings| {
        ScriptDefinition::new(
            ScriptDomain::Control,
            "out = 0".to_owned().into(),
            1.try_into().unwrap(),
            ScriptParameterState::empty()
                .reserve(["amount".to_owned().try_into().unwrap()])
                .unwrap(),
            bindings,
        )
    };
    let mut slots = ModMatrixDefinition::empty(Default::default())
        .slots()
        .to_vec();
    slots[0].script = Some(
        ControlScriptNode::new(root, String::new(), definition(ScriptBindingTable::empty()))
            .unwrap(),
    );
    let binding = |member: &str, target| ScriptBinding {
        selector: ScriptModuleSelector::new(
            "lfo".to_owned().try_into().unwrap(),
            ScriptModuleInstance::new(1),
            member.to_owned().try_into().unwrap(),
        )
        .unwrap(),
        target,
    };
    let bindings = ScriptBindingTable::new(vec![
        binding(
            "out",
            ScriptBindingTarget::Signal {
                node: root,
                port: "out".to_owned().try_into().unwrap(),
            },
        ),
        binding(
            "amount",
            ScriptBindingTarget::Parameter {
                address: ScriptParameterAddress::Script {
                    node: root,
                    parameter: ScriptParameterId::new(0),
                },
                layer: ModulationParameterLayer::Base,
                representation: ScriptParameterRepresentation::Physical,
            },
        ),
    ])
    .unwrap();
    slots[1].script = Some(
        ControlScriptNode::new(2.try_into().unwrap(), String::new(), definition(bindings)).unwrap(),
    );
    let matrix = ModMatrixDefinition::new(Default::default(), slots).unwrap();
    let op = add(
        graph,
        ModGridConfig::Module {
            definition: Box::new(NodeDefinition::ModMatrix(Box::new(matrix))),
            seed: None,
        },
    );
    let inserted = apply_grid(&mut core, op);
    assert_eq!(inserted.created().len(), 5);
    let snapshot = core.snapshot();
    let (_, NodeDefinition::ModMatrix(matrix)) = snapshot
        .document()
        .data()
        .mod_grids
        .last()
        .unwrap()
        .module_definitions()
        .last()
        .unwrap()
    else {
        panic!("matrix")
    };
    let child = matrix.slots()[0].script.as_ref().unwrap().id();
    assert_ne!(root, child);
    for row in matrix.slots()[1]
        .script
        .as_ref()
        .unwrap()
        .definition()
        .bindings()
        .rows()
    {
        let expected = if matches!(row.target, ScriptBindingTarget::Signal { .. }) {
            root
        } else {
            child
        };
        assert_eq!(row.target.node(), Some(expected));
    }
}
