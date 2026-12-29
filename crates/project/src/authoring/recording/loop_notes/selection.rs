//! Recorded passes, carry-out policy and projected loop segments.
use super::*;

/// Backend-local pass identity, distinct from vector indices and renderer pass IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct RecordedPassId(std::num::NonZeroU64);

impl RecordedPassId {
    pub fn try_new(value: u64) -> Result<Self, RecordingError> {
        std::num::NonZeroU64::new(value)
            .map(Self)
            .ok_or(RecordingError::Intent("recorded pass ID must be nonzero"))
    }

    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}

/// Positive upper bound on retained loop passes admitted for a loop-recording arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct RecordedPassCount(std::num::NonZeroUsize);

impl RecordedPassCount {
    pub fn try_new(value: usize) -> Result<Self, RecordingError> {
        std::num::NonZeroUsize::new(value)
            .map(Self)
            .ok_or(RecordingError::Intent(
                "recorded pass count must be nonzero",
            ))
    }

    pub const fn get(self) -> usize {
        self.0.get()
    }
}

/// Validated non-empty, duplicate-free set of pass IDs chosen for commit or preview.
/// Stored as an exact-length boxed slice so retained pin accounting never exceeds `len`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct LoopPassSelection {
    passes: Box<[RecordedPassId]>,
}

impl LoopPassSelection {
    pub fn try_new(passes: Vec<RecordedPassId>) -> Result<Self, RecordingError> {
        if passes.is_empty() {
            return Err(RecordingError::Intent(
                "loop pass selection must contain at least one pass",
            ));
        }
        let mut seen = BTreeSet::new();
        for &pass in &passes {
            if !seen.insert(pass) {
                return Err(RecordingError::Intent(
                    "loop pass selection contains duplicate pass",
                ));
            }
        }
        Ok(Self {
            passes: passes.into_boxed_slice(),
        })
    }

    pub fn as_slice(&self) -> &[RecordedPassId] {
        &self.passes
    }

    pub fn len(&self) -> usize {
        self.passes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.passes.is_empty()
    }

    pub fn contains(&self, pass: RecordedPassId) -> bool {
        self.passes.contains(&pass)
    }

    pub(in super::super) fn retained_bytes(&self) -> Option<u64> {
        self.passes
            .len()
            .checked_mul(size_of::<RecordedPassId>())
            .and_then(|bytes| u64::try_from(bytes).ok())
    }
}

/// Explicit policy for a selected note that carries out past the last contiguous selected pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CarryOutPolicy {
    /// Refuse projection/commit when a selected note carries out into an unselected pass.
    #[default]
    Refuse,
    /// Trim the note to the end of its last contiguous selected pass and record synthetic closure.
    TrimToSelection,
}

/// Closure provenance of a projected loop segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopSegmentEnding {
    KeyRelease,
    LoopContinuation,
    SyntheticClosure {
        key_held: bool,
        pedal_held: Option<bool>,
    },
}

/// One unsnapped pass-relative segment produced from a sealed loop capture.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ProjectedLoopSegment {
    pub pass: RecordedPassId,
    pub occurrence: RecordedOccurrence,
    pub start: SongTick,
    pub end: SongTick,
    pub pitch: MidiNote,
    pub velocity: NoteVelocity,
    pub onset_error: NativeFrameError,
    pub release_error: NativeFrameError,
    /// `true` when the physical onset occurred in this pass; `false` for a carry-in.
    pub attack: bool,
    /// `true` when the physical occurrence continues past this pass's end into the next pass.
    pub continues: bool,
    pub ending: LoopSegmentEnding,
}

/// Owned, unsnapped loop projection across all captured passes.
/// `passes` preserves the exact capture order and defines pass contiguity.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct OwnedLoopNoteProjection {
    pub passes: Vec<RecordedPassId>,
    pub segments: Vec<ProjectedLoopSegment>,
    /// The take also has pedal or other controller data, which notes cannot express.
    pub controllers: bool,
}
