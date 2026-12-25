//! Cold candidate ownership and the final exclusive canonical publication cut.
use super::{
    ApplicationCore, CommittedChange, CompileImpact, DiagnosticCode, DiagnosticPath,
    OperationDiagnostic, OperationEffect, OperationId, OperationResult, ProjectSnapshot,
    diagnostic, revision_diagnostic,
};
use crate::authoring::revision::{PreparedDocumentSnapshot, ReservedDocumentSnapshot};

/// One admitted operation, fully prepared but never an effect receipt. The private
/// capture binds it to its actual owner, not merely equal public revision fields.
/// Dropping it publishes nothing; its admitted OperationId remains consumed.
/// There is no internal queue: trusted hosts must bound retained preparations.
#[derive(Debug)]
#[must_use]
pub struct PreparedOperation {
    pub(super) epoch: super::history::PreparationEpoch,
    pub(super) before: ProjectSnapshot,
    pub(super) result: OperationResult,
    pub(super) change: Option<PreparedChange>,
}
impl PreparedOperation {
    pub const fn id(&self) -> OperationId {
        self.result.id
    }
    pub const fn origin(&self) -> super::OperationOrigin {
        self.result.origin
    }
    pub fn source(&self) -> &ProjectSnapshot {
        &self.before
    }

    pub(in crate::authoring) fn changes_document(&self) -> bool {
        self.change.is_some()
    }

    pub(in crate::authoring) fn refusal(mut self, error: OperationDiagnostic) -> Self {
        refuse(&mut self.result, self.before.clone(), error);
        self.change = None;
        self
    }

    /// Conservative logical retention charge, including independently pinned
    /// before/after assets. This is an encoded-data budget, not allocator RSS.
    pub(in crate::authoring) fn retained_bytes(&self) -> Option<u64> {
        fn snapshot_bytes(snapshot: &ProjectSnapshot) -> Option<u64> {
            snapshot.assets().iter().try_fold(
                u64::try_from(snapshot.encoded_length()).ok()?,
                |bytes, asset| bytes.checked_add(u64::try_from(asset.bytes().len()).ok()?),
            )
        }
        let result = &self.result;
        let mut bytes = u64::try_from(size_of::<Self>())
            .ok()?
            .checked_add(snapshot_bytes(&self.before)?)?;
        for diagnostic in &result.diagnostics {
            bytes = bytes.checked_add(
                u64::try_from(
                    size_of::<OperationDiagnostic>().checked_add(diagnostic.message.capacity())?,
                )
                .ok()?,
            )?;
        }
        bytes = bytes.checked_add(
            u64::try_from(
                result
                    .created
                    .capacity()
                    .checked_mul(size_of::<super::EntityIdentity>())?
                    .checked_add(
                        result
                            .affected
                            .capacity()
                            .checked_mul(size_of::<super::AffectedReference>())?,
                    )?,
            )
            .ok()?,
        )?;
        if let Some(change) = &self.change {
            bytes = bytes
                .checked_add(snapshot_bytes(&change.history.before)?)?
                .checked_add(snapshot_bytes(&change.history.after)?)?
                .checked_add(
                    u64::try_from(size_of::<PreparedChange>() + size_of::<CommittedChange>())
                        .ok()?,
                )?
                .checked_add(
                    u64::try_from(
                        change
                            .history
                            .affected
                            .capacity()
                            .checked_mul(size_of::<super::AffectedReference>())?,
                    )
                    .ok()?,
                )?;
        }
        Some(bytes)
    }

    pub(in crate::authoring) fn receipt_bytes(&self) -> Option<u64> {
        let result = &self.result;
        let mut bytes = size_of::<OperationResult>()
            .checked_add(
                result
                    .created
                    .capacity()
                    .checked_mul(size_of::<super::EntityIdentity>())?,
            )?
            .checked_add(
                result
                    .affected
                    .capacity()
                    .checked_mul(size_of::<super::AffectedReference>())?,
            )?
            .checked_add(
                result
                    .diagnostics
                    .capacity()
                    .checked_mul(size_of::<OperationDiagnostic>())?,
            )?;
        for diagnostic in &result.diagnostics {
            bytes = bytes.checked_add(diagnostic.message.capacity())?;
        }
        u64::try_from(bytes).ok()
    }
}
#[derive(Debug)]
pub(super) struct PreparedChange {
    pub(super) document: Box<PreparedDocumentSnapshot>,
    pub(super) history: Box<CommittedChange>,
    pub(super) movement: super::history::HistoryMovement,
}

/// A refusal is a truthful None outcome, with the originally admitted ID.
/// Ready holds an exclusive borrow through publication or explicit abandonment.
#[must_use]
pub enum OperationReservation<'a> {
    Ready(ReservedOperation<'a>),
    Refused(OperationResult),
    /// Unchanged capability, not a result belonging to the receiving owner.
    Foreign(PreparedOperation),
}

/// All fallible canonical work precedes construction. The borrowed history slot
/// cannot be consumed by another commit while this token exists. This is a cold
/// capability; it does not claim suitability for an audio callback.
#[must_use]
pub struct ReservedOperation<'a> {
    publication: Option<(
        ReservedDocumentSnapshot<'a>,
        Box<CommittedChange>,
        super::history::HistoryMovement,
    )>,
    history: &'a mut Vec<CommittedChange>,
    history_position: &'a mut super::HistoryPosition,
    result: OperationResult,
    before: ProjectSnapshot,
}
impl ReservedOperation<'_> {
    /// Result to be published by this exclusive reservation. Dropping the
    /// reservation abandons the proposed revision and all authored changes.
    pub fn proposed_result(&self) -> &OperationResult {
        &self.result
    }

    pub(in crate::authoring) fn refuse(mut self, error: OperationDiagnostic) -> OperationResult {
        refuse(&mut self.result, self.before, error);
        self.result
    }
    /// Infallible canonical ownership movement. No validation, allocation, token
    /// minting, user callback or result construction is performed here.
    pub fn publish(self) -> OperationResult {
        self.publish_captured().0
    }

    pub(in crate::authoring) fn publish_captured(mut self) -> (OperationResult, ProjectSnapshot) {
        let snapshot = if let Some((document, mut change, movement)) = self.publication {
            let publication = document.publish();
            change.after = publication.snapshot().clone();
            self.result.result = change.after.revision();
            match movement {
                super::history::HistoryMovement::Append => {
                    self.history.truncate(self.history_position.get());
                    self.history.push(*change); // spare capacity checked before reservation
                    *self.history_position = super::HistoryPosition::from_len(self.history.len());
                }
                super::history::HistoryMovement::Restore(position) => {
                    *self.history_position = position;
                }
            }
            publication.snapshot().clone()
        } else {
            self.before
        };
        (self.result, snapshot)
    }
}
impl ApplicationCore {
    pub(in crate::authoring) fn prepare_refusal(
        &mut self,
        error: OperationDiagnostic,
        origin: super::OperationOrigin,
    ) -> Result<PreparedOperation, super::OperationAdmissionError> {
        let (before, mut result) = self.admit_preparation(origin)?;
        result.diagnostics.push(error);
        Ok(PreparedOperation {
            epoch: self.preparation_epoch,
            before,
            result,
            change: None,
        })
    }
    /// Recheck private owner/base and storage before giving out a publication
    /// capability. No new OperationId is minted on stale or foreign submission.
    pub fn reserve(&mut self, prepared: PreparedOperation) -> OperationReservation<'_> {
        if matches!(
            self.owner.check_capture(&prepared.before),
            Err(crate::authoring::revision::RevisionError::ForeignPreparation)
        ) {
            return OperationReservation::Foreign(prepared);
        }
        let PreparedOperation {
            epoch,
            before,
            mut result,
            change,
        } = prepared;
        let invalid = self
            .owner
            .check_capture(&before)
            .err()
            .map(revision_diagnostic);
        if let Some(error) = invalid {
            refuse(&mut result, self.owner.snapshot(), error);
            return OperationReservation::Refused(result);
        }
        if epoch != self.preparation_epoch {
            refuse(
                &mut result,
                self.owner.snapshot(),
                super::history::stale_preparation(),
            );
            return OperationReservation::Refused(result);
        }
        if change.as_ref().is_some_and(|change| {
            matches!(change.movement, super::history::HistoryMovement::Append)
        }) && (self.history_position.get() >= self.limits.history_units.get()
            || self.history_position.get() >= self.history.capacity())
        {
            refuse(
                &mut result,
                self.owner.snapshot(),
                diagnostic(
                    DiagnosticCode::ResourceLimit,
                    DiagnosticPath::History,
                    "prepared history reservation is no longer available",
                ),
            );
            return OperationReservation::Refused(result);
        }
        if let Some(error) = change.as_ref().and_then(|change| {
            self.check_history_storage(&change.history, change.movement)
                .err()
        }) {
            refuse(&mut result, self.owner.snapshot(), error);
            return OperationReservation::Refused(result);
        }
        let publication = if let Some(change) = change {
            match self.owner.reserve(change.document) {
                Ok(document) => Some((document, change.history, change.movement)),
                Err(error) => {
                    // This duplicates the capture check defensively before the
                    // exclusive token exists, never after canonical publication.
                    refuse(&mut result, before, revision_diagnostic(error));
                    return OperationReservation::Refused(result);
                }
            }
        } else {
            None
        };
        OperationReservation::Ready(ReservedOperation {
            publication,
            history: &mut self.history,
            history_position: &mut self.history_position,
            result,
            before,
        })
    }

    pub(super) fn finish_preparation(
        &mut self,
        prepared: PreparedOperation,
    ) -> Result<OperationResult, super::OperationAdmissionError> {
        match self.reserve(prepared) {
            OperationReservation::Ready(reserved) => Ok(reserved.publish()),
            OperationReservation::Refused(result) => Ok(result),
            OperationReservation::Foreign(prepared) => Err(
                super::OperationAdmissionError::ForeignPreparation(Box::new(prepared)),
            ),
        }
    }
}

fn refuse(result: &mut OperationResult, current: ProjectSnapshot, error: OperationDiagnostic) {
    // Preserve the revision actually evaluated during preparation. Refusal can
    // observe a newer result revision without having applied that candidate.
    result.result = current.revision();
    result.effect = OperationEffect::None;
    result.created = Vec::new();
    result.affected = Vec::new();
    result.compile_impact = CompileImpact::None;
    result.diagnostics.clear();
    result.diagnostics.push(error);
}
