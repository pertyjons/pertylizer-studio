//! The selected notes, and what the panels beside Tracker know of them.
use super::*;
use crate::{app::objects::Object, document::Error};
use copied::At;
use entry::Targets;

pub(super) const SEVERAL: &str = "A row has several notes in one voice. Choose shorter Rows";
pub(super) const ELSEWHERE: &str = "Move the cursor to select notes here first";
pub(super) const LARGE: &str = "The block is too large. Select fewer rows";
/// The most cells of a block, so that a song of any length can be selected in at once.
const CELLS: usize = 1 << 16;

/// One selected cell and the note that starts there.
pub(super) type Hit = (At, Occurrence);

pub(super) fn targets(keys: impl Iterator<Item = (PatternId, NoteId)>) -> Targets {
    let mut targets = Targets::new();
    for (pattern, note) in keys {
        targets.entry(pattern).or_default().insert(note);
    }
    targets
}

impl SongTracker {
    /// The rows and columns from where Shift was held to the cursor.
    pub(super) fn block(&self, plan: &Plan) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let (row, slot) = (plan.row(self.cursor), self.slot(plan));
        let (from, place) = self.origin.unwrap_or((self.cursor, None));
        let from = plan.row(from).min(plan.count() - 1);
        let other = place
            .and_then(|place| {
                (plan.slots.iter()).position(|slot| Self::place_of(plan, *slot) == Some(place))
            })
            .unwrap_or(slot);
        (
            from.min(row)..from.max(row) + 1,
            other.min(slot)..other.max(slot) + 1,
        )
    }

    /// The note starts in some rows and columns, in order of rows. The flag tells whether a
    /// cell has more than one.
    pub(super) fn starts(
        &self,
        plan: &Plan,
        (rows, slots): (std::ops::Range<usize>, std::ops::Range<usize>),
    ) -> Result<(Vec<Hit>, bool), &'static str> {
        if rows.len().saturating_mul(slots.len()) > CELLS {
            return Err(LARGE);
        }
        let first = slots.start;
        let slots = plan.slots.get(slots).unwrap_or_default();
        let window = plan.window(rows.start, rows.len(), slots.iter().copied());
        let mut several = !window.dense.is_empty();
        let mut hits = Vec::new();
        for ((row, group, voice), cell) in window.cells {
            // What a clip hides with its `?` cannot be selected.
            let clip = plan.clip(group, row);
            if clip.is_some_and(|clip| plan.problem(clip).is_some()) {
                continue;
            }
            several |= cell.len() > 1;
            let slot = Slot::Voice(group, voice);
            if let Some(index) = slots.iter().position(|s| *s == slot) {
                hits.extend(
                    cell.into_iter()
                        .map(|hit| ((row as u64, first + index), hit)),
                );
            }
        }
        Ok((hits, several))
    }

    /// The selected notes for an edit, which needs to know each of them.
    pub(super) fn hits(&self, plan: &Plan) -> Result<Vec<Hit>, Error> {
        if self.foreign {
            return Err(ELSEWHERE.into());
        }
        match self.starts(plan, self.block(plan))? {
            (_, true) => Err(SEVERAL.into()),
            (hits, false) => Ok(hits),
        }
    }

    /// Marks the notes in the block, wherever they are played.
    pub(super) fn mark(&mut self) {
        self.foreign = false;
        self.several = false;
        self.unsent = true;
        self.marked.clear();
        if let Some(plan) = &self.plan
            && let Ok((hits, several)) = self.starts(plan, self.block(plan))
        {
            self.several = several;
            self.marked = hits
                .iter()
                .map(|(_, hit)| (hit.pattern, hit.note))
                .collect();
        }
        self.focus = (self.current()).map(|(_, hit)| (hit.pattern, hit.note));
    }

    /// Whether the block has too many cells to select notes in.
    pub(super) fn too_large(&self) -> bool {
        self.plan.as_ref().is_some_and(|plan| {
            let (rows, slots) = self.block(plan);
            rows.len().saturating_mul(slots.len()) > CELLS
        })
    }

    /// Drops the selection. The cursor selects again when it moves.
    pub(super) fn forget(&mut self) {
        self.marked.clear();
        self.origin = None;
        self.digits.clear();
        self.foreign = true;
        self.several = false;
        self.unsent = false;
    }

    /// Marks again when the document or a preview has changed, or when another `pattern`
    /// was chosen beside Tracker.
    pub(super) fn remark(&mut self, pattern: Option<PatternId>) {
        let Some(plan) = &self.plan else {
            return;
        };
        if let Some(chosen) = pattern
            && self.marked.iter().any(|(pattern, _)| *pattern != chosen)
        {
            self.forget();
        } else if self.foreign {
            // Notes of a pattern without clips can be selected in the panels too.
            let patterns = &plan.snapshot.document().data().patterns;
            self.marked.retain(|(pattern, note)| {
                let pattern = patterns.iter().find(|p| p.id == *pattern);
                pattern.is_some_and(|pattern| pattern.notes.iter().any(|n| n.id == *note))
            });
        } else if self.seen.as_ref().is_none_or(|seen| seen.draft.is_none()) {
            let unsent = self.unsent;
            self.mark();
            self.unsent = unsent;
        }
    }

    /// What the panels hold when they have the marks: notes of one pattern, or none.
    pub(super) fn selection(&self) -> Selection {
        if self.several {
            return None;
        }
        let mut targets = targets(self.marked.iter().copied());
        let (pattern, notes) = targets.pop_first()?;
        targets
            .is_empty()
            .then(|| (pattern, std::rc::Rc::new(notes)))
    }

    /// The preview of a transform of the marked notes, or none if it is for something else.
    pub(super) fn read_draft(
        &self,
        cx: &mut UpdateContext,
        revision: ProjectRevision,
    ) -> Result<Option<std::rc::Rc<transform::Draft>>, RuntimeError> {
        let state = &self.inspector.transform;
        let open = cx.read(&state.open)?;
        let poly = cx.read(&self.inspector.poly.read_only())?;
        let Some(draft) = cx.read(&state.draft.read_only())? else {
            return Ok(None);
        };
        let ours = self.selection().is_some_and(|(pattern, ids)| {
            pattern == draft.pattern() && draft.fits(revision, poly, &ids)
        });
        if open && ours {
            return Ok(Some(draft));
        }
        cx.notifier().request();
        Ok(None)
    }

    /// Gives the Inspector and Transform the marked notes. They need those of one pattern.
    pub(super) fn publish(&mut self) -> Result<(), RuntimeError> {
        self.unsent = false;
        let targets = targets(self.marked.iter().copied());
        let Some((pattern, notes)) = targets.first_key_value() else {
            return self.inspector.unmark();
        };
        if self.several {
            return self.inspector.unmark();
        }
        if self.foreign {
            return self.inspector.keep(*pattern, notes);
        }
        if targets.len() > 1 {
            return self.inspector.several(targets.len());
        }
        let objects = &self.nav.objects;
        if objects.pattern()?.get()? != Some(*pattern)
            && objects.select(Object::Pattern(*pattern))?.is_none()
        {
            return self.message.set("Pattern removed".into());
        }
        self.inspector.notes(*pattern, notes)
    }
}
