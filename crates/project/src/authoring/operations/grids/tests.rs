use super::*;
use crate::{
    authoring::{
        parameter_fields::{FieldChange, grid::GridSource},
        presentation::note_grid::creation_presets,
    },
    editor::CanvasPosition,
    mod_matrix::{ControlScriptNode, ModMatrixDefinition, ModMatrixPosition, ModMatrixSlot},
    script_bindings::ScriptBindingTable,
    script_parameters::ScriptParameterState,
    scripts::{ScriptDefinition, ScriptDomain},
};

fn run(core: &mut ApplicationCore, ops: Vec<ProjectOperation>) -> OperationResult {
    core.execute(core.snapshot().revision().expected(), AtomicEdit::new(ops))
        .unwrap()
}
fn apply_grid(core: &mut ApplicationCore, op: GridEdit) -> OperationResult {
    let result = run(core, vec![ProjectOperation::Grid(op)]);
    assert_eq!(
        result.effect(),
        OperationEffect::Complete,
        "{:?}",
        result.diagnostics()
    );
    result
}
fn add_note(
    core: &mut ApplicationCore,
    graph: GraphId,
    matches: impl Fn(&NoteGridConfig) -> bool,
) -> NodeId {
    let config = creation_presets()
        .unwrap()
        .into_iter()
        .find(matches)
        .unwrap();
    let _result = apply_grid(
        core,
        GridEdit::AddNote {
            graph,
            position: None,
            config,
        },
    );
    core.snapshot()
        .document()
        .data()
        .note_graphs
        .last()
        .unwrap()
        .nodes
        .last()
        .unwrap()
        .id
}

#[test]
fn gate_preview_and_field_admission_include_virtual_dependencies() {
    let mut core = super::super::tests::core();
    let _result = apply_grid(&mut core, GridEdit::CreateNote);
    let graph = core
        .snapshot()
        .document()
        .data()
        .note_graphs
        .last()
        .unwrap()
        .id;
    let from = add_note(&mut core, graph, |n| {
        matches!(n, NoteGridConfig::Envelope { .. })
    });
    let to = add_note(&mut core, graph, |n| {
        matches!(n, NoteGridConfig::ProbabilityGate { .. })
    });
    let edge = GridEdit::NoteCable {
        graph,
        from,
        to,
        signal: NoteSignal::Gate,
        input: NoteInput::Control("threshold".to_owned().try_into().unwrap()),
    };
    assert_eq!(
        edge.preview_cable(core.snapshot().document().data()),
        Ok("Connect gate")
    );
    let _result = apply_grid(&mut core, edge.clone());
    assert!(
        edge.preview_cable(core.snapshot().document().data())
            .is_err()
    );
    let output = GridEdit::Output {
        graph,
        output: NoteGridOutput::Node(to),
    };
    let _result = apply_grid(&mut core, output.clone());
    let before = core.snapshot();
    let change = FieldChange::new("/trigger", r#""stream_onset""#).unwrap();
    assert!(!GridSource::accepts(&before, from, &change));
    assert!(!GridSource::accepts(
        &before,
        from,
        &FieldChange::new("/attack", "18446744073709551615").unwrap()
    ));
    let op = ProjectOperation::SetGridField { node: from, change };
    for edit in [op.clone(), ProjectOperation::Grid(output)] {
        assert_eq!(run(&mut core, vec![edit]).effect(), OperationEffect::None);
        assert_eq!(core.snapshot().revision(), before.revision());
    }
    let _result = apply_grid(
        &mut core,
        GridEdit::Output {
            graph,
            output: NoteGridOutput::Source,
        },
    );
    assert_eq!(run(&mut core, vec![op]).effect(), OperationEffect::Complete);
}

#[test]
fn guessed_grid_and_position_ids_are_not_local_references() {
    let mut core = super::super::tests::core();
    let next = |core: &ApplicationCore| {
        AllocationAuthority::open(core.snapshot().document().data().allocation.clone()).begin()
    };
    let graph = next(&core).allocate().unwrap();
    let add = ProjectOperation::Grid(GridEdit::AddNote {
        graph,
        position: None,
        config: creation_presets().unwrap()[0].clone(),
    });
    let before = core.snapshot();
    assert_eq!(
        run(
            &mut core,
            vec![ProjectOperation::Grid(GridEdit::CreateNote), add.clone()]
        )
        .effect(),
        OperationEffect::None
    );
    assert_eq!(before.revision(), core.snapshot().revision());
    let _result = apply_grid(&mut core, GridEdit::CreateNote);
    let before = core.snapshot();
    let node = next(&core).allocate().unwrap();
    let x = 0.0_f32.try_into().unwrap();
    let position = ProjectOperation::Editor(EditorEdit::SetGridPosition {
        graph,
        node,
        position: CanvasPosition { x, y: x },
    });
    for action in [
        position.clone(),
        ProjectOperation::Grid(GridEdit::Remove { graph, node }),
    ] {
        assert_eq!(
            run(&mut core, vec![add.clone(), action]).effect(),
            OperationEffect::None
        );
        assert_eq!(before.revision(), core.snapshot().revision());
    }
    assert_eq!(
        run(&mut core, vec![add]).effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        run(&mut core, vec![position]).effect(),
        OperationEffect::Complete
    );
}

#[test]
fn hosted_scripts_allocate_fresh_entities_and_use_declared_ports() {
    let mut core = super::super::tests::core();
    let _result = apply_grid(&mut core, GridEdit::CreateMod);
    let graph = core
        .snapshot()
        .document()
        .data()
        .mod_grids
        .last()
        .unwrap()
        .data()
        .id;
    let script = ScriptDefinition::new(
        ScriptDomain::Control,
        "out2 = in1".to_owned().into(),
        1.try_into().unwrap(),
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    );
    let add = |definition| GridEdit::AddMod {
        graph,
        position: None,
        config: Box::new(ModGridConfig::Module {
            definition: Box::new(definition),
            seed: None,
        }),
    };
    for _ in 0..2 {
        assert_eq!(
            apply_grid(&mut core, add(NodeDefinition::Script(script.clone())))
                .created()
                .len(),
            2
        );
    }
    let snapshot = core.snapshot();
    let nodes = &snapshot
        .document()
        .data()
        .mod_grids
        .last()
        .unwrap()
        .data()
        .nodes;
    let cable = |port: &str| GridEdit::ModCable {
        graph,
        from: GraphEndpoint {
            node: nodes[0].id,
            port: port.to_owned().try_into().unwrap(),
        },
        to: GraphEndpoint {
            node: nodes[1].id,
            port: "in1".to_owned().try_into().unwrap(),
        },
    };
    assert!(
        cable("out1")
            .preview_cable(snapshot.document().data())
            .is_err()
    );
    let _result = apply_grid(&mut core, cable("out2"));
    let mut slots = [0, 1].map(|row| ModMatrixSlot::empty(ModMatrixPosition::new(row)));
    slots[0].script =
        Some(ControlScriptNode::new(2.try_into().unwrap(), String::new(), script).unwrap());
    let matrix = ModMatrixDefinition::new(slots.to_vec()).unwrap();
    assert_eq!(
        apply_grid(&mut core, add(NodeDefinition::ModMatrix(Box::new(matrix))))
            .created()
            .len(),
        3
    );
}

#[test]
fn removing_a_grouped_grid_node_preserves_group_and_drops_exposed_ports() {
    use crate::{
        authoring::revision::{OpenInstanceCount, OpenInstanceRegistry},
        editor::{ExposedPort, ModuleGroup},
    };
    let mut core = super::super::tests::core();
    let _created = apply_grid(&mut core, GridEdit::CreateNote);
    let graph = core
        .snapshot()
        .document()
        .data()
        .note_graphs
        .last()
        .unwrap()
        .id;
    let x = 2.0_f32.try_into().unwrap();
    let position = CanvasPosition { x, y: x };
    let _added = apply_grid(
        &mut core,
        GridEdit::AddNote {
            graph,
            config: creation_presets().unwrap()[0].clone(),
            position: Some(position),
        },
    );
    let snapshot = core.snapshot();
    let mut candidate = snapshot.document().candidate();
    let node = candidate.note_graphs.last().unwrap().nodes[0].id;
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let id = batch.allocate().unwrap();
    let layout = candidate.editor.layouts.last_mut().unwrap();
    assert_eq!(layout.nodes[0].position, position);
    layout.groups.push(ModuleGroup {
        id,
        name: "Rack".into(),
        position,
        color: None,
        collapsed: false,
        members: vec![node],
        inputs: vec![ExposedPort {
            node,
            port: "notes".to_owned().try_into().unwrap(),
            label: "Stream".into(),
        }],
        outputs: vec![],
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, snapshot.assets().clone())
        .unwrap();
    let mut reopened = ApplicationCore::new(owner, core.limits).unwrap();
    let _removed = apply_grid(&mut reopened, GridEdit::Remove { graph, node });
    let next = reopened.snapshot();
    let layout = next.document().data().editor.layouts.last().unwrap();
    assert!(layout.nodes.is_empty());
    assert_eq!(layout.groups[0].id, id);
    assert!(layout.groups[0].members.is_empty() && layout.groups[0].inputs.is_empty());
}

mod references;

#[test]
fn scope_and_tracks_change_together_and_refuse_unknown_tracks() {
    let mut core = super::super::tests::core();
    let _result = apply_grid(&mut core, GridEdit::CreateMod);
    let grid = |core: &ApplicationCore| {
        let snapshot = core.snapshot();
        let grid = snapshot.document().data().mod_grids.last().unwrap();
        grid.candidate()
    };
    let graph = grid(&core).id;
    let track = core
        .snapshot()
        .document()
        .data()
        .tracks
        .iter()
        .find(|track| matches!(track, Track::Instrument(_)))
        .unwrap()
        .id();
    let edit = |scope, tracks| GridEdit::Scope {
        graph,
        scope,
        tracks,
    };
    let _result = apply_grid(&mut core, edit(ModGridScope::Track, vec![track]));
    assert_eq!(grid(&core).scope, ModGridScope::Track);
    assert_eq!(grid(&core).assigned_tracks, [track]);

    // Both are saved in the existing format.
    let saved = serde_json::to_value(grid(&core)).unwrap();
    assert_eq!(saved["scope"], "track");
    assert_eq!(
        saved["assigned_tracks"],
        serde_json::json!([track.as_u64().to_string()])
    );

    let unknown = TrackId::try_from(999_999).unwrap();
    for refused in [
        edit(ModGridScope::Global, vec![track]),
        edit(ModGridScope::Track, vec![unknown]),
    ] {
        let before = core.snapshot().revision();
        let result = run(&mut core, vec![ProjectOperation::Grid(refused)]);
        assert_ne!(result.effect(), OperationEffect::Complete);
        assert_eq!(core.snapshot().revision(), before);
    }
}
