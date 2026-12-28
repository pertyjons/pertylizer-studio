//! Grid notes retain authored details. A loop plays them, and recording needs plain notes.
use perty_core::MidiNote;
use perty_project::{
    authoring::{
        operations::{NoteDraft, PatternDraft},
        revision::ProjectSnapshot,
    },
    automation::SongTick,
    document::ProjectCandidate,
    identity::{NoteId, PatternId, PlacementId},
    notes::{ClipTick, Note, NoteVelocity, TickSpan},
    patterns::{ClipLength, Pattern},
    timeline::{LoopMode, Placement},
};

pub(super) const BEATS: u8 = 4;
pub(super) const STEPS: u8 = BEATS * 4;
pub(super) const STEP: TickSpan = TickSpan::new(SongTick::TICKS_PER_QUARTER / 4);
pub(super) const BAR: TickSpan = TickSpan::new(SongTick::TICKS_PER_QUARTER * BEATS as u64);
pub(super) const LOW: MidiNote = MidiNote::C4;
pub(super) const HIGH: MidiNote = match MidiNote::new(LOW.as_u8() + 12) {
    Ok(note) => note,
    Err(_) => panic!("C5 is a valid MIDI note"),
};

pub(super) fn empty() -> Result<PatternDraft, crate::document::Error> {
    Ok(PatternDraft {
        name: "One bar".into(),
        description: String::new(),
        length: ClipLength::try_from(BAR.as_u64())?,
        notes: Vec::new(),
        note_graph: None,
    })
}

/// Where the song is in a pattern: in `reference` if that clip plays, or else in any
/// clip that does.
pub(super) fn playing(
    data: &ProjectCandidate,
    id: PatternId,
    now: SongTick,
    reference: Option<PlacementId>,
) -> Option<ClipTick> {
    let length = data.patterns.iter().find(|p| p.id == id)?.length.as_u64();
    data.placements
        .iter()
        .filter_map(|placement| {
            let Placement::Pattern(p) = placement else {
                return None;
            };
            if p.pattern != id || length == 0 {
                return None;
            }
            let delta = now.as_u64().checked_sub(p.start.as_u64())?;
            if delta >= p.length_override.map_or(length, TickSpan::as_u64)
                || (p.loop_mode == LoopMode::Clip && delta >= length)
            {
                return None;
            }
            Some((Some(p.id) == reference, ClipTick::new(delta % length)))
        })
        .max_by_key(|(selected, _)| *selected)
        .map(|(_, tick)| tick)
}

/// The ruler over a pattern. Its columns are sixteenths, `width` wide. Bars
/// and beats read as in every other position: 1, 1.2, 1.3, 1.4, 2.
pub(super) fn beat(column: u32, width: f32) -> String {
    let (bar, beat, sixteenth) = (column / 16 + 1, column / 4 % 4 + 1, column % 4 + 1);
    if column.is_multiple_of(16) {
        bar.to_string()
    } else if column.is_multiple_of(4) {
        format!("{bar}.{beat}")
    } else if width >= 46. {
        format!("{bar}.{beat}.{sixteenth}")
    } else {
        String::new()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Tone {
    pub start: ClipTick,
    pub length: TickSpan,
    pub pitch: MidiNote,
    pub velocity: NoteVelocity,
}
impl Tone {
    fn project(n: &Note) -> Self {
        Self {
            start: n.start,
            // One tick is a visual marker only. Preserve Auto on unrelated edits.
            length: n.duration.unwrap_or(TickSpan::new(1)),
            pitch: n.pitch,
            velocity: n.velocity,
        }
    }
    fn overlaps(self, other: Self) -> bool {
        self.start < other.end() && other.start < self.end()
    }
    pub fn end(self) -> ClipTick {
        ClipTick::new(self.start.as_u64().saturating_add(self.length.as_u64()))
    }
    pub fn draft(self) -> NoteDraft {
        NoteDraft {
            start: self.start,
            duration: Some(self.length),
            pitch: self.pitch,
            velocity: self.velocity,
            legato: false,
            glide: None,
            expression: None,
            ornament: None,
            note_graph: None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Bar {
    pub id: PatternId,
    pub length: TickSpan,
    pub poly: bool,
    pub notes: Vec<(NoteId, Tone)>,
    // Cheap immutable handle to the exact document behind this projection.
    pub source: ProjectSnapshot,
}
impl Bar {
    /// The pattern as a loop plays it, with every expression, ornament, automatic length and
    /// Note Grid.
    pub fn read(snapshot: &ProjectSnapshot, id: PatternId) -> Result<Self, &'static str> {
        let pattern = Self::pattern(snapshot, id)?;
        if !pattern.automation.is_empty() || !pattern.node_slots.is_empty() {
            return Err("Pattern preview cannot play automation or node slots");
        }
        let bar = Self::grid(snapshot, id)?;
        // Recorded notes may overlap at one pitch, or last past the end, where the
        // loop cuts them. Each note keeps its own voice in the engine.
        if bar
            .notes
            .iter()
            .any(|(_, n)| n.length.as_u64() == 0 || n.start.as_u64() >= bar.length.as_u64())
        {
            return Err("Note outside pattern");
        }
        Ok(bar)
    }
    /// The pattern as a take is recorded over it.
    ///
    /// A take sounds beside the notes until it is applied, and among them after that.
    /// Only plain notes sound the same in both cases.
    pub fn recordable(snapshot: &ProjectSnapshot, id: PatternId) -> Result<Self, &'static str> {
        let bar = Self::read(snapshot, id)?;
        let pattern = Self::pattern(snapshot, id)?;
        if pattern.note_graph.is_some() || pattern.notes.iter().any(|n| n.note_graph.is_some()) {
            return Err("Recording needs a pattern without Note Grids");
        }
        if pattern.notes.iter().any(|n| {
            n.duration.is_none()
                || n.legato
                || n.glide.is_some()
                || n.expression.is_some()
                || n.ornament.is_some()
        }) {
            return Err(
                "Recording needs a pattern without note expression, ornaments and automatic lengths",
            );
        }
        Ok(bar)
    }
    fn pattern(snapshot: &ProjectSnapshot, id: PatternId) -> Result<&Pattern, &'static str> {
        // Snapshots hold the patterns in the order of their identities.
        let patterns = &snapshot.document().data().patterns;
        let at = patterns.binary_search_by_key(&id, |p| p.id);
        (at.ok().and_then(|at| patterns.get(at))).ok_or("Pattern removed")
    }
    pub fn note(&self, id: NoteId) -> Result<&Note, &'static str> {
        let p = Self::pattern(&self.source, self.id)?;
        // Native snapshots canonicalize the note pool by stable identity.
        p.notes
            .binary_search_by_key(&id, |n| n.id)
            .ok()
            .and_then(|i| p.notes.get(i))
            .ok_or("Note removed")
    }

    /// The note as `tone` changes it. Refuses a pitch that the rest of the note cannot have.
    pub fn replacement(&self, id: NoteId, tone: Tone) -> Result<NoteDraft, crate::document::Error> {
        let old = self.note(id)?;
        if tone.pitch != old.pitch {
            use super::roll::articulation::{glide, ornament};
            glide::check(&self.source, self.id, tone.pitch, old.glide.as_ref())?;
            ornament::check(old.ornament.as_ref(), tone)?;
        }
        let mut draft = note_draft(old);
        draft.start = tone.start;
        draft.pitch = tone.pitch;
        draft.velocity = tone.velocity;
        if old.duration.unwrap_or(TickSpan::new(1)) != tone.length {
            draft.duration = Some(tone.length);
        }
        Ok(draft)
    }

    pub fn grid(snapshot: &ProjectSnapshot, id: PatternId) -> Result<Self, &'static str> {
        let p = Self::pattern(snapshot, id)?;
        if p.length.as_u64() == 0 || p.length.as_u64() > BAR.as_u64() * 4096 {
            return Err("Choose a pattern of up to 4096 bars");
        }
        let mut bar = Self {
            id,
            length: TickSpan::new(p.length.as_u64()),
            poly: false,
            notes: Vec::with_capacity(p.notes.len()),
            source: snapshot.clone(),
        };
        for &id in &p.note_order {
            let n = bar.note(id)?;
            bar.notes.push((id, Tone::project(n)));
        }
        bar.notes.sort_by_key(|(_, n)| n.start);
        let mut last = ClipTick::new(0);
        for (_, n) in &bar.notes {
            bar.poly |= last > n.start;
            last = last.max(n.end());
        }
        Ok(bar)
    }
    pub fn check(&self, tone: Tone, replacing: Option<NoteId>) -> Result<(), &'static str> {
        self.check_change(tone, replacing, None)
    }

    pub fn check_change(
        &self,
        tone: Tone,
        replacing: Option<NoteId>,
        old: Option<Tone>,
    ) -> Result<(), &'static str> {
        // Field edits may retain a native overhang or an existing collision.
        // Never introduce one or lengthen an already overhanging note.
        let end = self.length.as_u64();
        let retained = old.is_some_and(|n| n.end().as_u64() > end && tone.length <= n.length);
        if tone.length.as_u64() == 0
            || tone.start.as_u64() >= end
            || (tone.end().as_u64() > end && !retained)
        {
            return Err("Keep notes inside the pattern");
        }
        if self.notes.iter().any(|(id, n)| {
            Some(*id) != replacing
                && (!self.poly || n.pitch == tone.pitch)
                && tone.overlaps(*n)
                && !old.is_some_and(|before| {
                    // A previous member of a batch may already have moved.
                    before.pitch == tone.pitch
                        && self.note(*id).is_ok_and(|other| {
                            other.pitch == before.pitch && before.overlaps(Tone::project(other))
                        })
                })
        }) {
            return Err("Enable Poly for chords. Overlaps at the same pitch are unavailable");
        }
        Ok(())
    }
}

/// Both editors display one-based bars and beats with a zero-based tick offset.
pub(super) fn interval_label(start: TickSpan, length: TickSpan) -> String {
    let beat = SongTick::TICKS_PER_QUARTER;
    let position = |ticks: u64| {
        format!(
            "{}.{}.{:03}",
            ticks / BAR.as_u64() + 1,
            ticks % BAR.as_u64() / beat + 1,
            ticks % beat
        )
    };
    let duration = if length.as_u64().is_multiple_of(BAR.as_u64()) {
        let bars = length.as_u64() / BAR.as_u64();
        format!("{bars} bar{}", if bars == 1 { "" } else { "s" })
    } else {
        format!("{} ticks", length.as_u64())
    };
    format!(
        "{} → {}  ·  {duration}",
        position(start.as_u64()),
        position(start.as_u64().saturating_add(length.as_u64()))
    )
}

pub(super) fn note_draft(note: &Note) -> NoteDraft {
    NoteDraft {
        start: note.start,
        duration: note.duration,
        pitch: note.pitch,
        velocity: note.velocity,
        legato: note.legato,
        glide: note.glide.clone(),
        expression: note.expression.clone(),
        ornament: note.ornament.clone(),
        note_graph: note.note_graph,
    }
}

/// A native pattern with a free first beat, a chord and an off-grid answer.
pub(crate) fn lab() -> Result<crate::song::Song, crate::document::Error> {
    use crate::song::Song;
    use perty_project::{authoring::operations::ProjectOperation, sampling::UnitValue};
    let mut song = Song::phrase_lab()?;
    let mut pattern = empty()?;
    pattern.name = "Afterglow".into();
    for (start, pitch, length, level) in [
        (960, 57, 720, 0.65),
        (960, 60, 480, 0.55),
        (960, 64, 480, 0.5),
        (1447, 67, 240, 0.75),
        (1920, 53, 720, 0.65),
        (1920, 60, 720, 0.5),
        (1920, 69, 360, 0.7),
        (2400, 67, 240, 0.6),
        (2880, 55, 720, 0.65),
        (2880, 62, 480, 0.5),
        (2880, 65, 480, 0.6),
        (3360, 64, 240, 0.75),
    ] {
        pattern.notes.push(
            Tone {
                start: ClipTick::new(start),
                pitch: MidiNote::new(pitch)?,
                length: TickSpan::new(length),
                velocity: NoteVelocity::new(UnitValue::try_from(level)?),
            }
            .draft(),
        );
    }
    song.apply(ProjectOperation::CreatePattern(pattern))?;
    let mut project = song.core.snapshot().document().candidate();
    project.metadata.name = "Tracker Lab".into();
    project.editor.row_grid.ticks_per_row =
        perty_project::editor::EditorTicksPerRow::try_from(STEP.as_u64())?;
    Song::of(project)
}

#[cfg(test)]
mod tests;
