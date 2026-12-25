//! The line under every editor: the latest message, or what the view can do.
use pert_ui::{ColorRole, Dynamic, MetricRole, TextOverflow, TextStyle, Tooltip, prelude::*};

/// Shows `message`, or `hint` while there is none. The message label has `key`.
pub(crate) fn line(
    key: &'static str,
    message: &ReadSignal<String>,
    hint: &ReadSignal<String>,
) -> Result<Element, RuntimeError> {
    let shown = ReadSignal::combine((message, hint), |(message, hint)| {
        if message.is_empty() {
            (false, hint.clone())
        } else {
            (true, message.clone())
        }
    })?;
    Ok(Dynamic::new(shown, move |_, (urgent, text)| {
        let (key, role) = if *urgent {
            (key, ColorRole::OnSurface)
        } else {
            ("hint", ColorRole::Muted)
        };
        let label = Label::new(text.clone())
            .style(TextStyle::Caption)
            .color_role(role)
            .overflow(TextOverflow::Ellipsis)
            .key(key);
        pert_ui::Container::new(Tooltip::new(label, text.clone()).key("status-text-help"))
            .padding_x(MetricRole::ControlPaddingX)
            .padding_y(2)
            .key("inset")
    })
    .key(format!("{key}-line")))
}

/// A hint that never changes.
pub(crate) fn fixed(ui: &Runtime, hint: &str) -> ReadSignal<String> {
    ui.signal(hint.to_owned()).read_only()
}
