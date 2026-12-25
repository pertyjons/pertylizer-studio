//! All fallible work precedes the backend's final exclusive source reservation.
use super::*;
use crate::authoring::{
    application::ApplicationReservation,
    operations::{DiagnosticCode, DiagnosticPath, DiagnosticSeverity, OperationDiagnostic},
};

impl<P, B: CaptureBackend> RecordingOwner<P, B> {
    /// Fix one exact attempt input and stage its complete canonical candidate.
    /// This call is cold. It retains refusals as well as successful preparations.
    pub fn prepare_commit(
        &mut self,
        attempt: &AttemptCapability,
        draft: <B::Context as RecordingContext>::Draft,
    ) -> Result<(), RecordingError> {
        let index = self.index(attempt.capture())?;
        let row = self.row(index)?;
        if row.attempt != *attempt {
            return Err(RecordingError::Expired);
        }
        if row.draft.as_ref().is_some_and(|fixed| *fixed != draft) {
            return Err(RecordingError::PayloadMismatch);
        }
        if row.result.is_some() || row.prepared.is_some() {
            return Ok(());
        }
        // Bind the input even if ordinary admission later exhausts its counter.
        // A subsequent call can only retry this same payload.
        if row.draft.is_none() {
            draft_pins(row, &draft, self.limits.pinned_bytes)?;
            self.row_mut(index)?.draft = Some(draft);
        } else {
            // Equal replay inputs need no second retained metadata owner.
            drop(draft);
        }
        self.refresh(index)?;
        // The minimum refusal itself pins the actual current document. Check
        // that entitlement before admitting an operation or building a candidate.
        let current = self.application.read().snapshot().clone();
        if pin_bytes(&current)
            .and_then(|n| n.checked_add(2048))
            .is_none_or(|n| n > self.limits.preparation_bytes.as_u64())
        {
            self.row_mut(index)?.admission_refused = true;
            return Err(RecordingError::Capacity("minimum prepared refusal storage"));
        }
        let candidate = self.prepare_edit(index).and_then(|edit| {
            let projection = self
                .row(index)?
                .projection
                .as_ref()
                .ok_or(RecordingError::Unresolved)?;
            B::Context::check_preparation(&current, &edit, projection, self.limits)?;
            Ok(edit)
        });
        let expected = {
            let fixed = self
                .row(index)?
                .draft
                .as_ref()
                .ok_or(RecordingError::Unresolved)?;
            B::Context::draft_base(fixed).revision().expected()
        };
        let origin = self.row(index)?.origin;
        let prepared = match candidate {
            Ok(edit) => self.application.prepare_with_origin(expected, edit, origin),
            Err(error) => self
                .application
                .prepare_refusal(recording_diagnostic(&error), origin),
        };
        let mut prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.row_mut(index)?.admission_refused = true;
                return Err(error.into());
            }
        };
        if prepared
            .retained_bytes()
            .is_none_or(|n| n > self.limits.preparation_bytes.as_u64())
            || prepared
                .receipt_bytes()
                .and_then(|n| n.checked_add(quality_diagnostic_bytes()?))
                .is_none_or(|n| n > self.limits.receipt_bytes.as_u64())
        {
            prepared = prepared.refusal(recording_diagnostic(&RecordingError::Capacity(
                "prepared candidate or receipt storage",
            )));
        }
        if prepared
            .retained_bytes()
            .is_none_or(|n| n > self.limits.preparation_bytes.as_u64())
            || prepared
                .receipt_bytes()
                .and_then(|n| n.checked_add(quality_diagnostic_bytes()?))
                .is_none_or(|n| n > self.limits.receipt_bytes.as_u64())
        {
            // Defensive against a future change to the ordinary result shape.
            // Never retain even a refusal beyond its charged entitlement.
            self.row_mut(index)?.admission_refused = true;
            return Err(RecordingError::Capacity("prepared refusal storage"));
        }
        let row = self.row_mut(index)?;
        row.prepared = Some(prepared);
        row.prepared_quality = Some(row.version);
        row.admission_refused = false;
        Ok(())
    }

    fn prepare_edit(&mut self, index: usize) -> Result<AtomicEdit, RecordingError> {
        let row = self.row(index)?;
        let draft = row.draft.as_ref().ok_or(RecordingError::Unresolved)?;
        validate_attempt(row, draft, row.attempt.ordinal == 1)?;
        if self.backend.has_active_capture() {
            return Err(RecordingError::ActiveCapture);
        }
        if row.observation.state != CaptureState::Complete || row.observation.saturated {
            return Err(RecordingError::Unresolved);
        }
        let take = row.take;
        // A failed ordinary admission can leave a projection without a prepared
        // result. Release that owner before constructing a replacement: the row
        // reserves one projection peak, including during same-payload retries.
        drop(self.row_mut(index)?.projection.take());
        let projection = self.backend.project(take, self.limits)?;
        let row = self.row(index)?;
        let draft = row.draft.as_ref().ok_or(RecordingError::Unresolved)?;
        let edit = row.arm.prepare_edit(draft, &projection, self.limits)?;
        let tempo_differs = B::Context::draft_base(draft).document().data().transport
            != row.arm.base().document().data().transport;
        let row = self.row_mut(index)?;
        row.projection = Some(projection);
        row.tempo_differs = tempo_differs;
        Ok(edit)
    }

    /// Recheck canonical ownership and source quality, then publish exactly once.
    /// Source reservation remains borrowed until the historical result is stored.
    pub fn publish_commit(
        &mut self,
        attempt: &AttemptCapability,
    ) -> Result<CommitReply<'_, B>, RecordingError> {
        let index = self.index(attempt.capture())?;
        if self.row(index)?.attempt != *attempt {
            return Err(RecordingError::Expired);
        }
        if self.row(index)?.result.is_none() {
            self.refresh(index)?;
            let fault = if self.backend.has_active_capture() {
                Some(RecordingError::ActiveCapture)
            } else if self.row(index)?.prepared_quality != Some(self.row(index)?.version)
                || self.row(index)?.observation.state != CaptureState::Complete
                || self.row(index)?.observation.saturated
            {
                Some(RecordingError::Unresolved)
            } else {
                None
            };
            let mut prepared = self
                .row_mut(index)?
                .prepared
                .take()
                .ok_or(RecordingError::Busy)?;
            if let Some(error) = fault {
                prepared = prepared.refusal(recording_diagnostic(&error));
            }
            let changes_document = prepared.changes_document();
            let row = self.slots[index]
                .row
                .as_mut()
                .ok_or(RecordingError::Expired)?;
            match self.application.reserve(prepared) {
                ApplicationReservation::Foreign(prepared) => {
                    row.prepared = Some(prepared);
                    return Err(RecordingError::Intent(
                        "recording preparation belongs to another application",
                    ));
                }
                ApplicationReservation::Refused(result) => {
                    row.result = Some(result.into_parts().0);
                }
                ApplicationReservation::Ready(reserved) => {
                    if !changes_document {
                        row.result = Some(reserved.publish().into_parts().0);
                    } else {
                        // The backend independently rechecks its actual binding,
                        // all active captures and its finite source publication fence.
                        match self.backend.reserve(row.take, row.observation) {
                            Err(error) => {
                                row.result = Some(
                                    reserved
                                        .refuse(recording_diagnostic(&error.into()))
                                        .into_parts()
                                        .0,
                                );
                            }
                            Ok(source) => {
                                let (operation, scheduling) = reserved.publish().into_parts();
                                row.result = Some(operation);
                                // No fallible operation, allocation or notification
                                // occurs between the final source cut and storage.
                                drop(source);
                                row.scheduling_failure = scheduling.schedule().into_parts().1;
                            }
                        }
                    }
                }
            }
        }
        // Replays expose current quality separately from immutable history.
        self.refresh_for_reply(index)?;
        let runtime = self.application.read().runtime().clone();
        let row = self.row(index)?;
        let historical = row.result.as_ref().ok_or(RecordingError::Busy)?;
        Ok(CommitReply {
            binding: ResultBinding {
                attempt: attempt.clone(),
                operation: historical.id(),
            },
            historical,
            quality: quality(row),
            projection: row.projection.as_ref(),
            original_tempo_differs: row.tempo_differs,
            scheduling_failure: row.scheduling_failure.as_ref(),
            runtime,
            quality_observation_failure: row.observation_failure.as_ref(),
        })
    }

    pub fn commit(
        &mut self,
        attempt: &AttemptCapability,
        draft: <B::Context as RecordingContext>::Draft,
    ) -> Result<CommitReply<'_, B>, RecordingError> {
        self.prepare_commit(attempt, draft)?;
        self.publish_commit(attempt)
    }
}

pub(super) fn recording_diagnostic(error: &RecordingError) -> OperationDiagnostic {
    let code = match error {
        RecordingError::Capacity(_)
        | RecordingError::AudioMaterial(
            crate::authoring::operations::RecordedAudioMaterialError::Capacity { .. }
            | crate::authoring::operations::RecordedAudioMaterialError::Allocation(_)
            | crate::authoring::operations::RecordedAudioMaterialError::GrantedCapacity
            | crate::authoring::operations::RecordedAudioMaterialError::Arithmetic,
        ) => DiagnosticCode::ResourceLimit,
        RecordingError::CounterExhausted => DiagnosticCode::CounterExhausted,
        _ => DiagnosticCode::InvalidOperation,
    };
    // Backend messages are untrusted variable text. Receipt reservations cover
    // this bounded diagnostic even when preparation itself cannot be retained.
    let mut message = BoundedDiagnostic(String::with_capacity(512));
    // Formatting writes directly into bounded storage. It never first copies
    // the complete backend-controlled message into an intermediate String.
    let formatted = std::fmt::write(&mut message, format_args!("{error}"));
    debug_assert!(
        formatted.is_ok(),
        "bounded diagnostic formatting is infallible"
    );
    OperationDiagnostic {
        code,
        severity: DiagnosticSeverity::Error,
        path: DiagnosticPath::Candidate,
        message: message.0,
    }
}

struct BoundedDiagnostic(String);

fn quality_diagnostic_bytes() -> Option<u64> {
    u64::try_from(512 + size_of::<OperationDiagnostic>()).ok()
}
impl std::fmt::Write for BoundedDiagnostic {
    fn write_str(&mut self, value: &str) -> std::fmt::Result {
        let mut end = value.len().min(512 - self.0.len());
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        self.0.push_str(&value[..end]);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
