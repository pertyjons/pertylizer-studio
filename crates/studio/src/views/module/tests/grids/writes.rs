//! Structured controls and the atomic submission contract.
use super::*;
#[test]
fn grid_multi_field_writes_are_atomic_and_invalid_scripts_keep_the_wrapper() -> Result<(), Error> {
    use perty_project::{
        authoring::operations::{GridEdit, ProjectOperation},
        graph::NodeDefinition,
        script_bindings::ScriptBindingTable,
        script_parameters::ScriptParameterState,
        scripts::{ScriptDefinition, ScriptDomain},
    };
    let mut song = song()?;
    let snapshot = song.core.snapshot();
    let grid = snapshot.document().data().mod_grids[0].data();
    let id = grid.nodes[0].id;
    let expected = snapshot.revision().expected();
    let fields = [
        ("/name".into(), r#""Gain""#.into()),
        ("/value".into(), "2".into()),
    ];
    assert!(song.write_fields_json(expected, id, &fields).is_err());
    assert_eq!(song.core.snapshot().revision(), snapshot.revision());
    song.write_fields_json(
        expected,
        id,
        &[fields[0].clone(), ("/value".into(), "0.25".into())],
    )?;
    assert_eq!(song.module_values(id)?["/name"], json!("Gain"));
    song.core.change_history(
        song.core.snapshot().revision().expected(),
        HistoryDirection::Undo,
    )?;
    assert_eq!(song.module_values(id)?["/name"], json!("Mix"));
    let script = ScriptDefinition::new(
        ScriptDomain::Control,
        "out = (".to_owned().into(),
        1.try_into()?,
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    );
    song.apply(ProjectOperation::Grid(GridEdit::AddMod {
        graph: grid.id,
        position: None,
        config: Box::new(ModGridConfig::Module {
            definition: Box::new(NodeDefinition::Script(script)),
            seed: None,
        }),
    }))?;
    let snapshot = song.core.snapshot();
    let node = snapshot.document().data().mod_grids[0]
        .data()
        .nodes
        .last()
        .ok_or("script")?;
    let spec = ModuleSpec::grid(node.id, GridSource::Mod(&node.config))?;
    assert!(spec.groups[0].fields.is_err());
    assert!(
        spec.groups
            .iter()
            .filter_map(|g| g.fields.as_ref().ok())
            .flatten()
            .any(|f| f.path == "/grid_seed")
    );
    song.write_module_field(
        snapshot.revision().expected(),
        node.id,
        "/grid_seed",
        r#""123""#,
    )?;
    assert_eq!(song.module_values(node.id)?["/grid_seed"], json!("123"));
    Ok(())
}

#[test]
fn tree_text_is_plain_and_a_stale_draft_cannot_overwrite_the_document() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(song()?));
    let snapshot = owner.borrow().core.snapshot();
    let node = &snapshot.document().data().mod_grids[0].data().nodes[0];
    let mut mounted = mount_spec(
        &owner,
        ModuleSpec::grid(node.id, GridSource::Mod(&node.config))?,
    )?;
    let field = mounted.part("tree", "name", "macro-name")?;
    mounted.enter_value(&field, "First")?;
    assert_eq!(
        owner.borrow().module_values(node.id)?["/name"],
        json!("First")
    );
    let card = mounted.part("content", "name-editor", "macro-name")?;
    mounted
        .ui
        .text_command(&card, pert_ui::TextCommand::BeginEdit)?;
    let mut driver = Driver::new(&mut mounted.ui);
    driver.settle().map_err(|e| e.to_string())?;
    driver.type_text("Stale").map_err(|e| e.to_string())?;
    driver.settle().map_err(|e| e.to_string())?;
    let revision = owner.borrow().core.snapshot().revision().expected();
    owner
        .borrow_mut()
        .write_module_field(revision, node.id, "/name", r#""Newer""#)?;
    driver.key(KeyCode::Enter).map_err(|e| e.to_string())?;
    driver.settle().map_err(|e| e.to_string())?;
    assert_eq!(
        owner.borrow().module_values(node.id)?["/name"],
        json!("Newer")
    );
    Ok(())
}

#[test]
fn exact_rate_input_refuses_non_numbers_and_keeps_unsigned_ticks() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(song()?));
    let snapshot = owner.borrow().core.snapshot();
    let id = snapshot.document().data().note_graphs[0]
        .nodes
        .iter()
        .find(|n| matches!(n.config, NoteGridConfig::Arpeggiator(_)))
        .ok_or("arp")?
        .id;
    owner.borrow_mut().write_module_field(
        snapshot.revision().expected(),
        id,
        "/rate",
        r#"{"ticks":333}"#,
    )?;
    let snapshot = owner.borrow().core.snapshot();
    let spec = ModuleSpec::grid(
        id,
        GridSource::find(snapshot.document().data(), id).ok_or("arp")?,
    )?;
    let mut mounted = mount_spec(&owner, spec)?;
    let exact = mounted.part("content", "rate-editor", "exact")?;
    mounted.enter_value(&exact, "-1")?;
    assert_eq!(
        owner.borrow().core.snapshot().revision(),
        snapshot.revision()
    );
    let exact = mounted.part("tree", "rate", "exact")?;
    mounted.enter_value(&exact, "123")?;
    assert_eq!(
        owner.borrow().module_values(id)?["/rate"],
        json!({"ticks":123})
    );
    Ok(())
}
