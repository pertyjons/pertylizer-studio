//! The command column: how a note is played, one letter for each thing.
use super::*;
use crate::document::Error;
use articulation::Shade;
use perty_project::{authoring::revision::ProjectSnapshot, notes::Note};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Code {
    Level(Shade),
    Ghost,
    Legato,
    /// Slide.
    Glide,
    Vibrato,
    Ornament,
}

impl Code {
    /// In the order they are shown.
    const ALL: [(char, KeyCode, Self); 8] = [
        ('A', KeyCode::KeyA, Self::Level(Shade::Accent)),
        ('G', KeyCode::KeyG, Self::Level(Shade::Gate)),
        ('P', KeyCode::KeyP, Self::Level(Shade::Probability)),
        ('H', KeyCode::KeyH, Self::Ghost),
        ('L', KeyCode::KeyL, Self::Legato),
        ('S', KeyCode::KeyS, Self::Glide),
        ('V', KeyCode::KeyV, Self::Vibrato),
        ('O', KeyCode::KeyO, Self::Ornament),
    ];

    pub fn typed(key: KeyCode) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(_, k, _)| *k == key)
            .map(|(_, _, code)| *code)
    }

    pub fn of_letter(letter: char) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(l, _, _)| *l == letter)
            .map(|(_, _, code)| *code)
    }

    pub fn letter(self) -> char {
        Self::ALL
            .iter()
            .find(|(_, _, code)| *code == self)
            .map_or('?', |(letter, _, _)| *letter)
    }

    /// What the note has, in order.
    pub fn of(note: &Note) -> Vec<Self> {
        Self::ALL
            .iter()
            .map(|(_, _, code)| *code)
            .filter(|code| code.on(note))
            .collect()
    }

    /// The page of the Inspector that has its settings.
    pub fn page(self) -> &'static str {
        match self {
            Self::Ornament => "ornament",
            _ => "expression",
        }
    }

    pub fn on(self, note: &Note) -> bool {
        match self {
            Self::Level(shade) => shade.read(note).is_some(),
            Self::Ghost => articulation::is_ghost(note),
            Self::Legato => note.legato,
            Self::Glide => note.glide.is_some(),
            Self::Vibrato => articulation::vibrato(note).is_some(),
            Self::Ornament => note.ornament.is_some(),
        }
    }

    /// The letter, and the level if there is one: `A125`.
    pub fn text(self, note: &Note) -> String {
        let level = match self {
            Self::Level(shade) => shade.read(note),
            _ => None,
        };
        level.map_or_else(
            || self.letter().to_string(),
            |level| format!("{}{level}", self.letter()),
        )
    }

    pub fn switch(
        self,
        snapshot: &ProjectSnapshot,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        on: bool,
    ) -> Result<Vec<Op>, Error> {
        if let Self::Level(shade) = self {
            return shade.switch(snapshot, pattern, ids, on);
        }
        articulation::edits(snapshot, pattern, ids, |_, draft| {
            match self {
                Self::Level(_) => {}
                Self::Ghost => articulation::set_ghost(draft, on),
                Self::Legato => draft.legato = on,
                Self::Glide => articulation::switch_glide(draft, on)?,
                Self::Vibrato => articulation::switch_vibrato(draft, on)?,
                Self::Ornament => articulation::ornament::switch(draft, on)?,
            }
            Ok(())
        })
    }
}

/// The command that keys apply to: the chosen one if the note has it, or its first.
pub(super) fn current(chosen: Option<Code>, codes: &[Code]) -> Option<Code> {
    chosen
        .filter(|code| codes.contains(code))
        .or(codes.first().copied())
}

/// Chooses the next or the previous command of the note. False at the end.
pub(super) fn turn(chosen: &mut Option<Code>, codes: &[Code], forward: bool) -> bool {
    let at = current(*chosen, codes).and_then(|now| codes.iter().position(|code| *code == now));
    let next = at
        .and_then(|at| {
            if forward {
                at.checked_add(1)
            } else {
                at.checked_sub(1)
            }
        })
        .and_then(|next| codes.get(next));
    *chosen = next.copied().or(*chosen);
    next.is_some()
}

impl Tracker {
    pub(super) fn command(&self, codes: &[Code]) -> Option<Code> {
        current(self.chosen, codes)
    }
}
