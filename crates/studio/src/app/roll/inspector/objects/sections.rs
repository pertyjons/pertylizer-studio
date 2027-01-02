//! Properties of a named part of the song.
use super::*;
use crate::{
    app::arrangement::{number, sections},
    components::toolbar,
};
use perty_project::{
    authoring::operations::SectionDraft, automation::SongTick, identity::SectionId,
    transport::SongBars,
};

fn change(s: &ProjectSnapshot, section: SectionId, edit: impl FnOnce(&mut SectionDraft)) -> Edits {
    let mut draft = sections::find(s, section)?.into();
    edit(&mut draft);
    Ok(vec![Op::SetSection { section, draft }])
}

/// A number of bars as it is typed. Part of a bar is a decimal.
fn count(text: &str) -> Result<f64, Error> {
    let bars: f64 = text.trim().parse()?;
    if !(0. ..=f64::from(sections::SONG_BARS)).contains(&bars) {
        return Err(out_of_range());
    }
    Ok(bars)
}

/// Where a typed bar starts. The song begins with bar 1.
pub(super) fn start(bars: &SongBars, text: &str) -> Result<SongTick, Error> {
    let before = count(text)? - 1.;
    if before < 0. {
        return Err(out_of_range());
    }
    Ok(bars.time(before))
}

fn bars(s: &ProjectSnapshot) -> SongBars {
    s.document().data().transport.bars()
}

fn out_of_range() -> Error {
    format!("Use bars from 1 to {}", sections::SONG_BARS).into()
}

impl Form {
    pub(in crate::app::roll::inspector) fn section(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        id: SectionId,
    ) -> Result<Element, Error> {
        let section = sections::find(s, id)?;
        let [start, end] = [section.start, section.end()].map(|at| bars(s).position(at));
        let kind = ui.signal(section.kind);
        let (form, old) = (self.clone(), section.kind);
        let choices = sections::kinds().map(|(kind, name)| pert_ui::Choice::new(kind, name));
        let chosen = kind.clone();
        let types = pert_ui::Select::new(ui, kind, choices)?.on_change(move |_, kind| {
            let saved = form.save(|s| {
                let draft = sections::retyped(sections::find(s, id)?, *kind);
                Ok(vec![Op::SetSection { section: id, draft }])
            })?;
            if saved { Ok(()) } else { chosen.set(old) }
        });
        let [r, g, b, a] = section.color.as_rgba();
        let initial = pert_ui::Color::from_srgb8(r, g, b, a);
        let (form, color) = (self.clone(), ui.signal(initial));
        let picker = pert_ui::ColorPicker::new(color.clone())
            .name("Color")
            .on_change(move |_, v| {
                let new = perty_project::values::ProjectColor::new(v.to_srgb8());
                if form.save(|s| change(s, id, |draft| draft.color = new))? {
                    Ok(())
                } else {
                    color.set(initial)
                }
            });
        let rows = grid([
            self.text(
                ui,
                "section-name",
                "Name",
                section.name.clone(),
                move |s, v| change(s, id, |draft| draft.name = v.trim().to_owned()),
            ),
            Property::new(
                "type",
                "Type",
                toolbar::explained(
                    "music-section-type",
                    types,
                    "What the part is. It is shown while the section has no name",
                ),
            ),
            Property::new(
                "color",
                "Color",
                toolbar::explained("music-color", picker.into_popover(), "Choose the color"),
            ),
            self.text(
                ui,
                "section-start",
                "First bar",
                number(start + 1.),
                move |s, v| {
                    let (start, length) =
                        (self::start(&bars(s), v)?, sections::find(s, id)?.length);
                    let end = SongTick::new(start.as_u64().saturating_add(length.as_u64()));
                    Ok(vec![sections::placed(s, id, start, end)?])
                },
            ),
            self.text(
                ui,
                "section-length",
                "Length (bars)",
                number(end - start),
                move |s, v| {
                    let start = sections::find(s, id)?.start;
                    let bars = bars(s);
                    let end = bars.time(bars.position(start) + count(v)?);
                    Ok(vec![sections::placed(s, id, start, end)?])
                },
            ),
        ]);
        Ok(titled(
            format!("Section · {}", sections::title(section)),
            rows,
            format!("section-inspector-{}", id.as_u64()),
        ))
    }
}
