//! Copies one column of a block of notes to other notes of the pattern.
use super::*;
use crate::app::roll::tracker::copied::{self, At, Copied, Value, name};
use crate::components::status::Message;
use perty_project::authoring::operations::NoteDraft;
use std::collections::BTreeMap;

impl Tracker {
    /// The first row and voice of the selected rectangle.
    fn first_cell(&self) -> At {
        let row = |tick: ClipTick| tick.as_u64() / self.spacing.as_u64();
        let (tick, voice) = self.origin.unwrap_or((self.cursor, self.voice));
        (row(tick).min(row(self.cursor)), voice.min(self.voice))
    }

    fn at(&self, (row, voice): At) -> Option<NoteId> {
        let tick = ClipTick::new(row.checked_mul(self.spacing.as_u64())?);
        self.lanes.columns.get(voice)?.get(&tick).map(|(id, _)| *id)
    }

    /// The row and voice of each of the notes.
    fn cells(&self, ids: &BTreeSet<NoteId>) -> Vec<(At, NoteId)> {
        let mut cells = Vec::new();
        for (voice, lane) in self.lanes.columns.iter().enumerate() {
            for (tick, (id, _)) in lane {
                if ids.contains(id) {
                    cells.push(((tick.as_u64() / self.spacing.as_u64(), voice), *id));
                }
            }
        }
        cells
    }

    /// The first row and voice of the selection. Notes that were marked elsewhere have no
    /// rectangle, and start at the first of them.
    fn corner(&self, cells: &[(At, NoteId)]) -> At {
        let row = cells.iter().map(|(at, _)| at.0).min();
        let voice = cells.iter().map(|(at, _)| at.1).min();
        match (row, voice) {
            (Some(row), Some(voice)) if self.origin.is_none() => (row, voice),
            _ => self.first_cell(),
        }
    }
}

impl Roll {
    pub(super) fn copy_column(&mut self) -> Result<(), RuntimeError> {
        let Ok(bar) = &self.bar else {
            return Ok(());
        };
        let t = &self.tracker;
        let cells = t.cells(&self.edited());
        let notes = cells.iter().filter_map(|&(at, id)| {
            let note = bar.note(id).ok()?;
            let offset = note.start.as_u64() - anchor(note.start, t.spacing).as_u64();
            Some((at, note, TickSpan::new(offset)))
        });
        let text = match Copied::of(t.field, t.corner(&cells), notes) {
            Ok(copied) => {
                let text = Message::info(format!("Copied {}", copied.name()));
                self.options.tracker.copied.replace(Some(copied));
                text
            }
            Err(reason) => reason.into(),
        };
        self.message.set(text)
    }

    /// The copied notes that land where there are none, with their voices.
    fn new_notes(
        &self,
        copied: &Copied,
        selected: &[(At, NoteId)],
    ) -> Result<Vec<(NoteDraft, usize)>, &'static str> {
        let t = &self.tracker;
        // One pitch goes to the selected notes, and notes marked elsewhere have no empty cells.
        if (copied.single() || t.origin.is_none() && selected.len() > 1) && !selected.is_empty() {
            return Ok(Vec::new());
        }
        let corner = t.corner(selected);
        let row = t.cursor.as_u64() / t.spacing.as_u64();
        let end = t.origin.map(|(tick, voice)| {
            let from = tick.as_u64() / t.spacing.as_u64();
            (from.max(row), voice.max(t.voice))
        });
        let mut new = Vec::new();
        for (place, offset, note) in copied.notes(corner) {
            let inside = end.is_none_or(|end| place.0 <= end.0 && place.1 <= end.1);
            if !inside || t.at(place).is_some() {
                continue;
            }
            if offset >= t.spacing {
                return Err("The offset does not fit within a row");
            }
            let start = place.0.checked_mul(t.spacing.as_u64());
            let start = start.and_then(|start| start.checked_add(offset.as_u64()));
            let start = ClipTick::new(start.ok_or("Outside the pattern")?);
            new.push((
                NoteDraft {
                    start,
                    ..note.clone()
                },
                place.1,
            ));
        }
        Ok(new)
    }

    /// Marks the notes that came with a paste.
    fn select_new(
        &mut self,
        pattern: PatternId,
        before: &BTreeSet<NoteId>,
    ) -> Result<(), RuntimeError> {
        let snapshot = self.owner.borrow().core.snapshot();
        let patterns = &snapshot.document().data().patterns;
        if let Some(after) = patterns.iter().find(|p| p.id == pattern) {
            let ids = after.note_order.iter().copied();
            self.marked = ids.filter(|id| !before.contains(id)).collect();
        }
        self.publish_selection()
    }

    /// One value goes to every selected note. Several keep their places from the first
    /// selected row and voice, and stay inside a selected block.
    pub(super) fn paste_column(&mut self) -> Result<(), RuntimeError> {
        let Ok(bar) = &self.bar else {
            return Ok(());
        };
        let Some(copied) = self.options.tracker.copied.borrow().clone() else {
            return self.message.set("Copy a column of notes first".into());
        };
        let t = &self.tracker;
        if copied.field != t.field {
            let name = copied.name();
            return self.message.set(Message::warning(format!(
                "{name} copied. Paste in that column"
            )));
        }
        let cells = t.cells(&self.edited());
        let block = t.origin.is_some() || cells.len() > 1;
        let given = copied.give(&cells, t.corner(&cells), block, |at| t.at(at));
        let values: BTreeMap<_, _> = given.into_iter().collect();
        let new = match self.new_notes(&copied, &cells) {
            Ok(new) => new,
            Err(reason) => return self.message.set(reason.into()),
        };
        if values.is_empty() && new.is_empty() {
            return self.message.set(copied::nowhere(copied.field).into());
        }
        let count = values.len() + new.len();
        let before: BTreeSet<_> = bar.notes.iter().map(|(id, _)| *id).collect();
        let ids: BTreeSet<_> = values.keys().copied().collect();
        let ops = if copied.field == COMMAND {
            articulation::edits(&bar.source, bar.id, &ids, |note, draft| {
                if let Some(Value::Commands(commands)) = values.get(&note.id) {
                    commands.give(draft);
                }
                Ok(())
            })
        } else {
            let field = |note: &perty_project::notes::Note| match values.get(&note.id) {
                Some(Value::Note(value)) => Ok(*value),
                Some(Value::Offset(offset)) if *offset < t.spacing => {
                    let row = anchor(note.start, t.spacing).as_u64();
                    Ok(NoteValue::Start(ClipTick::new(row + offset.as_u64())))
                }
                Some(Value::Offset(_)) => Err("The offset does not fit within a row".into()),
                _ => Err("Note selection changed".into()),
            };
            properties::changes_by(&bar.source, bar.id, &ids, field, bar.poly, Some(t.spacing))
        };
        let ops = ops.and_then(|mut ops| {
            ops.extend(voices::copies(bar, self.tracker.spacing, &new)?);
            Ok(ops)
        });
        let pattern = bar.id;
        self.message.set(Message::default())?;
        self.write(ops)?;
        if self.message.get()?.is_empty() {
            let what = if new.is_empty() {
                name(copied.field, count)
            } else {
                self.select_new(pattern, &before)?;
                copied::notes(count)
            };
            self.message.set(Message::info(format!("Pasted {what}")))?;
        }
        Ok(())
    }
}
