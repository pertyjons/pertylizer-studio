//! Frozen fresh constructors and span helper from 9280d809; imports/caller/type/visibility only.
use super::*;
fn producer_spans(producer_ranges: &[HeldNoteCount]) -> Vec<Range> {
    let mut ranges = Vec::with_capacity(producer_ranges.len());
    let mut start = 0_u32;
    for range in producer_ranges {
        ranges.push(Range {
            start,
            len: range.get(),
        });
        start = start.saturating_add(range.get());
    }
    ranges
}

pub(super) fn table(
    max_held_notes: HeldNoteCount,
    producer_ranges: &[HeldNoteCount],
    generation_ceiling: u32,
) -> Result<IdentityTable, IdentityError> {
    if producer_ranges.len() > PRODUCER_SPACE {
        return Err(IdentityError::TooManyProducers {
            count: producer_ranges.len(),
            available: PRODUCER_SPACE,
        });
    }
    if max_held_notes.get() > INDEX_SPACE {
        return Err(IdentityError::IndexSpaceBelowHeldNotes {
            available: INDEX_SPACE,
            needed: max_held_notes,
        });
    }

    let mut needed: u64 = 0;
    for range in producer_ranges {
        needed = needed.saturating_add(u64::from(range.get()));
    }
    if needed > u64::from(INDEX_SPACE) {
        return Err(IdentityError::RangesExceedIndexSpace {
            needed,
            available: INDEX_SPACE,
        });
    }

    let id = issue_table_id().ok_or(IdentityError::TableSpaceExhausted)?;
    // Refused rather than substituted with zero: an empty table would pass construction
    // and fail every mint, which is worse than a construction that says it cannot.
    let total =
        usize::try_from(needed).map_err(|_| IdentityError::ExtentUnallocatable { needed })?;
    let ranges = producer_spans(producer_ranges);

    Ok(IdentityTable {
        group_policy: None,
        id,
        slots: vec![Slot::Free { next_generation: 0 }; total],
        ranges,
        generation_ceiling,
        retired: 0,
        live: 0,
        minted: 0,
    })
}

pub(super) fn live(
    id: TableId,
    producer_ranges: &[crate::quantities::HeldNoteCount],
) -> Result<LiveNotes, IdentityError> {
    let mut needed: u64 = 0;
    for range in producer_ranges {
        needed = needed.saturating_add(u64::from(range.get()));
    }
    if needed > u64::from(INDEX_SPACE) {
        return Err(IdentityError::RangesExceedIndexSpace {
            needed,
            available: INDEX_SPACE,
        });
    }
    let total =
        usize::try_from(needed).map_err(|_| IdentityError::ExtentUnallocatable { needed })?;
    Ok(LiveNotes {
        id,
        slots: vec![None; total],
        ranges: producer_spans(producer_ranges),
    })
}
