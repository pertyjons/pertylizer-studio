//! Bounded lookup and owner validation; scanned with the renderer.
use super::{FirstMatchSelector, SelectedZone, SelectionError, VelocityCode, ZoneOrdinal};
use crate::quantities::{MidiNote, Velocity};
use crate::sample::SampleZone;
impl FirstMatchSelector {
    /// Exact float-domain lookup, with no allocation or linear zone traversal.
    /// # Errors
    /// An impossible private storage inconsistency is distinct from a range miss.
    pub fn select(
        &self,
        key: MidiNote,
        velocity: Velocity,
    ) -> Result<Option<SelectedZone<'_>>, SelectionError> {
        let row = self
            .rows
            .get(usize::from(key.as_u8()))
            .ok_or(SelectionError::InvalidStorage)?;
        let start = usize::try_from(row.start.0).map_err(|_| SelectionError::InvalidStorage)?;
        let count = usize::try_from(row.count.0).map_err(|_| SelectionError::InvalidStorage)?;
        let end = start
            .checked_add(count)
            .ok_or(SelectionError::InvalidStorage)?;
        let runs = self
            .runs
            .get(start..end)
            .ok_or(SelectionError::InvalidStorage)?;
        let code = VelocityCode::of(velocity);
        let mut low = 0;
        let mut high = runs.len();
        while low < high {
            // low <= high <= len; mid < high, so mid+1 cannot overflow.
            let mid = low + (high - low) / 2;
            let run = runs.get(mid).ok_or(SelectionError::InvalidStorage)?;
            if run.last.0 < code.0 {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let run = runs.get(low).ok_or(SelectionError::InvalidStorage)?;
        Ok(run.zone.map(|zone| SelectedZone { owner: self, zone }))
    }
    /// Dereference only through the originating selector, including identical maps.
    /// # Errors
    /// Refuses a foreign selector's token or invalid private storage.
    pub fn resolve<'a>(
        &'a self,
        choice: SelectedZone<'a>,
    ) -> Result<&'a SampleZone, SelectionError> {
        if !std::ptr::eq(self, choice.owner) {
            return Err(SelectionError::ForeignSelector);
        }
        let index = usize::try_from(choice.zone.0).map_err(|_| SelectionError::InvalidStorage)?;
        self.zones.get(index).ok_or(SelectionError::InvalidStorage)
    }
    pub(crate) fn selected_index(
        &self,
        choice: SelectedZone<'_>,
    ) -> Result<ZoneOrdinal, SelectionError> {
        if !std::ptr::eq(self, choice.owner) {
            return Err(SelectionError::ForeignSelector);
        }
        let index = usize::try_from(choice.zone.0).map_err(|_| SelectionError::InvalidStorage)?;
        self.zones
            .get(index)
            .ok_or(SelectionError::InvalidStorage)?;
        Ok(choice.zone)
    }
}

impl VelocityCode {
    pub(super) fn of(value: Velocity) -> Self {
        let value = value.as_f32();
        Self(if value == 0.0 { 0 } else { value.to_bits() })
    }
}

impl ZoneOrdinal {
    pub(crate) fn as_index(self) -> Option<usize> {
        usize::try_from(self.0).ok()
    }
}
