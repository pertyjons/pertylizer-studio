//! Finite original PCM with a source-owned cursor. No device clock or project mapping.
mod hot;
use crate::{
    host::{ConnectionGeneration, OutputFormat, audio_input::InputFrame},
    quantities::PreparedBytes,
    recording::CaptureError,
    time::{FrameCount, SampleTime},
};

#[must_use]
pub(super) struct SoftwareSource {
    generation: ConnectionGeneration,
    binding: super::SessionBinding,
    format: OutputFormat,
    first: InputFrame,
    start: SampleTime,
    end: SampleTime,
    cursor: InputFrame,
    samples: Box<[f32]>,
}

// Private, non-cloneable emission. Capture cannot manufacture source sequence.
pub(super) struct SourceSpan<'a> {
    pub(super) binding: super::SessionBinding,
    pub(super) generation: ConnectionGeneration,
    pub(super) format: OutputFormat,
    pub(super) first: InputFrame,
    pub(super) nominal: SampleTime,
    pub(super) frames: FrameCount,
    pub(super) samples: &'a [f32],
}

impl SoftwareSource {
    pub(super) fn checked_end(
        request: super::PcmCaptureRequest,
        frames: FrameCount,
        maximum: FrameCount,
    ) -> Result<SampleTime, super::PcmCaptureError> {
        if frames > maximum {
            return Err(super::PcmCaptureError::FrameBudget);
        }
        let end = request
            .source_at
            .checked_add(frames)
            .map_err(|_| super::PcmCaptureError::Range)?;
        request
            .source_first
            .as_u64()
            .checked_add(frames.as_u64())
            .ok_or(super::PcmCaptureError::Range)?;
        Ok(end)
    }
    #[cfg(test)]
    pub(in crate::recording::pcm) fn corrupt_sample_for_test(&mut self, index: usize, value: f32) {
        if let Some(sample) = self.samples.get_mut(index) {
            *sample = value;
        }
    }
    pub(super) fn prepare(
        binding: super::SessionBinding,
        request: super::PcmCaptureRequest,
        samples: &[f32],
        maximum_frames: FrameCount,
        occupied: PreparedBytes,
        limit: PreparedBytes,
    ) -> Result<Self, super::PcmCaptureError> {
        let format = request.format;
        let first = request.source_first;
        let start = request.source_at;
        let channels = format.layout.channels();
        if samples.is_empty()
            || !samples.len().is_multiple_of(channels)
            || samples.iter().any(|sample| !sample.is_finite())
        {
            return Err(super::PcmCaptureError::SourceShape);
        }
        let frames = FrameCount::new(
            u64::try_from(samples.len() / channels).map_err(|_| CaptureError::LayoutOverflow)?,
        );
        let end = Self::checked_end(request, frames, maximum_frames)?;
        let mut storage = Vec::new();
        super::check_allocation::<f32>(samples.len(), occupied, limit)?;
        storage
            .try_reserve_exact(samples.len())
            .map_err(|_| CaptureError::Allocation)?;
        super::check_allocation::<f32>(storage.capacity(), occupied, limit)?;
        storage.extend_from_slice(samples);
        let generation = crate::host::issue_capture_source_generation()
            .map_err(|_| super::PcmCaptureError::IdentityExhausted)?;
        Ok(Self {
            generation,
            binding,
            format,
            first,
            start,
            end,
            cursor: first,
            samples: storage.into_boxed_slice(),
        })
    }

    pub(super) fn bytes(&self) -> Result<u64, CaptureError> {
        super::array_bytes::<f32>(self.samples.len())
    }
    pub(super) const fn start(&self) -> SampleTime {
        self.start
    }
    pub(super) const fn end(&self) -> SampleTime {
        self.end
    }
}
