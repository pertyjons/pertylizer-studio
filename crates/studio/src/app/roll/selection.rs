//! Proposals hold stable note IDs until release. Validate the resulting bar as a whole.
use super::*;
use crate::components::status::Message;
use perty_project::authoring::operations::{AtomicEdit, EditorEdit};

/// Checks new notes against the pattern and each other.
pub(super) fn check_new(bar: &Bar, tones: &[Tone]) -> Result<(), &'static str> {
    for (i, &tone) in tones.iter().enumerate() {
        bar.check(tone, None)?;
        if tones[..i].iter().any(|other| {
            (!bar.poly || other.pitch == tone.pitch)
                && other.start < tone.end()
                && tone.start < other.end()
        }) {
            return Err("Enable Poly for chords. Overlaps at the same pitch are unavailable");
        }
    }
    Ok(())
}

/// Adds notes to the pattern as one edit.
fn additions(bar: &Bar, tones: &[Tone]) -> Result<Vec<Op>, crate::document::Error> {
    check_new(bar, tones)?;
    let ops = tones.iter().map(|tone| Op::AddNote {
        pattern: PatternTarget::Existing(bar.id),
        draft: tone.draft(),
    });
    Ok(ops.collect())
}

/// Deletes notes with their Tracker voices. Core refuses to delete a note that has one.
pub(super) fn deletions(
    snapshot: &perty_project::authoring::revision::ProjectSnapshot,
    notes: impl IntoIterator<Item = (PatternId, NoteId)>,
) -> Vec<Op> {
    let lanes = &snapshot.document().data().editor.note_lanes;
    let mut ops = Vec::new();
    for (pattern, note) in notes {
        ops.push(Op::Delete(DeleteEntity::Note { pattern, note }));
        if lanes.iter().any(|lane| lane.note == note) {
            ops.push(Op::Editor(EditorEdit::SetNoteLane { note, lane: None }));
        }
    }
    ops
}

impl Roll {
    pub(super) fn batch(&self, ops: Vec<Op>) -> Result<(), RuntimeError> {
        if ops.is_empty() {
            return Ok(());
        }
        let result = self.owner.borrow_mut().apply_all(AtomicEdit::new(ops));
        self.message.set(Message::outcome(result))
    }

    pub(super) fn translate(&self, bar: &Bar, ticks: i64, rows: i16) -> Result<(), RuntimeError> {
        let Some(changes) = self.shifted(bar, ticks, rows) else {
            return self
                .message
                .set("Keep the selection inside the grid".into());
        };
        let mut candidate = bar.clone();
        candidate.notes.retain(|(id, _)| !self.marked.contains(id));
        let mut edits = Vec::new();
        for (note, tone) in changes {
            if let Err(message) = candidate.check(tone, None) {
                return self.message.set(message.into());
            }
            candidate.notes.push((note, tone));
            let draft = match bar.replacement(note, tone) {
                Ok(draft) => draft,
                Err(error) => return self.message.set(Message::error(error)),
            };
            edits.push(Op::Musical(MusicalEdit::ReplaceNote {
                pattern: PatternTarget::Existing(bar.id),
                note,
                draft,
            }));
        }
        self.batch(edits)
    }

    pub(super) fn shifted(&self, bar: &Bar, ticks: i64, rows: i16) -> Option<Vec<(NoteId, Tone)>> {
        bar.notes
            .iter()
            .filter(|(id, _)| self.marked.contains(id))
            .map(|&(id, tone)| {
                let start = ClipTick::new(tone.start.as_u64().checked_add_signed(ticks)?);
                let pitch =
                    MidiNote::new(u8::try_from(i16::from(tone.pitch.as_u8()) + rows).ok()?).ok()?;
                Some((
                    id,
                    Tone {
                        start,
                        pitch,
                        ..tone
                    },
                ))
            })
            .collect()
    }

    /// Drag insertion and step chords share the revision guard and one undo unit. A chord
    /// goes to the `voice` of Tracker's cursor.
    pub(super) fn insert(
        &mut self,
        tones: &[Tone],
        pattern: PatternId,
        revision: ProjectRevision,
        voice: Option<usize>,
    ) -> Result<(), RuntimeError> {
        let Ok(bar) = &self.bar else {
            return self.message.set("Choose a pattern".into());
        };
        if self.owner.borrow().core.snapshot().revision() != revision
            || bar.source.revision() != revision
            || bar.id != pattern
            || self.selected.get()? != Some(pattern)
        {
            return self
                .message
                .set("Pattern changed during entry. Try again".into());
        }
        let ops = match voice {
            Some(voice) => tracker::entered(bar, self.tracker.spacing(), tones, voice),
            None => additions(bar, tones),
        };
        match ops {
            Ok(ops) => self.batch(ops)?,
            Err(error) => return self.message.set(Message::error(error)),
        }
        if self.message.get()?.is_empty() {
            let snapshot = self.owner.borrow().core.snapshot();
            let Some(after) = snapshot
                .document()
                .data()
                .patterns
                .iter()
                .find(|p| p.id == pattern)
            else {
                return self
                    .message
                    .set("Notes added but unavailable for selection".into());
            };
            self.marked = after
                .note_order
                .iter()
                .copied()
                .filter(|id| bar.note(*id).is_err())
                .collect();
        }
        Ok(())
    }
}
