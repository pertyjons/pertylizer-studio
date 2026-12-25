//! Edits and history.
use super::*;

pub(super) fn check_revision(
    snapshot: &ProjectSnapshot,
    expected: ExpectedRevision,
) -> Result<ProjectRevision, ServiceError> {
    let actual = snapshot.revision();
    if actual.expected() != expected {
        return Err(ServiceError::StaleRevision { expected, actual });
    }
    Ok(actual)
}

pub(super) fn finish_edit_result(
    before: ProjectRevision,
    expected: ExpectedRevision,
    after_snapshot: ProjectRevision,
    result: ApplicationOperationResult,
    operations_applied: usize,
) -> OwnerExecutionOutcome {
    let scheduling_warning = result
        .scheduling_failure()
        .map(|err| bounded_error_text(err.to_string()));
    let op = result.operation();
    match op.effect() {
        OperationEffect::Complete => OwnerExecutionOutcome {
            outcome: Ok(ServiceResponse::Edited(EditReceipt {
                document: DocumentHandle::from_revision(after_snapshot),
                before,
                after: after_snapshot,
                operations_applied: EntityCount::new(operations_applied),
                created_count: EntityCount::new(op.created().len()),
                runtime_scheduling_warning: scheduling_warning,
            })),
            committed: true,
        },
        OperationEffect::Partial => {
            let message = op.diagnostics().first().map_or_else(
                || "partial document commit".to_owned(),
                |d| bounded_error_text(&d.message),
            );
            OwnerExecutionOutcome {
                outcome: Err(ServiceError::PartialCommit(message)),
                committed: true,
            }
        }
        OperationEffect::None => {
            if op
                .diagnostics()
                .iter()
                .any(|d| d.code == DiagnosticCode::StaleRevision)
            {
                return OwnerExecutionOutcome {
                    outcome: Err(ServiceError::StaleRevision {
                        expected,
                        actual: after_snapshot,
                    }),
                    committed: false,
                };
            }
            let message = op.diagnostics().first().map_or_else(
                || "operation refused".to_owned(),
                |d| bounded_error_text(&d.message),
            );
            OwnerExecutionOutcome {
                outcome: Err(ServiceError::Execution(message)),
                committed: false,
            }
        }
    }
}

pub(super) fn execute_history<P>(
    owner: &mut ApplicationService<P>,
    expected: ExpectedRevision,
    direction: HistoryDirection,
    grants: ServiceGrants,
) -> OwnerExecutionOutcome {
    let before = match check_revision(owner.read().snapshot(), expected) {
        Ok(rev) => rev,
        Err(err) => {
            return OwnerExecutionOutcome {
                outcome: Err(err),
                committed: false,
            };
        }
    };
    let pos = owner.history_position().get();
    let target_entry = match direction {
        HistoryDirection::Undo => pos.checked_sub(1).and_then(|idx| owner.history().get(idx)),
        HistoryDirection::Redo => owner.history().get(pos),
    };
    if let Some(entry) = target_entry
        && let Err(denial) = grants.check_history_entry(entry)
    {
        return OwnerExecutionOutcome {
            outcome: Err(denial),
            committed: false,
        };
    }
    let prepared =
        match owner.prepare_history_with_origin(expected, direction, OperationOrigin::External) {
            Ok(prepared) => prepared,
            Err(err) => {
                return OwnerExecutionOutcome {
                    outcome: Err(map_admission_error(err)),
                    committed: false,
                };
            }
        };
    let result = match owner.reserve(prepared) {
        ApplicationReservation::Ready(reserved) => reserved.publish().schedule(),
        ApplicationReservation::Refused(res) => res,
        ApplicationReservation::Foreign(_) => {
            return OwnerExecutionOutcome {
                outcome: Err(ServiceError::Execution(bounded_error_text(
                    "foreign history preparation",
                ))),
                committed: false,
            };
        }
    };
    let after = owner.read().snapshot().revision();
    finish_edit_result(before, expected, after, result, 1)
}

/// Exhaustively map typed [`OperationAdmissionError`] variants without string matching.
pub(super) fn map_admission_error(error: OperationAdmissionError) -> ServiceError {
    match error {
        OperationAdmissionError::CounterExhausted => ServiceError::IdentityExhausted,
        OperationAdmissionError::ForeignPreparation(_)
        | OperationAdmissionError::InitialDocumentLimit
        | OperationAdmissionError::InitialAssetLimit
        | OperationAdmissionError::InitialHistoryLimit
        | OperationAdmissionError::HistoryCapacity
        | OperationAdmissionError::InitialStorageQuote(_) => {
            ServiceError::Execution(bounded_error_text(error.to_string()))
        }
    }
}
