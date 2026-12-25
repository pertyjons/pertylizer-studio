//! The keys played over a loop, for the editors to draw beside the pattern.
//!
//! This is a display and not a recording. Nothing here can be applied to the
//! project, and it is gone when the loop stops.
use super::sequence::Heard;
use crate::app::phrase::Tone;
use perty_project::{
    identity::PatternId,
    notes::{ClipTick, TickSpan},
};
use perty_render::owned_patch::jobs::LoopPassIndex;

const CAPACITY: usize = 256;

/// The keys of the latest pass that was played over, and of the one before it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Take {
    pattern: Option<PatternId>,
    notes: Vec<Heard>,
}

/// The part of a played key that falls inside one drawing of the loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct Part {
    pub tone: Tone,
    pub pass: LoopPassIndex,
    /// Belongs to the latest pass that was played over.
    pub latest: bool,
    pub held: bool,
    /// Continues from the end of the loop instead of starting here.
    pub continued: bool,
    /// Kept in a take, and not only shown.
    pub recorded: bool,
}

impl Take {
    pub(super) fn hear(&mut self, pattern: PatternId, heard: Heard) {
        if self.pattern != Some(pattern) {
            self.pattern = Some(pattern);
            self.notes.clear();
        }
        if heard.held.is_some()
            && let Some(note) = self.notes.iter_mut().find(|n| {
                n.held.is_none() && (n.key, n.pass, n.start) == (heard.key, heard.pass, heard.start)
            })
        {
            *note = heard;
            return;
        }
        // One key cannot be down twice, so an open note has lost its release.
        self.notes
            .retain(|n| n.held.is_some() || n.key != heard.key);
        let before = self
            .notes
            .iter()
            .map(|n| n.pass)
            .filter(|pass| *pass < heard.pass)
            .max();
        self.notes
            .retain(|n| n.held.is_none() || before.is_none_or(|pass| n.pass >= pass));
        if self.notes.len() >= CAPACITY {
            let _oldest = self.notes.remove(0);
        }
        self.notes.push(heard);
    }

    /// Where the keys lie in `pattern`. A held key reaches the position `now`.
    pub fn parts(
        &self,
        pattern: PatternId,
        length: TickSpan,
        now: Option<(LoopPassIndex, ClipTick)>,
    ) -> Vec<Part> {
        let latest = self.notes.iter().map(|n| n.pass).max();
        let mut parts = Vec::new();
        if self.pattern != Some(pattern) {
            return parts;
        }
        let length = length.as_u64();
        for note in &self.notes {
            let start = note.start.as_u64();
            if start >= length {
                continue;
            }
            // The position is reported less often than keys, so it may lie before the press.
            let total = note.held.map_or_else(
                || {
                    now.and_then(|(pass, at)| {
                        pass.as_u64()
                            .checked_sub(note.pass.as_u64())?
                            .checked_mul(length)?
                            .checked_add(at.as_u64())?
                            .checked_sub(start)
                    })
                    .unwrap_or(0)
                },
                TickSpan::as_u64,
            );
            let mut add = |from: u64, span: u64, continued| {
                parts.push(Part {
                    tone: Tone {
                        start: ClipTick::new(from),
                        length: TickSpan::new(span),
                        pitch: note.key,
                        velocity: note.velocity,
                    },
                    pass: note.pass,
                    latest: Some(note.pass) == latest,
                    held: note.held.is_none(),
                    continued,
                    recorded: false,
                });
            };
            let first = total.min(length - start);
            add(start, first.max(1), false);
            // A key held past the wrap fills the start, at most up to its own press.
            let rest = (total - first).min(start);
            if rest > 0 {
                add(0, rest, true);
            }
        }
        parts
    }
}

#[cfg(test)]
mod tests;
