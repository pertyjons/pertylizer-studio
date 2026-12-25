//! History, suffix and stamping arrays. Existing control/owner views remain separate.
use super::*;
use crate::{
    compile::storage::PreparationEntries,
    quantities::PreparedBytes,
    schedule::{ScheduleEventCount, ScheduleStorageError, storage as arrays},
};
fn held(
    events: ScheduleEventCount,
    capacity: HeldNoteCount,
) -> Result<ScheduleEventCount, ScheduleStorageError> {
    Ok(ScheduleEventCount::new(events.get().min(
        usize::try_from(capacity.get()).map_err(|_| ScheduleStorageError::Layout)?,
    )))
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct MixedHistoryStorageQuote {
    pub(super) book: ScheduleEventCount,
    pub(super) held: ScheduleEventCount,
    pub(super) capacity: HeldNoteCount,
    pub(super) rows: PreparationEntries,
    pub(super) restoration: PreparationEntries,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl MixedHistoryStorageQuote {
    pub fn for_control(
        control: &MixedStreamControl,
        position: PlanPosition,
    ) -> Result<Self, ScheduleStorageError> {
        let count = control
            .stream
            .events()
            .partition_point(|event| event.position() < position);
        Self::for_plan(
            &control.plan,
            ScheduleEventCount::new(count),
            HeldNoteCount::measured(control.compiled_span.len),
            PreparationEntries::new(control.partition.restoration_groups().len()),
        )
    }
    /// Pure pre-owner sizing; restoration count may conservatively use all parameter addresses.
    pub fn for_plan(
        plan: &CompiledPlan,
        prefix: ScheduleEventCount,
        capacity: HeldNoteCount,
        restoration: PreparationEntries,
    ) -> Result<Self, ScheduleStorageError> {
        let held = held(prefix, capacity)?;
        let book = if plan.stealing().steals() {
            prefix
        } else {
            held
        };
        let rows = PreparationEntries::new(plan.parameter_targets().len());
        let retained = arrays::add(
            arrays::add(
                arrays::bytes::<OpenNote<()>>(held.get())?,
                arrays::bytes::<OpenNote<()>>(held.get())?,
            )?,
            arrays::bytes::<TimedEvent>(restoration.get())?,
        )?;
        let retained = if plan.stealing().steals() {
            arrays::add(
                retained,
                arrays::bytes::<OpenNote<()>>(
                    prefix
                        .get()
                        .checked_mul(2)
                        .ok_or(ScheduleStorageError::Layout)?,
                )?,
            )?
        } else {
            retained
        };
        let construction = arrays::add(
            arrays::add(
                retained,
                arrays::bytes::<Option<ParameterValue>>(rows.get())?,
            )?,
            super::super::gate_rows_backing_bound(plan)?,
        )?;
        let construction = if plan.stealing().steals() {
            arrays::add(
                construction,
                arrays::bytes::<HistoryMagnitude>(prefix.get())?,
            )?
        } else {
            construction
        };
        Ok(Self {
            book,
            held,
            capacity,
            rows,
            restoration,
            construction,
            retained,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct MixedSuffixStorageQuote {
    pub(super) included: ScheduleEventCount,
    pub(super) held: ScheduleEventCount,
    pub(super) capacity: HeldNoteCount,
    construction: PreparedBytes,
    additional: PreparedBytes,
}
impl MixedSuffixStorageQuote {
    pub fn for_candidate(
        control: &MixedStreamControl,
        history: &MixedHistoryCandidate,
    ) -> Result<Self, ScheduleStorageError> {
        let count = control
            .stream
            .events()
            .len()
            .checked_sub(history.prefix_end)
            .ok_or(ScheduleStorageError::Layout)?;
        let mut quote = Self::for_shape(
            ScheduleEventCount::new(count),
            HeldNoteCount::measured(control.compiled_span.len),
            history.book.retained_backing_bytes()?,
        )?;
        if control.plan.stealing().steals() {
            quote.held = quote.included;
            quote.construction = arrays::add(
                quote.construction,
                arrays::bytes::<OpenNote<()>>(
                    count.checked_mul(2).ok_or(ScheduleStorageError::Layout)?,
                )?,
            )?;
        }
        Ok(quote)
    }
    pub fn for_shape(
        included: ScheduleEventCount,
        capacity: HeldNoteCount,
        history_book: PreparedBytes,
    ) -> Result<Self, ScheduleStorageError> {
        let held = held(included, capacity)?;
        let additional = arrays::bytes::<usize>(included.get())?;
        // Working arrays are live when a refusal boxes the original candidate.
        let construction = arrays::add(
            arrays::add(
                arrays::add(history_book, arrays::bytes::<OpenNote<()>>(held.get())?)?,
                additional,
            )?,
            arrays::bytes::<(MixedSuffixPrepareError, MixedHistoryCandidate)>(1)?,
        )?;
        Ok(Self {
            included,
            held,
            capacity,
            construction,
            additional,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    /// Success keeps a same-capacity replacement book and adds only the selection array.
    pub const fn retained_additional_backing_bound(self) -> PreparedBytes {
        self.additional
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct MixedStampStorageQuote {
    pub(super) selected: ScheduleEventCount,
    pub(super) combined: ScheduleEventCount,
    construction: PreparedBytes,
    retained_new: PreparedBytes,
}
impl MixedStampStorageQuote {
    pub fn for_suffix(
        control: &MixedStreamControl,
        suffix: &MixedSuffixCandidate,
    ) -> Result<Self, ScheduleStorageError> {
        let mut quote = Self::for_shape(
            ScheduleEventCount::new(suffix.included.len()),
            PreparationEntries::new(suffix.history.restoration.len()),
            HeldNoteCount::measured(control.compiled_span.len),
        )?;
        if control.plan.stealing().steals() {
            let capacity = HeldNoteCount::measured(control.compiled_span.len);
            let tokens = initial_storage::TokenStorageQuote::for_shape(quote.selected, capacity)?
                .with_stealing(&control.plan)?;
            let extra = quote
                .selected
                .get()
                .checked_mul(2)
                .ok_or(ScheduleStorageError::Layout)?;
            quote.combined = ScheduleEventCount::new(
                quote
                    .combined
                    .get()
                    .checked_add(extra)
                    .ok_or(ScheduleStorageError::Layout)?,
            );
            let added = arrays::bytes::<MixedCompiledEvent>(extra)?;
            quote.retained_new = arrays::add(quote.retained_new, added)?;
            quote.construction =
                arrays::add(quote.construction, arrays::add(tokens.construction, added)?)?;
        }
        Ok(quote)
    }

    pub fn for_shape(
        selected: ScheduleEventCount,
        restoration: PreparationEntries,
        capacity: HeldNoteCount,
    ) -> Result<Self, ScheduleStorageError> {
        let combined = ScheduleEventCount::new(
            selected
                .get()
                .checked_add(restoration.get())
                .ok_or(ScheduleStorageError::Layout)?,
        );
        let token = initial_storage::TokenStorageQuote::for_shape(selected, capacity)?;
        let retained_new = arrays::add(
            arrays::bytes::<MixedCompiledEvent>(combined.get())?,
            arrays::bytes::<MixedNoteToken>(token.held.get())?,
        )?;
        let construction = arrays::add(
            arrays::add(
                arrays::bytes::<PlacedInputEvent>(selected.get())?,
                token.construction,
            )?,
            arrays::bytes::<MixedCompiledEvent>(combined.get())?,
        )?
        .max(arrays::bytes::<(
            MixedStampPrepareError,
            MixedSuffixCandidate,
        )>(1)?);
        Ok(Self {
            selected,
            combined,
            construction,
            retained_new,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    /// New sealed arrays. The existing suffix is separate and loses its old restoration vector.
    pub const fn retained_new_backing_bound(self) -> PreparedBytes {
        self.retained_new
    }
}
impl MixedHistoryCandidate {
    pub fn retained_backing_bytes(&self) -> Result<PreparedBytes, ScheduleStorageError> {
        arrays::add(
            arrays::add(
                self.book.retained_backing_bytes()?,
                arrays::bytes::<OpenNote<()>>(self.open_at_destination.capacity())?,
            )?,
            arrays::bytes::<TimedEvent>(self.restoration.capacity())?,
        )
    }
}
impl MixedSuffixCandidate {
    pub fn retained_backing_bytes(&self) -> Result<PreparedBytes, ScheduleStorageError> {
        arrays::add(
            self.history.retained_backing_bytes()?,
            arrays::bytes::<usize>(self.included.capacity())?,
        )
    }
}
impl MixedStampedCandidate {
    pub fn retained_backing_bytes(&self) -> Result<PreparedBytes, ScheduleStorageError> {
        arrays::add(
            arrays::add(
                self.suffix.retained_backing_bytes()?,
                arrays::bytes::<MixedCompiledEvent>(self.events.capacity())?,
            )?,
            arrays::bytes::<MixedNoteToken>(self.outstanding.capacity())?,
        )
    }
}
