//! Shared runtime settings for the Settings menu and the status line.
use super::Commands;
use pert_ui::{Density, MenuItem, ThemeMode, Tooltip, UiZoom, prelude::*};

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

pub(super) fn menu(
    ui: &Runtime,
    commands: &Commands,
    fonts: MenuItem,
) -> Result<MenuItem, RuntimeError> {
    let icons = &commands.icons;
    let zoom = ui.ui_settings().zoom_binding()?;
    let mode = ui.theme().mode_binding()?;
    let theme = |key, name, choice| -> Result<MenuItem, RuntimeError> {
        Ok(MenuItem::new(
            key,
            name,
            change(commands, move |ui| ui.theme().set_mode(choice).map(|_| ())),
        )
        .selected_signal(mode.map(move |current| *current == choice)?))
    };
    let density = ui.theme().density_binding()?;
    let spacing = |key, name, choice| -> Result<MenuItem, RuntimeError> {
        Ok(MenuItem::new(
            key,
            name,
            change(commands, move |ui| {
                ui.theme().set_density(choice).map(|_| ())
            }),
        )
        .selected_signal(density.map(move |current| *current == choice)?))
    };
    Ok(MenuItem::submenu(
        "appearance",
        "Appearance",
        vec![
            MenuItem::new("zoom-in", "Zoom in", Zoom::In.action(commands))
                .leading_icon(icons.zoom_in.clone())
                .enabled(zoom.map(|v| *v != UiZoom::MAX)?),
            MenuItem::new("zoom-out", "Zoom out", Zoom::Out.action(commands))
                .leading_icon(icons.zoom_out.clone())
                .enabled(zoom.map(|v| *v != UiZoom::MIN)?),
            MenuItem::new(
                "zoom-reset",
                "Reset zoom (1:1)",
                Zoom::Reset.action(commands),
            )
            .leading_icon(icons.zoom_actual_size.clone()),
            MenuItem::separator(),
            theme("light", "Light", ThemeMode::Light)?.leading_icon(icons.theme_light.clone()),
            theme("dark", "Dark", ThemeMode::Dark)?.leading_icon(icons.theme_dark.clone()),
            MenuItem::separator(),
            spacing("compact", "Compact", Density::Compact)?
                .leading_icon(icons.density_compact.clone()),
            spacing("standard", "Standard", Density::Standard)?
                .leading_icon(icons.density_standard.clone()),
            spacing("comfortable", "Comfortable", Density::Comfortable)?
                .leading_icon(icons.density_comfortable.clone()),
            MenuItem::separator(),
            fonts.leading_icon(icons.font_family.clone()),
        ],
    ))
}

pub(super) fn window_controls(
    ui: &Runtime,
    prefs: &std::rc::Rc<super::preferences::Preferences>,
) -> Result<Element, RuntimeError> {
    let action = |step: Zoom| {
        let prefs = prefs.clone();
        move |cx: &mut EventContext| {
            let prefs = prefs.clone();
            cx.defer(move |ui| {
                let settings = ui.ui_settings();
                settings.set_zoom(step.next(settings.zoom()?))?;
                prefs.save(ui)
            })?;
            Ok(())
        }
    };
    Ok(Row::new([
        Label::new("Interface zoom").key("title"),
        Button::new("Zoom out", action(Zoom::Out)).key("out"),
        Label::new(
            ui.ui_settings()
                .zoom_binding()?
                .map(|zoom| format!("{:.0}%", zoom.get() * 100.))?,
        )
        .key("percent"),
        Button::new("Zoom in", action(Zoom::In)).key("in"),
        Button::new("Reset", action(Zoom::Reset)).key("reset"),
    ])
    .gap(8)
    .key("zoom"))
}
