//! Arm a capture and accept its input.
use super::*;

impl<P, B: CaptureBackend> RecordingOwner<P, B> {
    pub fn arm(
        &mut self,
        context: B::Context,
        input: B::ArmInput,
    ) -> Result<AttemptCapability, RecordingError> {
        self.arm_with_origin(
            context,
            input,
            crate::authoring::operations::OperationOrigin::Local,
        )
    }
    /// Capture request attribution before delayed preparation or retry can occur.
    pub fn arm_with_origin(
        &mut self,
        context: B::Context,
        input: B::ArmInput,
        origin: crate::authoring::operations::OperationOrigin,
    ) -> Result<AttemptCapability, RecordingError> {
        context.validate_arm()?;
        let current = self.application.read();
        if !current.snapshot().shares_lifetime(context.base())
            || current.snapshot().revision() != context.base().revision()
        {
            return Err(RecordingError::Intent(
                "arm base is not the actual current capture",
            ));
        }
        let index = self
            .slots
            .iter()
            .position(|slot| slot.row.is_none())
            .ok_or(RecordingError::Capacity("retained capture rows"))?;
        let generation = self
            .last_generation
            .checked_add(1)
            .ok_or(RecordingError::CounterExhausted)?;
        let pins = context
            .arm_retained_bytes()?
            .as_u64()
            .checked_add(context.first_draft_retained_bytes()?.as_u64())
            .ok_or(RecordingError::Capacity(
                "arm and first-draft retention arithmetic",
            ))?;
        if pins > self.limits.pinned_bytes.as_u64() {
            return Err(RecordingError::Capacity("arm and first-draft retention"));
        }
        let prepared = self.backend.prepare_arm(&context, &current, input)?;
        let charge = self
            .backend
            .arm_bytes(&prepared)
            .as_u64()
            .checked_add(self.limits.projection_bytes.as_u64())
            .and_then(|n| n.checked_add(self.limits.receipt_bytes.as_u64()))
            .and_then(|n| n.checked_add(self.limits.pinned_bytes.as_u64()))
            .and_then(|n| n.checked_add(self.limits.preparation_bytes.as_u64()))
            .ok_or(RecordingError::Capacity("capture accounting overflow"))?;
        let charged = self
            .charged
            .checked_add(charge)
            .filter(|n| *n <= self.limits.total_bytes.as_u64())
            .ok_or(RecordingError::Capacity("aggregate capture bytes"))?;
        let capture = CaptureCapability {
            owner: Arc::clone(&self.owner),
            generation,
        };
        let attempt = AttemptCapability {
            capture,
            ordinal: 1,
        };
        let take = self.backend.arm(prepared)?;
        // Everything after accepted arm is movement into already allocated storage.
        self.slots[index] = Slot {
            generation,
            disposed: None,
            row: Some(Row {
                origin,
                arm: context,
                take,
                charge,
                observation: BackendObservation {
                    state: CaptureState::ArmedOrActive,
                    quality: None,
                    sources_quiescent: false,
                    saturated: false,
                },
                version: QualityVersion {
                    ordinal: 1,
                    saturated: false,
                },
                observation_failure: None,
                quality_ack: None,
                attempt: attempt.clone(),
                draft: None,
                prepared: None,
                prepared_quality: None,
                result: None,
                result_ack: false,
                transition: None,
                projection: None,
                tempo_differs: false,
                admission_refused: false,
                scheduling_failure: None,
            }),
        };
        self.last_generation = generation;
        self.charged = charged;
        Ok(attempt)
    }
    pub fn input(
        &mut self,
        capture: &CaptureCapability,
        input: B::Input,
    ) -> Result<B::InputReceipt, RecordingError> {
        let index = self.index(capture)?;
        let take = self.row(index)?.take;
        let receipt = self.backend.consume(take, input)?;
        // The source change already happened. Observation is a separate read;
        // its failure must not discard this receipt and invite duplicate input.
        Ok(receipt)
    }
    /// Authorized in-process enumeration recovers lost Arm responses and capabilities.
    /// It only borrows payload/context; no extra take or snapshot is admitted.
    pub fn enumerate(&mut self) -> Result<Vec<CaptureListing<'_, B>>, RecordingError> {
        for index in 0..self.slots.len() {
            if self.slots[index].row.is_some() {
                self.refresh_for_reply(index)?;
            }
        }
        Ok(self
            .slots
            .iter()
            .filter_map(|slot| slot.row.as_ref())
            .map(|row| CaptureListing {
                capture: row.attempt.capture.clone(),
                attempt: row.attempt.clone(),
                arm: &row.arm,
                status: status(row),
                quality: quality(row),
                admission_refused: row.admission_refused,
                result_binding: row.result.as_ref().map(|result| ResultBinding {
                    attempt: row.attempt.clone(),
                    operation: result.id(),
                }),
                quality_observation_failure: row.observation_failure.as_ref(),
            })
            .collect())
    }
    pub fn current_attempt(
        &self,
        capture: &CaptureCapability,
    ) -> Result<AttemptCapability, RecordingError> {
        Ok(self.row(self.index(capture)?)?.attempt.clone())
    }
}
