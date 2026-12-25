use super::*;
use pert_ui::{NativeWindowOptions, testing::HostIntegration};
use perty_project::authoring::operations::{
    GraphTarget, NativeNodeFactory, NodeDraft, ProjectOperation,
};

#[test]
fn graph_edits_follow_hidden_and_detached_tabs() -> Result<(), Error> {
    let mut song = Song::connection_lab()?;
    let master = song.core.snapshot().document().data().master.effects.id;
    song.apply(ProjectOperation::AddNode {
        graph: GraphTarget::Existing(master),
        draft: NodeDraft {
            description: "Master amplifier".into(),
            factory: NativeNodeFactory::Amplifier(serde_json::from_value(
                json!({"level":1,"pan":0,"cv_bipolar":false}),
            )?),
        },
    })?;
    let nodes = song.parameter_nodes()?;
    let (_, amp, _) = nodes
        .iter()
        .find(|(graph, _, _)| *graph == master)
        .ok_or("master amp")?;
    let (_, envelope, _) = nodes
        .iter()
        .find(|(_, _, kind)| kind == "envelope")
        .ok_or("envelope")?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280.0, 820.0, 1.0)?)?;
    let (endpoint, server) = Endpoint::channel(&mut ui)?;
    let root =
        crate::app::mount_document(&mut ui, song, None, Some(endpoint.clone()), "studio".into())?;
    let tabs = ui.find_descendant(&root, "views")?.ok_or("tabs")?;
    let patch = ui.find(&tabs, &["patch"])?.ok_or("Patch Editor")?;
    let parameters = ui
        .find(&tabs, &["parameters"])?
        .ok_or("Project parameters")?;
    let check = |ui: &mut Runtime, node: NodeId, path: &str, number: f64| -> Result<(), Error> {
        let project = call(ui, &server, Operation::Project)??;
        let document = project["document"].as_str().ok_or("document")?;
        let revision = project["revision"].as_str().ok_or("revision")?;
        let stale = Operation::Write(Write {
            document: "closed document".into(),
            node: u64::MAX.to_string(),
            path: path.into(),
            expected_revision: revision.into(),
            native_json: number.to_string(),
        });
        let changed = call(
            ui,
            &server,
            Operation::Write(Write {
                document: document.into(),
                node: node.as_u64().to_string(),
                path: path.into(),
                expected_revision: revision.into(),
                native_json: number.to_string(),
            }),
        )??;
        assert_ne!(changed["revision"], revision);
        let field = call(
            ui,
            &server,
            Operation::Read(Field {
                document: document.into(),
                node: node.as_u64().to_string(),
                path: path.into(),
            }),
        )??;
        assert_eq!(field["field"]["native_value"], number);
        assert_eq!(
            call(ui, &server, stale)?.unwrap_err(),
            "The requested document is no longer open"
        );
        Ok(())
    };
    ui.reveal_child(&tabs, "mixer")?;
    check(&mut ui, *envelope, "/attack", 0.25)?;
    ui.reveal_child(&tabs, "patch")?;
    ui.flush_windows(ui.now())?;
    let detach = ui.prepare_detach(&patch, NativeWindowOptions::new("Patch Editor")?)?;
    let patch_window = ui.commit_detach(detach)?;
    ui.select_window(&ui.primary_window())?;
    ui.reveal_child(&tabs, "parameters")?;
    ui.flush_windows(ui.now())?;
    let detach = ui.prepare_detach(&parameters, NativeWindowOptions::new("Project parameters")?)?;
    let parameter_window = ui.commit_detach(detach)?;
    ui.select_window(&parameter_window)?;
    ui.flush_windows(ui.now())?;
    let tree = ui
        .find_descendant(&parameters, "project-parameters-tree")?
        .ok_or("parameter tree")?;
    let node_key = format!("node-{}", amp.as_u64());
    let row = ui.find(&tree, &[&node_key])?.ok_or("master amp row")?;
    Driver::new(&mut ui)
        .click(&row)
        .map_err(|e| e.to_string())?;
    ui.focus(&tree)?;
    Driver::new(&mut ui)
        .key(KeyCode::ArrowRight)
        .map_err(|e| e.to_string())?;
    let level_row = ui
        .find(&tree, &[&format!("{node_key}/level")])?
        .ok_or("master level row")?;
    check(&mut ui, *amp, "/level", 0.5)?;
    ui.select_window(&patch_window)?;
    ui.set_window_visible(false)?;
    check(&mut ui, *envelope, "/attack", 0.125)?;
    let main = ui.primary_window();
    ui.select_window(&main)?;
    ui.set_window_visible(false)?;
    check(&mut ui, *amp, "/level", 0.25)?;
    ui.select_window(&parameter_window)?;
    ui.set_window_visible(false)?;
    check(&mut ui, *envelope, "/attack", 0.0625)?;
    ui.set_window_visible(true)?;
    ui.flush_windows(ui.now())?;
    let level = ui
        .find_descendant(&level_row, "value")?
        .ok_or("expanded master level")?;
    assert_eq!(
        Driver::new(&mut ui)
            .semantics(&level)
            .map_err(|e| e.to_string())?
            .value,
        Some(SemanticValue::Text("25".into()))
    );
    ui.select_window(&patch_window)?;
    ui.set_window_visible(true)?;
    ui.flush_windows(ui.now())?;
    let card = ui
        .find_descendant(&patch, &format!("node-{}", envelope.as_u64()))?
        .ok_or("envelope card")?;
    let attack = ui.find_descendant(&card, "attack")?.ok_or("attack")?;
    let attack = ui
        .find_descendant(&attack, "value")?
        .ok_or("attack value")?;
    assert_eq!(
        Driver::new(&mut ui)
            .semantics(&attack)
            .map_err(|e| e.to_string())?
            .value,
        Some(SemanticValue::Text("0.0625".into()))
    );
    Ok(())
}

#[test]
fn refused_view_restores_the_edit_and_a_fresh_request_can_retry() -> Result<(), Error> {
    let song = Song::connection_lab()?;
    let node = song
        .parameter_nodes()?
        .into_iter()
        .find(|(_, _, kind)| kind == "envelope")
        .ok_or("fixture envelope")?
        .1
        .as_u64()
        .to_string();
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let (endpoint, server) = Endpoint::channel(&mut ui)?;
    let _root =
        crate::app::mount_document(&mut ui, song, None, Some(endpoint.clone()), "studio".into())?;
    let session = endpoint.current.borrow().upgrade().ok_or("session")?;
    let project = call(&mut ui, &server, Operation::Project)??;
    let document = project["document"].as_str().ok_or("document")?;
    let read = || {
        Operation::Read(Field {
            document: document.into(),
            node: node.clone(),
            path: "/attack".into(),
        })
    };
    let write = |source: &Value| -> Result<Operation, Error> {
        Ok(Operation::Write(Write {
            document: document.into(),
            node: node.clone(),
            path: "/attack".into(),
            expected_revision: source["revision"].as_str().ok_or("revision")?.into(),
            native_json: "0.125".into(),
        }))
    };
    let before = call(&mut ui, &server, read())??;
    let refuse: crate::song::FieldSync = Rc::new(|_| {
        Err(pert_ui::ApplicationError::from("The view cannot follow".to_owned()).into())
    });
    session
        .owner
        .borrow()
        .watch_field(node_id(&node)?, "/attack", &refuse);
    let error = call(&mut ui, &server, write(&before)?)?.unwrap_err();
    assert!(error.contains("restored the document"), "{error}");
    let restored = call(&mut ui, &server, read())??;
    assert_eq!(restored["field"], before["field"]);
    assert_ne!(restored["revision"], before["revision"]);
    drop(refuse);
    let accepted = call(&mut ui, &server, write(&restored)?)??;
    assert_eq!(accepted["field"]["native_value"], 0.125);
    Ok(())
}
