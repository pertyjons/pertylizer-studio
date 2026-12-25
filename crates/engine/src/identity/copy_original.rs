//! Frozen copy/split bodies from 07124ec6; import/caller/type/visibility adapters only.
use super::*;
pub(super) fn copy(table: &IdentityTable) -> IdentityTable {
    IdentityTable {
        group_policy: None,
        id: table.id,
        slots: table.slots.clone(),
        ranges: table.ranges.clone(),
        generation_ceiling: table.generation_ceiling,
        retired: table.retired,
        live: table.live,
        minted: table.minted,
    }
}

pub(super) fn split(table: IdentityTable) -> Result<(RangeMinter, RangeMinter), IdentityTable> {
    let [first, second] = table.ranges.as_slice() else {
        return Err(table);
    };
    let Some(first_end) = first.start.checked_add(first.len) else {
        return Err(table);
    };
    let Some(second_end) = second.start.checked_add(second.len) else {
        return Err(table);
    };
    let Ok(end) = usize::try_from(second_end) else {
        return Err(table);
    };
    if table.live != 0
        || table.retired != 0
        || table.minted != 0
        || first.start != 0
        || first.len == 0
        || second.len == 0
        || second.start != first_end
        || second_end > INDEX_SPACE
        || end != table.slots.len()
    {
        return Err(table);
    }
    let Ok(split) = usize::try_from(second.start) else {
        return Err(table);
    };
    let mut first_slots = table.slots;
    let second_slots = first_slots.split_off(split);
    let make = |producer, span, slots| RangeMinter {
        group_policy: None,
        id: table.id,
        producer,
        span,
        slots,
        generation_ceiling: table.generation_ceiling,
        retired: 0,
        live: 0,
        minted: 0,
    };
    Ok((
        make(ProducerId::new(0), *first, first_slots),
        make(ProducerId::new(1), *second, second_slots),
    ))
}
