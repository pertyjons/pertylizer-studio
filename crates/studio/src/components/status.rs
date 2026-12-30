//! The line under every editor: the latest message, or what the view can do.
mod message;
use crate::console::Level;
pub(crate) use message::{Message, Part, Place};
use pert_ui::{
    ColorRole, Dynamic, Link, MetricRole, TextOverflow, TextStyle, Tooltip,
    component::EventContext, prelude::*,
};
use std::rc::Rc;

/// Shows the part of the project that a link in a message names.
pub(crate) type Follow = Rc<dyn Fn(&mut EventContext, Place) -> Result<(), RuntimeError>>;

/// Shows `message`, or `hint` while there is none. An icon tells how serious it is, and
/// what the message names can be a link. The message has `key`.
pub(crate) fn line(
    key: &'static str,
    message: &ReadSignal<Message>,
    hint: &ReadSignal<String>,
    follow: Follow,
) -> Result<Element, RuntimeError> {
    let shown = ReadSignal::combine((message, hint), |(message, hint)| {
        if message.is_empty() {
            (false, Message::info(hint.clone()))
        } else {
            (true, message.clone())
        }
    })?;
    Ok(Dynamic::new(shown, move |_, (urgent, message)| {
        let (key, role) = if *urgent {
            (key, ColorRole::OnSurface)
        } else {
            ("hint", ColorRole::Muted)
        };
        let last = message.parts().len().saturating_sub(1);
        let mut row = vec![icon(message.level())];
        row.extend(message.parts().iter().enumerate().map(|(index, part)| {
            match part {
                Part::Text(text) => {
                    let label = Label::new(text.clone())
                        .style(TextStyle::Caption)
                        .color_role(role)
                        .overflow(TextOverflow::Ellipsis);
                    // The end of a long message gives way first.
                    if index == last {
                        label.key(key).with_grow(1)
                    } else {
                        label.key(format!("text-{index}"))
                    }
                }
                Part::Link(name, place) => {
                    let (follow, place) = (follow.clone(), *place);
                    Link::new(name.clone(), move |cx| follow(cx, place))
                        .style(TextStyle::Caption)
                        .underline(pert_ui::LinkUnderline::Always)
                        .key(format!("link-{index}"))
                }
            }
        }));
        let row = Row::new(row)
            .gap(4)
            .align(pert_ui::Align::Center)
            .key("status-text");
        pert_ui::Container::new(Tooltip::new(row, message.to_string()).key("status-text-help"))
            .padding_x(MetricRole::ControlPaddingX)
            .padding_y(2)
            .key("inset")
    })
    .key(format!("{key}-line")))
}

/// The same marks as in the Console.
pub(crate) fn icon(level: Level) -> Element {
    let (icon, role) = level.marker();
    let mark = Label::new("")
        .leading_icon(icon)
        .style(TextStyle::Caption)
        .color_role(role)
        .key("mark");
    Tooltip::new(mark, level.label()).key("level")
}

/// A hint that never changes.
pub(crate) fn fixed(ui: &Runtime, hint: &str) -> ReadSignal<String> {
    ui.signal(hint.to_owned()).read_only()
}
