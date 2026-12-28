//! Shared editor panel defaults. Each view retains its controller and workspace keys.
pub(crate) mod inspector;
use pert_ui::{
    EdgeMode, Icon, ToolEdge, ToolWindow, ToolWindowController, ToolWindowLayout, prelude::*,
};

pub(crate) const INSET: u16 = 6;

pub(crate) fn editor(
    center: Element,
    controller: &ToolWindowController,
    icons: &crate::icons::Icons,
) -> ToolWindowLayout {
    ToolWindowLayout::new(center)
        .controller(controller)
        .option_icons(icons.panel_options.clone())
        .edge(ToolEdge::Left, EdgeMode::Stripe)
        .edge(ToolEdge::Right, EdgeMode::Stripe)
}

/// The controls of a tool panel in one inset column.
pub(crate) fn form(rows: Vec<Element>) -> Element {
    let rows = Column::new(rows)
        .gap(INSET)
        .align(pert_ui::Align::Stretch)
        .key("rows");
    pert_ui::Container::new(rows).padding(INSET).key("inset")
}

/// Names a control for inspection and assistive technology when its visible
/// label is drawn elsewhere.
pub(crate) fn named(label: &str, control: Element) -> Element {
    let key = format!("{}-field", control.key());
    pert_ui::Field::new(control)
        .label(label.to_owned())
        .hide_label()
        .key(key)
}

/// The width of the lists at the left edge of every editor.
pub(crate) const BROWSER_WIDTH: u16 = 224;

/// A list at the left edge of an editor.
pub(crate) fn browser(
    key: &str,
    title: &str,
    body: Element,
    icon: impl Into<pert_ui::IconSource>,
) -> ToolWindow {
    ToolWindow::new(key, title.to_owned(), body)
        .icon(icon)
        .extent(BROWSER_WIDTH.into())
}

/// Match the adjacent panel menu and hide actions.
pub(crate) fn header_action(
    key: &'static str,
    icon: Icon,
    name: &'static str,
    action: impl FnMut(&mut pert_ui::EventContext) -> Result<(), RuntimeError> + 'static,
) -> Element {
    let button = Button::icon(icon, name, action).frameless().key(key);
    pert_ui::Tooltip::new(button, name).key(format!("{key}-help"))
}
