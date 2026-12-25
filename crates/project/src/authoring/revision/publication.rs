//! Prepared, reserved and published document snapshots.
use super::*;

/// Validated draft has a base, but intentionally no public proposed revision.
#[derive(Debug)]
#[must_use]
pub struct PreparedDocumentSnapshot {
    pub(super) base: ProjectRevision,
    pub(super) owner: Arc<()>,
    pub(super) content: Arc<SnapshotContent>,
    pub(super) next: Option<RevisionOrdinal>,
    pub(super) script_floors: BTreeMap<NodeId, ScriptParameterHistory>,
    pub(super) admitted_assets: CanonicalAssets,
}
impl PreparedDocumentSnapshot {
    pub(in super::super) fn publication_snapshot(&self) -> ProjectSnapshot {
        ProjectSnapshot {
            revision: ProjectRevision {
                instance: self.base.instance,
                ordinal: self.next.unwrap_or(self.base.ordinal),
            },
            content: Arc::clone(&self.content),
            owner: Arc::clone(&self.owner),
        }
    }
    pub(in super::super) fn admitted_assets(&self) -> &CanonicalAssets {
        &self.admitted_assets
    }
    pub(in super::super) fn effect(&self) -> SnapshotEffect {
        if self.next.is_some() {
            SnapshotEffect::Published
        } else {
            SnapshotEffect::Unchanged
        }
    }
    pub(in super::super) fn encoded_length(&self) -> usize {
        self.content.encoded.len()
    }
    pub fn assets(&self) -> &CanonicalAssets {
        &self.content.assets
    }
    pub fn candidate(&self) -> &ProjectDocument {
        &self.content.document
    }
}
/// A private exclusive publication capability. Construction performs the last
/// fallible check; consuming it moves preallocated ownership without failure.
#[must_use]
pub(in super::super) struct ReservedDocumentSnapshot<'a> {
    pub(super) owner: &'a mut DocumentRevisionOwner,
    pub(super) prepared: Box<PreparedDocumentSnapshot>,
}
impl ReservedDocumentSnapshot<'_> {
    pub(in super::super) fn publish(self) -> RevisionPublication {
        let Self { owner, prepared } = self;
        let effect = if let Some(ordinal) = prepared.next {
            owner.current = ProjectSnapshot {
                revision: ProjectRevision {
                    instance: prepared.base.instance,
                    ordinal,
                },
                content: prepared.content,
                owner: prepared.owner,
            };
            owner.script_floors = prepared.script_floors;
            owner.admitted_assets = prepared.admitted_assets;
            SnapshotEffect::Published
        } else {
            SnapshotEffect::Unchanged
        };
        RevisionPublication {
            snapshot: owner.current.clone(),
            effect,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotEffect {
    Published,
    Unchanged,
}
#[derive(Debug)]
#[must_use]
pub struct RevisionPublication {
    snapshot: ProjectSnapshot,
    effect: SnapshotEffect,
}
impl RevisionPublication {
    pub fn snapshot(&self) -> &ProjectSnapshot {
        &self.snapshot
    }
    pub const fn effect(&self) -> SnapshotEffect {
        self.effect
    }
}

pub(super) fn publication_ordinal(
    base: ProjectRevision,
    changed: bool,
) -> Result<Option<RevisionOrdinal>, RevisionError> {
    if !changed {
        return Ok(None);
    }
    base.ordinal
        .checked_next()
        .map(Some)
        .ok_or(RevisionError::CounterExhausted)
}
