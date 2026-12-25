//! Complete placement pipeline bound from borrowed input and trusted capacities.
//! Ordinary binding, seed, environment, graph and work checks remain at their
//! execution points. A quote refuses only storage arithmetic/layout failures.
use super::*;
use crate::{
    authoring::revision::ProjectSnapshot,
    note_clock::{NoteClockObservationStorageQuote, NoteClockStorageQuote},
    note_intervals::NoteIntervalStorageQuote,
    occurrence::LogicalNoteOccurrence,
    placement_source::PlacementSourceRequest,
    snapshot_storage::SnapshotStorageError,
};
use std::alloc::Layout;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct PlacementSourceStorageBytes(u64);
impl PlacementSourceStorageBytes {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    fn add(self, other: u64) -> Result<Self, PlacementSourceStorageError> {
        self.0
            .checked_add(other)
            .map(Self)
            .ok_or(PlacementSourceStorageError::Layout)
    }
}
#[derive(Debug, thiserror::Error)]
pub enum PlacementSourceStorageError {
    #[error("placement source backing arithmetic/layout overflows")]
    Layout,
    #[error(transparent)]
    Transform(#[from] NoteTransformError),
    #[error(transparent)]
    Scripts(#[from] ScriptedNoteTransformError),
    #[error(transparent)]
    Clock(#[from] crate::note_clock::NoteClockError),
    #[error(transparent)]
    Intervals(#[from] crate::note_intervals::NoteIntervalStorageError),
    #[error(transparent)]
    Snapshot(#[from] SnapshotStorageError),
}
fn bytes<T>(count: usize) -> Result<u64, PlacementSourceStorageError> {
    let layout = Layout::array::<T>(count).map_err(|_| PlacementSourceStorageError::Layout)?;
    u64::try_from(layout.size()).map_err(|_| PlacementSourceStorageError::Layout)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PlacementSourceStorageQuote {
    construction: PlacementSourceStorageBytes,
    retained: PlacementSourceStorageBytes,
    capture: PlacementSourceStorageBytes,
}
impl PlacementSourceStorageQuote {
    /// Includes a full capture pin, with the supported-build Arc accounting
    /// contract documented by ProjectSnapshot::retained_storage_bytes. Every
    /// request pays its own pin; callers must also charge their other pins.
    pub fn for_request(
        snapshot: &ProjectSnapshot,
        request: PlacementSourceRequest,
        limits: NoteTransformLimits,
        clock_capacity: crate::note_clock::NoteClockSegmentCount,
    ) -> Result<Self, PlacementSourceStorageError> {
        let document = snapshot.document();
        let pattern = document
            .data()
            .placements
            .iter()
            .find_map(|p| match p {
                Placement::Pattern(p) if p.id == request.placement() => Some(p.pattern),
                _ => None,
            })
            .and_then(|id| document.data().patterns.iter().find(|p| p.id == id));
        let metadata = NotePreparationStorageQuote::for_capacity(document, pattern, limits)?;
        let sources = crate::note_sources::NoteSourceStorageQuote::for_capacity(limits.sources)
            .map_err(NoteTransformError::from)?;
        let partition = partition::for_capacity(limits.sources)?;
        let graphs = pattern.into_iter().flat_map(|p| {
            p.note_graph
                .into_iter()
                .chain(p.notes.iter().filter_map(|n| n.note_graph))
        });
        // Generation holds an outer analysis while preparing a control graph;
        // the cache bound includes two peaks per graph occurrence. Other graph
        // analyses are sequential. Duplicate occurrences overcharge safely.
        let scripts = NoteScriptCacheStorageQuote::for_iter(document, graphs, limits.graph)?;
        let material = NoteMaterialStorageQuote::for_limits(limits)?;
        let clock = NoteClockStorageQuote::for_capacity(clock_capacity)?;
        let observations = NoteClockObservationStorageQuote::for_work(limits.work)?;
        let intervals = NoteIntervalStorageQuote::for_material(limits.material)?;
        let capture = PlacementSourceStorageBytes(snapshot.retained_storage_bytes()?.as_u64());
        let error = bytes::<LogicalNoteOccurrence>(1)?
            .checked_add(bytes::<EmissionStep>(material.max_path_steps().get())?)
            .ok_or(PlacementSourceStorageError::Layout)?;
        let mut construction = capture;
        for term in [
            metadata.backing_bytes().as_u64(),
            sources.peak_backing_bytes().as_u64(),
            partition.as_u64(),
            scripts.construction_backing_bound().as_u64(),
            scripts.retained_backing_bound().as_u64(),
            material.peak_backing_bytes().as_u64(),
            clock.peak_backing_bytes().as_u64(),
            observations.backing_bytes().as_u64(),
            intervals.construction_backing_bound().as_u64(),
            error,
        ] {
            construction = construction.add(term)?;
        }
        let mut retained = capture;
        for term in [
            sources.retained_backing_bytes().as_u64(),
            material.peak_backing_bytes().as_u64(),
            scripts.retained_backing_bound().as_u64(),
            intervals.retained_backing_bound().as_u64(),
        ] {
            retained = retained.add(term)?;
        }
        Ok(Self {
            construction,
            retained,
            capture,
        })
    }
    pub const fn construction_backing_bound(self) -> PlacementSourceStorageBytes {
        self.construction
    }
    /// Conservative retained bound: material/rejection and diagnostic carrier
    /// allowances can retain unused transient capacity. This is not an exact sum.
    pub const fn retained_backing_bound(self) -> PlacementSourceStorageBytes {
        self.retained
    }
    pub const fn capture_pinning_bound(self) -> PlacementSourceStorageBytes {
        self.capture
    }
}

#[cfg(test)]
mod tests;
