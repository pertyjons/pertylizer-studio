//! Placement/pass binding for the complete authored song clock.
//! Mapping a point does not qualify its playback or clip its transform tails.

use thiserror::Error;

use crate::{
    document::ProjectDocument,
    identity::PlacementId,
    note_clock::{
        NoteClockError, NoteClockSegmentCount, NoteClockStorageQuote, PreparedProjectNoteClock,
        ProjectClockPoint, ProjectClockSeconds, SignedSongTick,
    },
    occurrence::{LocalNoteTick, PlacementPass},
    patterns::ClipLength,
    timeline::{LoopMode, PatternPlacement, Placement},
    transport::TempoBpm,
};

#[derive(Debug, Clone, PartialEq, Error)]
pub enum PlacementNoteClockError {
    #[error("placement {placement:?} does not name a musical pattern")]
    Placement { placement: PlacementId },
    #[error("placement {placement:?} has no occupied pass {pass:?}")]
    Unoccupied {
        placement: PlacementId,
        pass: PlacementPass,
    },
    #[error("placement {placement:?} pass {pass:?} has an unrepresentable song origin")]
    Origin {
        placement: PlacementId,
        pass: PlacementPass,
    },
    #[error("local point {local:?} overflows the bound song coordinate")]
    Point { local: LocalNoteTick },
    #[error("placement clock failed: {0}")]
    Clock(#[from] NoteClockError),
}

/// Immutable local-to-song translation for one occupied placement pass.
/// The end is descriptive: signed source points and tails remain queryable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PlacementClockBinding {
    placement: PlacementId,
    pass: PlacementPass,
    origin: SignedSongTick,
    local_end: LocalNoteTick,
}
impl PlacementClockBinding {
    pub const fn placement(self) -> PlacementId {
        self.placement
    }
    pub const fn pass(self) -> PlacementPass {
        self.pass
    }
    pub const fn origin(self) -> SignedSongTick {
        self.origin
    }
    pub const fn local_end(self) -> LocalNoteTick {
        self.local_end
    }
    pub fn song_tick(
        self,
        local: LocalNoteTick,
    ) -> Result<SignedSongTick, PlacementNoteClockError> {
        self.origin
            .as_i128()
            .checked_add(local.get())
            .map(SignedSongTick::new)
            .ok_or(PlacementNoteClockError::Point { local })
    }
    pub fn at_tick(
        self,
        local: LocalNoteTick,
    ) -> Result<ProjectClockPoint, PlacementNoteClockError> {
        Ok(ProjectClockPoint::at_tick(self.song_tick(local)?)?)
    }
    pub fn before_half(
        self,
        local: LocalNoteTick,
    ) -> Result<ProjectClockPoint, PlacementNoteClockError> {
        Ok(ProjectClockPoint::before_half(self.song_tick(local)?)?)
    }
    pub fn after_half(
        self,
        local: LocalNoteTick,
    ) -> Result<ProjectClockPoint, PlacementNoteClockError> {
        Ok(ProjectClockPoint::after_half(self.song_tick(local)?)?)
    }
}

/// Internal local-to-song binding supporting both placed and unplaced pattern evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(crate) struct NoteClockBinding {
    placement: Option<PlacementId>,
    origin: SignedSongTick,
}
impl From<PlacementClockBinding> for NoteClockBinding {
    fn from(binding: PlacementClockBinding) -> Self {
        Self {
            placement: Some(binding.placement),
            origin: binding.origin,
        }
    }
}
impl NoteClockBinding {
    pub(crate) const fn for_pattern(origin: SignedSongTick) -> Self {
        Self {
            placement: None,
            origin,
        }
    }
    pub(crate) const fn placement(self) -> Option<PlacementId> {
        self.placement
    }
    pub(crate) fn song_tick(
        self,
        local: LocalNoteTick,
    ) -> Result<SignedSongTick, PlacementNoteClockError> {
        self.origin
            .as_i128()
            .checked_add(local.get())
            .map(SignedSongTick::new)
            .ok_or(PlacementNoteClockError::Point { local })
    }
    pub(crate) fn at_tick(
        self,
        local: LocalNoteTick,
    ) -> Result<ProjectClockPoint, PlacementNoteClockError> {
        Ok(ProjectClockPoint::at_tick(self.song_tick(local)?)?)
    }
    pub(crate) fn before_half(
        self,
        local: LocalNoteTick,
    ) -> Result<ProjectClockPoint, PlacementNoteClockError> {
        Ok(ProjectClockPoint::before_half(self.song_tick(local)?)?)
    }
    pub(crate) fn after_half(
        self,
        local: LocalNoteTick,
    ) -> Result<ProjectClockPoint, PlacementNoteClockError> {
        Ok(ProjectClockPoint::after_half(self.song_tick(local)?)?)
    }
}

/// Owns the tempo snapshot; later document edits cannot retime this preparation.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreparedPlacementNoteClock {
    binding: PlacementClockBinding,
    clock: PreparedProjectNoteClock,
}
impl PreparedPlacementNoteClock {
    pub const fn binding(&self) -> PlacementClockBinding {
        self.binding
    }
    pub const fn project_clock(&self) -> &PreparedProjectNoteClock {
        &self.clock
    }
    pub(crate) fn into_project_clock(self) -> PreparedProjectNoteClock {
        self.clock
    }
    pub fn seconds_at(
        &self,
        local: LocalNoteTick,
    ) -> Result<ProjectClockSeconds, PlacementNoteClockError> {
        Ok(self.clock.seconds_at(self.binding.at_tick(local)?)?)
    }
    pub fn tempo_at(&self, local: LocalNoteTick) -> Result<TempoBpm, PlacementNoteClockError> {
        Ok(self.clock.tempo_at(self.binding.at_tick(local)?)?)
    }
    pub fn interval_seconds(
        &self,
        start: LocalNoteTick,
        end: LocalNoteTick,
    ) -> Result<ProjectClockSeconds, PlacementNoteClockError> {
        Ok(self
            .clock
            .interval_seconds(self.binding.at_tick(start)?, self.binding.at_tick(end)?)?)
    }
}

impl PatternPlacement {
    /// One pass of this placement, whose pattern is `length` long. Use it to read many
    /// passes without looking the placement up for each. The rules are those of
    /// [`ProjectDocument::placement_clock_binding`].
    pub fn clock_binding(
        &self,
        length: ClipLength,
        pass: PlacementPass,
    ) -> Result<PlacementClockBinding, PlacementNoteClockError> {
        let placement = self.id;
        let period = length.as_u64();
        let effective = self
            .length_override
            .map_or(period, crate::notes::TickSpan::as_u64);
        let unoccupied = || PlacementNoteClockError::Unoccupied { placement, pass };
        if self.loop_mode == LoopMode::Clip && pass.get() != 0 {
            return Err(unoccupied());
        }
        // Both factors are u64: their full product fits u128. Compare before
        // narrowing, so an enormous requested pass never wraps into this clip.
        let offset = u128::from(pass.get()) * u128::from(period);
        if offset >= u128::from(effective) {
            return Err(unoccupied());
        }
        let offset = u64::try_from(offset).map_err(|_| unoccupied())?;
        let origin = self
            .start
            .as_u64()
            .checked_add(offset)
            .ok_or(PlacementNoteClockError::Origin { placement, pass })?;
        let local_end = period.min(effective - offset);
        Ok(PlacementClockBinding {
            placement,
            pass,
            origin: SignedSongTick::new(i128::from(origin)),
            local_end: LocalNoteTick::new(i128::from(local_end)),
        })
    }
}

impl ProjectDocument {
    /// Clip plays once; Repeat wraps at the source period until the placement
    /// ends. Zero-length and out-of-range passes refuse before clock allocation.
    /// Transport passes name repeated visits to the same song time; they never
    /// shift the authored tempo map and are not an input to this translation.
    pub fn placement_clock_binding(
        &self,
        placement: PlacementId,
        pass: PlacementPass,
    ) -> Result<PlacementClockBinding, PlacementNoteClockError> {
        let Some(Placement::Pattern(placed)) =
            self.data().placements.iter().find(|p| p.id() == placement)
        else {
            return Err(PlacementNoteClockError::Placement { placement });
        };
        let pattern = self
            .data()
            .patterns
            .iter()
            .find(|p| p.id == placed.pattern)
            .ok_or(PlacementNoteClockError::Placement { placement })?;
        placed.clock_binding(pattern.length, pass)
    }

    pub fn placement_note_clock_storage_quote(
        &self,
        placement: PlacementId,
        pass: PlacementPass,
        capacity: NoteClockSegmentCount,
    ) -> Result<NoteClockStorageQuote, PlacementNoteClockError> {
        let binding = self.placement_clock_binding(placement, pass)?;
        let _origin_point = binding.at_tick(LocalNoteTick::new(0))?;
        Ok(self.project_note_clock_storage_quote(capacity)?)
    }

    pub fn prepare_placement_note_clock(
        &self,
        placement: PlacementId,
        pass: PlacementPass,
        capacity: NoteClockSegmentCount,
    ) -> Result<PreparedPlacementNoteClock, PlacementNoteClockError> {
        let binding = self.placement_clock_binding(placement, pass)?;
        // A structural binding may exceed this clock's exact coordinate domain.
        // Refuse that prepared clock now, while preserving the editable document.
        let _origin_point = binding.at_tick(LocalNoteTick::new(0))?;
        let clock = self.prepare_project_note_clock(capacity)?;
        Ok(PreparedPlacementNoteClock { binding, clock })
    }
}
