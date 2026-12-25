//! Proposals hold stable note IDs until release. Validate the resulting bar as a whole.
use super::*;
use perty_project::authoring::operations::AtomicEdit;

impl Roll {
    pub(super) fn batch(&self, ops: Vec<Op>) -> Result<(), RuntimeError> {
        if ops.is_empty() {
            return Ok(());
        }
        let result = self.owner.borrow_mut().apply_all(AtomicEdit::new(ops));
        self.message
            .set(result.err().map_or_else(String::new, |e| e.to_string()))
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
            edits.push(Op::Musical(MusicalEdit::ReplaceNote {
                pattern: PatternTarget::Existing(bar.id),
                note,
                draft: bar
                    .replacement(note, tone)
                    .map_err(|e| crate::document::app_error(e.into()))?,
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

    /// Drag insertion and step chords share the revision guard and one undo unit.
    pub(super) fn insert(
        &mut self,
        tones: &[Tone],
        pattern: PatternId,
        revision: ProjectRevision,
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
        let mut ops = Vec::new();
        for (i, &tone) in tones.iter().enumerate() {
            if let Err(reason) = bar.check(tone, None) {
                return self.message.set(reason.into());
            }
            if tones[..i].iter().any(|other| {
                (!bar.poly || other.pitch == tone.pitch)
                    && other.start < tone.end()
                    && tone.start < other.end()
            }) {
                return self.message.set(
                    "Enable Poly for chords. Overlaps at the same pitch are unavailable".into(),
                );
            }
            ops.push(Op::AddNote {
                pattern: PatternTarget::Existing(pattern),
                draft: tone.draft(),
            });
        }
        self.batch(ops)?;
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
