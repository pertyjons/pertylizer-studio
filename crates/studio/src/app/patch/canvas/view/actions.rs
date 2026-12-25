//! The buttons that open the picker, and what each one offers.
use super::*;
use crate::components::toolbar;

impl Palette {
    pub(super) fn add_module(self: &Rc<Self>, picker: &QuickPickController) -> Element {
        let active = self.active.clone();
        let source = self.clone();
        let open = picker.clone();
        let help = "Add a module. Right-click the canvas to add one at the pointer";
        toolbar::primary(
            "add-module",
            pert_ui::Icon::Add,
            "Add module",
            help,
            move |_| {
                if active.get()?.is_some() {
                    let items = catalogue(&source.maps.get()?).into_iter();
                    let items = items.map(|item| {
                        let icon = source.icons.module(&item.key);
                        item.icon(icon)
                    });
                    open.open(items.collect::<Vec<_>>())?;
                }
                Ok(())
            },
        )
    }

    pub(super) fn connections(self: &Rc<Self>, picker: &QuickPickController) -> Element {
        let open_edges = picker.clone();
        let state = self.clone();
        let icon = self.icons.patch_cable.clone();
        let help = "Connect or disconnect modules from a list";
        toolbar::action("connections", icon, "Connections", help, true, move |_| {
            let Some(key) = state.active.get()? else {
                return Ok(());
            };
            let Some(editor) = state.instruments.get(&key) else {
                return Ok(());
            };
            let song = editor.song.borrow();
            let snapshot = song.core.snapshot();
            let graph = &snapshot
                .document()
                .data()
                .instruments
                .iter()
                .find(|i| i.id == editor.id)
                .ok_or(RuntimeError::Unmounted)?
                .patch
                .graph;
            let names = crate::views::patch::PatchNames::new(&graph.nodes)
                .map_err(pert_ui::ApplicationError::from)?;
            let mut items = Vec::new();
            let choices = crate::song::Connections::new(graph)
                .map_err(Error::from)
                .and_then(|connections| connections.choices())
                .map_err(pert_ui::ApplicationError::from)?;
            for cable in choices {
                let label = names
                    .connection(&cable.from, &cable.to)
                    .map_err(pert_ui::ApplicationError::from)?;
                items.push(PickItem::new(
                    format!(
                        "connect/{}/{}/{}/{}/{}",
                        graph.id.as_u64(),
                        cable.from.node.as_u64(),
                        cable.from.port.as_str(),
                        cable.to.node.as_u64(),
                        cable.to.port.as_str()
                    ),
                    format!("Connect {label}"),
                ));
            }
            if items.is_empty() {
                items.push(
                    PickItem::new("no-connect", "No compatible direct cable")
                        .detail("Add compatible modules or disconnect an occupied input.")
                        .disabled(true),
                );
            }
            for edge in &graph.edges {
                let label = names
                    .connection(&edge.from, &edge.to)
                    .map_err(pert_ui::ApplicationError::from)?;
                items.push(PickItem::new(
                    format!("disconnect-{}", edge.id.as_u64()),
                    format!("Disconnect {label}"),
                ));
            }
            open_edges.open(items)
        })
    }

    pub(super) fn reset_parameter(
        self: &Rc<Self>,
        picker: &QuickPickController,
    ) -> Result<Element, RuntimeError> {
        let state = self.clone();
        let open_reset = picker.clone();
        let icon = self.icons.reset_default.clone();
        let selected_module = state.selection.active().map(|key| {
            key.as_deref()
                .is_some_and(|path| crate::views::graph::selection_node(path).is_some())
        })?;
        let help = "Reset a parameter on the selected module";
        Ok(toolbar::action(
            "reset-parameter",
            icon,
            "Reset parameter",
            help,
            selected_module,
            move |_| {
                let Some(instrument) = state
                    .active
                    .get()?
                    .and_then(|key| state.instruments.get(&key))
                else {
                    return Ok(());
                };
                let selected = state.selection.active().get()?.unwrap_or_default();
                let key = selected.split('/').next().unwrap_or_default();
                let song = instrument.song.borrow();
                let snapshot = song.core.snapshot();
                let instance = snapshot
                    .document()
                    .data()
                    .instruments
                    .iter()
                    .find(|i| i.id == instrument.id)
                    .ok_or(RuntimeError::Unmounted)?;
                let mut items = Vec::new();
                for node in instance
                    .patch
                    .graph
                    .nodes
                    .iter()
                    .chain(&instance.channel.inserts.nodes)
                    .filter(|n| crate::views::graph::selection_key(n.id) == key)
                {
                    for field in crate::views::module::ModuleSpec::read(node)
                        .map_err(pert_ui::ApplicationError::from)?
                        .resets()
                    {
                        items.push(
                            PickItem::new(
                                format!(
                                    "reset/{}/{}{}",
                                    node.id.as_u64(),
                                    field.node.as_u64(),
                                    field.path
                                ),
                                field.label,
                            )
                            .detail(field.detail),
                        );
                    }
                }
                open_reset.open(items)
            },
        ))
    }
}
