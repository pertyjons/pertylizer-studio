//! Finds room for played keys in the Tracker's voice columns.
use super::*;
use crate::app::playback::Part;

/// The voice and the first row of each played key, by its place in the take.
#[derive(Default)]
pub(in crate::app::roll) struct TakeCells(Vec<(usize, ClipTick)>);

impl TakeCells {
    pub fn voice(&self, index: usize) -> Option<usize> {
        self.0.get(index).map(|(voice, _)| *voice)
    }

    /// The key to show at a row, and whether it starts there.
    pub fn at(&self, take: &[Part], voice: usize, row: ClipTick) -> Option<(Part, bool)> {
        self.0
            .iter()
            .zip(take)
            .filter(|((v, start), part)| {
                *v == voice && *start <= row && (*start == row || part.tone.end() > row)
            })
            .max_by_key(|((_, start), _)| *start)
            .map(|((_, start), part)| (*part, *start == row))
    }
}

impl Tracker {
    /// Gives each key the first voice that is silent on the row where it starts,
    /// so a key stays in its column while it grows.
    pub fn take_cells(&self, bar: &Bar, take: &[Part]) -> TakeCells {
        let mut cells = TakeCells::default();
        for part in take {
            let row = anchor(part.tone.start, self.spacing);
            let voice = (0..self.max_voice())
                .find(|&v| !self.sounds(bar, v, row) && cells.at(take, v, row).is_none())
                .unwrap_or(self.max_voice());
            cells.0.push((voice, row));
        }
        cells
    }

    /// Whether a note of the pattern starts on or lasts into the row.
    fn sounds(&self, bar: &Bar, voice: usize, row: ClipTick) -> bool {
        self.lanes
            .columns
            .get(voice)
            .and_then(|lane| lane.range(..=row).next_back())
            .is_some_and(|(&start, &(_, index))| {
                start == row || bar.notes.get(index).is_some_and(|(_, n)| n.end() > row)
            })
    }
}
