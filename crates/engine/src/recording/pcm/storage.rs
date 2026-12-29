//! Sizes of one validated PCM capture request.
use super::*;

pub(super) struct PcmRequestLayout {
    pub(super) samples: usize,
    pub(super) descriptors: usize,
    pub(super) raw_without_source: PreparedBytes,
    pub(super) descriptor_bytes: PreparedBytes,
}
impl PcmRequestLayout {
    pub(super) fn for_request(
        request: PcmCaptureRequest,
        limits: RecordingLimits,
    ) -> Result<Self, PcmCaptureError> {
        let capture = limits.capture().ok_or(CaptureError::MissingConfiguration)?;
        if request.start >= request.end || request.source_at > request.start {
            return Err(PcmCaptureError::Range);
        }
        for at in [request.start, request.end] {
            let distance = at
                .as_u64()
                .checked_sub(request.anchor.time().as_u64())
                .ok_or(PcmCaptureError::Range)?;
            let position = request
                .anchor
                .position()
                .checked_add(FrameCount::new(distance))
                .map_err(|_| PcmCaptureError::Range)?;
            if request.anchor.time_of(position) != Some(at) {
                return Err(PcmCaptureError::Range);
            }
        }
        let selected = request.end.as_u64() - request.start.as_u64();
        if selected > capture.max_audio_capture_frames().as_u64() {
            return Err(PcmCaptureError::FrameBudget);
        }
        let descriptors =
            usize::try_from(request.descriptors.get()).map_err(|_| CaptureError::LayoutOverflow)?;
        let quanta = (request.end.as_u64() - 1) / u64::from(QUANTUM_FRAMES)
            - request.start.as_u64() / u64::from(QUANTUM_FRAMES)
            + 1;
        if u64::from(request.descriptors.get()) < quanta {
            return Err(PcmCaptureError::DescriptorBudget);
        }
        let samples = usize::try_from(selected)
            .ok()
            .and_then(|n| n.checked_mul(request.format.layout.channels()))
            .ok_or(CaptureError::LayoutOverflow)?;
        let fixed =
            u64::try_from(size_of::<PcmStorage>()).map_err(|_| CaptureError::LayoutOverflow)?;
        let descriptor_bytes = array_bytes::<Option<PcmDescriptor>>(descriptors)?;
        let raw_without_source = add_bytes(
            fixed,
            add_bytes(descriptor_bytes, array_bytes::<f32>(samples)?)?,
        )?;
        Ok(Self {
            samples,
            descriptors,
            raw_without_source: PreparedBytes::measured(raw_without_source),
            descriptor_bytes: PreparedBytes::measured(descriptor_bytes),
        })
    }
}
