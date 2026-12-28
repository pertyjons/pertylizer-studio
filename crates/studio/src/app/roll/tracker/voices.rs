//! Allocates notes to Tracker voice columns.
use super::*;
use crate::document::Error;
use perty_project::authoring::operations::{EditorEdit, NoteDraft};

#[derive(Default)]
pub(super) struct Voices {
    pub(super) columns: Vec<BTreeMap<ClipTick, (NoteId, usize)>>,
    pub(super) attacks: BTreeMap<ClipTick, Vec<usize>>,
    /// For each start in a column, when the last note up to there ends. A voice can have
    /// notes that sound together, so that is not always the note that starts there.
    ends: Vec<Ends>,
}

type Ends = BTreeMap<ClipTick, ClipTick>;

/// Gives each note a voice. Notes come in order of start. A note is in the voice that is
/// stored for it, also while others sound there. A row of a voice has room for one start, so
/// only a later one on the same row looks for another place, with the notes that have no voice.
fn allocate(
    notes: impl Iterator<Item = (Tone, Option<usize>)>,
    spacing: TickSpan,
) -> (Vec<usize>, Vec<Ends>) {
    let mut ends: Vec<Ends> = Vec::new();
    let mut voices = Vec::new();
    let mut pending = Vec::new();
    for (index, (tone, stored)) in notes.enumerate() {
        let at = anchor(tone.start, spacing);
        voices.push(0);
        if let Some(v) = stored {
            if v >= ends.len() {
                ends.resize_with(v + 1, BTreeMap::new);
            }
            if !ends[v].contains_key(&at) {
                let before = ends[v].last_key_value().map(|(_, end)| *end);
                ends[v].insert(at, before.map_or(tone.end(), |end| end.max(tone.end())));
                voices[index] = v;
                continue;
            }
        }
        pending.push((index, tone));
    }
    for (index, tone) in pending {
        let at = anchor(tone.start, spacing);
        let v = ends
            .iter()
            .position(|lane| {
                lane.range(..=at)
                    .next_back()
                    .is_none_or(|(&start, &end)| start < at && end <= tone.start)
                    && lane
                        .range(at..)
                        .next()
                        .is_none_or(|(&next, _)| tone.end() <= next)
            })
            .unwrap_or(ends.len());
        if v == ends.len() {
            ends.push(BTreeMap::new());
        }
        ends[v].insert(at, tone.end());
        voices[index] = v;
    }
    (voices, ends)
}

fn stored(bar: &Bar) -> BTreeMap<NoteId, usize> {
    let lanes = &bar.source.document().data().editor.note_lanes;
    lanes
        .iter()
        .map(|h| (h.note, usize::from(h.lane.as_u8())))
        .collect()
}

impl Voices {
    pub(super) fn build(bar: &Bar, spacing: TickSpan) -> Self {
        let stored = stored(bar);
        let notes = bar
            .notes
            .iter()
            .map(|(id, tone)| (*tone, stored.get(id).copied()));
        let (places, ends) = allocate(notes, spacing);
        let mut voices = Self {
            columns: vec![BTreeMap::new(); ends.len()],
            attacks: BTreeMap::new(),
            ends,
        };
        for (index, (&(id, tone), &voice)) in bar.notes.iter().zip(&places).enumerate() {
            voices.columns[voice].insert(anchor(tone.start, spacing), (id, index));
        }
        for (voice, lane) in voices.columns.iter().enumerate() {
            for at in lane.keys() {
                voices.attacks.entry(*at).or_default().push(voice);
            }
        }
        voices
    }

    /// Whether a note from an earlier row still sounds at the start of a row.
    pub(super) fn held(&self, voice: usize, row: ClipTick) -> bool {
        (self.ends.get(voice))
            .and_then(|lane| lane.range(..row).next_back())
            .is_some_and(|(_, end)| *end > row)
    }

    /// Whether the last note that starts before a row still sounds at the start of it.
    pub(super) fn last_sounds(&self, bar: &Bar, voice: usize, row: ClipTick) -> bool {
        (self.columns.get(voice))
            .and_then(|lane| lane.range(..row).next_back())
            .and_then(|(_, (_, index))| bar.notes.get(*index))
            .is_some_and(|(_, tone)| tone.end() > row)
    }

    /// Whether a note sounds on after `at` under the last one that starts up to a row.
    pub(super) fn covered(&self, voice: usize, row: ClipTick, at: ClipTick) -> bool {
        (self.ends.get(voice)).is_some_and(|lane| {
            let mut starts = lane.range(..=row).rev();
            starts.next().is_some() && starts.next().is_some_and(|(_, end)| *end > at)
        })
    }

    /// The row of the first note to read for all that sound at `at` or start later.
    pub(super) fn first_heard(&self, voice: usize, at: ClipTick) -> ClipTick {
        (self.ends.get(voice))
            .and_then(|lane| {
                let before = lane.range(..=at).rev();
                before.take_while(|(_, end)| **end > at).last()
            })
            .map_or(at, |(row, _)| *row)
    }

    pub(super) fn locate(
        &self,
        bar: &Bar,
        id: NoteId,
        spacing: TickSpan,
    ) -> Option<(ClipTick, usize)> {
        let at = anchor(bar.note(id).ok()?.start, spacing);
        Some((
            at,
            self.columns
                .iter()
                .position(|lane| lane.get(&at).is_some_and(|(key, _)| *key == id))?,
        ))
    }
}

fn lane(voice: usize) -> Result<VoiceLaneIndex, Error> {
    let voice = u8::try_from(voice).map_err(|_| "Outside the stored voice range")?;
    Ok(VoiceLaneIndex::new(voice))
}

/// Stores the chosen voices, and those of the notes without a stored voice that would
/// otherwise go to another one, because of that or of the `changed` and `new` notes.
fn assign(
    bar: &Bar,
    spacing: TickSpan,
    mut chosen: BTreeMap<NoteId, usize>,
    changed: &BTreeMap<NoteId, Tone>,
    new: &[(Tone, usize)],
) -> Result<Vec<Op>, Error> {
    let stored = stored(bar);
    let voice = |id: &NoteId| stored.get(id).copied();
    let (before, _) = allocate(
        bar.notes.iter().map(|(id, tone)| (*tone, voice(id))),
        spacing,
    );
    loop {
        let old = bar.notes.iter().enumerate().map(|(i, (id, tone))| {
            let tone = changed.get(id).unwrap_or(tone);
            (Some(i), *tone, chosen.get(id).copied().or(voice(id)))
        });
        let added = new.iter().map(|(tone, voice)| (None, *tone, Some(*voice)));
        let mut notes: Vec<_> = old.chain(added).collect();
        notes.sort_by_key(|(_, tone, _)| tone.start);
        let (after, _) = allocate(
            notes.iter().map(|(_, tone, voice)| (*tone, *voice)),
            spacing,
        );
        let count = chosen.len();
        for ((index, _, stored), after) in notes.iter().zip(after) {
            if let (Some(index), None) = (index, stored)
                && before[*index] != after
                // A column after the last that can be stored is only for display.
                && u8::try_from(before[*index]).is_ok()
            {
                chosen.insert(bar.notes[*index].0, before[*index]);
            }
        }
        // Each note that stays can keep another one from moving.
        if chosen.len() == count {
            break;
        }
    }
    let ops = chosen.into_iter().map(|(note, voice)| {
        Ok(Op::Editor(EditorEdit::SetNoteLane {
            note,
            lane: Some(lane(voice)?),
        }))
    });
    ops.collect()
}

/// Keeps notes in their voices when some of them get another start or length.
pub(in crate::app::roll) fn kept(
    bar: &Bar,
    spacing: TickSpan,
    changed: &BTreeMap<NoteId, Tone>,
) -> Result<Vec<Op>, Error> {
    assign(bar, spacing, BTreeMap::new(), changed, &[])
}

/// Moves a note to the voice beside it. A note that starts there on the same row takes its
/// place, and others stay where they are.
pub(super) fn moved(
    bar: &Bar,
    spacing: TickSpan,
    note: NoteId,
    forward: bool,
) -> Result<Vec<Op>, Error> {
    let voices = Voices::build(bar, spacing);
    let (at, from) = voices
        .locate(bar, note, spacing)
        .ok_or("Note selection changed")?;
    let to = from
        .checked_add_signed(if forward { 1 } else { -1 })
        .ok_or("Outside the stored voice range")?;
    let mut chosen = BTreeMap::from([(note, to)]);
    if let Some((other, _)) = voices.columns.get(to).and_then(|lane| lane.get(&at)) {
        chosen.insert(*other, from);
    }
    assign(bar, spacing, chosen, &BTreeMap::new(), &[])
}

/// Adds a chord from the keys in a voice and those after it. Voices where a note starts on
/// the same row are passed over, so that every note stays.
pub(in crate::app::roll) fn entered(
    bar: &Bar,
    spacing: TickSpan,
    tones: &[Tone],
    voice: usize,
) -> Result<Vec<Op>, Error> {
    crate::app::roll::selection::check_new(bar, tones)?;
    let voices = Voices::build(bar, spacing);
    let taken = |voice: usize, at: ClipTick| {
        (voices.columns.get(voice)).is_some_and(|lane| lane.contains_key(&at))
    };
    let mut next = voice;
    let mut placed = Vec::new();
    for tone in tones {
        while taken(next, anchor(tone.start, spacing)) {
            next += 1;
        }
        placed.push((*tone, next));
        next += 1;
    }
    let mut ops = assign(bar, spacing, BTreeMap::new(), &BTreeMap::new(), &placed)?;
    for (tone, voice) in placed {
        ops.push(Op::AddNoteInLane {
            pattern: PatternTarget::Existing(bar.id),
            draft: tone.draft(),
            lane: lane(voice)?,
        });
    }
    Ok(ops)
}

/// Adds notes to the pattern in the voices where they are pasted. A copy may sound together
/// with its original at the same pitch, as in a recorded take.
pub(super) fn copies(
    bar: &Bar,
    spacing: TickSpan,
    notes: &[(NoteDraft, usize)],
) -> Result<Vec<Op>, Error> {
    let tones = notes.iter().map(|(draft, voice)| {
        let tone = Tone {
            start: draft.start,
            length: draft.duration.unwrap_or(TickSpan::new(1)),
            pitch: draft.pitch,
            velocity: draft.velocity,
        };
        (tone, *voice)
    });
    let tones: Vec<_> = tones.collect();
    if tones.is_empty() {
        return Ok(Vec::new());
    }
    let mut ops = assign(bar, spacing, BTreeMap::new(), &BTreeMap::new(), &tones)?;
    for (i, ((draft, voice), (tone, _))) in notes.iter().zip(&tones).enumerate() {
        if tone.end().as_u64() > bar.length.as_u64() {
            return Err("The notes do not fit before the end of the pattern".into());
        }
        let old = bar.notes.iter().map(|(_, other)| other);
        let mut others = old.chain(tones[..i].iter().map(|(other, _)| other));
        if !bar.poly && others.any(|other| other.start < tone.end() && tone.start < other.end()) {
            return Err("Enable Poly for notes that sound together".into());
        }
        // The pattern can be transposed otherwise than the one it was copied from.
        articulation::glide::check(&bar.source, bar.id, draft.pitch, draft.glide.as_ref())?;
        ops.push(Op::AddNoteInLane {
            pattern: PatternTarget::Existing(bar.id),
            draft: draft.clone(),
            lane: lane(*voice)?,
        });
    }
    Ok(ops)
}

#[cfg(test)]
mod tests;
