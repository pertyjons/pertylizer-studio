use super::*;
use pert_ui::{Container, Viewport, testing::Driver};
use perty_project::authoring::{operations::GridEdit, presentation::mod_grid};

#[test]
fn mod_grid_script_diagnostics_report_syntax_and_unsupported_inputs() {
    assert_eq!(
        diagnostics("param gain = 0.5 [0, 1]\nout1 = in1 * gain + beat"),
        "Saved Control Script compiled"
    );
    assert!(
        diagnostics("out1 = velocity").contains("Refused in Mod Grid: reads velocity"),
        "note-scoped macro must be refused in inline diagnostics"
    );
    assert!(
        diagnostics("out1 = gate").contains("Refused in Mod Grid: reads gate"),
        "note-scoped context must be refused in inline diagnostics"
    );
    assert!(
        diagnostics("out1 = age").contains("Refused in Mod Grid: reads age"),
        "voice age must be refused in inline diagnostics"
    );
    assert!(
        diagnostics("src cut = flt-1.cutoff\nout1 = cut")
            .contains("Refused in Mod Grid: reads named module references"),
        "named module bindings must be refused in inline diagnostics"
    );
    assert!(
        diagnostics("out1 = ???").contains("Line 1"),
        "syntax errors must include line and column"
    );
}

#[test]
fn inline_mod_script_editor_applies_reloads_and_refuses_stale_conflicts() -> Result<(), Error> {
    let mut song = Song::connection_lab()?;
    song.apply(ProjectOperation::Grid(GridEdit::CreateMod))?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let graph = data.mod_grids.last().ok_or("Mod Grid")?.data().id;
    let preset = mod_grid::creation_presets(data.master.id)?
        .into_iter()
        .find(|cfg| {
            matches!(
                cfg,
                ModGridConfig::Module { definition }
                    if matches!(definition.as_ref(), NodeDefinition::Script(_))
            )
        })
        .ok_or("Control Script preset")?;
    song.apply(ProjectOperation::Grid(GridEdit::AddMod {
        graph,
        config: Box::new(preset),
        position: None,
    }))?;
    let node = song
        .core
        .snapshot()
        .document()
        .data()
        .mod_grids
        .last()
        .ok_or("Mod Grid")?
        .data()
        .nodes
        .last()
        .ok_or("Script node")?
        .id;

    let owner = Rc::new(RefCell::new(song));
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(600., 600., 1.)?)?;
    let status = owner.borrow().editor_status(&ui);
    let element = editor(&mut ui, &owner, &status, node)?.ok_or("Missing inline editor")?;
    let root = ui.mount_tree(Container::new(element).key("host"))?;
    Driver::new(&mut ui).settle()?;
    let click = |ui: &mut Runtime, key: &str| -> Result<(), Error> {
        let button = ui
            .find_descendant(&root, key)?
            .ok_or_else(|| format!("Missing {key}"))?;
        Driver::new(ui).click(&button)?;
        Ok(())
    };

    // 1. Apply valid source with a declared parameter and confirm saved source + reservation.
    let (_, initial) = find_mod_grid_script(&owner.borrow().core.snapshot(), node)
        .ok_or("Missing initial script")?;
    let draft = owner.borrow().note_drafts.open(&ui, node, &initial)?;
    let v1 = "param gain = 0.25 [0, 1]\nout1 = in1 * gain\n";
    draft.text.set(v1.to_owned())?;
    Driver::new(&mut ui).settle()?;
    click(&mut ui, "apply-mod-script")?;
    let (_, saved) = find_mod_grid_script(&owner.borrow().core.snapshot(), node)
        .ok_or("Script missing after Apply")?;
    assert_eq!(saved, v1);

    // 2. Start editing a second draft, then change the project out-of-band (e.g. Undo/MCP).
    //    Apply must refuse with a conflict message and preserve the user's draft.
    draft.text.set("out1 = in1 * 0.9\n".to_owned())?;
    Driver::new(&mut ui).settle()?;
    let external = "out1 = in1 * 0.1\n";
    owner
        .borrow_mut()
        .apply(ProjectOperation::SetScriptSource {
            graph: GraphTarget::Existing(graph),
            node: NodeTarget::Existing(node),
            source: external.to_owned().into(),
            reserve_names: vec![],
        })?;
    click(&mut ui, "apply-mod-script")?;
    assert!(
        status.get()?.contains("Field changed during editing"),
        "stale draft Apply must report conflict, got: {:?}",
        status.get()?
    );
    assert_eq!(draft.text.get()?, "out1 = in1 * 0.9\n");

    // 3. Reload restores the project's current source and clears the conflict.
    click(&mut ui, "reload-mod-script")?;
    assert_eq!(draft.text.get()?, external);
    assert!(status.get()?.is_empty());
    Ok(())
}
