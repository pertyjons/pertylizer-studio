//! Inspector content derived from the same metadata and parameter order as the card.
use super::spec::{ModuleSpec, ModuleType};
use crate::components::status::Message;
use crate::components::toolbar;
use pert_ui::{Property, PropertyGrid, prelude::*};

use crate::{document::Error, song::Song, views::outline::Modules};
use perty_project::identity::NodeId;
use std::{cell::RefCell, rc::Rc};

impl ModuleType {
    pub(crate) fn identity(&self) -> Vec<Property> {
        let mut identity = Vec::new();
        let property = |key: &str, label: &str, text: String| {
            Property::new(key, label.to_owned(), Label::new(text).key("value"))
        };
        if let Some(info) = self.info {
            identity
                .push(property("type-name", "Module", info.name.to_owned()).help(info.description));
            identity.push(property(
                "category",
                "Category",
                info.category.name().to_owned(),
            ));
            if !info.tags.is_empty() {
                identity.push(property("tags", "Tags", info.tags.join(" · ")));
            }
        }
        identity
    }
    pub(crate) fn port_details(&self) -> Option<Element> {
        let mut ports = Vec::new();
        for port in &self.ports {
            let detail = format!(
                "{} · {} · {}\n{}",
                port.direction.id(),
                port.key,
                port.signal.id(),
                port.description
            );
            ports.push(
                Collapsible::new(port.name, Label::new(detail).key("port-detail"))
                    .expanded(false)
                    .key(format!("{}-{}", port.direction.id(), port.key)),
            );
        }
        if ports.is_empty() {
            return None;
        }
        Some(
            Collapsible::new(
                "Port details",
                Column::new(ports).align(Align::Stretch).key("ports"),
            )
            .expanded(false)
            .key("port-details"),
        )
    }
}
impl ModuleSpec<'_> {
    /// Keep the same authored ordering and hosted Script identities as the card.
    pub(crate) fn field_details(self) -> Vec<Element> {
        let mut details = Vec::new();
        for group in self.groups {
            let prefix = group.prefix();
            let fields = match group.fields {
                Ok(fields) => fields,
                Err(error) => {
                    details.push(
                        Label::new(format!("Field metadata unavailable. {error}"))
                            .key(format!("error-{}", group.node.as_u64())),
                    );
                    continue;
                }
            };
            for field in fields {
                let name = format!("{}{}", prefix, field.label);
                let item = |key: &str, label: &str, value: String| {
                    Property::new(key, label.to_owned(), Label::new(value).key("value"))
                };
                let descriptor = PropertyGrid::new([
                    item("base", "Base", field.shown(&field.value)),
                    item("reset", "Reset", field.shown(&field.reset)),
                    item("native", "Native", field.value.to_string()),
                    item("node", "Node ID", group.node.as_u64().to_string()),
                    item("path", "Path", field.path.clone()),
                ]);
                let key = format!("field-{}{}", group.node.as_u64(), field.path);
                let changed = if field.value == field.reset {
                    ""
                } else {
                    " •"
                };
                details.push(
                    Collapsible::new(
                        format!("{name}{changed}"),
                        Column::new([
                            descriptor.key("descriptor"),
                            Label::new(field.help)
                                .style(pert_ui::TextStyle::Caption)
                                .key("help"),
                        ])
                        .gap(6)
                        .align(pert_ui::Align::Stretch)
                        .key("detail"),
                    )
                    .expanded(false)
                    .key(key),
                );
            }
        }
        details
    }
}

/// Only the owning adapter knows the graph-specific navigation and native payload.
pub(crate) struct ModuleContext {
    pub id: NodeId,
    pub title: String,
    pub cables: Vec<Element>,
    pub metadata: Vec<Element>,
    pub native: String,
    pub show_routing: bool,
}

pub(crate) struct Reset {
    pub node: NodeId,
    pub path: String,
    pub label: String,
    pub detail: String,
    pub token: String,
}

impl ModuleSpec<'_> {
    pub(crate) fn resets(&self) -> Vec<Reset> {
        let mut items = Vec::new();
        for group in &self.groups {
            let Ok(entries) = &group.fields else { continue };
            for field in entries.iter().filter(|f| f.value != f.reset) {
                items.push(Reset {
                    node: group.node,
                    path: field.path.clone(),
                    label: format!("{}{}", group.prefix(), field.label),
                    detail: format!(
                        "{} → {}",
                        field.shown(&field.value),
                        field.shown(&field.reset)
                    ),
                    token: field.reset.to_string(),
                });
            }
        }
        items
    }

    fn reset_menu(
        &self,
        ui: &impl pert_ui::StateOwner,
        owner: &Rc<RefCell<Song>>,
        status: &Signal<Message>,
    ) -> Result<Option<Element>, Error> {
        let expected = owner.borrow().core.snapshot().revision().expected();
        let mut items = Vec::new();
        for reset in self.resets() {
            let target = super::binding::Target {
                owner: owner.clone(),
                node: reset.node,
                path: reset.path,
                status: status.clone(),
                mixer: None,
            };
            items.push(pert_ui::MenuItem::new(
                format!("{}{}", target.node.as_u64(), target.path),
                format!("{} · {}", reset.label, reset.detail),
                move |_| {
                    super::editor::Commit::apply(
                        &target,
                        &[(target.path.clone(), reset.token.clone())],
                        expected,
                    )
                },
            ));
        }
        if items.is_empty() {
            return Ok(None);
        }
        Ok(Some(toolbar::explained(
            "inspector-reset-parameter",
            pert_ui::Menu::new(ui, "Reset parameter", items)?,
            "Set a parameter back to its default",
        )))
    }

    /// The adapters supply contextual metadata and navigation, never the page layout.
    pub(crate) fn inspect(
        self,
        ui: &impl pert_ui::StateOwner,
        modules: &Modules,
        owner: &Rc<RefCell<Song>>,
        status: &Signal<Message>,
        context: ModuleContext,
    ) -> Result<Element, Error> {
        let ModuleContext {
            id,
            title,
            cables,
            mut metadata,
            native,
            show_routing,
        } = context;
        let key = crate::views::graph::selection_key(id);
        let mut fields = modules.controls(&format!("{key}/parameters"), "inspect-fields")?;
        fields.extend(self.reset_menu(ui, owner, status)?);
        if fields.is_empty() {
            fields.push(Label::new("No parameter controls.").key("no-fields"));
        }
        let mut routing = modules.controls(&format!("{key}/connections"), "inspect-sockets")?;
        if !cables.is_empty() {
            routing.push(
                Collapsible::new(
                    "Cables",
                    Column::new(cables)
                        .gap(6)
                        .align(Align::Stretch)
                        .key("links"),
                )
                .expanded(true)
                .key("cables"),
            );
        }
        routing.extend(self.kind.port_details());
        if routing.is_empty() {
            routing.push(Label::new("No sockets or cables.").key("no-ports"));
        }
        metadata.push(
            Collapsible::new("Native node", Label::new(native).key("native-json"))
                .expanded(false)
                .key("native"),
        );
        let mut details = self.field_details();
        if details.is_empty() {
            details.push(Label::new("No field metadata.").key("no-details"));
        }
        Ok(crate::components::panels::inspector::module(
            title,
            &key,
            fields,
            routing,
            metadata,
            details,
            show_routing,
        ))
    }
}
