mod clips;
pub(super) mod modulators;
mod sends;
mod slots;
mod strips;
use super::*;
use crate::components::toolbar;
use clips::check_space;
use perty_core::{Gain, Semitones};
use perty_project::{
    authoring::operations::PatternProperties,
    automation::SongTick,
    document::{InstrumentTrack, ProjectCandidate, Track},
    patterns::{ClipLength, Pattern},
    timeline::{LoopMode, PatternPlacement, Placement},
    values::{LinearGain, Pan},
};

fn pattern(data: &ProjectCandidate, id: PatternId) -> Result<&Pattern, Error> {
    data.patterns
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| "Pattern removed".into())
}
pub(super) fn track(data: &ProjectCandidate, id: TrackId) -> Result<&InstrumentTrack, Error> {
    data.tracks
        .iter()
        .find_map(|t| match t {
            Track::Instrument(i) if i.id == id => Some(i),
            _ => None,
        })
        .ok_or_else(|| "Instrument track unavailable".into())
}
pub(super) fn clips(data: &ProjectCandidate) -> impl Iterator<Item = &PatternPlacement> {
    data.placements.iter().filter_map(|p| match p {
        Placement::Pattern(p) => Some(p),
        _ => None,
    })
}
fn pattern_edit(
    s: &ProjectSnapshot,
    id: PatternId,
    change: impl FnOnce(&mut PatternProperties) -> Result<(), Error>,
) -> Edits {
    let data = s.document().data();
    let p = pattern(data, id)?;
    let mut properties = PatternProperties {
        name: p.name.clone(),
        description: p.description.clone(),
        length: p.length,
        note_graph: p.note_graph,
    };
    change(&mut properties)?;
    if properties.length != p.length {
        let length = properties.length.as_u64();
        if length > 4096 * phrase::BAR.as_u64()
            || p.notes.iter().any(|n| {
                n.start
                    .as_u64()
                    .saturating_add(n.duration.map_or(1, TickSpan::as_u64))
                    > length
            })
        {
            return Err("Keep notes inside the pattern and length within 4096 bars".into());
        }
        for c in clips(data).filter(|c| c.pattern == id && c.length_override.is_none()) {
            check_space(data, c, TickSpan::new(length))?;
        }
    }
    Ok(vec![Op::Musical(MusicalEdit::SetPatternProperties {
        pattern: PatternTarget::Existing(id),
        properties,
    })])
}

impl Form {
    fn usage(&self, data: &ProjectCandidate, id: PatternId) -> Vec<Element> {
        let mut rows = Vec::new();
        for p in clips(data).filter(|p| p.pattern == id) {
            let pid = p.id;
            let name = track(data, p.track).map_or_else(
                |_| format!("Track {}", p.track.as_u64()),
                |t| t.metadata.name.clone(),
            );
            let form = self.clone();
            rows.push(toolbar::explained(
                &format!("placement-{}", pid.as_u64()),
                Button::new(format!("{name} · tick {}", p.start.as_u64()), move |_| {
                    if form.objects.select(Object::Placement(pid))?.is_none() {
                        return form.message.set("Clip removed".into());
                    }
                    form.inspector.clip(pid)
                }),
                "Select this clip and show its properties",
            ));
        }
        if rows.is_empty() {
            rows.push(Label::new("Unused pattern").key("unused"));
        }
        rows
    }

    pub(super) fn pattern(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        id: PatternId,
        desk: &Desk,
    ) -> Result<Element, Error> {
        let data = s.document().data();
        let p = pattern(data, id)?;
        let mut general = vec![
            self.text(ui, "pattern-name", "Name", p.name.clone(), move |s, v| {
                pattern_edit(s, id, |p| {
                    p.name = v.to_owned();
                    Ok(())
                })
            }),
            self.text(
                ui,
                "description",
                "Description",
                p.description.clone(),
                move |s, v| {
                    pattern_edit(s, id, |p| {
                        p.description = v.to_owned();
                        Ok(())
                    })
                },
            ),
            self.text(
                ui,
                "pattern-length",
                "Length (ticks)",
                p.length.as_u64().to_string(),
                move |s, v| {
                    pattern_edit(s, id, |p| {
                        p.length = ClipLength::try_from(v.trim().parse::<u64>()?)?;
                        Ok(())
                    })
                },
            ),
            info("count", "Notes", p.notes.len()),
            info(
                "range",
                "Pitch range",
                p.notes
                    .iter()
                    .map(|n| n.pitch)
                    .fold(None, |r: Option<(MidiNote, MidiNote)>, v| {
                        Some(r.map_or((v, v), |(a, b)| (a.min(v), b.max(v))))
                    })
                    .map_or_else(
                        || "—".into(),
                        |(a, b)| format!("{} – {}", note_name(a), note_name(b)),
                    ),
            ),
            info(
                "uses",
                "Placements",
                clips(data).filter(|c| c.pattern == id).count(),
            ),
            info("slots", "Node slots", p.node_slots.len()),
            info("automation", "Automation lanes", p.automation.len()),
        ];
        let bound = note_fx::Bound {
            graph: Some(p.note_graph),
            pattern: id,
            note: None,
        };
        let help = "Process all notes of the pattern, in the loop and in the arrangement";
        general.extend(self.note_fx(ui, s, desk, &bound, help, move |s, graph| {
            let mut ops = pattern_edit(s, id, |p| {
                p.note_graph = graph;
                Ok(())
            })?;
            if graph.is_some() {
                ops.extend(crate::app::seed::missing(s));
            }
            Ok(ops)
        })?);
        let mut notes = Vec::new();
        let by_id: std::collections::BTreeMap<_, _> = p.notes.iter().map(|n| (n.id, n)).collect();
        for note in &p.note_order {
            let n = by_id.get(note).ok_or("Missing ordered note")?;
            let inspector = self.inspector.clone();
            let key = *note;
            notes.push(toolbar::explained(
                &format!("inspect-note-{}", note.as_u64()),
                Button::new(
                    format!("{} · tick {}", note_name(n.pitch), n.start.as_u64()),
                    move |_| inspector.notes(id, &BTreeSet::from([key])),
                ),
                "Select this note and show its properties",
            ));
        }
        if notes.is_empty() {
            notes.push(Label::new("No notes").key("empty"));
        }
        let tabs = Tabs::new([
            page("general", "General", vec![grid(general)]),
            page("notes", "Notes", notes),
            page("usage", "Usage", self.usage(data, id)),
        ]);
        Ok(titled(
            format!("Pattern · {}", p.name),
            tabs.key("music-tabs"),
            format!("pattern-inspector-{}", id.as_u64()),
        ))
    }
}
