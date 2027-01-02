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

/// Shows a panel that a command asked for, also when another one fills the editor over it.
pub(crate) fn show(tools: &ToolWindowController, key: &str) -> Result<(), pert_ui::RuntimeError> {
    if !tools.expand(key)? && !tools.is_maximized(key)? {
        // Nothing expands when it is open but hidden. Only one panel can fill the editor,
        // so this returns the other one to its place.
        tools.set_maximized(key, true)?;
        tools.set_maximized(key, false)?;
    }
    Ok(())
}

/// The controls of a tool panel in one inset column.
pub(crate) fn form(rows: Vec<Element>) -> Element {
    let rows = Column::new(rows)
        .gap(INSET)
        .align(pert_ui::Align::Stretch)
        .key("rows");
    inset(rows)
}

/// Keeps the edges and the scrollbar away from what a page holds.
pub(crate) fn inset(content: Element) -> Element {
    pert_ui::Container::new(content).padding(INSET).key("inset")
}

/// A bold title over the rows that belong together.
pub(crate) fn titled(
    key: &str,
    title: &'static str,
    rows: impl IntoIterator<Item = Element>,
) -> Element {
    let title = Label::new(title)
        .weight(pert_ui::FontWeight::BOLD)
        .key("heading");
    Column::new(std::iter::once(title).chain(rows))
        .gap(INSET)
        .align(pert_ui::Align::Stretch)
        .key(key.to_owned())
}

/// Text to read and copy, which takes no room while it is empty.
pub(crate) fn note(key: &str, text: &ReadSignal<String>) -> Result<Element, RuntimeError> {
    let shown = text.map(|text| !text.is_empty())?;
    let text = pert_ui::SelectableText::new(text.clone()).key(key.to_owned());
    Ok(pert_ui::View::new(text)
        .visible_signal(shown)
        .key(format!("{key}-note")))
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
