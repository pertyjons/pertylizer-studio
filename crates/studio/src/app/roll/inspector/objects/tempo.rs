//! Properties of one point in the tempo of the song.
use super::*;
use crate::{
    app::arrangement::{bars, tempo},
    components::toolbar,
};
use perty_project::{
    automation::SongTick,
    transport::{TempoBpm, TempoShape},
};
use std::{cell::Cell, rc::Rc};

fn bpm(text: &str, own: TempoBpm) -> Result<TempoBpm, Error> {
    let value: f64 = text.trim().parse()?;
    let (least, most) = tempo::range(own);
    if !(least..=most).contains(&value) {
        return Err(format!("Use a tempo from {least} to {most} BPM").into());
    }
    Ok(TempoBpm::try_from(value)?)
}

impl Form {
    pub(in crate::app::roll::inspector) fn tempo(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        at: SongTick,
    ) -> Result<Element, Error> {
        let point = tempo::find(s, at)?;
        let shape = ui.signal(point.shape);
        let (form, chosen) = (self.clone(), shape.clone());
        let choices = tempo::SHAPES.map(|(shape, name)| pert_ui::Choice::new(shape, name));
        let shapes = pert_ui::Select::new(ui, shape, choices)?.on_change(move |_, new| {
            let new: TempoShape = *new;
            if form.save(|s| Ok(vec![tempo::changed(s, at, |point| point.shape = new)?]))? {
                Ok(())
            } else {
                chosen.set(point.shape)
            }
        });
        let mut rows = vec![
            self.text(
                ui,
                "tempo-bpm",
                "Tempo (BPM)",
                tempo::label(point.bpm),
                move |s, text| {
                    let bpm = bpm(text, point.bpm)?;
                    Ok(vec![tempo::changed(s, at, |point| point.bpm = bpm)?])
                },
            ),
            Property::new(
                "shape",
                "To the next tempo",
                toolbar::explained(
                    "music-tempo-shape",
                    shapes,
                    "Step keeps this tempo until the next one. Ramp glides to it",
                ),
            ),
        ];
        // The first tempo stays at the start of the song.
        if at != SongTick::new(0) {
            let moved = Rc::new(Cell::new(at));
            let place = Rc::clone(&moved);
            rows.push(self.text_then(
                ui,
                "tempo-bar",
                "Bar",
                (bars(at.as_u64()) + 1.).to_string(),
                move |s, text| {
                    let to = sections::start(text)?;
                    place.set(to);
                    Ok(vec![tempo::changed(s, at, |point| point.at = to)?])
                },
                move |form| form.inspector.tempo(moved.get()),
            ));
        }
        Ok(titled("Tempo".to_owned(), grid(rows), tempo::page_key(at)))
    }
}
