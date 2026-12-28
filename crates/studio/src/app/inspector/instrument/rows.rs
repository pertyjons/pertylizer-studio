//! Property rows shared by the pages.
use super::*;
use crate::components::toolbar;

pub(super) fn categories() -> [(InstrumentCategory, &'static str); 8] {
    use InstrumentCategory::{Arp, Bass, Drums, Fx, Keys, Lead, Pad, Uncategorized};
    [
        (Uncategorized, "Uncategorized"),
        (Drums, "Drums"),
        (Bass, "Bass"),
        (Pad, "Pad"),
        (Lead, "Lead"),
        (Arp, "Arp"),
        (Keys, "Keys"),
        (Fx, "FX"),
    ]
}

pub(in crate::app) fn category_name(category: InstrumentCategory) -> &'static str {
    (categories().into_iter())
        .find(|(entry, _)| *entry == category)
        .map_or("Uncategorized", |(_, name)| name)
}

pub(super) fn name(setting: &Setting<String>) -> Property {
    let save = setting.clone();
    let field = TextField::new(setting.value.clone())
        .normalize(|text| match text.trim() {
            "" => Err(InputRejection::new("Enter a name")),
            name => Ok(name.to_owned()),
        })
        .on_save(move |_, value| save.save(value.to_owned()));
    Property::new("name", "Name", field.key("value"))
}

pub(super) fn text(row: &str, label: &str, setting: &Setting<String>) -> Property {
    let save = setting.clone();
    let field = TextField::new(setting.value.clone())
        .normalize(Ok)
        .on_save(move |_, value| save.save(value.to_owned()));
    Property::new(row, label.to_owned(), field.key("value"))
}

pub(super) fn area(row: &str, label: &str, setting: &Setting<String>) -> Property {
    let save = setting.clone();
    let field = TextArea::new(setting.value.clone())
        .style(pert_ui::TextStyle::Body)
        .normalize(Ok)
        .on_save(move |_, value| save.save(value.to_owned()));
    Property::new(row, label.to_owned(), field.key("value"))
}

pub(super) fn switch(
    row: &str,
    label: &str,
    tip: &'static str,
    setting: &Setting<bool>,
) -> Property {
    let save = setting.clone();
    let toggle =
        Toggle::new(setting.value.clone(), String::new()).on_change(move |_, on| save.save(on));
    Property::new(
        row,
        label.to_owned(),
        toolbar::explained("value", toggle, tip),
    )
}

pub(super) fn choice<T: Clone + Eq + 'static, L: Into<String>>(
    ui: &impl StateOwner,
    row: &str,
    label: &str,
    tip: &'static str,
    setting: &Setting<T>,
    options: impl IntoIterator<Item = (T, L)>,
) -> Result<Property, Error> {
    let save = setting.clone();
    let select = Select::new(
        ui,
        setting.value.clone(),
        options
            .into_iter()
            .map(|(value, label)| Choice::new(value, label)),
    )?
    .on_change(move |_, value| save.save(value.clone()));
    Ok(Property::new(
        row,
        label.to_owned(),
        toolbar::explained("value", select, tip),
    ))
}
