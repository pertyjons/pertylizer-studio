//! Shared module header, socket rails, content and footer.
mod layout;
mod paint;
use super::ports::{self, Port, SignalStyle};
use super::style::*;
use crate::components::toolbar;
use pert_ui::component::*;
use pert_ui::{Icon, Label, ListSelection, Menu, MenuItem, Popover, Runtime, Tooltip, View};
use perty_project::authoring::presentation::{Category, PortDirection};
use std::cell::Cell;

/// What a card says about its module's type.
pub(crate) struct Chrome {
    pub(super) title: String,
    pub(super) icon: pert_ui::IconGlyph,
    pub(super) category: Option<Category>,
    pub(super) about: String,
    pub(super) status: String,
}

/// The prefix of a socket label's key. Sockets start with `in-` or `out-`
/// and the frame's own parts with neither, so no port name can collide.
const LABEL: &str = "name-";

/// A socket as its card shows it.
pub(crate) struct Socket {
    /// The element key, `in-cutoff_cv`.
    pub key: String,
    pub port: Port,
    pub label: String,
    pub help: String,
    pub connected: bool,
}

pub(crate) struct ModuleFrame {
    pub(super) category: Option<Category>,
    selection: Option<(ListSelection, String)>,
    ports: Vec<Port>,
    keys: Vec<(String, Port)>,
    connected: Vec<Port>,
    /// The keys of the outputs Mod Matrix routes read, and their last value.
    routed: Option<ReadSignal<Vec<String>>>,
    routed_now: Vec<String>,
    children: Vec<Element>,
    /// The input and output rail widths of the last arrangement.
    rails: Cell<(f32, f32)>,
}

impl ModuleFrame {
    /// The canvas attaches its own selection when it mounts the frame.
    /// Standalone gallery cards have no outline to select.
    #[must_use]
    pub(super) fn select_on_focus(mut self, selection: ListSelection, row: String) -> Self {
        self.selection = Some((selection, row));
        self
    }

    pub(super) fn ports(&self) -> &[Port] {
        &self.ports
    }

    /// The socket a child belongs to, and whether the child is its label.
    fn port(&self, key: &str) -> Option<(Port, bool)> {
        let (key, label) = key
            .strip_prefix(LABEL)
            .map_or((key, false), |key| (key, true));
        self.keys
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, port)| (*port, label))
    }

    /// Each side's rail: wide enough for its sockets' labels, or nothing.
    fn rails(&self, labels: &[(Port, f32)]) -> (f32, f32) {
        let rail = |direction| {
            if !self.ports.iter().any(|port| port.direction == direction) {
                return 0.0;
            }
            let label = labels
                .iter()
                .filter(|(port, _)| port.direction == direction)
                .map(|(_, width)| *width)
                .fold(0.0_f32, f32::max);
            (SOCKET_INSET + LABEL_GAP + label + 6.0).max(RAIL_WIDTH)
        };
        (rail(PortDirection::Input), rail(PortDirection::Output))
    }

    pub(super) fn new(
        ui: &Runtime,
        chrome: Chrome,
        content: Element,
        sockets: &[Socket],
    ) -> Result<Self, RuntimeError> {
        let title = chrome.title;
        let show_status = ui.signal(true);
        let menu = Menu::icon(
            ui,
            Icon::MoreVertical,
            format!("{title} options"),
            vec![
                MenuItem::toggle("show-status", show_status.clone(), "Show status"),
                MenuItem::separator(),
                MenuItem::new("settings", "Module settings (not connected)", |_| Ok(())).disabled(),
            ],
        )?;
        let info_open = ui.signal(false);
        let info = Popover::new(
            info_open.clone(),
            toolbar::action(
                "show-info",
                Icon::Info,
                format!("About {title}"),
                format!("What {title} does"),
                true,
                move |_| info_open.set(true),
            ),
            Element::new("description", Label::new(chrome.about)),
        );
        let mut children = vec![
            Element::new("title", Label::new(title.clone()).leading_icon(chrome.icon)),
            Element::new("info", info),
            Element::new("options", menu),
            content,
            Element::new(
                "footer",
                View::new(Element::new(
                    "status",
                    Label::new(chrome.status).style(pert_ui::TextStyle::Caption),
                ))
                .visible_signal(show_status.read_only()),
            ),
        ];
        for (direction, key, caption) in [
            (PortDirection::Input, "rail-in", "IN"),
            (PortDirection::Output, "rail-out", "OUT"),
        ] {
            if sockets
                .iter()
                .any(|socket| socket.port.direction == direction)
            {
                children.push(Element::new(
                    key,
                    Label::new(caption)
                        .style(pert_ui::TextStyle::Caption)
                        .color_role(ColorRole::Muted),
                ));
            }
        }
        for socket in sockets {
            let help = format!("{title} · {}", socket.help);
            // The socket and its label each show the help.
            children.push(Element::new(
                socket.key.clone(),
                Tooltip::new(Element::new("hit", Label::new(String::new())), help.clone()),
            ));
            children.push(Element::new(
                format!("{LABEL}{}", socket.key),
                Tooltip::new(
                    Element::new(
                        "label",
                        Label::new(socket.label.clone()).style(pert_ui::TextStyle::Caption),
                    ),
                    help,
                ),
            ));
        }
        Ok(Self {
            category: chrome.category,
            selection: None,
            children,
            connected: sockets
                .iter()
                .filter(|socket| socket.connected)
                .map(|socket| socket.port)
                .collect(),
            routed: None,
            routed_now: Vec::new(),
            ports: sockets.iter().map(|socket| socket.port).collect(),
            keys: sockets
                .iter()
                .map(|socket| (socket.key.clone(), socket.port))
                .collect(),
            rails: Cell::new((0.0, 0.0)),
        })
    }
}

impl ModuleFrame {
    /// Marks the outputs whose socket keys the signal lists as read by a Mod
    /// Matrix route.
    pub(crate) fn routed(mut self, keys: ReadSignal<Vec<String>>) -> Self {
        self.routed = Some(keys);
        self
    }
}

impl Component for ModuleFrame {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.children)
    }

    fn inspect(&self) -> ComponentDetails {
        ComponentDetails {
            properties: [(
                "routed_outputs".to_owned(),
                InspectValue::Text(self.routed_now.join(" ")),
            )]
            .into_iter()
            .collect(),
            ..ComponentDetails::default()
        }
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        if let Some(routed) = &self.routed {
            self.routed_now = cx.read_paint(routed)?;
        }
        Ok(())
    }

    fn focus_within_changed(
        &mut self,
        _: &mut EventContext,
        within: bool,
    ) -> Result<(), RuntimeError> {
        if within && let Some((selection, row)) = &self.selection {
            selection.set_active(Some(row.clone()))?;
        }
        Ok(())
    }

    fn measure(&self, cx: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        let natural = Constraints::default();
        let control_height = cx.metric(MetricRole::ControlHeight);
        let title_height = title_height(control_height);
        let actions_width = title_actions_width(control_height);
        let mut labels = Vec::new();
        for index in 0..cx.len() {
            if let Some((port, true)) = self.port(cx.key(index)?) {
                labels.push((port, cx.measure(index, natural)?.width()));
            }
        }
        let (left, right) = self.rails(&labels);
        let mut width = 0.0_f32;
        let mut body = None;
        for index in 0..cx.len() {
            match cx.key(index)? {
                "title" => {
                    width =
                        width.max(cx.measure(index, natural)?.width() + actions_width + TITLE_INSET)
                }
                "footer" => {
                    width = width.max(cx.measure(index, natural)?.width() + 2.0 * CONTENT_INSET)
                }
                "content" => {
                    width = width.max(
                        cx.measure(index, natural)?.width() + left + right + 2.0 * CONTENT_INSET,
                    );
                    body = Some(index);
                }
                _ => (),
            }
        }
        let content_width = width - left - right - 2.0 * CONTENT_INSET;
        let body = body.ok_or(RuntimeError::Unmounted)?;
        let height = cx
            .measure(body, Constraints::new(Some(content_width), None)?)?
            .height()
            + 2.0 * CONTENT_INSET;
        let mut rail_height = 0.0_f32;
        for port in &self.ports {
            let anchor = ports::socket(Size::new(width, 0.0)?, &self.ports, *port, title_height)?;
            rail_height = rail_height.max(anchor.y() - title_height + PITCH / 2.0);
        }
        Ok(Size::new(
            width,
            title_height + height.max(rail_height) + FOOTER_HEIGHT,
        )?)
    }

    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        self.arrange_card(cx, size)
    }

    fn paint(&self, painter: &mut Painter) -> Result<(), DrawError> {
        self.paint_card(painter)
    }
}
