//! Bounded pages of stable ids.
use super::*;

/// Typed non-negative entity / item count returned by discovery and analysis summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[must_use]
pub struct EntityCount(usize);

impl EntityCount {
    pub const ZERO: Self = Self(0);

    pub const fn new(value: usize) -> Self {
        Self(value)
    }

    pub const fn get(self) -> usize {
        self.0
    }
}

/// Stateless revision-pinned pagination cursor carrying only `(revision, entity_id)`
/// (`MCP-INV-003`: never retains an old snapshot across pages).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PageCursor<Id> {
    pub(super) revision: ProjectRevision,
    pub(super) after: Id,
}

impl<Id: Copy> PageCursor<Id> {
    pub const fn new(revision: ProjectRevision, after: Id) -> Self {
        Self { revision, after }
    }

    pub const fn revision(self) -> ProjectRevision {
        self.revision
    }

    pub const fn after(self) -> Id {
        self.after
    }
}

/// Bounded page of entity IDs with an optional stateless cursor for the next page.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct IdPage<Id> {
    pub document: DocumentHandle,
    pub revision: ProjectRevision,
    pub total: EntityCount,
    pub items: Vec<Id>,
    pub next: Option<PageCursor<Id>>,
}

pub(super) fn paginate_ids<Id: Copy + PartialEq>(
    snapshot: &ProjectSnapshot,
    expected: ExpectedRevision,
    cursor: Option<PageCursor<Id>>,
    page_size: PageSize,
    all_ids: &[Id],
) -> Result<IdPage<Id>, ServiceError> {
    let revision = check_revision(snapshot, expected)?;
    let start_index = if let Some(c) = cursor {
        if c.revision() != revision {
            return Err(ServiceError::StaleRevision {
                expected: c.revision().expected(),
                actual: revision,
            });
        }
        let Some(pos) = all_ids.iter().position(|id| *id == c.after()) else {
            return Err(ServiceError::InvalidCursor);
        };
        pos + 1
    } else {
        0
    };
    let limit = page_size.get();
    let remaining = all_ids.get(start_index..).unwrap_or(&[]);
    let take = remaining.len().min(limit);
    let items = remaining[..take].to_vec();
    let next = if remaining.len() > take {
        items
            .last()
            .copied()
            .map(|last| PageCursor::new(revision, last))
    } else {
        None
    };
    Ok(IdPage {
        document: DocumentHandle::from_revision(revision),
        revision,
        total: EntityCount::new(all_ids.len()),
        items,
        next,
    })
}
