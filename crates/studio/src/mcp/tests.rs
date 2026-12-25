use super::*;
use crate::test_files::save_and_reopen;
use pert_ui::{KeyCode, SemanticValue, Viewport, testing::Driver};

fn call(ui: &mut Runtime, server: &Server, op: Operation) -> Result<Result<Value, String>, Error> {
    let (reply, mut receive) = oneshot::channel();
    // Sent from another thread, as the MCP transport does.
    let sender = server.sender.clone();
    std::thread::spawn(move || {
        sender
            .send(Request {
                op,
                reply,
                cancellation: CancellationToken::new(),
            })
            .map_err(|e| format!("{e:?}"))
    })
    .join()
    .map_err(|_| "sender thread panicked")??;
    // The request is due at once; one pass at the same time delivers it.
    let now = ui.now();
    assert_eq!(
        pert_ui::testing::HostIntegration::service_deadline(ui),
        Some(now)
    );
    pert_ui::testing::HostIntegration::flush_windows(ui, now)?;
    let answer = receive.try_recv()?;
    // Delivered once: nothing stays queued and nothing schedules a wake.
    assert_eq!(
        pert_ui::testing::HostIntegration::service_deadline(ui),
        None
    );
    Ok(answer)
}

mod parameter_round_trip;
#[test]
fn wishlist_replace_root() -> Result<(), Error> {
    use pert_ui::prelude::*;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let (endpoint, _server) = Endpoint::channel(&mut ui)?;
    let stale = ui.mount_tree(Label::new("Stale").key("old"))?;
    ui.unmount(&stale)?;
    let root = crate::app::mount_document(
        &mut ui,
        Song::connection_lab()?,
        None,
        Some(endpoint.clone()),
        "studio".into(),
    )?;
    let current = || endpoint.current.borrow().upgrade().ok_or("no document");
    let old = current()?;
    let roots = |ui: &Runtime| {
        ui.inspect()
            .components
            .iter()
            .filter(|c| c.parent.is_none())
            .count()
    };
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    let pin = ui.find_descendant(&root, "pin-instrument")?.ok_or("pin")?;
    ui.focus(&pin)?;
    let candidate = OpenDocument::new(Rc::new(RefCell::new(Song::connection_lab()?)));
    for incumbent in [&stale, &root] {
        let view = if incumbent == &root {
            Row::new([Label::new("A").key("a"), Label::new("B").key("a")]).key("studio")
        } else {
            Label::new("Next").key("next")
        };
        assert!(ui.replace_root(incumbent, view).is_err());
        assert_eq!(roots(&ui), 1);
        assert_eq!(ui.focused().as_ref(), Some(&pin));
        assert!(Rc::ptr_eq(&current()?, &old));
    }
    let next = ui.replace_root(&root, Label::new("Next").key("studio"))?;
    assert_eq!(roots(&ui), 1);
    assert!(ui.focused().is_none());
    assert_eq!(ui.key(&next)?, "studio");
    endpoint.attach(&candidate);
    assert!(Rc::ptr_eq(&current()?, &candidate));
    Ok(())
}

mod delivery_checks;
mod window_delivery;

#[test]
fn studio_card_and_mcp_share_the_document_and_revision() -> Result<(), Error> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280.0, 820.0, 1.0)?)?;
    let (endpoint, server) = Endpoint::channel(&mut ui)?;
    let tools = server.tools.list_all();
    assert_eq!(tools.len(), 4);
    for tool in tools {
        assert_eq!(
            tool.input_schema.get("additionalProperties"),
            Some(&Value::Bool(false)),
            "{}",
            tool.name
        );
    }
    let song = Song::connection_lab()?;
    let (_, node, _) = song
        .parameter_nodes()?
        .into_iter()
        .find(|(_, _, kind)| kind == "envelope")
        .ok_or("Fixture envelope")?;
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("envelope.ptz.zip");
    let root = crate::app::mount_document(
        &mut ui,
        song,
        Some(path.clone()),
        Some(endpoint.clone()),
        "studio".into(),
    )?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    let project = call(&mut ui, &server, Operation::Project)??;
    let token = project["document"].as_str().ok_or("Open token")?;
    let revision = project["revision"].as_str().ok_or("Revision")?.to_owned();
    let write = |revision: &str| {
        Operation::Write(Write {
            document: token.into(),
            node: node.as_u64().to_string(),
            path: "/attack".into(),
            expected_revision: revision.into(),
            native_json: "0.125".into(),
        })
    };
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let (reply, _receive) = oneshot::channel();
    server
        .sender
        .send(Request {
            op: write(&revision),
            cancellation: cancelled,
            reply,
        })
        .map_err(|e| format!("{e:?}"))?;
    let committed = call(&mut ui, &server, write(&revision))??;
    assert_eq!(committed["field"]["native_value"], 0.125);
    assert_ne!(committed["revision"], project["revision"]);
    assert!(call(&mut ui, &server, write(&revision))?.is_err());
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    let card = ui
        .find_descendant(&root, &format!("node-{}", node.as_u64()))?
        .ok_or("Envelope card")?;
    let attack = ui.find_descendant(&card, "attack")?.ok_or("Attack field")?;
    let attack = ui
        .find_descendant(&attack, "value")?
        .ok_or("Attack value")?;
    assert_eq!(
        Driver::new(&mut ui)
            .semantics(&attack)
            .map_err(|e| e.to_string())?
            .value,
        Some(SemanticValue::Text("0.125".into()))
    );
    // Give the lower envelope card the full canvas height at 1280 × 820.
    for title in ["Keyboard", "Note history"] {
        crate::app::tests::global_tools::click(&mut ui, &root, title).map_err(|e| e.to_string())?;
    }
    let mut driver = Driver::new(&mut ui);
    driver.settle().map_err(|e| e.to_string())?;
    driver.click(&attack).map_err(|e| e.to_string())?;
    driver.type_text("12.5").map_err(|e| e.to_string())?;
    driver.key(KeyCode::Enter).map_err(|e| e.to_string())?;
    driver.settle().map_err(|e| e.to_string())?;
    let read = call(
        &mut ui,
        &server,
        Operation::Read(Field {
            document: token.into(),
            node: node.as_u64().to_string(),
            path: "/attack".into(),
        }),
    )??;
    assert_eq!(read["field"]["native_value"], 12.5);
    assert_ne!(read["revision"], committed["revision"]);
    save_and_reopen(&mut ui, &root)?;
    let restored = call(&mut ui, &server, Operation::Project)??;
    let new_token = restored["document"].as_str().ok_or("New document token")?;
    assert_ne!(token, new_token);
    let read = |document: &str| {
        Operation::Read(Field {
            document: document.into(),
            node: node.as_u64().to_string(),
            path: "/attack".into(),
        })
    };
    assert!(call(&mut ui, &server, read(token))?.is_err());
    assert_eq!(
        call(&mut ui, &server, read(new_token))??["field"]["native_value"],
        12.5
    );
    Ok(())
}
