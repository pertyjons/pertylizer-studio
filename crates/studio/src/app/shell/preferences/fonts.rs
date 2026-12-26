//! Search installed families lazily and preview without changing runtime defaults.
use super::{Family, Preferences, Selection};
use pert_ui::{
    DialogController, FontData, FontFamilyId, FontManager, FontRole, MenuItem, PickChoice,
    PickItem, QuickPick, QuickPickController, RichText, TextSpan, prelude::*,
};
use std::{collections::BTreeMap, rc::Rc};

#[derive(Default)]
pub(super) struct Catalog {
    database: Option<fontdb::Database>,
    registered: BTreeMap<fontdb::ID, FontFamilyId>,
}

impl Catalog {
    fn faces(&mut self, role: FontRole) -> BTreeMap<String, fontdb::ID> {
        let db = self.database.get_or_insert_with(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            db
        });
        let mut families = BTreeMap::new();
        for face in db.faces() {
            if face.index != 0 || face.style != fontdb::Style::Normal {
                continue;
            }
            if let fontdb::Source::File(path) = &face.source
                && !path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("ttf") || ext.eq_ignore_ascii_case("otf")
                })
            {
                continue;
            }
            let Some((name, _)) = face.families.first() else {
                continue;
            };
            // Variable families such as Noto Sans Mono omit the post fixed-pitch flag.
            if role == FontRole::Monospace
                && !face.monospaced
                && !name
                    .split_whitespace()
                    .any(|part| part.eq_ignore_ascii_case("Mono"))
            {
                continue;
            }
            let rank = (
                face.stretch != fontdb::Stretch::Normal,
                face.weight.0.abs_diff(400),
            );
            let entry = families.entry(name.clone()).or_insert((rank, face.id));
            if rank < entry.0 {
                *entry = (rank, face.id);
            }
        }
        families
            .into_iter()
            .map(|(name, (_, id))| (name, id))
            .collect()
    }

    pub(super) fn resolve(
        &mut self,
        fonts: &FontManager,
        role: FontRole,
        name: &str,
    ) -> Result<FontFamilyId, String> {
        let id = self
            .faces(role)
            .get(name)
            .copied()
            .ok_or_else(|| format!("Font unavailable: {name}"))?;
        if let Some(family) = self.registered.get(&id) {
            return Ok(family.clone());
        }
        let data = self
            .database
            .as_ref()
            .and_then(|db| db.with_face_data(id, |bytes, _| FontData::from_owned(bytes.to_vec())))
            .ok_or_else(|| format!("Cannot read {name}"))?;
        let family = fonts
            .register_family([data])
            .map_err(|e| format!("Cannot use {name}: {e}"))?;
        self.registered.insert(id, family.clone());
        Ok(family)
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Sample {
    pub(super) choice: Family,
    pub(super) family: FontFamilyId,
}

impl Sample {
    pub(super) fn system(family: &FontFamilyId) -> Self {
        Self {
            choice: Family::System,
            family: family.clone(),
        }
    }

    fn set(&self, fonts: &FontManager, role: FontRole) -> Result<(), RuntimeError> {
        match self.choice {
            Family::System => fonts.reset_default(role),
            Family::Installed(_) => fonts.set_default(role, self.family.clone()),
        }
    }
}

impl Preferences {
    pub(super) fn restore_fonts(
        &self,
        fonts: &FontManager,
        selection: Selection,
    ) -> Result<(), RuntimeError> {
        let resolve = |role, choice: Family, default: &FontFamilyId| {
            let Family::Installed(name) = &choice else {
                return Sample::system(default);
            };
            let family = self.catalog.borrow_mut().resolve(fonts, role, name)
                .unwrap_or_else(|reason| {
                    let label = if role == FontRole::Body { "interface" } else { "monospace" };
                    self.warning(&format!("{reason}. Using the system {label} font for this session. Keeping the saved choice."));
                    default.clone()
                });
            Sample { choice, family }
        };
        let body = resolve(FontRole::Body, selection.interface, &self.system_body);
        let mono = resolve(FontRole::Monospace, selection.monospace, &self.system_mono);
        self.apply_fonts(fonts, body, mono)
    }

    pub(super) fn apply_fonts(
        &self,
        fonts: &FontManager,
        body: Sample,
        mono: Sample,
    ) -> Result<(), RuntimeError> {
        let previous = fonts.default_font(FontRole::Body)?;
        body.set(fonts, FontRole::Body)?;
        if let Err(error) = mono.set(fonts, FontRole::Monospace) {
            if let Err(rollback) = fonts.set_default(FontRole::Body, previous) {
                self.warning(&format!("Could not restore the interface font. {rollback}"));
            }
            return Err(error);
        }
        self.selected.replace(Selection {
            interface: body.choice,
            monospace: mono.choice,
        });
        Ok(())
    }

    pub(super) fn selector(
        self: &Rc<Self>,
        ui: &Runtime,
        role: FontRole,
        draft: &Signal<Sample>,
    ) -> Result<Element, RuntimeError> {
        let (key, title, example, system) = if role == FontRole::Body {
            (
                "interface",
                "Interface font",
                "Oscillator · ÅÄÖ åäö · 440 Hz",
                self.system_body.clone(),
            )
        } else {
            (
                "monospace",
                "Monospace font",
                "let gain = 0.75;  01:04  Il1O0",
                self.system_mono.clone(),
            )
        };
        let picker = QuickPickController::new(ui);
        let open = picker.clone();
        let data = self.clone();
        let fallback = system.clone();
        let caption = draft.map(move |sample| match &sample.choice {
            Family::System => "System default".to_owned(),
            Family::Installed(name) if sample.family == fallback => format!("{name} (unavailable)"),
            Family::Installed(name) => name.clone(),
        })?;
        let button = Button::new(caption, move |_| {
            let mut items = vec![PickItem::new("system", "System default")];
            items.extend(
                data.catalog
                    .borrow_mut()
                    .faces(role)
                    .into_keys()
                    .map(|name| PickItem::new(format!("installed/{name}"), name)),
            );
            open.open(items)
        })
        .trailing_icon(pert_ui::Icon::ChevronDown)
        .key(format!("choose-{key}"));
        let data = self.clone();
        let fonts = ui.fonts();
        let selected = draft.clone();
        let picker = QuickPick::new(picker, button, move |_, item| {
            let sample = if item.key == "system" {
                Sample::system(&system)
            } else {
                match data.catalog.borrow_mut().resolve(&fonts, role, &item.label) {
                    Ok(family) => Sample {
                        choice: Family::Installed(item.label.clone()),
                        family,
                    },
                    Err(reason) => return Ok(PickChoice::Refused(reason)),
                }
            };
            selected.set(sample)?;
            Ok(PickChoice::Done)
        })
        .name(title)
        .placeholder("Search fonts")
        .key("picker");
        let preview = draft.map(move |sample| {
            RichText::new().span(TextSpan::new(example).font_family(sample.family.clone()))
        })?;
        Ok(Column::new([
            Label::new(title)
                .style(pert_ui::TextStyle::Caption)
                .key("label"),
            picker,
            Label::new(preview).key("preview"),
        ])
        .gap(4)
        .key(key))
    }

    pub(in crate::app) fn dialog(
        self: &Rc<Self>,
        ui: &Runtime,
    ) -> Result<(MenuItem, DialogController, Element), RuntimeError> {
        let controller = DialogController::new(ui);
        let body = ui.signal(Sample::system(&self.system_body));
        let mono = ui.signal(Sample::system(&self.system_mono));
        let interface = self.selector(ui, FontRole::Body, &body)?;
        let monospace = self.selector(ui, FontRole::Monospace, &mono)?;
        let base = Rc::new(std::cell::RefCell::new(None));
        let baseline = base.clone();
        let conflict = ui.signal(false);
        let clear = conflict.clone();
        let menu = {
            let (data, body, mono, fonts, open) = (
                self.clone(),
                body.clone(),
                mono.clone(),
                ui.fonts(),
                controller.clone(),
            );
            MenuItem::new("fonts", "Fonts…", move |_| {
                open.take_outcome()?;
                clear.set(false)?;
                let current = data.selected.borrow();
                baseline.replace(Some(current.clone()));
                body.set(Sample {
                    choice: current.interface.clone(),
                    family: fonts.default_font(FontRole::Body)?,
                })?;
                mono.set(Sample {
                    choice: current.monospace.clone(),
                    family: fonts.default_font(FontRole::Monospace)?,
                })?;
                open.open()
            })
        };
        let reset = {
            let (data, body, mono) = (self.clone(), body.clone(), mono.clone());
            Button::new("Restore defaults", move |_| {
                body.set(Sample::system(&data.system_body))?;
                mono.set(Sample::system(&data.system_mono))
            })
            .key("restore-fonts")
        };
        let cancel = controller.clone();
        let cancel =
            Button::new("Cancel", move |_| cancel.cancel().map(|_| ())).key("cancel-fonts");
        let accept = controller.clone();
        let data = self.clone();
        let fonts = ui.fonts();
        let caption = conflict.map(|stale| {
            if *stale {
                "Reload fonts".to_owned()
            } else {
                "Apply".to_owned()
            }
        })?;
        let apply = Button::new(caption, move |cx| {
            if conflict.get()? {
                let current = data.selected.borrow();
                body.set(Sample {
                    choice: current.interface.clone(),
                    family: fonts.default_font(FontRole::Body)?,
                })?;
                mono.set(Sample {
                    choice: current.monospace.clone(),
                    family: fonts.default_font(FontRole::Monospace)?,
                })?;
                base.replace(Some(current.clone()));
                return conflict.set(false);
            }
            if base.borrow().as_ref() != Some(&data.selected.borrow()) {
                data.warning("Fonts changed elsewhere. Reload fonts before applying.");
                return conflict.set(true);
            }
            let body = body.get()?;
            let mono = mono.get()?;
            data.apply_fonts(&fonts, body, mono)?;
            let data = data.clone();
            cx.defer(move |ui| data.save(ui))?;
            accept.accept().map(|_| ())
        })
        .key("apply-fonts");
        let content = Column::new([
            Label::new("Fonts")
                .style(pert_ui::TextStyle::Heading)
                .key("title"),
            interface,
            monospace,
            Row::new([reset, cancel, apply]).key("actions"),
        ])
        .gap(12)
        .key("font-settings");
        Ok((
            menu,
            controller,
            pert_ui::Container::new(content)
                .padding(12)
                .key("font-dialog"),
        ))
    }
}

#[cfg(test)]
impl Preferences {
    pub(in crate::app) fn fixture_fonts(&self) {
        let mut db = fontdb::Database::new();
        db.load_font_data(pert_ui_noto::SANS.to_vec());
        db.load_font_data(crate::TEST_MONO.to_vec());
        self.catalog.borrow_mut().database = Some(db);
    }
}

#[cfg(test)]
mod tests;
