//! Bounded snapshot history under ADR-0015; no persisted history encoding.
use super::{
    ApplicationCore, CommittedChange, CompileImpact, DiagnosticCode, DiagnosticPath,
    OperationAdmissionError, OperationEffect, PreparedOperation, asset_byte_length, diagnostic,
    preparation::PreparedChange, revision_diagnostic,
};
use crate::authoring::revision::ExpectedRevision;

/// Applied prefix of retained transactions, independent of revision ordinals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct HistoryPosition(usize);
impl HistoryPosition {
    pub(super) const ZERO: Self = Self(0);
    pub(super) const fn from_len(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryDirection {
    Undo,
    Redo,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum HistoryMovement {
    Append,
    Restore(HistoryPosition),
}

impl ApplicationCore {
    /// `history()` includes the redo suffix; this position is its applied prefix.
    pub const fn history_position(&self) -> HistoryPosition {
        self.history_position
    }

    /// Prepare one whole-transaction restoration using the ordinary opaque
    /// publication capability. Dropped/refused/stale work never moves history.
    /// An empty undo/redo is a truthful no-op; expected revision still applies.
    pub fn prepare_history(
        &mut self,
        expected: ExpectedRevision,
        direction: HistoryDirection,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        self.prepare_history_with_origin(expected, direction, super::OperationOrigin::Local)
    }

    pub fn prepare_history_with_origin(
        &mut self,
        expected: ExpectedRevision,
        direction: HistoryDirection,
        origin: super::OperationOrigin,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        let (before, mut result) = self.admit_preparation(origin)?;
        let preparation = (|| {
            self.owner
                .check_expected(expected)
                .map_err(revision_diagnostic)?;
            let position = self.history_position.get();
            let (target, destination) = match direction {
                HistoryDirection::Undo => {
                    let Some(previous) = position.checked_sub(1) else {
                        return Ok(None);
                    };
                    let Some(entry) = self.history.get(previous) else {
                        return Err(diagnostic(
                            DiagnosticCode::InternalFailure,
                            DiagnosticPath::History,
                            "history position has no preceding transaction",
                        ));
                    };
                    (entry.before(), previous)
                }
                HistoryDirection::Redo => {
                    let Some(entry) = self.history.get(position) else {
                        return Ok(None);
                    };
                    (entry.after(), position + 1)
                }
            };
            self.prepare_restoration_change(
                expected,
                &before,
                &mut result,
                target,
                HistoryMovement::Restore(HistoryPosition(destination)),
            )
        })();
        let change = match preparation {
            Ok(change) => change,
            Err(error) => {
                result.diagnostics.push(error);
                None
            }
        };
        Ok(PreparedOperation {
            epoch: self.preparation_epoch,
            before,
            result,
            change,
        })
    }
    pub(super) fn prepare_restoration_change(
        &self,
        expected: ExpectedRevision,
        before: &crate::authoring::revision::ProjectSnapshot,
        result: &mut super::OperationResult,
        target: &crate::authoring::revision::ProjectSnapshot,
        movement: HistoryMovement,
    ) -> Result<Option<PreparedChange>, super::OperationDiagnostic> {
        let document = match movement {
            HistoryMovement::Append => self.owner.prepare_capture_restore(expected, target),
            HistoryMovement::Restore(_) => self.owner.prepare_history_restore(expected, target),
        }
        .map_err(revision_diagnostic)?;
        // Reconciled identity floors can enlarge an older document. Apply
        // the ordinary logical document/preparation/owner-asset budgets.
        let preparation_bytes = u64::try_from(before.encoded_length())
            .ok()
            .and_then(|bytes| bytes.checked_add(u64::try_from(document.encoded_length()).ok()?));
        if document.encoded_length() > self.limits.document_bytes.get()
            || preparation_bytes.is_none_or(|bytes| bytes > self.limits.preparation_bytes.as_u64())
            || asset_byte_length(document.admitted_assets())
                .is_none_or(|bytes| bytes.as_u64() > self.limits.retained_asset_bytes.as_u64())
        {
            return Err(diagnostic(
                DiagnosticCode::ResourceLimit,
                DiagnosticPath::History,
                "restored history exceeds application storage limits",
            ));
        }
        let after = document.publication_snapshot();
        let (affected, compile_impact) =
            restoration_effect(before.document(), document.candidate())?;
        if matches!(movement, HistoryMovement::Append) {
            use crate::authoring::revision::SnapshotEffect;
            match (document.effect(), affected.is_empty()) {
                (SnapshotEffect::Unchanged, true) => return Ok(None),
                (SnapshotEffect::Published, false) => {}
                _ => {
                    return Err(diagnostic(
                        DiagnosticCode::InternalFailure,
                        DiagnosticPath::Candidate,
                        "encoded and typed rollback effects disagree",
                    ));
                }
            }
            if self.history_position.get() >= self.limits.history_units.get() {
                return Err(diagnostic(
                    DiagnosticCode::ResourceLimit,
                    DiagnosticPath::History,
                    "retained history is full; no change was published",
                ));
            }
        }
        let history = Box::new(CommittedChange {
            operation: result.id,
            origin: result.origin,
            before: before.clone(),
            after,
            affected: affected.clone(),
            compile_impact,
        });
        self.check_history_storage(&history, movement)?;
        result.result = history.after.revision();
        result.effect = OperationEffect::Complete;
        result.affected = affected;
        result.compile_impact = compile_impact;
        Ok(Some(PreparedChange {
            document: Box::new(document),
            history,
            movement,
        }))
    }
}

/// Restored captures are private validated history, not caller-supplied edit
/// intentions. Census the actual records after floor reconciliation; identities
/// coming back from history are affected references, never newly minted IDs.
fn restoration_effect(
    old: &crate::document::ProjectDocument,
    new: &crate::document::ProjectDocument,
) -> Result<(Vec<super::AffectedReference>, CompileImpact), super::OperationDiagnostic> {
    use std::collections::BTreeSet;
    let census = super::audit::entities(old.data())
        .union(&super::audit::entities(new.data()))
        .copied()
        .collect::<BTreeSet<_>>();
    let changes = census
        .into_iter()
        .filter(|entity| entity.changed(old.data(), new.data()))
        .collect::<Vec<_>>();
    let invalid = |_| {
        diagnostic(
            DiagnosticCode::InternalFailure,
            DiagnosticPath::History,
            "validated history has an invalid identity table",
        )
    };
    let old_ids = old
        .identity_table()
        .map_err(invalid)?
        .identities()
        .collect::<BTreeSet<_>>();
    let new_ids = new
        .identity_table()
        .map_err(invalid)?
        .identities()
        .collect::<BTreeSet<_>>();
    let mut affected = changes
        .iter()
        .map(|entity| entity.reference())
        .collect::<BTreeSet<_>>();
    affected.extend(
        old_ids
            .symmetric_difference(&new_ids)
            .copied()
            .map(super::AffectedReference::Entity),
    );
    let compile_impact = changes
        .iter()
        .map(|entity| entity.compile_impact(old.data(), new.data()))
        .max()
        .unwrap_or(CompileImpact::None);
    Ok((affected.into_iter().collect(), compile_impact))
}

#[cfg(test)]
mod tests;

// Requested backing, not allocator overhead or RSS. No sharing credit: every
// retained pin charges all reachable owners (including shared PCM) independently.
// This intentionally overcharges shared captures/assets and never copies them.
pub(super) fn capacity_bytes(history: &Vec<CommittedChange>) -> Option<u64> {
    u64::try_from(
        history
            .capacity()
            .checked_mul(size_of::<CommittedChange>())?,
    )
    .ok()
}

impl ApplicationCore {
    /// Conservative history charge, including unused reserved entry capacity.
    /// External captures and preparations have their own host-owned budgets.
    pub fn retained_history_bytes(&self) -> Option<super::HistoryByteCount> {
        self.history
            .iter()
            .try_fold(capacity_bytes(&self.history)?, |bytes, entry| {
                bytes.checked_add(entry_storage_bytes(entry)?)
            })
            .map(super::HistoryByteCount::new)
    }

    pub(super) fn check_history_storage(
        &self,
        change: &CommittedChange,
        movement: HistoryMovement,
    ) -> Result<(), super::OperationDiagnostic> {
        let retained = (|| {
            let count = match movement {
                HistoryMovement::Append => self.history_position.get(),
                HistoryMovement::Restore(_) => self.history.len(),
            };
            let mut bytes = capacity_bytes(&self.history)?;
            for entry in self.history.iter().take(count) {
                bytes = bytes.checked_add(entry_storage_bytes(entry)?)?;
            }
            if matches!(movement, HistoryMovement::Append) {
                bytes = bytes.checked_add(entry_storage_bytes(change)?)?;
            }
            Some(bytes)
        })();
        let unquotable = || {
            diagnostic(
                DiagnosticCode::InternalFailure,
                DiagnosticPath::History,
                "cannot compute retained history storage charge",
            )
        };
        let retained = retained.ok_or_else(unquotable)?;
        let current = change
            .after
            .retained_storage_bytes()
            .map_err(|_| unquotable())?;
        if retained > self.limits.history_bytes.as_u64()
            || current.as_u64() > self.limits.restoration_bytes.as_u64()
        {
            return Err(diagnostic(
                DiagnosticCode::ResourceLimit,
                DiagnosticPath::History,
                "history backing or current restoration capture exceeds retained storage limits",
            ));
        }
        Ok(())
    }
}

fn entry_storage_bytes(entry: &CommittedChange) -> Option<u64> {
    entry
        .before
        .retained_storage_bytes()
        .ok()?
        .as_u64()
        .checked_add(entry.after.retained_storage_bytes().ok()?.as_u64())?
        .checked_add(
            u64::try_from(
                entry
                    .affected
                    .capacity()
                    .checked_mul(size_of::<super::AffectedReference>())?,
            )
            .ok()?,
        )
}

/// Stable within an open lifetime, independent of cursor indices and revisions.
/// Ordinal zero names the initial root rather than an admitted operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct HistoryStateId(super::OperationId);
impl HistoryStateId {
    pub(super) fn root(revision: super::ProjectRevision) -> Self {
        Self(super::OperationId {
            instance: revision.instance(),
            ordinal: super::OperationOrdinal(0),
        })
    }
    pub const fn instance(self) -> super::OpenInstanceId {
        self.0.instance()
    }
    pub const fn operation_ordinal(self) -> super::OperationOrdinal {
        self.0.ordinal()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PreparationEpoch(u64);
impl PreparationEpoch {
    pub(super) const ZERO: Self = Self(0);
    #[cfg(test)]
    pub(super) const EXHAUSTED: Self = Self(u64::MAX);
    pub(super) fn checked_next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum HistoryControlError {
    #[error("history cursor does not identify a retained applied state")]
    InvalidPosition,
    #[error("cannot trim more entries than the applied history prefix")]
    BeyondAppliedPrefix,
    #[error("preparation epoch is exhausted; history was not reclaimed")]
    EpochExhausted,
}

#[derive(Debug)]
#[must_use]
pub struct HistoryTrimReport {
    removed: super::HistoryUnitCount,
    base: HistoryStateId,
}
impl HistoryTrimReport {
    pub const fn removed(&self) -> super::HistoryUnitCount {
        self.removed
    }
    pub const fn base(&self) -> HistoryStateId {
        self.base
    }
}

pub(super) fn stale_preparation() -> super::OperationDiagnostic {
    diagnostic(
        DiagnosticCode::StalePreparation,
        DiagnosticPath::History,
        "history or admitted asset ownership was reclaimed after this work was prepared",
    )
}

impl ApplicationCore {
    pub fn history_state(&self) -> Result<HistoryStateId, HistoryControlError> {
        match self.history_position.get().checked_sub(1) {
            None => Ok(self.history_base),
            Some(index) => self
                .history
                .get(index)
                .map(|entry| HistoryStateId(entry.operation))
                .ok_or(HistoryControlError::InvalidPosition),
        }
    }

    /// Explicit, non-undoable cold reclamation of exactly an applied prefix.
    /// Current content and redo survive; outstanding preparations are fenced.
    pub fn trim_history(
        &mut self,
        count: super::HistoryUnitCount,
    ) -> Result<HistoryTrimReport, HistoryControlError> {
        let _current = self.history_state()?;
        let count_value = count.get();
        if count_value > self.history_position.get() {
            return Err(HistoryControlError::BeyondAppliedPrefix);
        }
        if let Some(index) = count_value.checked_sub(1) {
            let base = self
                .history
                .get(index)
                .map(|entry| HistoryStateId(entry.operation))
                .ok_or(HistoryControlError::InvalidPosition)?;
            let epoch = self
                .preparation_epoch
                .checked_next()
                .ok_or(HistoryControlError::EpochExhausted)?;
            drop(self.history.drain(..count_value));
            self.history_base = base;
            self.history_position = HistoryPosition(self.history_position.get() - count_value);
            self.preparation_epoch = epoch;
        }
        Ok(HistoryTrimReport {
            removed: count,
            base: self.history_base,
        })
    }
}
