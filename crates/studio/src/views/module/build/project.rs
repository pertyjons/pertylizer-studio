//! Project-level parameter browser. Cards and rows consume the same module spec.
use super::*;
use crate::components::status::Message;
use crate::views::outline::Outline;
use perty_project::authoring::parameter_fields::grid::GridSource;

/// Project-owned graphs outside the instrument patch and channel canvases.
pub(crate) fn project_parameters(
    ui: &mut Runtime,
    owner: &Rc<RefCell<Song>>,
    live: &mut Live,
) -> Result<Element, RuntimeError> {
    let snapshot = owner.borrow().core.snapshot();
    let document = snapshot.document();
    let project = document.data();
    let mut graphs = BTreeMap::from([(project.master.effects.id, "Master effects".to_owned())]);
    for bus in &project.returns {
        graphs.insert(
            bus.effects.id,
            format!("{} · return effects", bus.metadata.name),
        );
    }
    for grid in &project.mod_grids {
        graphs.insert(
            grid.data().id,
            format!("{} · modulation grid", grid.data().name),
        );
    }
    for grid in &project.note_graphs {
        graphs.insert(grid.id, format!("{} · note grid", grid.name));
    }
    let mut tree = Outline::default();
    let status = owner.borrow().editor_status(ui);
    for (graph, name) in &graphs {
        tree.add("", &format!("graph-{}", graph.as_u64()), name.clone());
    }
    let effects = project
        .dsp_graph_captures()
        .filter(|capture| graphs.contains_key(&capture.graph().id))
        .flat_map(|capture| {
            let graph = capture.graph();
            graph
                .nodes
                .iter()
                .map(move |node| (graph.id, node.id, ModuleSpec::read(node)))
        });
    let notes = project.note_graphs.iter().flat_map(|grid| {
        grid.nodes.iter().map(move |node| {
            (
                grid.id,
                node.id,
                ModuleSpec::grid(node.id, GridSource::Note(&node.config)),
            )
        })
    });
    let mods = project.mod_grids.iter().flat_map(|grid| {
        grid.data().nodes.iter().map(move |node| {
            (
                grid.data().id,
                node.id,
                ModuleSpec::grid(node.id, GridSource::Mod(&node.config)),
            )
        })
    });
    for (graph, id, spec) in effects.chain(notes).chain(mods) {
        let spec = spec.map_err(app_error)?;
        let kind = spec.kind;
        let node = format!("node-{}", id.as_u64());
        tree.add(
            &format!("graph-{}", graph.as_u64()),
            &node,
            format!("{} · {}", kind.name(), id.as_u64()),
        );
        for group in spec.groups {
            let id = group.node;
            let prefix = group.prefix();
            let fields = match group.fields {
                Ok(fields) => fields,
                Err(error) => {
                    tree.add(&node, &format!("{node}/{prefix}error"), error.to_string());
                    continue;
                }
            };
            for field in fields {
                let key = format!("{node}/{prefix}{}", field.key());
                let part =
                    Rc::new(Part::bind(ui, owner, id, &status, field, live).map_err(app_error)?);
                tree.add_content(&node, &key, part.outline(None, "row".to_owned()));
            }
        }
    }
    let selection = pert_ui::ListSelection::new(ui, pert_ui::SelectionMode::Single);
    let controller = pert_ui::TreeController::new(ui, selection, pert_ui::TreeSource::new(tree))?;
    for graph in graphs.keys() {
        controller.set_expanded(&format!("graph-{}", graph.as_u64()), true)?;
    }
    Ok(Column::new([
        pert_ui::Tree::new(&controller, MetricRole::ControlHeight)?.key("project-parameters-tree"),
        Label::new(status.map(Message::to_string)?)
            .reserve_line(true)
            .key("field-status"),
    ])
    .key("project-parameters"))
}
