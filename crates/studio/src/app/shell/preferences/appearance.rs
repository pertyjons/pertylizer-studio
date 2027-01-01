//! The Appearance tab. Each choice applies and is saved at once.
use super::{fonts::Sample, *};
use crate::components::{panels, toolbar};
use pert_ui::{Choice, Icon, Justify, Property, PropertyGrid, ScrollArea, SegmentedControl, View};

#[derive(Clone, PartialEq)]
struct Values {
    zoom: UiZoom,
    theme: ThemeMode,
    density: Density,
    body: Sample,
    mono: Sample,
}

impl Preferences {
    fn values(&self, ui: &Runtime) -> Result<Values, RuntimeError> {
        let selected = self.selected.borrow();
        Ok(Values {
            zoom: ui.ui_settings().zoom()?,
            theme: ui.theme().mode()?,
            density: ui.theme().density()?,
            body: Sample {
                choice: selected.interface.clone(),
                family: ui.fonts().default_font(FontRole::Body)?,
            },
            mono: Sample {
                choice: selected.monospace.clone(),
                family: ui.fonts().default_font(FontRole::Monospace)?,
            },
        })
    }

    fn defaults(&self) -> Values {
        Values {
            zoom: UiZoom::default(),
            theme: ThemeMode::default(),
            density: Density::default(),
            body: Sample::system(&self.system_body),
            mono: Sample::system(&self.system_mono),
        }
    }
}

/// What the controls show. It follows changes made elsewhere, such as in the status bar.
pub(super) struct Appearance {
    zoom: Signal<UiZoom>,
    theme: Signal<ThemeMode>,
    density: Signal<Density>,
    body: Signal<Sample>,
    mono: Signal<Sample>,
    message: Signal<String>,
    retry: Signal<bool>,
}
impl Appearance {
    pub(super) fn new(ui: &Runtime, prefs: &Preferences) -> Result<Rc<Self>, RuntimeError> {
        let current = prefs.values(ui)?;
        let page = Self {
            zoom: ui.signal(current.zoom),
            theme: ui.signal(current.theme),
            density: ui.signal(current.density),
            body: ui.signal(current.body),
            mono: ui.signal(current.mono),
            message: ui.signal(String::new()),
            retry: ui.signal(false),
        };
        page.saved(if prefs.save_failed.get() {
            Saved::Failed
        } else if prefs.file.borrow().is_none() {
            Saved::Session
        } else {
            Saved::Disk
        })?;
        Ok(Rc::new(page))
    }
    fn read(&self) -> Result<Values, RuntimeError> {
        Ok(Values {
            zoom: self.zoom.get()?,
            theme: self.theme.get()?,
            density: self.density.get()?,
            body: self.body.get()?,
            mono: self.mono.get()?,
        })
    }
    fn fill(&self, value: Values) -> Result<(), RuntimeError> {
        self.zoom.set(value.zoom)?;
        self.theme.set(value.theme)?;
        self.density.set(value.density)?;
        self.body.set(value.body)?;
        self.mono.set(value.mono)
    }
    pub(super) fn follow(
        &self,
        ui: &Runtime,
        prefs: &Preferences,
        outcome: Saved,
    ) -> Result<(), RuntimeError> {
        self.fill(prefs.values(ui)?)?;
        self.saved(outcome)
    }
    fn saved(&self, outcome: Saved) -> Result<(), RuntimeError> {
        self.retry.set(matches!(outcome, Saved::Failed))?;
        self.message.set(
            match outcome {
                Saved::Disk => "",
                Saved::Session => "Changes last for this session.",
                Saved::Failed => "Saving failed. Studio tries again on exit.",
            }
            .to_owned(),
        )
    }
    /// Applies and saves what the controls show, once the input is handled.
    pub(super) fn submit(
        self: &Rc<Self>,
        prefs: &Rc<Preferences>,
        cx: &mut EventContext,
    ) -> Result<(), RuntimeError> {
        let (page, prefs) = (self.clone(), prefs.clone());
        cx.defer(move |ui| page.apply(ui, &prefs))?;
        Ok(())
    }
    fn apply(&self, ui: &Runtime, prefs: &Preferences) -> Result<(), RuntimeError> {
        let previous = prefs.values(ui)?;
        let Err(error) = prefs.set_appearance(ui, self.read()?) else {
            return self.follow(ui, prefs, prefs.write(ui)?);
        };
        let rollback = [
            ui.ui_settings().set_zoom(previous.zoom).map(|_| ()),
            ui.theme().set_mode(previous.theme).map(|_| ()),
            ui.theme().set_density(previous.density).map(|_| ()),
            prefs.apply_fonts(&ui.fonts(), previous.body, previous.mono),
        ];
        for reason in rollback.into_iter().filter_map(Result::err) {
            prefs.warning(&format!("Appearance restoration failed: {reason}"));
        }
        self.fill(prefs.values(ui)?)?;
        self.message
            .set(format!("Could not change the appearance: {error}"))
    }
}

impl Preferences {
    fn set_appearance(&self, ui: &Runtime, value: Values) -> Result<(), RuntimeError> {
        ui.ui_settings().set_zoom(value.zoom)?;
        ui.theme().set_mode(value.theme)?;
        ui.theme().set_density(value.density)?;
        self.apply_fonts(&ui.fonts(), value.body, value.mono)
    }
}
impl Appearance {
    fn zoom_button(
        self: &Rc<Self>,
        prefs: &Rc<Preferences>,
        (key, icon, name): (&str, Icon, &'static str),
        end: UiZoom,
        step: fn(UiZoom) -> UiZoom,
    ) -> Result<Element, RuntimeError> {
        let (page, prefs) = (self.clone(), prefs.clone());
        let button = Button::icon(icon, name, move |cx| {
            page.zoom.update(|zoom| *zoom = step(*zoom))?;
            page.submit(&prefs, cx)
        })
        .enabled(self.zoom.map(move |zoom| *zoom != end)?);
        Ok(toolbar::explained(key, button, name))
    }

    pub(super) fn page(
        self: &Rc<Self>,
        ui: &Runtime,
        prefs: &Rc<Preferences>,
    ) -> Result<Element, RuntimeError> {
        let (page, data) = (self.clone(), prefs.clone());
        let theme = SegmentedControl::new(
            self.theme.clone(),
            [
                Choice::new(ThemeMode::Light, "Light"),
                Choice::new(ThemeMode::Dark, "Dark"),
            ],
        )
        .map_err(pert_ui::ApplicationError::new)?
        .on_change(move |cx, _| page.submit(&data, cx));
        let (page, data) = (self.clone(), prefs.clone());
        let spacing = SegmentedControl::new(
            self.density.clone(),
            [
                Choice::new(Density::Compact, "Compact"),
                Choice::new(Density::Standard, "Standard"),
                Choice::new(Density::Comfortable, "Comfortable"),
            ],
        )
        .map_err(pert_ui::ApplicationError::new)?
        .on_change(move |cx, _| page.submit(&data, cx));
        let zoom = Row::new([
            self.zoom_button(
                prefs,
                ("out", Icon::Remove, "Zoom out"),
                UiZoom::MIN,
                UiZoom::decreased,
            )?,
            Label::new(self.zoom.map(|zoom| format!("{:.0}%", zoom.get() * 100.))?).key("percent"),
            self.zoom_button(
                prefs,
                ("in", Icon::Add, "Zoom in"),
                UiZoom::MAX,
                UiZoom::increased,
            )?,
        ])
        .gap(8);
        let rows = PropertyGrid::new([
            Property::new("theme-row", "Theme", theme.key("mode")),
            Property::new("density-row", "Control density", spacing.key("spacing")),
            Property::new("zoom-row", "Interface zoom", zoom.key("zoom")),
            prefs.selector(ui, FontRole::Body, self, &self.body)?,
            prefs.selector(ui, FontRole::Monospace, self, &self.mono)?,
        ])
        .resizable(false)
        .persist(false)
        .key("fields");
        Ok(ScrollArea::new(panels::inset(rows)).key("appearance-fields"))
    }

    pub(super) fn actions(
        self: &Rc<Self>,
        prefs: &Rc<Preferences>,
    ) -> Result<Element, RuntimeError> {
        let (page, data) = (self.clone(), prefs.clone());
        let defaults = Button::new("Restore defaults", move |cx| {
            page.fill(data.defaults())?;
            page.submit(&data, cx)
        });
        let data = prefs.clone();
        let again = Button::new("Retry save", move |cx| {
            let prefs = data.clone();
            cx.defer(move |ui| prefs.save(ui))?;
            Ok(())
        });
        let left = Row::new([
            defaults.key("defaults"),
            View::new(again.key("retry"))
                .visible_signal(self.retry.read_only())
                .key("unsaved"),
        ])
        .gap(6)
        .key("recovery");
        Ok(Column::new([
            panels::note("notice", &self.message.read_only())?,
            Row::new([left, Button::new("Close", prefs.dismiss()).key("close")])
                .justify(Justify::SpaceBetween)
                .key("buttons"),
        ])
        .gap(6)
        .align(pert_ui::Align::Stretch)
        .key("footer"))
    }
}

#[cfg(test)]
mod tests;
