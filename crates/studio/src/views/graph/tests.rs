//! An editor with no instrument, audio graph or project connection type.
use super::*;
use crate::views::{
    module_frame::{Chrome, Socket},
    outline::ModuleNavigation,
    ports::{Signal, SocketIndex},
};
use pert_ui::{
    Button, IntoElement, ListSelection, SelectionMode, ToolWindowController, Viewport,
    testing::Driver,
};

struct Links;

impl Adapter for Links {
    type Connection = (NodeId, NodeId);
    const NAME: &'static str = "Links";
    fn connect(&self, from: Endpoint, to: Endpoint) -> Result<Self::Connection, &'static str> {
        Ok((from.module, to.module))
    }
    fn hint(&self, _: &Self::Connection) -> Result<&'static str, &'static str> {
        Ok("Link")
    }
}

#[test]
fn added_cards_keep_distinct_sockets_and_reverse_drag_uses_editor_connection()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(900., 600., 1.)?)?;
    let navigation = ModuleNavigation {
        icons: crate::icons::Icons::register(&ui)?,
        selection: ListSelection::new(&ui, SelectionMode::Single),
        locate: ui.signal(None),
        trace: ui.signal(None),
        panels: ToolWindowController::new(),
        mixer: None,
    };
    let empty = GraphCanvas::new(Links, Scene::default(), &navigation, Origin::default(), &[])?;
    empty.remember_session();
    let mut scene = Scene::default();
    let source = NodeId::try_from(17)?;
    let target = NodeId::try_from(4)?;
    for (id, direction) in [
        (source, PortDirection::Output),
        (target, PortDirection::Input),
    ] {
        let title = card_key(id);
        let frame = ModuleFrame::new(
            &ui,
            Chrome {
                icon: navigation.icons.synth_module.clone(),
                title,
                category: None,
                about: String::new(),
                status: String::new(),
            },
            pert_ui::Column::new([Button::new("Link", |_| Ok(())).key("focus-target")])
                .key("content"),
            &[Socket {
                key: ports::socket_key(direction, "event"),
                port: Port {
                    direction,
                    id: SocketIndex::try_from(0)?,
                    signal: Signal::Gate,
                },
                label: "Event".into(),
                help: "Event".into(),
                connected: false,
            }],
        )?;
        scene.push(id, frame);
    }
    let mut canvas = GraphCanvas::new(Links, scene, &navigation, Origin::default(), &[])?;
    canvas.restore_session(empty.session())?;
    for node in &canvas.nodes {
        assert!(node.measured(Size::new(160., 140.)?, false));
    }
    canvas.place_added_cards()?;
    let [left, right] = canvas.nodes.as_slice() else {
        panic!("expected two cards")
    };
    assert!(left.position.get().x() + left.size.get().width() < right.position.get().x());
    let hit = |node: &Node| -> Result<Endpoint, Box<dyn std::error::Error>> {
        let ep = Endpoint::new(node.id, node.ports[0]);
        let point = canvas.endpoint_position(ep)?.ok_or("missing endpoint")?;
        canvas
            .socket_at(point)?
            .ok_or_else(|| "socket missed".into())
    };
    let output = hit(left)?;
    let input = hit(right)?;
    assert_eq!(canvas.propose_cable(input, output)?, (source, target));
    assert!(canvas.propose_cable(input, input).is_err());
    let root = ui.mount_tree(Element::new("graph", canvas))?;
    Driver::new(&mut ui).settle()?;
    for id in [source, target] {
        let card = ui
            .find_descendant(&root, &card_key(id))?
            .ok_or("missing card")?;
        let button = ui
            .find_descendant(&card, "focus-target")?
            .ok_or("missing button")?;
        ui.focus(&button)?;
        Driver::new(&mut ui).settle()?;
        assert_eq!(
            navigation.selection.active().get()?,
            Some(format!("module-node-{}", id.as_u64()))
        );
        let selected = ui.inspect().components.into_iter().find_map(|component| {
            match component.details.properties.get("selected_module") {
                Some(InspectValue::Text(key)) => Some(key.clone()),
                _ => None,
            }
        });
        assert_eq!(selected, Some(card_key(id)));
    }
    Ok(())
}
