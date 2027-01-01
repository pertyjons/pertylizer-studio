//! The sections of the song in a panel at the left edge.
use super::*;
use crate::{
    app::roll::panels::source::BrowserRow,
    components::{panels, toolbar},
};

impl Sections {
    pub fn window(
        &self,
        ui: &Runtime,
        session: &Session,
    ) -> Result<pert_ui::ToolWindow, RuntimeError> {
        const KEY: &str = "section-browser";
        let chosen = self.marks.inspector.section_signal()?;
        let data = ReadSignal::combine(
            (
                &self.marks.inspector.controller.expanded_binding(ui, KEY)?,
                &session.nav.objects.revision(),
                &chosen,
            ),
            |(open, revision, chosen)| open.then_some((*revision, *chosen)),
        )?;
        let sections = self.clone();
        let list = Dynamic::new(data, move |_, state| {
            let Some((_, chosen)) = state else {
                return Label::new("").key("closed");
            };
            let snapshot = sections.marks.owner.borrow().core.snapshot();
            let all = &snapshot.document().data().transport.sections;
            if all.is_empty() {
                return Label::new("No sections").key("empty");
            }
            // Other meters have bars of another length.
            let regular = edit::regular_meter(&snapshot);
            let rows = (all.iter())
                .map(|section| sections.row(section, *chosen == Some(section.id), regular));
            match rows.collect::<Result<Vec<_>, _>>() {
                Ok(rows) => Column::new(rows)
                    .gap(1)
                    .align(pert_ui::Align::Stretch)
                    .key("sections"),
                Err(error) => Label::new(error.to_string()).key("unavailable"),
            }
        });
        let remove = self.clone();
        Ok(panels::browser(
            KEY,
            "Sections",
            pert_ui::ScrollArea::new(list.key("section-list")).key("section-scroll"),
            session.nav.icons.timeline_marker.clone(),
        )
        .actions(toolbar::action(
            "remove-section",
            pert_ui::Icon::Delete,
            "Remove section",
            "Remove the chosen section. Its clips stay",
            chosen.map(Option::is_some)?,
            move |_| remove.remove(),
        ))
        .group(pert_ui::StripeGroup::End))
    }

    fn row(&self, section: &Section, selected: bool, regular: bool) -> Result<Element, Error> {
        let (start, _) = edges(section);
        let length = bars(section.length.as_u64());
        let unit = if length == 1. { "bar" } else { "bars" };
        let place = regular.then(|| format!("Bar {} · {length} {unit}", start + 1.));
        let name = title(section).to_owned();
        let help = place.as_ref().map(|place| format!("{name} · {place}"));
        let [r, g, b, _] = section.color.as_rgba();
        let color = pert_ui::Container::new(Label::new("").key("none"))
            .background(Color::from_srgb8(r, g, b, 255))
            .preferred_size(Size::new(4., 20.)?)
            .key("color");
        let (sections, id) = (self.clone(), section.id);
        let select = BrowserRow {
            transfer: None,
            help: help.unwrap_or_else(|| name.clone()),
            name,
            usage: place,
            selected,
        }
        .build("choose".to_owned(), move || {
            sections.marks.inspector.section(id)?;
            sections.show()
        });
        Ok(pert_ui::Row::new([color, select.with_grow(1)])
            .align(pert_ui::Align::Center)
            .gap(2)
            .key(format!("section-{}", id.as_u64())))
    }
}
