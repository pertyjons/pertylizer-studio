//! Edits of how a note is played. The Inspector and Tracker share them, so that both
//! give the same values and the same undo steps.
pub(in crate::app) mod glide;
pub(in crate::app) mod ornament;
use super::*;
use crate::document::Error;
use perty_core::{Gain, Hertz, Milliseconds, Semitones};
use perty_project::{
    authoring::{operations::NoteDraft, revision::ProjectSnapshot},
    notes::{
        GlideFrom, GlideInterpolation, Note, NoteExpression, NoteGlide, Ornament, Vibrato,
        VibratoShape,
    },
    values::{ModulationRate, NoteTime, PitchOffset},
};

/// The part of a note's expression that has a level.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Shade {
    /// Multiplies the velocity, up to the highest one.
    Accent,
    /// How much of a fixed length sounds.
    Gate,
    /// How often the note plays.
    Probability,
}

/// A level as the user reads and types it. 100 is the note as it is written.
#[derive(Clone, Copy, PartialEq, Debug)]
#[must_use]
pub(super) struct Percent(f64);

impl Percent {
    /// Reads digits with an optional percent sign.
    pub(super) fn parse(text: &str) -> Result<Self, Error> {
        let text = text.trim();
        let value: f64 = text
            .strip_suffix('%')
            .unwrap_or(text)
            .trim()
            .parse()
            .map_err(|_| "Enter a percentage, such as 50")?;
        if !value.is_finite() || value < 0. {
            return Err("Enter a percentage of 0 or more".into());
        }
        // Adding zero turns -0 into 0.
        Ok(Self(value + 0.))
    }

    fn of(factor: f32) -> Self {
        Self(f64::from(factor) * 100.)
    }

    pub(super) fn of_unit(value: UnitValue) -> Self {
        Self::of(value.as_normalized().as_f32())
    }

    /// The percentage as a value that ends at 100 %.
    pub(super) fn unit(self) -> Result<UnitValue, Error> {
        // Checked before it is stored, since that rounds.
        if self.0 > 100. {
            return Err("Enter a percentage from 0 to 100".into());
        }
        let factor = self.factor().ok_or("The percentage is too small")?;
        Ok(UnitValue::try_from(factor)?)
    }

    /// As few decimals as give the stored fraction back, so 0.7 reads 70 and two different
    /// fractions never read the same.
    fn shown(self) -> Self {
        let short = Self((self.0 * 1000.).round() / 1000.);
        if short.factor() == self.factor() {
            short
        } else {
            self
        }
    }

    /// The stored fraction, or none if it is too large or too small to store.
    fn factor(self) -> Option<f32> {
        #[allow(clippy::cast_possible_truncation)] // Both ends are checked below.
        let factor = (self.0 / 100.) as f32;
        (factor.is_finite() && (factor != 0. || self.0 == 0.)).then_some(factor)
    }
}

impl std::fmt::Display for Percent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.shown().0)
    }
}

impl Shade {
    pub(super) fn read(self, note: &Note) -> Option<Percent> {
        let expression = note.expression.as_ref()?;
        match self {
            Self::Accent => expression.accent.map(|v| v.as_gain().as_f32()),
            Self::Gate => expression.gate.map(|v| v.as_normalized().as_f32()),
            Self::Probability => expression.probability.map(|v| v.as_normalized().as_f32()),
        }
        .map(Percent::of)
    }

    /// The level a note gets when this is switched on without one.
    pub(super) const fn first(self) -> Percent {
        Percent(match self {
            Self::Accent => 125.,
            Self::Gate | Self::Probability => 50.,
        })
    }

    pub(super) fn write(self, draft: &mut NoteDraft, level: Option<Percent>) -> Result<(), Error> {
        let unit = || level.map(Percent::unit).transpose();
        match self {
            Self::Accent => {
                let gain = |v: Percent| Gain::new(v.factor()?).ok()?.try_into().ok();
                expression(draft).accent = match level {
                    Some(level) => Some(gain(level).ok_or("The accent is too large or too small")?),
                    None => None,
                };
            }
            Self::Gate => expression(draft).gate = unit()?,
            Self::Probability => expression(draft).probability = unit()?,
        }
        Ok(())
    }

    /// Gives the notes `level`, or takes it away.
    pub(super) fn set(
        self,
        snapshot: &ProjectSnapshot,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        level: Option<Percent>,
    ) -> Result<Vec<Op>, Error> {
        self.change(snapshot, pattern, ids, |_| level)
    }

    /// Switches the notes on or off. Those that have a level keep it.
    pub(super) fn switch(
        self,
        snapshot: &ProjectSnapshot,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        on: bool,
    ) -> Result<Vec<Op>, Error> {
        self.change(snapshot, pattern, ids, |old| {
            on.then(|| old.unwrap_or(self.first()))
        })
    }

    /// Moves the levels that exist by `delta`.
    pub(super) fn step(
        self,
        snapshot: &ProjectSnapshot,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        delta: f64,
    ) -> Result<Vec<Op>, Error> {
        self.change(snapshot, pattern, ids, |old| {
            old.map(|v| Percent((v.shown().0 + delta).max(0.)))
        })
    }

    fn change(
        self,
        snapshot: &ProjectSnapshot,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        level: impl Fn(Option<Percent>) -> Option<Percent>,
    ) -> Result<Vec<Op>, Error> {
        edits(snapshot, pattern, ids, |note, draft| {
            let old = self.read(note);
            let new = level(old);
            // A level that stays is not written again, since it is stored in other units.
            if new == old {
                Ok(())
            } else {
                self.write(draft, new)
            }
        })
    }
}

/// What the command column of the Tracker shows.
#[derive(Clone, PartialEq)]
pub(super) struct Articulation {
    legato: bool,
    glide: Option<NoteGlide>,
    expression: Option<NoteExpression>,
    ornament: Option<Ornament>,
}

impl Articulation {
    pub(super) fn of(note: &Note) -> Self {
        Self {
            legato: note.legato,
            glide: note.glide.clone(),
            expression: note.expression.clone(),
            ornament: note.ornament.clone(),
        }
    }

    pub(super) fn give(&self, draft: &mut NoteDraft) {
        draft.legato = self.legato;
        draft.glide.clone_from(&self.glide);
        draft.expression.clone_from(&self.expression);
        draft.ornament.clone_from(&self.ornament);
    }
}

pub(super) fn is_ghost(note: &Note) -> bool {
    note.expression.as_ref().is_some_and(|e| e.ghost)
}

pub(super) fn vibrato(note: &Note) -> Option<&Vibrato> {
    note.expression.as_ref()?.vibrato.as_ref()
}

pub(super) fn set_ghost(draft: &mut NoteDraft, on: bool) {
    expression(draft).ghost = on;
}

pub(super) fn switch_glide(draft: &mut NoteDraft, on: bool) -> Result<(), Error> {
    if on {
        glide_of(draft)?;
    } else {
        draft.glide = None;
    }
    Ok(())
}

pub(super) fn switch_vibrato(draft: &mut NoteDraft, on: bool) -> Result<(), Error> {
    if on {
        vibrato_of(draft)?;
    } else {
        expression(draft).vibrato = None;
    }
    Ok(())
}

/// The glide of the draft, which gets the usual one if it has none.
pub(super) fn glide_of(draft: &mut NoteDraft) -> Result<&mut NoteGlide, Error> {
    Ok(match &mut draft.glide {
        Some(glide) => glide,
        none => none.insert(NoteGlide {
            from: GlideFrom::Semitones(PitchOffset::try_from(Semitones::new(-2.)?)?),
            time: NoteTime::try_from(Milliseconds::new(50.)?)?,
            interpolation: GlideInterpolation::Continuous,
        }),
    })
}

/// The vibrato of the draft, which gets the usual one if it has none.
pub(super) fn vibrato_of(draft: &mut NoteDraft) -> Result<&mut Vibrato, Error> {
    Ok(match &mut expression(draft).vibrato {
        Some(vibrato) => vibrato,
        none => none.insert(Vibrato {
            depth: PitchOffset::try_from(Semitones::new(0.5)?)?,
            rate: ModulationRate::try_from(Hertz::new(5.5)?)?,
            delay: NoteTime::try_from(Milliseconds::new(100.)?)?,
            shape: VibratoShape::Sine,
        }),
    })
}

fn expression(draft: &mut NoteDraft) -> &mut NoteExpression {
    draft.expression.get_or_insert(NONE)
}

const NONE: NoteExpression = NoteExpression {
    vibrato: None,
    accent: None,
    gate: None,
    ghost: false,
    probability: None,
};

/// One operation for each of the notes that `change` changes.
pub(super) fn edits(
    snapshot: &ProjectSnapshot,
    pattern: PatternId,
    ids: &BTreeSet<NoteId>,
    change: impl Fn(&Note, &mut NoteDraft) -> Result<(), Error>,
) -> Result<Vec<Op>, Error> {
    let patterns = &snapshot.document().data().patterns;
    let p = patterns
        .iter()
        .find(|p| p.id == pattern)
        .ok_or("Pattern removed")?;
    let selected: Vec<_> = p.notes.iter().filter(|n| ids.contains(&n.id)).collect();
    if selected.len() != ids.len() {
        return Err("Note selection changed".into());
    }
    let mut ops = Vec::new();
    let mut chance = false;
    for old in selected {
        let original = phrase::note_draft(old);
        let mut next = original.clone();
        change(old, &mut next)?;
        // Nothing left to express is stored as no expression.
        next.expression.take_if(|e| *e == NONE);
        if next.ornament != original.ornament {
            let tone = Tone {
                start: next.start,
                length: TickSpan::new(1),
                pitch: next.pitch,
                velocity: next.velocity,
            };
            ornament::check(next.ornament.as_ref(), tone)?;
        }
        if next.glide != original.glide {
            glide::check(snapshot, pattern, next.pitch, next.glide.as_ref())?;
        }
        if next != original {
            let chance_of = |draft: &NoteDraft| draft.expression.as_ref()?.probability;
            let new = chance_of(&next);
            chance |= new.is_some() && new != chance_of(&original);
            chance |= next.note_graph.is_some() && next.note_graph != original.note_graph;
            ops.push(Op::Musical(MusicalEdit::ReplaceNote {
                pattern: PatternTarget::Existing(pattern),
                note: old.id,
                draft: next,
            }));
        }
    }
    // Such notes and Note Grids do not play without a seed. The operation comes last, so that positions of
    // the others stay as they are.
    if chance {
        ops.extend(crate::app::seed::missing(snapshot));
    }
    Ok(ops)
}

#[cfg(test)]
mod tests;
