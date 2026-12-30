//! Grid-specific routes and metadata inside the shared module inspector.
use super::*;
use crate::components::status::Message;
use crate::views::{module::ModuleSpec, outline::Modules};
use pert_ui::{Property, PropertyGrid};
use perty_project::identity::NodeId;

pub(super) struct Selection {
    pub id: NodeId,
    pub show_routing: bool,
}

pub(super) fn module(
    ui: &impl pert_ui::StateOwner,
    grid: Option<Grid<'_>>,
    selection: Selection,
    modules: &Modules,
    nav: &ModuleNavigation,
    owner: &SongOwner,
    status: &Signal<Message>,
) -> Result<Element, Error> {
    let Selection { id, show_routing } = selection;
    let grid = grid.ok_or("Missing grid")?;
    let nodes = grid.nodes();

    let (_, source) = nodes
        .iter()
        .copied()
        .find(|(node, _)| *node == id)
        .ok_or("Module removed. Choose Follow selection in the inspector menu.")?;
    let spec = ModuleSpec::grid(id, source)?;
    let names = grid::Names::new(grid)?;
    let mut cables = Vec::new();
    for route in names.routes(grid)? {
        if route.from != id && route.to != id {
            continue;
        }
        let far = if route.from == id {
            route.to
        } else {
            route.from
        };
        let nav = nav.clone();
        let edge = route.edge;
        cables.push(
            Link::new(route.label, move |_| nav.follow_cable(far, edge))
                .key(format!("edge-{}", edge.as_u64())),
        );
    }
    let (description, native) = match grid {
        Grid::Notes(g) => {
            let node = g
                .nodes
                .iter()
                .find(|n| n.id == id)
                .ok_or("Missing note module")?;
            (&node.description, serde_json::to_string_pretty(node)?)
        }
        Grid::Mod(g) => {
            let node = g
                .nodes
                .iter()
                .find(|n| n.id == id)
                .ok_or("Missing modulation module")?;
            (&node.description, serde_json::to_string_pretty(node)?)
        }
    };

    let mut identity = spec.kind.identity();
    let property = |key: &str, label: &str, text: String| {
        Property::new(key, label.to_owned(), Label::new(text).key("value"))
    };
    identity.extend([
        property("description", "Description", description.clone()),
        property("graph", "Graph ID", grid.id().as_u64().to_string()),
        property("node", "Node ID", id.as_u64().to_string()),
    ]);
    spec.inspect(
        ui,
        modules,
        owner,
        status,
        crate::views::module::ModuleContext {
            id,
            title: names.node(id)?.to_owned(),
            cables,
            metadata: vec![PropertyGrid::new(identity).key("identity")],
            native,
            show_routing,
        },
    )
}
