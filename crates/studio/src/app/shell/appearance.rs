//! Status bar shortcuts for the shared interface zoom.
use super::Commands;
use pert_ui::{Tooltip, UiZoom, prelude::*};

#[derive(Clone, Copy)]
enum Zoom {
    Out,
    In,
    Reset,
}

impl Zoom {
    fn next(self, current: UiZoom) -> UiZoom {
        match self {
            Self::Out => current.decreased(),
            Self::In => current.increased(),
            Self::Reset => UiZoom::default(),
        }
    }

    fn action(
        self,
        commands: &Commands,
    ) -> impl Fn(&mut EventContext) -> Result<(), RuntimeError> + 'static {
        change(commands, move |ui| {
            let settings = ui.ui_settings();
            settings.set_zoom(self.next(settings.zoom()?)).map(|_| ())
        })
    }
}

fn change(
    commands: &Commands,
    update: impl Fn(&Runtime) -> Result<(), RuntimeError> + Copy + 'static,
) -> impl Fn(&mut EventContext) -> Result<(), RuntimeError> + 'static {
    let preferences = commands.preferences.clone();
    move |cx| {
        let preferences = preferences.clone();
        cx.defer(move |ui| {
            update(ui)?;
            preferences.save(ui)
        })?;
        Ok(())
    }
}

pub(super) fn controls(ui: &Runtime, commands: &Commands) -> Result<Element, RuntimeError> {
    let icons = &commands.icons;
    let zoom = ui.ui_settings().zoom_binding()?;
    let percent = zoom.map(|value| format!("{:.0}%", value.get() * 100.))?;
    let out = Button::icon(
        icons.zoom_out.clone(),
        "Zoom out",
        Zoom::Out.action(commands),
    )
    .enabled(zoom.map(|v| *v != UiZoom::MIN)?)
    .frameless()
    .key("zoom-out");
    let plus = Button::icon(icons.zoom_in.clone(), "Zoom in", Zoom::In.action(commands))
        .enabled(zoom.map(|v| *v != UiZoom::MAX)?)
        .frameless()
        .key("zoom-in");
    let reset = Button::icon(
        icons.zoom_actual_size.clone(),
        "Reset zoom (1:1)",
        Zoom::Reset.action(commands),
    )
    .frameless()
    .key("zoom-reset");
    Ok(Row::new([
        Tooltip::new(out, "Zoom out").key("zoom-out-help"),
        Label::new(percent).key("zoom-value"),
        Tooltip::new(plus, "Zoom in").key("zoom-in-help"),
        Tooltip::new(reset, "Reset zoom to 100%").key("zoom-reset-help"),
    ])
    .gap(0)
    .align(pert_ui::Align::Center)
    .key("zoom-controls"))
}
