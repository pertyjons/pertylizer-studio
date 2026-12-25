//! Cold exact-software source admission into the serial owning renderer.
mod hot;
#[cfg(test)]
mod tests;
use super::{SessionAudio, SessionControl};
use crate::{
    profile::RecordingLimits,
    recording::pcm::{
        PcmCaptureError, PcmCaptureRequest, PcmProjectionInput, PreparedPcmCapture, SessionBinding,
    },
};

pub(in crate::host) struct PcmRender<'a> {
    pub(in crate::host) capture: &'a mut PreparedPcmCapture,
    pub(in crate::host) binding: SessionBinding,
}

impl SessionControl {
    /// Includes prepared, attached and cold-removed owners until their actual drop.
    pub fn pcm_capture_usage(
        &self,
    ) -> Result<Option<crate::recording::pcm::PcmCustodyUsage>, PcmCaptureError> {
        self.pcm_custody
            .as_ref()
            .map(|custody| custody.usage())
            .transpose()
    }
    /// Prepare immutable original PCM against this actual session capability.
    /// This supplies neither an Application tempo map nor device-clock mapping.
    pub fn prepare_pcm_capture(
        &mut self,
        request: PcmCaptureRequest,
        original: &[f32],
        limits: RecordingLimits,
    ) -> Result<PreparedPcmCapture, PcmCaptureError> {
        self.prepare_pcm_capture_with(request, original, None, limits)
    }
    /// Retain a mathematical map before source emission. The Application host
    /// must derive it from its actual immutable compilation/activation source.
    pub fn prepare_projected_pcm_capture(
        &mut self,
        request: PcmCaptureRequest,
        original: &[f32],
        projection: PcmProjectionInput,
        limits: RecordingLimits,
    ) -> Result<PreparedPcmCapture, PcmCaptureError> {
        self.prepare_pcm_capture_with(request, original, Some(projection), limits)
    }
    fn prepare_pcm_capture_with(
        &mut self,
        request: PcmCaptureRequest,
        original: &[f32],
        projection: Option<PcmProjectionInput>,
        limits: RecordingLimits,
    ) -> Result<PreparedPcmCapture, PcmCaptureError> {
        if self.closed || self.has_replacements() {
            return Err(PcmCaptureError::Closed);
        }
        if request.format.rate != self.plan().sample_rate() {
            return Err(PcmCaptureError::Rate);
        }
        let binding = SessionBinding {
            family: self.family,
            generation: self.origin.generation,
            epoch: self.origin.epoch,
            plan: self.origin.plan,
            table: self.origin.table,
        };
        if self.pcm_custody.is_none() {
            self.pcm_custody = Some(crate::recording::pcm::PcmCustody::new(limits)?);
        }
        self.pcm_custody
            .as_ref()
            .ok_or(PcmCaptureError::Custody)?
            .prepare(binding, request, original, projection, limits)
    }
}
impl SessionAudio {
    /// Cold only, with serial callback ownership or a separately proven worker fence.
    /// A refused owner is returned intact, including all original and capture bytes.
    pub fn attach_pcm_capture(
        &mut self,
        capture: PreparedPcmCapture,
    ) -> Result<(), (PreparedPcmCapture, PcmCaptureError)> {
        let binding = self.pcm_binding();
        let error = if capture.binding().family != binding.family {
            Some(PcmCaptureError::Foreign)
        } else if capture.binding() != binding {
            Some(PcmCaptureError::Binding)
        } else if self.pcm.is_some() {
            Some(PcmCaptureError::Retained)
        } else if self.runtime.closed || self.fault.is_some() || self.running_transition {
            Some(PcmCaptureError::Closed)
        } else if capture.source_start() < self.clock() {
            Some(PcmCaptureError::MissedStart)
        } else {
            None
        };
        if let Some(error) = error {
            return Err((capture, error));
        }
        self.pcm = Some(capture);
        Ok(())
    }
    pub fn pcm_capture(&self) -> Option<&PreparedPcmCapture> {
        self.pcm.as_ref()
    }
    /// Explicit cold removal; collection of commands or plan replacements never
    /// implicitly releases this owner. An active removal is an explicit cancellation.
    pub fn take_pcm_capture(&mut self) -> Option<PreparedPcmCapture> {
        self.interrupt_pcm(crate::recording::pcm::PcmFaultReason::Closed);
        self.pcm.take()
    }
}
