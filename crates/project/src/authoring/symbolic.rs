//! Pure analysis of captured authored MIDI note labels.
//!
//! These results describe a pattern's authored note collection, including hidden
//! onsets beyond its current repeat length. They do not run Note Grid processors,
//! apply placement transforms, infer sounding simultaneity or reinterpret a tuning
//! as twelve-tone equal temperament.  No frontend DTO or audio-engine state enters this seam.

use perty_core::midi::MidiNote;
use thiserror::Error;

use super::revision::{ProjectRevision, ProjectSnapshot};
use crate::{
    identity::PatternId,
    note_grid::{NoteGridDataError, PitchClass},
    patterns::Pattern,
};

/// Count of authored notes, distinct from generated event/source budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct AuthoredNoteCount(usize);
impl AuthoredNoteCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}

/// Bounds input traversal; the chord catalog is finite.
#[derive(Debug, Clone, Copy)]
pub struct SymbolicLimits {
    pub notes: AuthoredNoteCount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct AuthoredPitchRange {
    low: MidiNote,
    high: MidiNote,
}
impl AuthoredPitchRange {
    pub const fn low(self) -> MidiNote {
        self.low
    }
    pub const fn high(self) -> MidiNote {
        self.high
    }
}

/// Closed candidate catalog. No match means no exact match in this catalog,
/// not absence of harmony. Every distinct authored pitch class must match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChordQuality {
    Major,
    Minor,
    Diminished,
    Augmented,
    SuspendedSecond,
    SuspendedFourth,
    MajorSeventh,
    MinorSeventh,
    DominantSeventh,
    HalfDiminishedSeventh,
    DiminishedSeventh,
    MajorSixth,
    MinorSixth,
}
impl ChordQuality {
    fn intervals(self) -> &'static [u8] {
        match self {
            Self::Major => &[0, 4, 7],
            Self::Minor => &[0, 3, 7],
            Self::Diminished => &[0, 3, 6],
            Self::Augmented => &[0, 4, 8],
            Self::SuspendedSecond => &[0, 2, 7],
            Self::SuspendedFourth => &[0, 5, 7],
            Self::MajorSeventh => &[0, 4, 7, 11],
            Self::MinorSeventh => &[0, 3, 7, 10],
            Self::DominantSeventh => &[0, 4, 7, 10],
            Self::HalfDiminishedSeventh => &[0, 3, 6, 10],
            Self::DiminishedSeventh => &[0, 3, 6, 9],
            Self::MajorSixth => &[0, 4, 7, 9],
            Self::MinorSixth => &[0, 3, 7, 9],
        }
    }
}
const CHORDS: [ChordQuality; 13] = [
    ChordQuality::Major,
    ChordQuality::Minor,
    ChordQuality::Diminished,
    ChordQuality::Augmented,
    ChordQuality::SuspendedSecond,
    ChordQuality::SuspendedFourth,
    ChordQuality::MajorSeventh,
    ChordQuality::MinorSeventh,
    ChordQuality::DominantSeventh,
    ChordQuality::HalfDiminishedSeventh,
    ChordQuality::DiminishedSeventh,
    ChordQuality::MajorSixth,
    ChordQuality::MinorSixth,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChordCandidate {
    pub root: PitchClass,
    pub quality: ChordQuality,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct PatternSymbolicAnalysis {
    revision: ProjectRevision,
    pattern: PatternId,
    notes: AuthoredNoteCount,
    pitches: Option<AuthoredPitchRange>,
    pitch_classes: Vec<PitchClass>,
    class_counts: [AuthoredNoteCount; 12],
    chords: Vec<ChordCandidate>,
}
impl PatternSymbolicAnalysis {
    pub const fn revision(&self) -> ProjectRevision {
        self.revision
    }
    pub const fn pattern(&self) -> PatternId {
        self.pattern
    }
    pub const fn note_count(&self) -> AuthoredNoteCount {
        self.notes
    }
    pub const fn pitch_range(&self) -> Option<AuthoredPitchRange> {
        self.pitches
    }
    pub fn pitch_classes(&self) -> &[PitchClass] {
        &self.pitch_classes
    }
    pub fn class_count(&self, class: PitchClass) -> AuthoredNoteCount {
        // PitchClass admits only 0..12 and its field is private.
        self.class_counts[usize::from(class.get())]
    }
    pub fn chord_candidates(&self) -> &[ChordCandidate] {
        &self.chords
    }
}

#[derive(Debug, Error)]
pub enum SymbolicError {
    #[error("pattern {0} is absent from the captured document")]
    PatternMissing(PatternId),
    #[error("authored note work needs {required:?}, limit is {available:?}")]
    NoteLimit {
        required: AuthoredNoteCount,
        available: AuthoredNoteCount,
    },
    #[error("derived symbolic arithmetic cannot be represented")]
    Arithmetic,
    #[error("derived pitch class is invalid: {0}")]
    PitchClass(#[from] NoteGridDataError),
}

fn captured_pattern(
    snapshot: &ProjectSnapshot,
    pattern: PatternId,
    limits: SymbolicLimits,
) -> Result<&Pattern, SymbolicError> {
    let pattern = snapshot
        .document()
        .data()
        .patterns
        .iter()
        .find(|candidate| candidate.id == pattern)
        .ok_or(SymbolicError::PatternMissing(pattern))?;
    if pattern.notes.len() > limits.notes.get() {
        return Err(SymbolicError::NoteLimit {
            required: AuthoredNoteCount::new(pattern.notes.len()),
            available: limits.notes,
        });
    }
    Ok(pattern)
}

fn mask(root: PitchClass, intervals: &[u8]) -> u16 {
    let mut mask = 0_u16;
    for &interval in intervals {
        let class = (u16::from(root.get()) + u16::from(interval)) % 12;
        mask |= 1_u16 << class;
    }
    mask
}

/// Analyze nominal authored pitch labels without acquiring runtime state.
/// Empty patterns have no pitch range and no chord candidates.
pub fn analyze_pattern(
    snapshot: &ProjectSnapshot,
    pattern: PatternId,
    limits: SymbolicLimits,
) -> Result<PatternSymbolicAnalysis, SymbolicError> {
    let source = captured_pattern(snapshot, pattern, limits)?;
    let mut counts = [AuthoredNoteCount::new(0); 12];
    let mut low: Option<MidiNote> = None;
    let mut high: Option<MidiNote> = None;
    let mut classes_mask = 0_u16;
    for note in &source.notes {
        let class = note.pitch.as_u8() % 12;
        let count = &mut counts[usize::from(class)];
        count.0 = count.0.checked_add(1).ok_or(SymbolicError::Arithmetic)?;
        classes_mask |= 1_u16 << class;
        low = Some(low.map_or(note.pitch, |previous| previous.min(note.pitch)));
        high = Some(high.map_or(note.pitch, |previous| previous.max(note.pitch)));
    }
    let notes = AuthoredNoteCount::new(source.notes.len());
    let mut pitch_classes = Vec::new();
    let mut chords = Vec::new();
    for root in 0_u8..12 {
        let tonic = PitchClass::try_from(root)?;
        if classes_mask & (1_u16 << root) != 0 {
            pitch_classes.push(tonic);
        }
        if source.notes.is_empty() {
            continue;
        }
        for quality in CHORDS {
            if mask(tonic, quality.intervals()) == classes_mask {
                chords.push(ChordCandidate {
                    root: tonic,
                    quality,
                });
            }
        }
    }
    Ok(PatternSymbolicAnalysis {
        revision: snapshot.revision(),
        pattern,
        notes,
        pitches: low
            .zip(high)
            .map(|(low, high)| AuthoredPitchRange { low, high }),
        pitch_classes,
        class_counts: counts,
        chords,
    })
}
