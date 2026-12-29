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
