//! Acknowledge results and capture quality.
use super::*;

impl<P, B: CaptureBackend> RecordingOwner<P, B> {
    pub fn result_acknowledgement(
        &self,
        binding: &ResultBinding,
    ) -> Result<AcknowledgementStatus, RecordingError> {
        let row = self.row(self.index(binding.attempt.capture())?)?;
        if row.transition.as_ref() == Some(binding) {
            return Ok(AcknowledgementStatus::Acknowledged);
        }
        if row.attempt != binding.attempt {
            return Ok(AcknowledgementStatus::Expired);
        }
        if row.result.as_ref().map(OperationResult::id) != Some(binding.operation) {
            return Err(RecordingError::Acknowledgement);
        }
        Ok(if row.result_ack {
            AcknowledgementStatus::Acknowledged
        } else {
            AcknowledgementStatus::NotAcknowledged
        })
    }
    pub fn acknowledge_result(
        &mut self,
        binding: &ResultBinding,
    ) -> Result<AcknowledgementStatus, RecordingError> {
        let status = self.result_acknowledgement(binding)?;
        if status == AcknowledgementStatus::Expired {
            return Ok(status);
        }
        let index = self.index(binding.attempt.capture())?;
        let row = self.row_mut(index)?;
        if row.attempt == binding.attempt {
            row.result_ack = true;
        }
        Ok(AcknowledgementStatus::Acknowledged)
    }
    pub fn acknowledge_quality(
        &mut self,
        capture: &CaptureCapability,
        version: QualityVersion,
    ) -> Result<AcknowledgementStatus, RecordingError> {
        let index = self.index(capture)?;
        self.refresh(index)?;
        let row = self.row_mut(index)?;
        if row.version != version {
            return Err(RecordingError::Acknowledgement);
        }
        if (version.saturated || row.observation.saturated) && !row.observation.sources_quiescent {
            return Err(RecordingError::Unresolved);
        }
        row.quality_ack = Some(version);
        Ok(AcknowledgementStatus::Acknowledged)
    }
    pub fn quality_acknowledgement(
        &mut self,
        capture: &CaptureCapability,
        version: QualityVersion,
    ) -> Result<AcknowledgementStatus, RecordingError> {
        let index = self.index(capture)?;
        self.refresh(index)?;
        let row = self.row(index)?;
        Ok(
            if row.quality_ack == Some(version) && row.version == version {
                AcknowledgementStatus::Acknowledged
            } else {
                AcknowledgementStatus::NotAcknowledged
            },
        )
    }
}
