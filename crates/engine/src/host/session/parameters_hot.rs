//! Audio-thread coalescing parameter publication for compiled sessions.
//!
//! No allocation, deallocation, locking, I/O, logging, or panics occur here.

use super::parameters::SessionParameters;
use crate::host::live::{LiveInputError, LiveInputStream, UpdateStatus, UpdateVersion};
use crate::plan::ParameterSlot;
use crate::publish::{ProducerClass, Publication, PublicationFault, WindowRow};
use crate::quantities::ParameterValue;
use crate::render::{EventEnvelope, EventPayload, TimedEvent};
use crate::time::{SampleTime, StreamEpoch, TimeSource};

impl SessionParameters {
    pub(crate) const fn has_cells(&self) -> bool {
        !self.cells.is_empty()
    }

    /// Publish or coalesce a new value for a prepared quantum-rate slot.
    /// Returns the superseded pending version, if any.
    pub(super) fn update(
        &mut self,
        slot: ParameterSlot,
        version: UpdateVersion,
        value: ParameterValue,
    ) -> Result<Option<UpdateVersion>, LiveInputError> {
        let index = self
            .indices
            .get(slot.index())
            .copied()
            .flatten()
            .ok_or(LiveInputError::Identity)?;
        let cell = self.cells.get_mut(index).ok_or(LiveInputError::Identity)?;
        if cell.slot != slot {
            return Err(LiveInputError::Identity);
        }
        if cell.version.is_some_and(|prior| version <= prior) {
            return Err(LiveInputError::Identity);
        }
        if !LiveInputStream::is_valid_parameter_value(cell.unit, value) {
            return Err(LiveInputError::Configuration);
        }
        let replaced = cell.pending.map(|(prior, _)| prior);
        cell.pending = Some((version, value));
        cell.version = Some(version);
        self.has_pending = true;
        Ok(replaced)
    }

    pub(super) fn status(&self, slot: ParameterSlot) -> Option<UpdateStatus> {
        let index = self.indices.get(slot.index()).copied().flatten()?;
        let cell = self.cells.get(index)?;
        if cell.slot != slot {
            return None;
        }
        let latest = cell.version?;
        Some(if cell.cancelled == Some(latest) {
            UpdateStatus::Cancelled(latest)
        } else if cell.applied == Some(latest) {
            UpdateStatus::Applied(latest)
        } else {
            UpdateStatus::Pending(latest)
        })
    }

    pub(super) fn applied(&self, slot: ParameterSlot) -> Option<UpdateVersion> {
        let index = self.indices.get(slot.index()).copied().flatten()?;
        let cell = self.cells.get(index)?;
        if cell.slot != slot {
            return None;
        }
        cell.applied
    }

    /// Drain dirty cells into the open quantum's remaining `ProducerClass::Session`
    /// budget using a fair round-robin cursor. Cells beyond the remaining budget stay
    /// pending for the next quantum rather than overrunning the share.
    pub(crate) fn drain_into(
        &mut self,
        publication: &mut Publication<'_>,
        epoch: StreamEpoch,
        clock: SampleTime,
    ) -> Result<(), PublicationFault> {
        let len = self.cells.len();
        if len == 0 || !self.has_pending {
            return Ok(());
        }
        let share = publication.share(ProducerClass::Session).get();
        let spent = publication
            .spent(WindowRow::FIRST, ProducerClass::Session)
            .get();
        let mut remaining = share.saturating_sub(spent);
        if remaining == 0 {
            return Ok(());
        }
        // Drain prioritized replacement seeds first so an ordinary post-begin update on
        // an earlier slot cannot displace an admitted first-quantum seed.
        if self.has_seeded {
            let mut seed_index = 0;
            while seed_index < len && remaining > 0 {
                if let Some(cell) = self.cells.get_mut(seed_index)
                    && cell.seeded
                    && let Some((version, value)) = cell.pending
                {
                    publication.charge(
                        ProducerClass::Session,
                        TimedEvent::new(
                            EventEnvelope::new(epoch, clock, TimeSource::Arrival),
                            EventPayload::SetParameter {
                                slot: cell.slot,
                                value,
                            },
                        ),
                    )?;
                    cell.pending = None;
                    cell.seeded = false;
                    cell.staged = Some(version);
                    self.has_staged = true;
                    remaining = remaining.saturating_sub(1);
                }
                seed_index += 1;
            }
            if remaining > 0 {
                self.has_seeded = false;
            }
        }
        let cursor_usize = self.drain_cursor as usize;
        let start = if cursor_usize < len { cursor_usize } else { 0 };
        let mut cursor = start;
        let mut inspected = 0;
        while inspected < len && remaining > 0 {
            if let Some(cell) = self.cells.get_mut(cursor)
                && let Some((version, value)) = cell.pending
            {
                publication.charge(
                    ProducerClass::Session,
                    TimedEvent::new(
                        EventEnvelope::new(epoch, clock, TimeSource::Arrival),
                        EventPayload::SetParameter {
                            slot: cell.slot,
                            value,
                        },
                    ),
                )?;
                cell.pending = None;
                cell.seeded = false;
                cell.staged = Some(version);
                self.has_staged = true;
                remaining = remaining.saturating_sub(1);
            }
            cursor += 1;
            if cursor == len {
                cursor = 0;
            }
            inspected += 1;
        }
        if remaining > 0 {
            self.has_pending = false;
            self.has_seeded = false;
        }
        self.drain_cursor = u32::try_from(cursor).unwrap_or(0);
        Ok(())
    }

    pub(crate) fn commit_staged(&mut self) {
        if !self.has_staged {
            return;
        }
        let mut index = 0;
        while index < self.cells.len() {
            if let Some(cell) = self.cells.get_mut(index)
                && let Some(version) = cell.staged.take()
            {
                cell.applied = Some(version);
            }
            index += 1;
        }
        self.has_staged = false;
    }

    pub(crate) fn cancel_all(&mut self) {
        if !self.has_pending && !self.has_seeded && !self.has_staged {
            return;
        }
        let mut index = 0;
        while index < self.cells.len() {
            if let Some(cell) = self.cells.get_mut(index) {
                cell.seeded = false;
                if let Some(version) = cell.staged.take()
                    && cell.cancelled.is_none_or(|prior| version > prior)
                {
                    cell.cancelled = Some(version);
                }
                if let Some((version, _)) = cell.pending.take()
                    && cell.cancelled.is_none_or(|prior| version > prior)
                {
                    cell.cancelled = Some(version);
                }
            }
            index += 1;
        }
        self.has_pending = false;
        self.has_seeded = false;
        self.has_staged = false;
    }
}
