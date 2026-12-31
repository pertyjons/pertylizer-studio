//! Cold preparation for a compiled session's coalescing live-parameter lane.
//!
//! Unlike [`crate::host::live::LiveInputStream`], a compiled arrangement may register
//! more quantum-rate parameters than a single quantum's `Session` share. The audio-thread
//! drain in `parameters_hot.rs` paces dirty cells against the quantum's remaining
//! `ProducerClass::Session` budget so bursts never trip `ShareOverrun`.

use crate::host::live::{LiveInputError, UpdateVersion};
use crate::node::{ParameterUnit, Smoothing};
use crate::plan::{CompiledPlan, ControlRate, ParameterSlot, ParameterWritePolicy};
use crate::quantities::{ParameterValue, PreparedBytes};

#[derive(Clone, Copy)]
pub(super) struct SessionParameterCell {
    pub(super) slot: ParameterSlot,
    pub(super) unit: ParameterUnit,
    pub(super) smoothing: Smoothing,
    pub(super) version: Option<UpdateVersion>,
    pub(super) pending: Option<(UpdateVersion, ParameterValue)>,
    pub(super) seeded: bool,
    pub(super) staged: Option<UpdateVersion>,
    pub(super) applied: Option<UpdateVersion>,
    pub(super) cancelled: Option<UpdateVersion>,
}

pub(crate) struct SessionParameters {
    pub(super) cells: Box<[SessionParameterCell]>,
    pub(super) indices: Box<[Option<usize>]>,
    pub(super) bytes: PreparedBytes,
    pub(super) drain_cursor: u32,
    pub(super) has_pending: bool,
    pub(super) has_seeded: bool,
    pub(super) has_staged: bool,
}

impl SessionParameters {
    /// Whether a written value has not reached its slot yet.
    pub(super) const fn has_unapplied(&self) -> bool {
        self.has_pending || self.has_staged
    }

    pub(super) fn empty() -> Self {
        Self {
            cells: Box::new([]),
            indices: Box::new([]),
            bytes: PreparedBytes::NONE,
            drain_cursor: 0,
            has_pending: false,
            has_seeded: false,
            has_staged: false,
        }
    }

    /// Cold, off-thread preparation. Validates every slot against `plan`, enforces
    /// `ceiling`, and allocates fixed backing that the audio thread never resizes.
    pub(super) fn prepare(
        &mut self,
        plan: &CompiledPlan,
        slots: &[ParameterSlot],
        ceiling: PreparedBytes,
    ) -> Result<(), LiveInputError> {
        if !self.cells.is_empty() {
            return Err(LiveInputError::Configuration);
        }
        let target_count = plan.parameter_targets().len();
        let required = slots
            .len()
            .checked_mul(size_of::<SessionParameterCell>())
            .and_then(|n| n.checked_add(target_count.checked_mul(size_of::<Option<usize>>())?))
            .and_then(|n| u64::try_from(n).ok())
            .ok_or(LiveInputError::Bytes)?;
        if required > ceiling.get() {
            return Err(LiveInputError::Bytes);
        }
        let mut cells = Vec::new();
        cells
            .try_reserve_exact(slots.len())
            .map_err(|_| LiveInputError::Allocation)?;
        if cells.capacity() != slots.len() {
            return Err(LiveInputError::Bytes);
        }
        let mut indices = Vec::new();
        indices
            .try_reserve_exact(target_count)
            .map_err(|_| LiveInputError::Allocation)?;
        if indices.capacity() != target_count {
            return Err(LiveInputError::Bytes);
        }
        indices.resize(target_count, None);
        for (index, slot) in slots.iter().copied().enumerate() {
            if slot.plan() != plan.id() {
                return Err(LiveInputError::Identity);
            }
            let Some(slot_index) = indices.get(slot.index()).copied() else {
                return Err(LiveInputError::Configuration);
            };
            if slot_index.is_some() {
                return Err(LiveInputError::Identity);
            }
            let target = plan
                .parameter_targets()
                .get(slot.index())
                .ok_or(LiveInputError::Configuration)?;
            if target.rate != ControlRate::Quantum
                || target.write_policy == ParameterWritePolicy::NoteContext
                || plan
                    .note_targets()
                    .iter()
                    .any(|note| note.parameter == slot)
                || plan
                    .note_magnitudes()
                    .iter()
                    .any(|magnitude| magnitude.parameter == slot)
            {
                return Err(LiveInputError::Configuration);
            }
            cells.push(SessionParameterCell {
                slot,
                unit: target.unit,
                smoothing: target.smoothing,
                version: None,
                pending: None,
                seeded: false,
                staged: None,
                applied: None,
                cancelled: None,
            });
            if let Some(entry) = indices.get_mut(slot.index()) {
                *entry = Some(index);
            }
        }
        self.cells = cells.into_boxed_slice();
        self.indices = indices.into_boxed_slice();
        self.bytes = PreparedBytes::measured(required);
        self.drain_cursor = 0;
        self.has_pending = false;
        self.has_seeded = false;
        self.has_staged = false;
        Ok(())
    }

    /// Cold seeding on a fresh unrendered replacement successor. Guarantees the seeded
    /// value takes effect on quantum 1 (during the replacement fade): uses an ordinary
    /// pending slot when first-quantum `Session` share has room, otherwise overrides the
    /// slot's existing `catch_up` restore in place, or refuses with `Capacity`.
    pub(super) fn seed_into_initial(
        &mut self,
        slot: ParameterSlot,
        version: UpdateVersion,
        value: ParameterValue,
        session_share: usize,
        boundary: crate::time::SampleTime,
        scheduler: &mut crate::schedule::CompiledEventScheduler,
    ) -> Result<Option<UpdateVersion>, LiveInputError> {
        let index = self
            .indices
            .get(slot.index())
            .copied()
            .flatten()
            .ok_or(LiveInputError::Identity)?;
        let cell = self.cells.get(index).ok_or(LiveInputError::Identity)?;
        if cell.slot != slot {
            return Err(LiveInputError::Identity);
        }
        if cell.version.is_some_and(|prior| version <= prior) {
            return Err(LiveInputError::Identity);
        }
        if !crate::host::live::LiveInputStream::is_valid_parameter_value(cell.unit, value) {
            return Err(LiveInputError::Configuration);
        }
        let other_pending = self
            .cells
            .iter()
            .enumerate()
            .filter(|(idx, entry)| *idx != index && entry.pending.is_some())
            .count();
        let needed = scheduler
            .initial_session_cost()
            .saturating_add(other_pending)
            .saturating_add(1);
        let fits_pending = needed <= session_share;
        if !fits_pending
            && (cell.smoothing != Smoothing::None
                || !scheduler.override_initial_catch_up(slot, value, boundary))
        {
            return Err(LiveInputError::Capacity);
        }
        let cell = self.cells.get_mut(index).ok_or(LiveInputError::Identity)?;
        let replaced = cell.pending.map(|(prior, _)| prior).or(cell.staged);
        if fits_pending {
            cell.pending = Some((version, value));
            cell.seeded = true;
            cell.staged = None;
            self.has_pending = true;
            self.has_seeded = true;
        } else {
            cell.pending = None;
            cell.seeded = false;
            cell.staged = Some(version);
            self.has_staged = true;
        }
        cell.version = Some(version);
        Ok(replaced)
    }

    /// Atomic all-or-nothing group seeding for a logical control backed by multiple
    /// parameter slots (such as a channel fader plus its post-fader sends). Either
    /// every slot is admitted for quantum 1 or none is mutated. Pending budget is
    /// reserved first for slots that cannot fall back to an in-place catch-up override
    /// so admission does not depend on slot order.
    pub(super) fn seed_group_into_initial(
        &mut self,
        slots: &[ParameterSlot],
        version: UpdateVersion,
        value: ParameterValue,
        session_share: usize,
        boundary: crate::time::SampleTime,
        scheduler: &mut crate::schedule::CompiledEventScheduler,
    ) -> Result<(), LiveInputError> {
        if slots.is_empty() {
            return Err(LiveInputError::Configuration);
        }
        let existing_pending = self
            .cells
            .iter()
            .filter(|entry| entry.pending.is_some())
            .count();
        let mut must_use_pending = 0usize;
        for (pos, &slot) in slots.iter().enumerate() {
            if slots[..pos].contains(&slot) {
                return Err(LiveInputError::Identity);
            }
            let index = self
                .indices
                .get(slot.index())
                .copied()
                .flatten()
                .ok_or(LiveInputError::Identity)?;
            let cell = self.cells.get(index).ok_or(LiveInputError::Identity)?;
            if cell.slot != slot || cell.version.is_some_and(|prior| version <= prior) {
                return Err(LiveInputError::Identity);
            }
            if !crate::host::live::LiveInputStream::is_valid_parameter_value(cell.unit, value) {
                return Err(LiveInputError::Configuration);
            }
            if cell.pending.is_some() {
                continue;
            }
            let can_catch_up = cell.smoothing == Smoothing::None
                && scheduler.can_override_initial_catch_up(slot, boundary);
            if !can_catch_up {
                must_use_pending = must_use_pending.saturating_add(1);
            }
        }
        let required = scheduler
            .initial_session_cost()
            .saturating_add(existing_pending)
            .saturating_add(must_use_pending);
        if required > session_share {
            return Err(LiveInputError::Capacity);
        }
        // Pass 1: admit slots that already hold pending budget or require pending budget.
        for &slot in slots {
            let Some(index) = self.indices.get(slot.index()).copied().flatten() else {
                return Err(LiveInputError::Identity);
            };
            let Some(cell) = self.cells.get(index) else {
                return Err(LiveInputError::Identity);
            };
            let needs_pending = cell.pending.is_some()
                || cell.smoothing != Smoothing::None
                || !scheduler.can_override_initial_catch_up(slot, boundary);
            if needs_pending {
                let _ = self.seed_into_initial(
                    slot,
                    version,
                    value,
                    session_share,
                    boundary,
                    scheduler,
                )?;
            }
        }
        // Pass 2: admit catch-up-capable slots using any remaining pending budget or catch-up.
        for &slot in slots {
            let Some(index) = self.indices.get(slot.index()).copied().flatten() else {
                return Err(LiveInputError::Identity);
            };
            let Some(cell) = self.cells.get(index) else {
                return Err(LiveInputError::Identity);
            };
            if cell.version != Some(version) {
                let _ = self.seed_into_initial(
                    slot,
                    version,
                    value,
                    session_share,
                    boundary,
                    scheduler,
                )?;
            }
        }
        Ok(())
    }
}
