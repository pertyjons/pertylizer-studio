//! An editable copy of the active appearance. Only Apply writes to the runtime.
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

pub(super) struct Draft {
    base: Signal<Values>,
    zoom: Signal<UiZoom>,
    theme: Signal<ThemeMode>,
    density: Signal<Density>,
    body: Signal<Sample>,
    mono: Signal<Sample>,
    message: Signal<String>,
    retry: Signal<bool>,
    conflict: Signal<bool>,
}
impl Draft {
    pub(super) fn new(ui: &Runtime, prefs: &Preferences) -> Result<Rc<Self>, RuntimeError> {
        let current = prefs.values(ui)?;
        Ok(Rc::new(Self {
            zoom: ui.signal(current.zoom),
            theme: ui.signal(current.theme),
            density: ui.signal(current.density),
            body: ui.signal(current.body.clone()),
            mono: ui.signal(current.mono.clone()),
            base: ui.signal(current),
            retry: ui.signal(prefs.save_failed.get()),
            conflict: ui.signal(false),
            message: ui.signal(if prefs.save_failed.get() {
                "Saving failed. Retry save or let Studio retry on exit.".to_owned()
            } else if prefs.file.borrow().is_none() {
                "Appearance changes last for this session.".to_owned()
            } else {
                String::new()
            }),
        }))
    }
    pub(super) fn dirty(&self) -> Result<bool, RuntimeError> {
        Ok(self.read()? != self.base.get()?)
    }
    pub(super) fn discard(&self, ui: &Runtime, prefs: &Preferences) -> Result<(), RuntimeError> {
        self.reload(prefs.values(ui)?)?;
        self.message.set(String::new())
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
    fn fill(&self, value: &Values) -> Result<(), RuntimeError> {
        self.zoom.set(value.zoom)?;
        self.theme.set(value.theme)?;
        self.density.set(value.density)?;
        self.body.set(value.body.clone())?;
        self.mono.set(value.mono.clone())
    }
    fn reload(&self, value: Values) -> Result<(), RuntimeError> {
        self.fill(&value)?;
        self.base.set(value)?;
        self.conflict.set(false)
    }
    pub(super) fn follow(
        &self,
        ui: &Runtime,
        prefs: &Preferences,
        outcome: Saved,
    ) -> Result<(), RuntimeError> {
        let current = prefs.values(ui)?;
        let base = self.base.get()?;
        if base == current {
            self.conflict.set(false)?;
        } else if base != self.read()? {
            self.conflict.set(true)?;
        } else {
            self.reload(current)?;
        }
        self.saved(outcome)
    }
    fn saved(&self, outcome: Saved) -> Result<(), RuntimeError> {
        self.retry.set(matches!(outcome, Saved::Failed))?;
        if self.conflict.get()? {
            return self.message.set(
                if self.retry.get()? {
                    "Save failed. Retry save and reload the newer appearance."
                } else {
                    "Appearance changed elsewhere. Reload before applying."
                }
                .to_owned(),
            );
        }
        self.message.set(
            match outcome {
                Saved::Disk => "Appearance saved.",
                Saved::Session => "Changes last for this session.",
                Saved::Failed => "Applied, but saving failed. Studio will retry on exit.",
            }
            .to_owned(),
        )
    }
    fn apply(&self, ui: &Runtime, prefs: &Preferences) -> Result<bool, RuntimeError> {
        let previous = prefs.values(ui)?;
        if self.conflict.get()? || previous != self.base.get()? {
            self.conflict.set(true)?;
            self.message
                .set("Appearance changed elsewhere. Reload before applying.".into())?;
            return Ok(false);
        }
        let next = self.read()?;
        if self.retry.get()? && next == previous {
            return Ok(true);
        }
        if let Err(error) = prefs.set_appearance(ui, &next) {
            let rollback = [
                ui.ui_settings().set_zoom(previous.zoom).map(|_| ()),
                ui.theme().set_mode(previous.theme).map(|_| ()),
                ui.theme().set_density(previous.density).map(|_| ()),
                prefs.apply_fonts(&ui.fonts(), previous.body, previous.mono),
            ];
            let reason = rollback
                .into_iter()
                .filter_map(Result::err)
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            if !reason.is_empty() {
                prefs.warning(&format!("Appearance restoration failed: {reason}"));
                self.reload(prefs.values(ui)?)?;
                self.message.set(format!(
                    "Apply failed ({error}). Restoration failed ({reason})."
                ))?;
            } else {
                self.message
                    .set(format!("Could not apply appearance: {error}"))?;
            }
            return Ok(false);
        }
        self.reload(prefs.values(ui)?)?;
        let result = prefs.write(ui)?;
        self.saved(result)?;
        Ok(!matches!(result, Saved::Failed))
    }
}

impl Preferences {
    fn retry_save(&self, ui: &mut Runtime) -> Result<(), RuntimeError> {
        self.save(ui)?;
        if !self.save_failed.get() {
            self.advance(ui)?;
        }
        Ok(())
    }
    fn set_appearance(&self, ui: &Runtime, value: &Values) -> Result<(), RuntimeError> {
        ui.ui_settings().set_zoom(value.zoom)?;
        ui.theme().set_mode(value.theme)?;
        ui.theme().set_density(value.density)?;
        self.apply_fonts(&ui.fonts(), value.body.clone(), value.mono.clone())
    }
}
impl Draft {
    pub(super) fn page(
        self: &Rc<Self>,
        ui: &Runtime,
        prefs: &Rc<Preferences>,
    ) -> Result<Element, RuntimeError> {
        let theme = SegmentedControl::new(
            self.theme.clone(),
            [
                Choice::new(ThemeMode::Light, "Light"),
                Choice::new(ThemeMode::Dark, "Dark"),
            ],
        )
        .map_err(pert_ui::ApplicationError::new)?;
        let spacing = SegmentedControl::new(
            self.density.clone(),
            [
                Choice::new(Density::Compact, "Compact"),
                Choice::new(Density::Standard, "Standard"),
                Choice::new(Density::Comfortable, "Comfortable"),
            ],
        )
        .map_err(pert_ui::ApplicationError::new)?;
        let out = self.zoom.clone();
        let plus = self.zoom.clone();
        let zoom = Row::new([
            toolbar::explained(
                "out",
                Button::icon(Icon::Remove, "Zoom out", move |_| {
                    out.update(|z| *z = z.decreased())
                })
                .enabled(self.zoom.map(|v| *v != UiZoom::MIN)?),
                "Zoom out",
            ),
            Label::new(self.zoom.map(|zoom| format!("{:.0}%", zoom.get() * 100.))?).key("percent"),
            toolbar::explained(
                "in",
                Button::icon(Icon::Add, "Zoom in", move |_| {
                    plus.update(|z| *z = z.increased())
                })
                .enabled(self.zoom.map(|v| *v != UiZoom::MAX)?),
                "Zoom in",
            ),
        ])
        .gap(8);
        let rows = PropertyGrid::new([
            Property::new("theme-row", "Theme", theme.key("mode")),
            Property::new("density-row", "Control density", spacing.key("spacing")),
            Property::new("zoom-row", "Interface zoom", zoom.key("zoom")),
            prefs.selector(ui, FontRole::Body, &self.body)?,
            prefs.selector(ui, FontRole::Monospace, &self.mono)?,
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
        let submit = |close| {
            let draft = self.clone();
            let prefs = prefs.clone();
            move |cx: &mut EventContext| {
                let draft = draft.clone();
                let prefs = prefs.clone();

                cx.defer(move |ui| {
                    let Some(dialog) = prefs
                        .window
                        .borrow()
                        .as_ref()
                        .filter(|open| Rc::ptr_eq(&open.draft, &draft))
                        .map(|open| open.dialog.clone())
                    else {
                        return Ok(());
                    };
                    if dialog.status().get()? != pert_ui::DialogStatus::Open {
                        return Ok(());
                    }
                    if !draft.apply(ui, &prefs)? {
                        return Ok(());
                    }
                    if !close {
                        return prefs.advance(ui);
                    }
                    dialog.accept()?;
                    Ok(())
                })?;
                Ok(())
            }
        };
        let reset = self.clone();
        let defaults = prefs.defaults();
        let reload = self.clone();
        let load = prefs.clone();
        let retry = prefs.clone();
        let reload = Button::new("Reload", move |cx| {
            let (load, reload) = (load.clone(), reload.clone());
            cx.defer(move |ui| {
                reload.reload(load.values(ui)?)?;
                if reload.retry.get()? {
                    reload.saved(Saved::Failed)
                } else {
                    reload.message.set("Current appearance loaded.".into())
                }
            })?;
            Ok(())
        });
        let again = Button::new("Retry save", move |cx| {
            let retry = retry.clone();
            cx.defer(move |ui| retry.retry_save(ui))?;
            Ok(())
        });
        let recovery = Row::new([
            Button::new("Restore defaults", move |_| reset.fill(&defaults))
                .enabled(self.conflict.map(|v| !*v)?)
                .key("defaults"),
            View::new(reload.key("reload"))
                .visible_signal(self.conflict.read_only())
                .key("conflict"),
            View::new(again.key("retry"))
                .visible_signal(self.retry.read_only())
                .key("unsaved"),
        ])
        .gap(6)
        .key("recovery");
        let changed = ReadSignal::combine(
            (
                &self.zoom,
                &self.theme,
                &self.density,
                &self.body,
                &self.mono,
                &self.base,
                &self.conflict,
            ),
            |(zoom, theme, density, body, mono, base, conflict)| {
                let same = (zoom, theme, density) == (&base.zoom, &base.theme, &base.density)
                    && (body, mono) == (&base.body, &base.mono);
                !same && !*conflict
            },
        )?;
        let commit = Row::new([
            Button::new("Cancel", prefs.dismiss()).key("cancel"),
            Button::new("Apply", submit(false))
                .enabled(changed)
                .key("apply"),
            Button::new("OK", submit(true))
                .enabled(self.conflict.map(|v| !*v)?)
                .key("ok"),
        ])
        .gap(6)
        .key("commit");
        Ok(Column::new([
            panels::note("notice", &self.message.read_only())?,
            Row::new([recovery, commit])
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
