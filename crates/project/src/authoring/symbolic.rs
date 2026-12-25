//! Pure analysis and composition of captured authored MIDI note labels.
//!
//! These results describe a pattern's authored note collection, including hidden
//! onsets beyond its current repeat length. They do not run Note Grid processors,
//! apply placement transforms, infer sounding simultaneity or reinterpret a tuning
//! as twelve-tone equal temperament. Scale fit is a ranked count, not a key or
//! confidence certificate. No frontend DTO or audio-engine state enters this seam.

use std::collections::{BTreeMap, BTreeSet};

use perty_core::MidiNote;
use thiserror::Error;

use super::{
    application::{ApplicationOperationResult, ApplicationService},
    operations::{AtomicEdit, OperationAdmissionError, OperationOrigin, ProjectOperation},
    revision::{ExpectedRevision, ProjectRevision, ProjectSnapshot},
};
use crate::{
    identity::{NoteId, PatternId},
    note_grid::{ChromaticInterval, NoteGridDataError, PitchClass},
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

/// Bounds input traversal and proposal size; scale/chord catalogs are finite.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ScaleMode {
    Major,
    NaturalMinor,
}
impl ScaleMode {
    fn intervals(self) -> &'static [u8] {
        match self {
            Self::Major => &[0, 2, 4, 5, 7, 9, 11],
            Self::NaturalMinor => &[0, 2, 3, 5, 7, 8, 10],
        }
    }
}

/// Equal-weight authored note membership; repeated notes each count once.
/// Candidates rank by descending matched count, then tonic and mode. Ties remain
/// visible and do not imply that one relative key was inferred as definitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScaleCandidate {
    pub tonic: PitchClass,
    pub mode: ScaleMode,
    pub matched: AuthoredNoteCount,
    pub total: AuthoredNoteCount,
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
    scales: Vec<ScaleCandidate>,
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
    pub fn scale_candidates(&self) -> &[ScaleCandidate] {
        &self.scales
    }
}

#[derive(Debug, Error)]
pub enum SymbolicError {
    #[error("pattern {0} is absent from the captured document")]
    PatternMissing(PatternId),
    #[error("note {note} is absent from pattern {pattern}")]
    NoteMissing { pattern: PatternId, note: NoteId },
    #[error("selection repeats note {0}")]
    DuplicateSelection(NoteId),
    #[error("authored note work needs {required:?}, limit is {available:?}")]
    NoteLimit {
        required: AuthoredNoteCount,
        available: AuthoredNoteCount,
    },
    #[error("note {note}: shifting pitch {pitch:?} by {interval:?} exceeds MIDI's exact range")]
    PitchRange {
        note: NoteId,
        pitch: MidiNote,
        interval: ChromaticInterval,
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
/// Empty patterns have no pitch range, chord candidates or scale candidates.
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
    let mut scales = Vec::new();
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
        for mode in [ScaleMode::Major, ScaleMode::NaturalMinor] {
            let scale = mask(tonic, mode.intervals());
            let mut matched = 0_usize;
            for (class, count) in counts.iter().enumerate() {
                if scale & (1_u16 << class) != 0 {
                    matched = matched
                        .checked_add(count.get())
                        .ok_or(SymbolicError::Arithmetic)?;
                }
            }
            scales.push(ScaleCandidate {
                tonic,
                mode,
                matched: AuthoredNoteCount::new(matched),
                total: notes,
            });
        }
    }
    scales.sort_by(|left, right| {
        right
            .matched
            .cmp(&left.matched)
            .then_with(|| left.tonic.get().cmp(&right.tonic.get()))
            .then_with(|| left.mode.cmp(&right.mode))
    });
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
        scales,
    })
}

/// A selection uses stable IDs owned by the named captured pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteSelection {
    All,
    Explicit(Vec<NoteId>),
}

/// Immutable proposal retains the source snapshot, the exact expected revision
/// and typed edits. Executing it uses the ordinary transaction boundary; a stale
/// proposal cannot silently overwrite a newer document revision.
#[derive(Debug)]
#[must_use]
pub struct TransposeProposal {
    source: ProjectSnapshot,
    pattern: PatternId,
    interval: ChromaticInterval,
    operations: Vec<ProjectOperation>,
}
impl TransposeProposal {
    pub fn source(&self) -> &ProjectSnapshot {
        &self.source
    }
    pub const fn pattern(&self) -> PatternId {
        self.pattern
    }
    pub const fn interval(&self) -> ChromaticInterval {
        self.interval
    }
    pub fn expected_revision(&self) -> ExpectedRevision {
        self.source.revision().expected()
    }
    pub fn operations(&self) -> &[ProjectOperation] {
        &self.operations
    }
    pub fn into_request(self) -> (ExpectedRevision, AtomicEdit) {
        (
            self.source.revision().expected(),
            AtomicEdit::new(self.operations),
        )
    }
    /// Commit through the shared service, including compile scheduling.
    pub fn apply<P>(
        self,
        application: &mut ApplicationService<P>,
    ) -> Result<ApplicationOperationResult, OperationAdmissionError> {
        self.apply_with_origin(application, OperationOrigin::Local)
    }
    /// The host supplies the origin captured when it accepted the proposal request.
    pub fn apply_with_origin<P>(
        self,
        application: &mut ApplicationService<P>,
        origin: OperationOrigin,
    ) -> Result<ApplicationOperationResult, OperationAdmissionError> {
        let (expected, edit) = self.into_request();
        application.execute_with_origin(expected, edit, origin)
    }
}

/// Propose an exact integer-semitone transpose of selected `Note.pitch` fields.
/// Any selected out-of-range note refuses the entire proposal before publication.
/// Zero and empty selections yield an ordinary no-op edit. All other note fields,
/// including explicit glide origins and graph configuration, and authored note
/// order are retained. This is a base-pitch edit, not a rendered-performance shift.
pub fn propose_transpose(
    snapshot: ProjectSnapshot,
    pattern: PatternId,
    selection: NoteSelection,
    interval: ChromaticInterval,
    limits: SymbolicLimits,
) -> Result<TransposeProposal, SymbolicError> {
    let source = captured_pattern(&snapshot, pattern, limits)?;
    let notes: BTreeMap<_, _> = source.notes.iter().map(|note| (note.id, note)).collect();
    let selected = match selection {
        NoteSelection::All => None,
        NoteSelection::Explicit(ids) => {
            if ids.len() > limits.notes.get() {
                return Err(SymbolicError::NoteLimit {
                    required: AuthoredNoteCount::new(ids.len()),
                    available: limits.notes,
                });
            }
            let mut selected = BTreeSet::new();
            for id in ids {
                if !selected.insert(id) {
                    return Err(SymbolicError::DuplicateSelection(id));
                }
                if !notes.contains_key(&id) {
                    return Err(SymbolicError::NoteMissing { pattern, note: id });
                }
            }
            Some(selected)
        }
    };
    let mut operations = Vec::new();
    for id in &source.note_order {
        if selected
            .as_ref()
            .is_some_and(|selection| !selection.contains(id))
        {
            continue;
        }
        let note = notes
            .get(id)
            .ok_or(SymbolicError::NoteMissing { pattern, note: *id })?;
        let shifted = i16::from(note.pitch.as_u8()) + i16::from(interval.get());
        if !(0..=127).contains(&shifted) {
            return Err(SymbolicError::PitchRange {
                note: *id,
                pitch: note.pitch,
                interval,
            });
        }
        let pitch = MidiNote::new(u8::try_from(shifted).map_err(|_| SymbolicError::Arithmetic)?)
            .map_err(|_| SymbolicError::Arithmetic)?;
        if pitch != note.pitch {
            operations.push(ProjectOperation::SetNotePitch {
                pattern,
                note: *id,
                pitch,
            });
        }
    }
    Ok(TransposeProposal {
        source: snapshot,
        pattern,
        interval,
        operations,
    })
}
