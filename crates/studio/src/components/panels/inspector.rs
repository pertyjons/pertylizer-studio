//! Inspector window, selection mode and page furniture shared across editors.
use pert_ui::{Dynamic, Menu, MenuItem, RegionLayout, Tab, ToolEdge, ToolWindow, prelude::*};

pub(crate) fn window(icons: &crate::icons::Icons, body: Element, actions: Element) -> ToolWindow {
    ToolWindow::new("inspector", "Inspector", body)
        .actions(actions)
        .edge(ToolEdge::Right)
        .icon(icons.inspector.clone())
        .extent(348.into())
}

/// What a panel says while it has nothing to show.
pub(crate) fn empty(text: &str) -> Element {
    super::form(vec![Label::new(text.to_owned()).key("empty")])
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode<T> {
    Follow,
    AutoOpen,
    Pinned(T),
}

use pert_ui::{ToolWindowController, component::UpdateContext};
use std::{cell::Cell, rc::Rc};

/// Selection history belongs to the workspace, even when its canvas is rebuilt.
#[derive(Clone)]
pub(crate) struct Follow<T: Copy> {
    active: ReadSignal<Option<T>>,
    mode: Signal<Mode<T>>,
    previous: Rc<Cell<Option<T>>>,
    panels: ToolWindowController,
    chosen: fn(T, Option<T>) -> bool,
    pending: bool,
}

impl<T: Copy + Eq + 'static> Follow<T> {
    pub(crate) fn new(
        active: ReadSignal<Option<T>>,
        mode: Signal<Mode<T>>,
        panels: ToolWindowController,
        chosen: fn(T, Option<T>) -> bool,
    ) -> Self {
        Self {
            active,
            mode,
            panels,
            chosen,
            previous: Rc::default(),
            pending: false,
        }
    }
    pub(crate) fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let active = cx.read(&self.active)?;
        let previous = self.previous.replace(active);
        if active != previous && active.is_some_and(|t| (self.chosen)(t, previous)) {
            self.pending = true;
            cx.notifier().request();
        }
        Ok(())
    }
    pub(crate) fn open(&mut self) -> Result<(), RuntimeError> {
        if std::mem::take(&mut self.pending)
            && self.previous.get().is_some()
            && self.mode.get()? == Mode::AutoOpen
        {
            self.panels.expand("inspector")?;
        }
        Ok(())
    }
    pub(crate) fn shown(&self) -> Result<ReadSignal<Option<T>>, RuntimeError> {
        ReadSignal::combine(
            (&self.active, &self.mode.read_only()),
            |(active, mode)| match mode {
                Mode::Pinned(id) => Some(*id),
                _ => *active,
            },
        )
    }
}

/// A hidden inspector should never build fields or serialize native nodes.
pub(crate) fn visible<T: Clone + Eq + 'static, R: Copy + Eq + 'static>(
    ui: &Runtime,
    controller: &ToolWindowController,
    shown: &ReadSignal<Option<T>>,
    revision: &ReadSignal<R>,
) -> Result<ReadSignal<Option<(T, R)>>, RuntimeError> {
    let open = controller.expanded_binding(ui, "inspector")?;
    ReadSignal::combine((shown, revision, &open), |(target, revision, open)| {
        if *open {
            target.clone().map(|t| (t, *revision))
        } else {
            None
        }
    })
}

pub(crate) fn mode_menu<T: Clone + Eq + 'static>(
    icons: &crate::icons::Icons,
    mode: &Signal<Mode<T>>,
    shown: ReadSignal<Option<T>>,
) -> Result<Element, RuntimeError> {
    let follow = icons.follow_selection.clone();
    let automatic = icons.auto_open.clone();
    let pin = icons.pin.clone();
    let enabled = shown.map(Option::is_some)?;
    let pinned = mode.map(|value| matches!(value, Mode::Pinned(_)))?;
    let state = mode.clone();
    Ok(Dynamic::new(mode.read_only(), move |cx, value| {
        let (icon, help) = match value {
            Mode::Follow => (
                follow.clone(),
                "Follow selection while open. Click to change inspector mode.",
            ),
            Mode::AutoOpen => (
                automatic.clone(),
                "Open automatically on selection. Click to change inspector mode.",
            ),
            Mode::Pinned(_) => (
                pin.clone(),
                "Pinned to this selection. Click to change inspector mode.",
            ),
        };
        let current = shown.clone();
        let lock = state.clone();
        let items = vec![
            MenuItem::radio("follow", state.clone(), Mode::Follow, "Follow selection")
                .leading_icon(follow.clone()),
            MenuItem::radio(
                "auto",
                state.clone(),
                Mode::AutoOpen,
                "Auto-open on selection",
            )
            .leading_icon(automatic.clone()),
            MenuItem::new("pin", "Pin this selection", move |_| {
                if let Some(target) = current.get()? {
                    lock.set(Mode::Pinned(target))?;
                }
                Ok(())
            })
            .leading_icon(pin.clone())
            .enabled(enabled.clone())
            .selected_signal(pinned.clone()),
        ];
        match Menu::icon(cx, icon, help, items) {
            Ok(menu) => Tooltip::new(menu.key("inspector-mode"), help).key("mode-help"),
            Err(error) => Label::new(error.to_string()).key("mode-error"),
        }
    })
    .key("inspector-actions"))
}

pub(crate) fn page(key: &str, title: &str, items: Vec<Element>) -> Tab {
    let content = Column::new(items)
        .gap(super::INSET)
        .align(Align::Stretch)
        .key("rows");
    Tab::new(
        key,
        title,
        ScrollArea::new(Container::new(content).padding(super::INSET).key("inset")).key("scroll"),
    )
    .fixed()
}

/// One object's pages under its full name.
pub(crate) fn titled(title: String, pages: Element, key: String) -> Element {
    RegionLayout::new()
        .fixed()
        .top(super::form(vec![
            Tooltip::new(
                Label::new(title.clone())
                    .overflow(pert_ui::TextOverflow::Ellipsis)
                    .key("inspect-title"),
                title,
            )
            .key("inspect-caption"),
        ]))
        .center(pages)
        .key(key)
}

/// Shared page order, keys and navigation targets for module inspectors.
pub(crate) fn module(
    title: String,
    key: &str,
    fields: Vec<Element>,
    routing: Vec<Element>,
    metadata: Vec<Element>,
    details: Vec<Element>,
    show_routing: bool,
) -> Element {
    let tabs = pert_ui::Tabs::new([
        page("values", "Parameters", fields),
        page("routing", "Routing", routing),
        page("metadata", "Metadata", metadata),
        page("details", "Fields", details),
    ])
    .selected(if show_routing { "routing" } else { "values" });

    titled(
        title,
        tabs.key("inspect-tabs"),
        format!("inspect-{key}-{show_routing}"),
    )
}
