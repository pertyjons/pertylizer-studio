use super::*;
use pert_ui::{TextCommand, WidgetId};
use perty_project::authoring::{
    operations::{GraphTarget, NativeNodeFactory, NodeDraft, ProjectOperation},
    presentation::lfo,
};

fn add(song: &mut Song, description: &str, factory: NativeNodeFactory) -> Result<String, Error> {
    let graph = song.core.snapshot().document().data().instruments[0]
        .patch
        .graph
        .id;
    song.apply(ProjectOperation::AddNode {
        graph: GraphTarget::Existing(graph),
        draft: NodeDraft {
            description: description.into(),
            factory,
        },
    })?;
    let snapshot = song.core.snapshot();
    let node = snapshot
        .document()
        .dsp_graph(graph)
        .ok_or("Missing graph")?
        .nodes
        .iter()
        .find(|n| n.description == description)
        .ok_or("Missing node")?;
    Ok(node.id.as_u64().to_string())
}

fn enter(
    ui: &mut Runtime,
    root: &WidgetId,
    node: &str,
    key: &str,
    text: &str,
) -> Result<(), Error> {
    let card = ui
        .find_descendant(root, &format!("node-{node}"))?
        .ok_or("Missing card")?;
    let row = ui.find_descendant(&card, key)?.ok_or("Missing card row")?;
    let field = ui.find_descendant(&row, "value")?.ok_or("Missing value")?;
    ui.text_command(&field, TextCommand::BeginEdit)?;
    let mut driver = Driver::new(ui);
    driver.type_text(text).map_err(|e| e.to_string())?;
    driver.key(KeyCode::Enter).map_err(|e| e.to_string())?;
    driver.settle().map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn exact_card_and_mcp_values_survive_native_archive_reopen() -> Result<(), Error> {
    for (seed, rate) in [(16_777_216, "0.125"), (16_777_217, "1000")] {
        check_round_trip(seed, rate)?;
    }
    Ok(())
}

fn check_round_trip(seed: u32, rate: &str) -> Result<(), Error> {
    let mut song = Song::connection_lab()?;
    let gates = || -> Result<NativeNodeFactory, Error> {
        Ok(NativeNodeFactory::RandomGates(serde_json::from_value(
            json!({
                "density":0.5,"seed":1,"burst":0.0,"gate_len":0.5
            }),
        )?))
    };
    let ui_seed = add(&mut song, "UI seed", gates()?)?;
    let mcp_seed = add(&mut song, "MCP seed", gates()?)?;
    let oscillator = add(
        &mut song,
        "LFO",
        NativeNodeFactory::Lfo(lfo::creation_preset()?),
    )?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let (endpoint, server) = Endpoint::channel(&mut ui)?;
    let directory = tempfile::tempdir()?;
    let root = crate::app::mount_document(
        &mut ui,
        song,
        Some(directory.path().join("exact.ptz.zip")),
        Some(endpoint),
        "studio".into(),
    )?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    enter(&mut ui, &root, &ui_seed, "seed", &seed.to_string())
        .map_err(|e| format!("Seed entry: {e}"))?;
    enter(&mut ui, &root, &oscillator, "rate", rate).map_err(|e| format!("Rate entry: {e}"))?;
    enter(&mut ui, &root, &oscillator, "phase", "359.9999784")?;
    let project = call(&mut ui, &server, Operation::Project)??;
    let document = project["document"].as_str().ok_or("Missing token")?;
    let written = call(
        &mut ui,
        &server,
        Operation::Write(Write {
            document: document.into(),
            node: mcp_seed.clone(),
            path: "/seed".into(),
            expected_revision: project["revision"]
                .as_str()
                .ok_or("Missing revision")?
                .into(),
            native_json: seed.to_string(),
        }),
    )??;
    assert_eq!(
        written["field"]["native_value"].as_u64(),
        Some(u64::from(seed))
    );
    save_and_reopen(&mut ui, &root).map_err(|e| format!("Save and reopen: {e}"))?;
    let reopened = call(&mut ui, &server, Operation::Project)??;
    let new_document = reopened["document"].as_str().ok_or("Missing new token")?;
    assert_ne!(new_document, document);
    for id in [&ui_seed, &mcp_seed] {
        let read = call(
            &mut ui,
            &server,
            Operation::Read(Field {
                document: new_document.into(),
                node: id.clone(),
                path: "/seed".into(),
            }),
        )??;
        assert_eq!(
            read["field"]["native_value"].as_u64(),
            Some(u64::from(seed))
        );
    }
    let discovered = call(
        &mut ui,
        &server,
        Operation::List(Node {
            document: new_document.into(),
            node: oscillator.clone(),
        }),
    )??;
    let fields = discovered["fields"].as_array().ok_or("Missing fields")?;
    let field = |path: &str| {
        fields
            .iter()
            .find(|f| f["path"] == path)
            .ok_or("Missing field")
    };
    let rate_field = field("/rate")?;
    assert_eq!(rate_field["display_unit"], "Hz");
    assert_eq!(rate_field["maximum"], 50);
    assert_eq!(
        rate_field["native_bounds"]["maximum"].as_f64(),
        Some(f64::from(f32::MAX))
    );
    assert_eq!(rate_field["native_value"].as_f64(), Some(rate.parse()?));
    assert_eq!(rate_field["display_value"].as_f64(), Some(rate.parse()?));
    let phase = field("/phase")?;
    assert_eq!(phase["display_unit"], "degrees");
    assert_eq!(phase["display_value"].as_f64(), Some(359.9999784));
    assert_eq!(
        serde_json::from_value::<f32>(phase["native_value"].clone())?.to_bits(),
        1.0_f32.next_down().to_bits()
    );
    Ok(())
}
