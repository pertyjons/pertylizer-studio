//! Runtime-only canonical recording intent, capabilities and storage units.
use crate::authoring::{
    operations::{NoteCommitMode, NoteCommitWindow, OperationAdmissionError},
    revision::ProjectSnapshot,
};
use crate::{
    automation::SongTick,
    identity::{PatternId, PlacementId},
    notes::{ClipTick, TickSpan},
    timeline::{LoopMode, Placement},
};
use std::sync::Arc;
use thiserror::Error;

macro_rules! unit {
    ($name:ident,$raw:ty,$get:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        #[must_use]
        pub struct $name($raw);
        impl $name {
            pub const fn new(value: $raw) -> Self {
                Self(value)
            }
            pub const fn $get(self) -> $raw {
                self.0
            }
        }
    };
}
unit!(RecordingBytes, u64, as_u64);
unit!(CaptureRowCount, usize, get);
unit!(RecordedNoteCount, usize, get);
/// Combined retained recording/native-runtime byte grant during project replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct ProjectOverlapBytes(u64);
impl ProjectOverlapBytes {
    pub const fn new(bytes: u64) -> Self {
        Self(bytes)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}
unit!(NativeFrameError, i64, as_i64);

/// Backend-local source generation and performed occurrence, qualified by the
/// retained capture capability. Neither is a canonical project identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct RecordedSourceGeneration(std::num::NonZeroU64);
impl RecordedSourceGeneration {
    pub fn try_new(value: u64) -> Result<Self, RecordingError> {
        std::num::NonZeroU64::new(value)
            .map(Self)
            .ok_or(RecordingError::Intent(
                "recorded source generation must be nonzero",
            ))
    }
    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct RecordedOccurrenceOrdinal(std::num::NonZeroU64);
impl RecordedOccurrenceOrdinal {
    pub fn try_new(value: u64) -> Result<Self, RecordingError> {
        std::num::NonZeroU64::new(value)
            .map(Self)
            .ok_or(RecordingError::Intent(
                "recorded occurrence ordinal must be nonzero",
            ))
    }
    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct RecordedOccurrence {
    source: RecordedSourceGeneration,
    ordinal: RecordedOccurrenceOrdinal,
}
impl RecordedOccurrence {
    pub const fn new(source: RecordedSourceGeneration, ordinal: RecordedOccurrenceOrdinal) -> Self {
        Self { source, ordinal }
    }
    pub const fn source(self) -> RecordedSourceGeneration {
        self.source
    }
    pub const fn ordinal(self) -> RecordedOccurrenceOrdinal {
        self.ordinal
    }
}
#[derive(Debug, Clone, Copy)]
pub struct RecordingLimits {
    pub rows: CaptureRowCount,
    pub total_bytes: RecordingBytes,
    pub projection_notes: RecordedNoteCount,
    pub projection_bytes: RecordingBytes,
    pub receipt_bytes: RecordingBytes,
    /// Independent snapshot pins plus retained arm/attempt metadata backing.
    pub pinned_bytes: RecordingBytes,
    pub preparation_bytes: RecordingBytes,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SourceInterval {
    start: SongTick,
    end: SongTick,
}
impl SourceInterval {
    pub fn new(start: SongTick, end: SongTick) -> Result<Self, RecordingError> {
        if start >= end {
            return Err(RecordingError::Intent("source interval must be nonempty"));
        }
        Ok(Self { start, end })
    }
    pub const fn start(self) -> SongTick {
        self.start
    }
    pub const fn end(self) -> SongTick {
        self.end
    }
    pub const fn length(self) -> TickSpan {
        TickSpan::new(self.end.as_u64() - self.start.as_u64())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingQuantization {
    Off,
    Grid(TickSpan),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MappingEvidence {
    ExplicitPatternOrigin,
    LinearPlacement(PlacementId),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteDestination {
    pub origin: ClipTick,
    pub evidence: MappingEvidence,
}
#[derive(Debug, Clone)]
pub struct ArmContext {
    pub base: ProjectSnapshot,
    pub pattern: PatternId,
    pub source: SourceInterval,
    pub destination: NoteDestination,
    pub mode: NoteCommitMode,
    pub quantization: RecordingQuantization,
}
impl ArmContext {
    pub fn first_draft(&self) -> CommitDraft {
        CommitDraft {
            base: self.base.clone(),
            pattern: self.pattern,
            source: self.source,
            destination: self.destination,
            mode: self.mode,
            quantization: self.quantization,
            acknowledge_original_tempo: false,
            recovery: None,
        }
    }
    pub fn validate(&self) -> Result<NoteCommitWindow, RecordingError> {
        validate_mapping(
            &self.base,
            self.pattern,
            self.source,
            self.destination,
            self.quantization,
        )
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct QualityVersion {
    pub(super) ordinal: u64,
    pub(super) saturated: bool,
}
impl QualityVersion {
    pub const fn ordinal(self) -> u64 {
        self.ordinal
    }
    pub const fn is_saturated(self) -> bool {
        self.saturated
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoverySelection {
    pub observed_quality: QualityVersion,
    pub interval: SourceInterval,
}
#[derive(Debug, Clone)]
pub struct CommitDraft {
    pub base: ProjectSnapshot,
    pub pattern: PatternId,
    pub source: SourceInterval,
    pub destination: NoteDestination,
    pub mode: NoteCommitMode,
    pub quantization: RecordingQuantization,
    pub acknowledge_original_tempo: bool,
    pub recovery: Option<RecoverySelection>,
}
impl PartialEq for CommitDraft {
    fn eq(&self, other: &Self) -> bool {
        self.base.revision() == other.base.revision()
            && self.base.shares_lifetime(&other.base)
            && self.pattern == other.pattern
            && self.source == other.source
            && self.destination == other.destination
            && self.mode == other.mode
            && self.quantization == other.quantization
            && self.acknowledge_original_tempo == other.acknowledge_original_tempo
            && self.recovery == other.recovery
    }
}
#[derive(Debug, Clone)]
#[must_use]
pub struct CaptureCapability {
    pub(super) owner: Arc<()>,
    pub(super) generation: u64,
}
impl PartialEq for CaptureCapability {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner) && self.generation == other.generation
    }
}
impl Eq for CaptureCapability {}
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct AttemptCapability {
    pub(super) capture: CaptureCapability,
    pub(super) ordinal: u64,
}
impl AttemptCapability {
    pub fn capture(&self) -> &CaptureCapability {
        &self.capture
    }
    pub const fn ordinal(&self) -> u64 {
        self.ordinal
    }
    /// Caller knows the exact identity before a successor-install response can be lost.
    pub fn successor(&self) -> Result<Self, RecordingError> {
        Ok(Self {
            capture: self.capture.clone(),
            ordinal: self
                .ordinal
                .checked_add(1)
                .ok_or(RecordingError::CounterExhausted)?,
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct DisposalIdentity {
    pub(super) capture: CaptureCapability,
}
impl CaptureCapability {
    pub fn disposal_identity(&self) -> DisposalIdentity {
        DisposalIdentity {
            capture: self.clone(),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedStatus {
    Unattempted,
    Prepared,
    Finished,
    Resolved,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcknowledgementStatus {
    Acknowledged,
    NotAcknowledged,
    Expired,
}
#[derive(Debug, Error)]
pub enum RecordingError {
    #[error(transparent)]
    AudioMaterial(#[from] crate::authoring::operations::RecordedAudioMaterialError),
    #[error("capture quality observation is unavailable; consult its retained diagnostic")]
    ObservationUnavailable,
    #[error("recorded occurrence {occurrence:?} projection refused: {reason}")]
    Projection {
        occurrence: RecordedOccurrence,
        reason: &'static str,
    },
    #[error("recording runtime operation refused: {0}")]
    Runtime(#[from] crate::authoring::compilation::CoordinatorError),
    #[error("recording intent refused: {0}")]
    Intent(&'static str),
    #[error("recording storage limit reached: {0}")]
    Capacity(&'static str),
    #[error("recording identity counter exhausted")]
    CounterExhausted,
    #[error("recording capability belongs to another owner or has expired")]
    Expired,
    #[error("this attempt already has different fixed input")]
    PayloadMismatch,
    #[error("an admitted attempt is still preparing or awaiting publication")]
    Busy,
    #[error("recording acknowledgement does not name the exact retained attempt/result")]
    Acknowledgement,
    #[error("an armed or active capture prevents recording commitment")]
    ActiveCapture,
    #[error("capture/result/source quality still requires an explicit decision")]
    Unresolved,
    #[error("capture backend refused: {0}")]
    Backend(#[from] BackendError),
    #[error("application refused before operation admission: {0}")]
    Admission(#[from] OperationAdmissionError),
}
#[derive(Debug, Error)]
pub enum BackendError {
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Storage(#[from] super::RuntimeStorageError),
    #[error(transparent)]
    DiagnosticStorage(#[from] crate::authoring::compilation::RuntimeDiagnosticStorageError),
    #[error(transparent)]
    ConfirmationStorage(#[from] crate::authoring::compilation::ConfirmationStorageError),
    #[error("{0}")]
    State(&'static str),
}

pub(super) fn validate_mapping(
    base: &ProjectSnapshot,
    pattern: PatternId,
    source: SourceInterval,
    destination: NoteDestination,
    quantization: RecordingQuantization,
) -> Result<NoteCommitWindow, RecordingError> {
    if matches!(quantization,RecordingQuantization::Grid(span) if span.as_u64()==0) {
        return Err(RecordingError::Intent("quantization grid must be positive"));
    }
    let document = base.document().data();
    let pattern_data = document
        .patterns
        .iter()
        .find(|p| p.id == pattern)
        .ok_or(RecordingError::Intent("pattern target is unavailable"))?;
    let end = destination
        .origin
        .as_u64()
        .checked_add(source.length().as_u64())
        .ok_or(RecordingError::Intent("destination interval overflows"))?;
    if let MappingEvidence::LinearPlacement(id) = destination.evidence {
        let placement = document
            .placements
            .iter()
            .find_map(|p| match p {
                Placement::Pattern(p) if p.id == id => Some(p),
                _ => None,
            })
            .ok_or(RecordingError::Intent("mapping placement is unavailable"))?;
        let span = placement
            .length_override
            .map_or(pattern_data.length.as_u64(), TickSpan::as_u64);
        let placement_end = placement
            .start
            .as_u64()
            .checked_add(span)
            .ok_or(RecordingError::Intent("placement interval overflows"))?;
        if placement.pattern != pattern
            || placement.loop_mode != LoopMode::Clip
            || source.start.as_u64() < placement.start.as_u64()
            || source.end.as_u64() > placement_end
            || destination.origin.as_u64() != source.start.as_u64() - placement.start.as_u64()
        {
            return Err(RecordingError::Intent(
                "explicit linear placement mapping does not match its base",
            ));
        }
    }
    NoteCommitWindow::new(destination.origin, ClipTick::new(end))
        .map_err(|_| RecordingError::Intent("destination interval is invalid"))
}
/// Supported-build full retained snapshot backing for ONE independent pin.
/// The separate pin_bytes helper remains logical encoded-size admission.
pub(super) fn retained_pin_bytes(snapshot: &ProjectSnapshot) -> Option<u64> {
    snapshot
        .retained_storage_bytes()
        .ok()
        .map(|bytes| bytes.as_u64())
}
pub(super) fn pin_bytes(snapshot: &ProjectSnapshot) -> Option<u64> {
    snapshot.assets().iter().try_fold(
        u64::try_from(snapshot.encoded_length())
            .ok()?
            .checked_add(u64::try_from(size_of::<ProjectSnapshot>()).ok()?)?,
        |sum, asset| sum.checked_add(u64::try_from(asset.bytes().len()).ok()?),
    )
}
