//! One audition cursor per map. Editing a zone never retunes the cursor.
use super::*;
use crate::components::status::Message;
use pert_ui::{Choice, InlineSelect};
use perty_project::{graph::NodeDefinition, identity::InstrumentId, notes::NoteVelocity};
use perty_render::owned_patch::jobs::{MidiVelocityByte, audition::Audition};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Target {
    Source,
    Instrument(InstrumentId),
}

#[derive(Clone)]
pub(super) struct Cursor {
    pub id: SampleMapId,
    pub note: Signal<String>,
    pub velocity: Signal<String>,
    pub target: Signal<Target>,
    pub pads: Signal<bool>,
}

pub(super) fn bindings(snap: &ProjectSnapshot, id: SampleMapId) -> Vec<(Target, String)> {
    snap.document()
        .data()
        .instruments
        .iter()
        .filter_map(|i| {
            let count = i
                .patch
                .graph
                .nodes
                .iter()
                .filter(|n| matches!(&n.definition, NodeDefinition::Sampler(s) if s.map == id))
                .count();
            let suffix = if count > 1 {
                format!(" · {count} samplers")
            } else {
                String::new()
            };
            (count > 0).then(|| {
                (
                    Target::Instrument(i.id),
                    format!("Instrument · {} #{}{suffix}", i.name, i.id.as_u64()),
                )
            })
        })
        .collect()
}

pub(super) struct Hit {
    pub pitch: MidiNote,
    pub strength: SampleVelocity,
    pub patch: Option<(InstrumentId, MidiVelocityByte)>,
}

impl Cursor {
    pub fn hit(&self, snap: &ProjectSnapshot, note: MidiNote) -> Result<Hit, Error> {
        let strength = fields::velocity(&self.velocity)?;
        let Target::Instrument(id) = self.target.get()? else {
            return Ok(Hit {
                pitch: note,
                strength,
                patch: None,
            });
        };
        let i = snap
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == id)
            .ok_or("Instrument removed")?;
        let pitch = Audition::effective_key(&i.performance, note)?;
        let velocity = MidiVelocityByte::from_note_velocity(NoteVelocity::new(strength.as_unit()))
            .ok_or("Velocity zero is silent in Instrument mode")?;
        let strength = SampleVelocity::new(UnitValue::try_from(
            perty_core::midi::Velocity::from_midi_u7(velocity.as_u8())?.as_f32(),
        )?);
        Ok(Hit {
            pitch,
            strength,
            patch: Some((id, velocity)),
        })
    }

    pub fn play(&self, e: &Editor, snap: &ProjectSnapshot) -> Result<(), Error> {
        let note = fields::key(&self.note)?;
        let hit = self.hit(snap, note)?;
        let map = snap
            .document()
            .data()
            .sampling
            .maps()
            .iter()
            .find(|m| m.id() == self.id)
            .ok_or("Map removed")?;
        let zone = map.select_zone(hit.pitch, hit.strength);
        let message = if let Some((id, velocity)) = hit.patch {
            if !bindings(snap, self.id)
                .iter()
                .any(|(t, _)| *t == Target::Instrument(id))
            {
                return Err("This instrument no longer uses the map".into());
            }
            if !e.playback.audio().get()? {
                return Err("Enable audio output to audition the instrument".into());
            }
            if !e.playback.map_key(id, note, velocity)? {
                return Err("Instrument preview unavailable · check transport status".into());
            }
            let selection = zone.map_or_else(
                || "No matching zone".to_owned(),
                |z| format!("Zone {}", z.id().as_u64()),
            );
            format!(
                "Instrument {} · MIDI {} · Velocity {} · {selection}",
                id.as_u64(),
                hit.pitch.as_u8(),
                velocity.as_u8()
            )
        } else {
            let z = zone.ok_or("No matching zone")?;
            e.listen(Preview::new(z.sample(), z.settings(), note))?;
            format!("Source · MIDI {} · Zone {}", note.as_u8(), z.id().as_u64())
        };
        e.status.set(Message::info(message))?;
        Ok(())
    }
}

impl Editor {
    pub(super) fn cursor(
        &self,
        ui: &Runtime,
        snap: &ProjectSnapshot,
        id: SampleMapId,
        zone: Option<SampleZone>,
        tools: &mut Actions,
        rows: &mut Vec<Element>,
    ) -> Result<Cursor, Error> {
        let options = bindings(snap, id);
        let mut cursors = self.cursors.borrow_mut();
        let cursor = cursors
            .entry(id)
            .or_insert_with(|| {
                let key = zone.map_or(60, |z| {
                    let s = z.settings();
                    s.root_key()
                        .as_u8()
                        .clamp(s.keys().low().as_u8(), s.keys().high().as_u8())
                });
                Cursor {
                    id,
                    note: ui.signal(key.to_string()),
                    velocity: ui.signal(
                        zone.map_or(0.8, |z| fields::level(z.settings().velocities().high()))
                            .to_string(),
                    ),
                    target: ui.signal(match options.as_slice() {
                        [(only, _)] => *only,
                        _ => Target::Source,
                    }),
                    pads: ui.signal(false),
                }
            })
            .clone();
        drop(cursors);
        let selected = cursor.target.get()?;
        if selected != Target::Source && !options.iter().any(|(t, _)| *t == selected) {
            cursor.target.set(Target::Source)?;
            self.status
                .set(Message::info("Map binding removed · Source selected"))?;
        }
        let hint = match options.len() {
            0 => "Source only · no instrument uses this map",
            1 => "Instrument plays the whole patch for one second, then releases",
            _ => "Shared map · edits affect all instruments listed above",
        };
        let mut choices = vec![Choice::new(Target::Source, "Source")];
        choices.extend(
            options
                .into_iter()
                .map(|(target, name)| Choice::new(target, name)),
        );
        tools.waveform.push(
            InlineSelect::new(ui, cursor.target.clone(), choices)?
                .label("Audition")
                .key("map-target"),
        );
        rows.push(Label::new(hint).key("map-users"));
        for (signal, key, label) in [
            (&cursor.note, "test-key", "Audition key · MIDI"),
            (&cursor.velocity, "test-velocity", "Audition velocity · 0–1"),
        ] {
            rows.push(Label::new(label).key(format!("{key}-title")));
            rows.push(TextField::new(signal.clone()).key(key).with_label(label));
        }
        Ok(cursor)
    }
}
