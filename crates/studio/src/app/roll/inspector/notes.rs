mod expression;
mod glide;
mod ornament;
mod parse;
mod vibrato;
use super::super::properties::{Field, NoteValue, changes};
use super::*;
use crate::app::roll::articulation::{self, Percent, Shade};
use crate::components::toolbar;
use expression::switch_label;
pub(in crate::app) use parse::position;
pub(super) use parse::{length, parse_note, parse_position};
use parse::{parse_glide_source, parse_note_time_ms, parse_vibrato_depth, parse_vibrato_rate};
use perty_core::{Hertz, Milliseconds, Semitones};
use perty_engine::articulation::{
    MAX_GLIDE_SECONDS, MAX_GLIDE_SEMITONES, MAX_VIBRATO_FADE_SECONDS, MAX_VIBRATO_RATE_HZ,
    MAX_VIBRATO_SEMITONES,
};
use perty_project::{
    authoring::operations::NoteDraft,
    automation::SongTick,
    notes::{GlideFrom, GlideInterpolation, Note, VibratoShape},
    values::{ModulationRate, NoteTime, PitchOffset},
};

fn common(notes: &[&Note], show: impl Fn(&Note) -> String) -> String {
    let mut values = notes.iter().map(|n| show(n));
    let Some(first) = values.next() else {
        return "—".into();
    };
    if values.all(|v| v == first) {
        first
    } else {
        "—".into()
    }
}

fn common_opt<T: Copy + PartialEq>(
    notes: &[&Note],
    extract: impl Fn(&Note) -> Option<T>,
) -> Option<T> {
    let mut values = notes.iter().filter_map(|n| extract(n));
    let first = values.next()?;
    if values.all(|v| v == first) {
        Some(first)
    } else {
        None
    }
}

impl Form {
    pub(super) fn notes(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        id: PatternId,
        ids: &BTreeSet<NoteId>,
        desk: &Desk,
    ) -> Result<Element, Error> {
        let p = s
            .document()
            .data()
            .patterns
            .iter()
            .find(|p| p.id == id)
            .ok_or("Pattern removed")?;
        let notes: Vec<_> = p.notes.iter().filter(|n| ids.contains(&n.id)).collect();
        let first = notes.first().ok_or("Note removed")?;
        if notes.len() != ids.len() {
            return Err("Selection changed. Select the notes again".into());
        }
        let title = if notes.len() == 1 {
            format!("{} · {}", note_name(first.pitch), p.name)
        } else {
            format!("{} notes · {}", notes.len(), p.name)
        };
        let name = common(&notes, |n| note_name(n.pitch));
        let pitch = common(&notes, |n| n.pitch.as_u8().to_string());
        let start = common(&notes, |n| n.start.as_u64().to_string());
        let duration = common(&notes, |n| {
            n.duration
                .map_or_else(|| "Until boundary".into(), |d| d.as_u64().to_string())
        });
        let velocity = common(&notes, |n| {
            (n.velocity.as_unit().as_normalized().as_f32() * 127.)
                .round()
                .to_string()
        });
        let mut general = Vec::new();
        if let Err(reason) = Bar::grid(s, id) {
            general.push(Label::new(format!("Read only · {reason}")).key("reason"));
            general.push(grid([
                info("name", "Note", name),
                info("pitch", "MIDI", pitch),
                info("start", "Start (ticks)", start),
                info("duration", "Length (ticks)", duration),
                info("velocity", "Velocity", velocity),
            ]));
        } else {
            let mut rows = Vec::new();
            for (key, label, initial, parse) in [
                (
                    "note-name",
                    "Note",
                    name,
                    parse_note as fn(&str) -> Result<NoteValue, Error>,
                ),
                (
                    "position",
                    "Bar.beat.tick",
                    common(&notes, |n| position(n.start)),
                    parse_position,
                ),
                ("duration", "Length (ticks or 1/4)", duration, length),
            ] {
                if key == "position" && !crate::app::arrangement::regular_meter(s) {
                    continue;
                }
                let ids = ids.clone();
                let poly = self.inspector.poly.clone();
                rows.push(self.text(ui, key, label, initial, move |s, text| {
                    changes(s, id, &ids, parse(text)?, poly.get()?)
                }));
            }
            for (key, label, initial, field, upper) in [
                ("pitch", "MIDI", pitch, Field::Pitch, 127),
                (
                    "start",
                    "Start (ticks)",
                    start,
                    Field::Start,
                    i64::try_from(p.length.as_u64())? - 1,
                ),
                ("velocity", "Velocity", velocity, Field::Velocity, 127),
            ] {
                let ids = ids.clone();
                let poly = self.inspector.poly.clone();
                if initial == "—" {
                    let key = match field {
                        Field::Pitch => "mixed-pitch",
                        Field::Velocity => "mixed-velocity",
                        Field::Start => "mixed-start",
                        Field::Length => "mixed-length",
                    };
                    rows.push(self.text(ui, key, label, initial, move |s, v| {
                        changes(
                            s,
                            id,
                            &ids,
                            field.parse_integer(v.trim().parse()?)?,
                            poly.get()?,
                        )
                    }));
                } else {
                    let n = initial.parse::<i64>()?;
                    let signal = ui.signal(n);
                    let form = self.clone();
                    let control = pert_ui::InlineInteger::new(signal.clone())
                        .range(0, upper)?
                        .on_save(move |_, v| {
                            if !form.save(|s| {
                                changes(s, id, &ids, field.parse_integer(v)?, poly.get()?)
                            })? {
                                signal.set(n)?;
                            }
                            Ok(())
                        });
                    rows.push(Property::new(
                        key,
                        label,
                        control.key(format!("music-{key}")),
                    ));
                }
            }
            general.push(grid(rows));
        }
        let form = self.clone();
        general.push(toolbar::explained(
            "parent-pattern",
            Button::new("Inspect pattern", move |_| {
                if form.objects.select(Object::Pattern(id))?.is_none() {
                    return form.message.set("Pattern removed".into());
                }
                form.inspector.pattern(id)
            }),
            "Show the properties of the pattern these notes are in",
        ));
        let tabs = Tabs::new([
            page("general", "General", general),
            page(
                "expression",
                "Expression",
                self.expression(ui, (s, desk), id, ids, &notes)?,
            ),
            page("ornament", "Ornament", self.ornament(ui, id, ids, &notes)?),
        ])
        .selected(self.inspector.page.get())
        .on_select({
            let current = self.inspector.page.clone();
            move |_, change| {
                for key in ["general", "expression", "ornament"] {
                    if change.selected.as_deref() == Some(key) {
                        current.set(key);
                    }
                }
                Ok(())
            }
        });
        Ok(titled(
            title,
            tabs.key("music-tabs"),
            // A page that was asked for shows in a new strip, since a strip keeps its own.
            format!(
                "note-inspector-{}-{}-{}",
                id.as_u64(),
                first.id.as_u64(),
                self.inspector.pages.get()?
            ),
        ))
    }
}
