//! Placement edits use native references. Independent copies are created and
//! placed in one transaction so undo never leaves an orphan pattern.
use super::super::{
    curves::bindings,
    phrase::{self, BAR, Bar, Tone},
};
use crate::{document::Error, song::Song};
use perty_core::oscillator::Waveform;
use perty_core::{
    midi::MidiNote,
    units::{Gain, Semitones},
};
use perty_project::{
    authoring::{
        operations::{
            AtomicEdit, ClipSource, CreateTrack, OperationPosition, PatternTarget, PlaceClip,
            ProjectOperation as Op, TrackTarget,
        },
        revision::ProjectSnapshot,
    },
    automation::SongTick,
    document::{InstrumentTrack, Track, TrackMetadata, TrackPerformanceMix},
    graph::NodeDefinition,
    identity::{InstrumentId, PatternId, PlacementId, TrackId},
    notes::{ClipTick, TickSpan},
    sampling::UnitValue,
    timeline::{LoopMode, PatternPlacement, Placement},
    values::{LinearGain, Pan, ProjectColor, Transpose},
};

pub(super) fn add_track(snapshot: &ProjectSnapshot, id: InstrumentId) -> Result<Op, Error> {
    let instrument = snapshot
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.id == id)
        .ok_or("Instrument removed")?;
    Ok(Op::CreateTrack(CreateTrack::Instrument {
        metadata: TrackMetadata {
            name: instrument.name.clone(),
            description: String::new(),
            color: instrument
                .color
                .unwrap_or(ProjectColor::new([54, 143, 190, 255])),
        },
        instrument: Some(id),
        mix: TrackPerformanceMix {
            volume: UnitValue::try_from(0.5)?,
            pan: Pan::CENTER,
            mute: false,
        },
        sends: Vec::new(),
    }))
}

/// The number of a track, its instrument, and its own name if that is another.
pub(in crate::app) fn track_name(s: &ProjectSnapshot, t: &InstrumentTrack) -> String {
    let name = (t.instrument)
        .and_then(|id| s.document().data().instruments.iter().find(|i| i.id == id))
        .filter(|i| i.name != t.metadata.name)
        .map_or_else(
            || t.metadata.name.clone(),
            |i| format!("{} · {}", i.name, t.metadata.name),
        );
    format!("T{}  {name}", t.id.as_u64())
}

pub(in crate::app) fn tracks(s: &ProjectSnapshot) -> impl Iterator<Item = &InstrumentTrack> {
    s.document().data().tracks.iter().filter_map(|t| match t {
        Track::Instrument(i) if i.instrument.is_some() => Some(i),
        _ => None,
    })
}

pub(in crate::app) fn regular_meter(s: &ProjectSnapshot) -> bool {
    let t = &s.document().data().transport;
    t.default_meter.numerator.as_u16() == 4
        && t.default_meter.denominator.as_u16() == 4
        && t.meter_changes.is_empty()
}

#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub track: TrackId,
    pub start: SongTick,
}

#[derive(Clone, Copy)]
pub(super) enum Occupancy {
    Free,
    Clip(PlacementId),
    Complex,
}

impl Slot {
    pub fn occupancy(self, s: &ProjectSnapshot, span: TickSpan) -> Occupancy {
        let data = s.document().data();
        let mut state = Occupancy::Free;
        let Some(end) = self.start.as_u64().checked_add(span.as_u64()) else {
            return Occupancy::Complex;
        };
        for placement in data.placements.iter().filter(|p| p.track() == self.track) {
            let Placement::Pattern(p) = placement else {
                continue;
            };
            if p.start.as_u64() >= end {
                continue;
            }
            let Some(length) = p.length_override.map(TickSpan::as_u64).or_else(|| {
                data.patterns
                    .iter()
                    .find(|item| item.id == p.pattern)
                    .map(|p| p.length.as_u64())
            }) else {
                return Occupancy::Complex;
            };
            if p.start.as_u64().saturating_add(length) <= self.start.as_u64()
                && p.start != self.start
            {
                continue;
            }
            if !matches!(state, Occupancy::Free) || p.start != self.start || length != span.as_u64()
            {
                return Occupancy::Complex;
            }
            state = Occupancy::Clip(p.id);
        }
        state
    }
}

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Link,
    Copy,
}

pub(super) fn place(
    song: &mut Song,
    slot: Slot,
    pattern: PatternId,
    mode: Mode,
) -> Result<PlacementId, Error> {
    let before = song.core.snapshot();
    if !regular_meter(&before)
        || !slot.start.as_u64().is_multiple_of(BAR.as_u64())
        || !tracks(&before).any(|t| t.id == slot.track)
    {
        return Err("Choose a bar on a bound 4/4 instrument track".into());
    }
    let span = Bar::grid(&before, pattern)?.length;
    if !matches!(slot.occupancy(&before, span), Occupancy::Free) {
        return Err("Bar already occupied".into());
    }

    let mut ops = Vec::new();
    append_clip(&before, slot, pattern, mode, None, &mut ops)?;
    song.apply_all(AtomicEdit::new(ops))?;
    match slot.occupancy(&song.core.snapshot(), span) {
        Occupancy::Clip(id) => Ok(id),
        _ => Err("Placement committed but could not be located".into()),
    }
}

/// Places a linked clip as the timeline does.
#[cfg(test)]
pub(in crate::app) fn place_link(
    song: &mut Song,
    track: TrackId,
    start: SongTick,
    pattern: PatternId,
) -> Result<PlacementId, Error> {
    place(song, Slot { track, start }, pattern, Mode::Link)
}

/// Use only the bundled voice as a template. V2 assigns all new identities.
fn sine_voice(template: &perty_project::document::InstrumentInstance) -> Result<Op, Error> {
    use perty_project::authoring::operations::{
        ChannelDraft, FactoryConnection, FactoryEndpoint, FactoryNodePosition, GraphDraft,
        InstrumentDraft, NativeNodeFactory as Factory, NodeDraft, PatchDraft,
    };
    let voice = &template.patch.graph;
    let mut nodes = Vec::new();
    for node in &voice.nodes {
        let factory = match &node.definition {
            NodeDefinition::Oscillator(o) => {
                Factory::Oscillator(perty_project::graph::OscillatorDefinition {
                    waveform: Waveform::Sine,
                    ..o.clone()
                })
            }
            NodeDefinition::Filter(f) => Factory::Filter(f.clone()),
            NodeDefinition::Envelope(e) => Factory::Envelope(e.clone()),
            NodeDefinition::Amplifier(a) => Factory::Amplifier(a.clone()),
            NodeDefinition::StereoOutput(o) => Factory::StereoOutput(o.clone()),
            _ => return Err("Unexpected Phrase Lab module".into()),
        };
        nodes.push(NodeDraft {
            description: node.description.clone(),
            factory,
        });
    }
    let endpoint = |e: &perty_project::graph::GraphEndpoint| -> Result<FactoryEndpoint, Error> {
        let index = voice
            .nodes
            .iter()
            .position(|n| n.id == e.node)
            .ok_or("Missing lab socket")?;
        Ok(FactoryEndpoint {
            node: FactoryNodePosition::new(index),
            port: e.port.clone(),
        })
    };
    let mut connections = Vec::new();
    for cable in &voice.edges {
        connections.push(FactoryConnection {
            from: endpoint(&cable.from)?,
            to: endpoint(&cable.to)?,
        });
    }
    Ok(Op::CreateInstrument(Box::new(InstrumentDraft {
        name: "Sine".into(),
        description: String::new(),
        category: template.category,
        color: None,
        performance: template.performance.clone(),
        trim: template.trim,
        patch: PatchDraft {
            metadata: template.patch.metadata.clone(),
            output_trim: template.patch.output_trim,
            graph: GraphDraft {
                nodes,
                connections,
                output: voice.output.as_ref().map(endpoint).transpose()?,
            },
        },
        channel: ChannelDraft {
            mix: template.channel.mix.clone(),
            graph: GraphDraft {
                nodes: Vec::new(),
                connections: Vec::new(),
                output: None,
            },
            order: Vec::new(),
        },
        track: None,
    })))
}

/// Build the example through V2 factories, then open it with empty history.
pub(crate) fn lab() -> Result<Song, Error> {
    let mut project = Song::phrase_lab()?.core.snapshot().document().candidate();
    project.metadata.name = "Arrangement Lab".into();
    let source = project.instruments.first_mut().ok_or("Missing saw")?;
    source.name = "Saw".into();
    let sine = sine_voice(source)?;
    let mut song = Song::of(project)?;
    song.apply(sine)?;
    let base = song.core.snapshot();
    let mut ops = Vec::new();
    for instrument in &base.document().data().instruments {
        ops.push(add_track(&base, instrument.id)?);
    }
    for (name, keys) in [("Rise", [60, 64, 67, 69]), ("Answer", [72, 67, 64, 60])] {
        let mut draft = phrase::empty()?;
        draft.name = name.into();
        for (step, key) in (0..).zip(keys) {
            draft.notes.push(
                Tone {
                    velocity: perty_project::notes::NoteVelocity::new(
                        perty_project::sampling::UnitValue::MAX,
                    ),
                    start: ClipTick::new(step * 4 * phrase::STEP.as_u64()),
                    length: TickSpan::new(2 * phrase::STEP.as_u64()),
                    pitch: MidiNote::new(key)?,
                }
                .draft(),
            );
        }
        ops.push(Op::CreatePattern(draft));
    }
    song.apply_all(AtomicEdit::new(ops))?;
    Song::of(song.core.snapshot().document().candidate())
}

pub(super) fn append(
    before: &ProjectSnapshot,
    p: &PatternPlacement,
    mode: Mode,
    ops: &mut Vec<Op>,
) -> Result<(), Error> {
    append_clip(
        before,
        Slot {
            track: p.track,
            start: p.start,
        },
        p.pattern,
        mode,
        Some(p),
        ops,
    )
}
fn append_clip(
    before: &ProjectSnapshot,
    slot: Slot,
    pattern: PatternId,
    mode: Mode,
    original: Option<&PatternPlacement>,
    ops: &mut Vec<Op>,
) -> Result<(), Error> {
    let node_bindings = match mode {
        Mode::Link => {
            let data = before.document().data();
            bindings::placed(data, pattern, slot.track, original)?
        }
        // An independent copy has no slots.
        Mode::Copy => Vec::new(),
    };
    let transpose = original.map_or(Transpose::try_from(Semitones::ZERO)?, |p| p.transpose);
    let gain = original.map_or(LinearGain::try_from(Gain::UNITY)?, |p| p.gain);
    let source = match mode {
        Mode::Link => ClipSource::Pattern {
            pattern,
            transpose,
            gain,
        },
        Mode::Copy => {
            Bar::grid(before, pattern)?;
            let data = before.document().data();
            let original = data
                .patterns
                .iter()
                .find(|p| p.id == pattern)
                .ok_or("Pattern removed")?;
            if original.note_graph.is_some()
                || original.notes.iter().any(|note| note.note_graph.is_some())
            {
                return Err(
                    "Independent copy cannot duplicate note graphs. Use a linked placement instead"
                        .into(),
                );
            }
            let mut draft = phrase::empty()?;
            draft.length = original.length;
            draft.name = format!("Copy of {}", original.name);
            draft.description = original.description.clone();
            if !original.automation.is_empty() || !original.node_slots.is_empty() {
                return Err("Use a linked placement to preserve automation and node slots".into());
            }
            let mut notes = Vec::new();
            for id in &original.note_order {
                let note = original
                    .notes
                    .iter()
                    .find(|note| note.id == *id)
                    .ok_or("Missing source note")?;
                let lane = data.editor.note_lanes.iter().find(|lane| lane.note == *id);
                notes.push((
                    perty_project::authoring::operations::NoteDraft::from(note),
                    lane.map(|lane| lane.lane),
                ));
            }
            let pattern = OperationPosition::new(ops.len());
            ops.push(Op::CreatePattern(draft));
            // One by one, since a pattern is created without the voices of its notes.
            let target = PatternTarget::CreatedBy(pattern);
            ops.extend(notes.into_iter().map(|(draft, lane)| match lane {
                Some(lane) => Op::AddNoteInLane {
                    pattern: target,
                    draft,
                    lane,
                },
                None => Op::AddNote {
                    pattern: target,
                    draft,
                },
            }));
            ClipSource::LocalPattern {
                pattern,
                transpose,
                gain,
            }
        }
    };
    ops.push(Op::PlaceClip(PlaceClip {
        source,
        track: TrackTarget::Existing(slot.track),
        start: slot.start,
        length_override: original.and_then(|p| p.length_override),
        loop_mode: original.map_or(LoopMode::Clip, |p| p.loop_mode),
        node_bindings,
    }));
    Ok(())
}
