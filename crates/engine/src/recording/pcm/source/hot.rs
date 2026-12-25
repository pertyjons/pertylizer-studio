//! Source emissions advance independently of capture publication.
use super::{SoftwareSource, SourceSpan};
use crate::{
    host::{ConnectionGeneration, OutputFormat, audio_input::InputFrame},
    time::{FrameCount, SampleTime},
};

impl SoftwareSource {
    pub(in crate::recording::pcm) const fn format(&self) -> OutputFormat {
        self.format
    }
    pub(in crate::recording::pcm) const fn generation(&self) -> ConnectionGeneration {
        self.generation
    }
    pub(in crate::recording::pcm) fn frame_at(&self, at: SampleTime) -> Option<InputFrame> {
        if at < self.start || at > self.end {
            return None;
        }
        self.first
            .as_u64()
            .checked_add(at.as_u64().checked_sub(self.start.as_u64())?)
            .map(InputFrame::new)
    }

    pub(in crate::recording::pcm) fn emit(
        &mut self,
        quantum: SampleTime,
    ) -> Result<Option<SourceSpan<'_>>, super::super::PcmFaultReason> {
        let begin = quantum.max(self.start);
        let end = quantum
            .checked_advance_quantum()
            .map_err(|_| super::super::PcmFaultReason::Range)?
            .min(self.end);
        if begin >= end {
            return Ok(None);
        }
        let first = self
            .frame_at(begin)
            .ok_or(super::super::PcmFaultReason::Range)?;
        if first != self.cursor {
            return Err(super::super::PcmFaultReason::SourceGap);
        }
        let frames = FrameCount::new(end.as_u64() - begin.as_u64());
        let next = first
            .as_u64()
            .checked_add(frames.as_u64())
            .ok_or(super::super::PcmFaultReason::Range)?;
        let channels = self.format.layout.channels();
        let offset = usize::try_from(begin.as_u64() - self.start.as_u64())
            .ok()
            .and_then(|n| n.checked_mul(channels))
            .ok_or(super::super::PcmFaultReason::Range)?;
        let length = usize::try_from(frames.as_u64())
            .ok()
            .and_then(|n| n.checked_mul(channels))
            .ok_or(super::super::PcmFaultReason::Range)?;
        let stop = offset
            .checked_add(length)
            .ok_or(super::super::PcmFaultReason::Range)?;
        let samples = self
            .samples
            .get(offset..stop)
            .ok_or(super::super::PcmFaultReason::SourceShape)?;
        self.cursor = InputFrame::new(next);
        Ok(Some(SourceSpan {
            binding: self.binding,
            generation: self.generation,
            format: self.format,
            first,
            nominal: begin,
            frames,
            samples,
        }))
    }
}
