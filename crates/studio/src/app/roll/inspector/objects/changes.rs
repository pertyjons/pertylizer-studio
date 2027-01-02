//! Properties of a tempo or a meter that begins at a place in the song.
use super::*;
use crate::app::arrangement::{self, Change, meter, tempo};
use perty_project::transport::{MeterChange, TempoBpm, TempoChange, TempoShape};
use std::cell::Cell;

fn bpm(text: &str, own: TempoBpm) -> Result<TempoBpm, Error> {
    let value: f64 = text.trim().parse()?;
    let (least, most) = tempo::range(own);
    if !(least..=most).contains(&value) {
        return Err(format!("Use a tempo from {least} to {most} BPM").into());
    }
    Ok(TempoBpm::try_from(value)?)
}

/// An edit of the change at `at`.
fn change<C: Change>(s: &ProjectSnapshot, at: SongTick, edit: impl FnOnce(&mut C)) -> Edits {
    Ok(vec![arrangement::changed(s, at, edit)?])
}

impl Form {
    pub(in crate::app::roll::inspector) fn tempo(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        at: SongTick,
    ) -> Result<Element, Error> {
        let point: TempoChange = arrangement::find_change(s, at)?;
        let shape = ui.signal(point.shape);
        let (form, chosen) = (self.clone(), shape.clone());
        let choices = tempo::SHAPES.map(|(shape, name)| pert_ui::Choice::new(shape, name));
        let shapes = pert_ui::Select::new(ui, shape, choices)?.on_change(move |_, new| {
            let new: TempoShape = *new;
            if form.save(|s| change(s, at, |point: &mut TempoChange| point.shape = new))? {
                Ok(())
            } else {
                chosen.set(point.shape)
            }
        });
        let value = self.text(
            ui,
            "tempo-bpm",
            "Tempo (BPM)",
            tempo::label(point.bpm),
            move |s, text| {
                let bpm = bpm(text, point.bpm)?;
                change(s, at, |point: &mut TempoChange| point.bpm = bpm)
            },
        );
        let shape = Property::new(
            "shape",
            "To the next tempo",
            toolbar::explained(
                "music-tempo-shape",
                shapes,
                "Step keeps this tempo until the next one. Ramp glides to it",
            ),
        );
        Ok(self.changing::<TempoChange>(ui, s, at, "tempo-bar", vec![value, shape]))
    }

    pub(in crate::app::roll::inspector) fn meter(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        at: SongTick,
    ) -> Result<Element, Error> {
        let point: MeterChange = arrangement::find_change(s, at)?;
        let value = self.text(
            ui,
            "meter-beats",
            "Meter",
            meter::label(point.meter),
            move |s, text| {
                let meter = meter::parse(text)?;
                change(s, at, |point: &mut MeterChange| point.meter = meter)
            },
        );
        Ok(self.changing::<MeterChange>(ui, s, at, "meter-bar", vec![value]))
    }

    /// The page with these values, and the place. The first one stays at the start of the song.
    fn changing<C: Change>(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        at: SongTick,
        bar: &'static str,
        mut rows: Vec<Property>,
    ) -> Element {
        if at != SongTick::new(0) {
            let position = s.document().data().transport.bars().position(at);
            let moved = Rc::new(Cell::new(at));
            let place = Rc::clone(&moved);
            rows.push(self.text_then(
                ui,
                bar,
                "Bar",
                arrangement::number(position + 1.),
                move |s, text| {
                    let to = arrangement::typed::<C>(s, at, |bars| sections::start(bars, text))?;
                    place.set(to);
                    change(s, at, |point: &mut C| point.move_to(to))
                },
                move |form| form.inspector.change_moved(C::KIND, at, moved.get()),
            ));
        }
        titled(C::KIND.title().to_owned(), grid(rows), C::KIND.page(at))
    }
}
