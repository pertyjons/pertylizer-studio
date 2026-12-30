//! One column of a block of notes, to give to other notes. The note column also has the
//! whole notes, to make new ones of where there are none.
use super::*;
use articulation::Articulation;
use perty_project::authoring::operations::NoteDraft;
use perty_project::notes::Note;
use properties::NoteValue;

/// The values with their places from the first row and voice of the block.
#[derive(Clone)]
pub(super) struct Copied {
    pub field: usize,
    cells: Vec<Cell>,
}

#[derive(Clone)]
struct Cell {
    row: u64,
    voice: usize,
    value: Value,
    /// How long after its row the note comes, and the note.
    note: (TickSpan, NoteDraft),
}

#[derive(Clone, PartialEq)]
pub(super) enum Value {
    Note(NoteValue),
    /// How long after the start of the row the note comes.
    Offset(TickSpan),
    Commands(Articulation),
}

/// A row and a voice, or a column of the song.
pub(super) type At = (u64, usize);

/// The name of a column in a message.
pub(super) fn name(field: usize, count: usize) -> String {
    let (one, many) = match field {
        0 => ("pitch", "pitches"),
        1 => ("velocity", "velocities"),
        2 => ("length", "lengths"),
        3 => ("offset", "offsets"),
        _ => ("command cell", "command cells"),
    };
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

pub(super) fn notes(count: usize) -> String {
    format!("{count} note{}", if count == 1 { "" } else { "s" })
}

const NOWHERE: &str =
    "There are no notes here to paste to. Copy in the note column to make new ones";

/// Why nothing was pasted in a column.
pub(super) fn nowhere(field: usize) -> &'static str {
    if field == 0 {
        "None of the copied notes land in the selected block"
    } else {
        NOWHERE
    }
}

impl Copied {
    /// Copies from notes that start `offset` after their rows.
    pub fn of<'a>(
        field: usize,
        corner: At,
        notes: impl Iterator<Item = (At, &'a Note, TickSpan)>,
    ) -> Result<Self, &'static str> {
        let cells = notes.map(|((row, voice), note, offset)| {
            let value = match field {
                0 => Value::Note(NoteValue::Pitch(note.pitch)),
                1 => Value::Note(NoteValue::Velocity(note.velocity)),
                2 => Value::Note(NoteValue::Length(
                    note.duration
                        .ok_or("An automatic length cannot be copied")?,
                )),
                3 => Value::Offset(offset),
                _ => Value::Commands(Articulation::of(note)),
            };
            Ok(Cell {
                row: row - corner.0,
                voice: voice - corner.1,
                value,
                note: (
                    offset,
                    perty_project::authoring::operations::NoteDraft::from(note),
                ),
            })
        });
        let mut cells = cells.collect::<Result<Vec<_>, &'static str>>()?;
        if let [cell] = cells.as_mut_slice() {
            // A single note has no place in a block, and goes where the cursor is.
            (cell.row, cell.voice) = (0, 0);
        }
        if cells.is_empty() {
            return Err("Select a note to copy from");
        }
        Ok(Self { field, cells })
    }

    pub fn name(&self) -> String {
        match (self.field, self.cells.len()) {
            (0, count) => notes(count),
            (field, count) => name(field, count),
        }
    }

    /// The whole notes and where they go, in the note column.
    pub fn notes(&self, corner: At) -> impl Iterator<Item = (At, TickSpan, &NoteDraft)> {
        let cells = self.cells.iter().filter(|_| self.field == 0);
        cells.filter_map(move |cell| {
            let place = (corner.0.checked_add(cell.row)?, corner.1 + cell.voice);
            Some((place, cell.note.0, &cell.note.1))
        })
    }

    pub fn single(&self) -> bool {
        self.cells.len() == 1
    }

    /// How many rows and voices the block has.
    pub fn size(&self) -> (usize, usize) {
        let rows = self.cells.iter().map(|cell| cell.row).max().unwrap_or(0);
        let voices = self.cells.iter().map(|cell| cell.voice).max().unwrap_or(0);
        let rows = usize::try_from(rows).unwrap_or(usize::MAX);
        (rows.saturating_add(1), voices + 1)
    }

    /// Which notes get which values. One value goes to every selected note. Several keep
    /// their places from the corner, and stay inside a selected `block`.
    pub fn give<K: Copy>(
        &self,
        selected: &[(At, K)],
        corner: At,
        block: bool,
        at: impl Fn(At) -> Option<K>,
    ) -> Vec<(K, &Value)> {
        if let [cell] = self.cells.as_slice() {
            return selected
                .iter()
                .map(|(_, key)| (*key, &cell.value))
                .collect();
        }
        let places: BTreeSet<At> = selected.iter().map(|(at, _)| *at).collect();
        (self.cells.iter())
            .filter_map(|cell| {
                let place = (corner.0.checked_add(cell.row)?, corner.1 + cell.voice);
                let inside = !block || places.contains(&place);
                Some((at(place).filter(|_| inside)?, &cell.value))
            })
            .collect()
    }
}
