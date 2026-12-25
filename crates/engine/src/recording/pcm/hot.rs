//! Borrowed, bounded staging and successful-quantum publication. No owner is dropped.
use super::{
    PcmCaptureStatus, PcmDescriptor, PcmFault, PcmFaultReason, PcmStorage, PreparedPcmCapture,
    SessionBinding,
};
use crate::{
    host::session::{PlaybackState, SessionCommandId},
    time::{FrameCount, SampleTime},
};

impl PcmStorage {
    pub(crate) fn interrupt(&mut self, at: SampleTime, reason: PcmFaultReason) {
        if matches!(
            self.status,
            PcmCaptureStatus::Armed | PcmCaptureStatus::Capturing
        ) {
            self.status = PcmCaptureStatus::Interrupted(PcmFault { at, reason });
        }
    }
    pub(crate) fn stage(
        &mut self,
        binding: SessionBinding,
        at: SampleTime,
        state: PlaybackState,
        transition: Option<SessionCommandId>,
    ) {
        // A foreign session cannot change another owner's status or source cursor.
        if binding.family != self.binding.family
            || !matches!(
                self.status,
                PcmCaptureStatus::Armed | PcmCaptureStatus::Capturing
            )
        {
            return;
        }
        if binding != self.binding {
            self.interrupt(at, PcmFaultReason::Binding);
            return;
        }
        if let Err(reason) = self.stage_inner(at, state, transition) {
            self.interrupt(at, reason);
        }
    }
    fn stage_inner(
        &mut self,
        at: SampleTime,
        state: PlaybackState,
        transition: Option<SessionCommandId>,
    ) -> Result<(), PcmFaultReason> {
        let stop = at
            .checked_advance_quantum()
            .map_err(|_| PcmFaultReason::Range)?;
        let begin = at.max(self.window.start());
        let end = stop.min(self.window.end());
        if begin >= end {
            if at >= self.window.end() {
                return Err(PcmFaultReason::SourceGap);
            }
            // Advance the independent source even before the selected subrange.
            let _span = self.source.emit(at)?;
            return Ok(());
        }
        if state != PlaybackState::Playing(self.anchor)
            || (self.published != 0 && self.transition != transition)
        {
            return Err(PcmFaultReason::Transport);
        }
        if self.pending.is_some() {
            return Err(PcmFaultReason::SourceGap);
        }
        let channels = self.source.format().layout.channels();
        let retained_frames =
            u64::try_from(self.samples / channels).map_err(|_| PcmFaultReason::Range)?;
        let expected = self
            .window
            .start()
            .checked_add(FrameCount::new(retained_frames))
            .map_err(|_| PcmFaultReason::Range)?;
        if begin != expected {
            return Err(PcmFaultReason::SourceGap);
        }
        if self.descriptors.get(self.published).is_none() {
            return Err(PcmFaultReason::DescriptorBudget);
        }
        let generation = self.source.generation();
        let format = self.source.format();
        let first = self.source.frame_at(begin).ok_or(PcmFaultReason::Range)?;
        let span = self.source.emit(at)?.ok_or(PcmFaultReason::SourceGap)?;
        let skip = begin
            .as_u64()
            .checked_sub(span.nominal.as_u64())
            .ok_or(PcmFaultReason::SourceGap)?;
        let frames = FrameCount::new(end.as_u64() - begin.as_u64());
        if span.binding != self.binding
            || span.generation != generation
            || span.format != format
            || span.first.as_u64().checked_add(skip) != Some(first.as_u64())
            || skip
                .checked_add(frames.as_u64())
                .is_none_or(|n| n > span.frames.as_u64())
        {
            return Err(PcmFaultReason::SourceGap);
        }
        let offset = usize::try_from(skip)
            .ok()
            .and_then(|n| n.checked_mul(channels))
            .ok_or(PcmFaultReason::Range)?;
        let n = usize::try_from(frames.as_u64())
            .ok()
            .and_then(|n| n.checked_mul(channels))
            .ok_or(PcmFaultReason::Range)?;
        let source_end = offset.checked_add(n).ok_or(PcmFaultReason::Range)?;
        let samples = span
            .samples
            .get(offset..source_end)
            .ok_or(PcmFaultReason::SourceShape)?;
        for sample in samples {
            if !sample.is_finite() {
                return Err(PcmFaultReason::SourceShape);
            }
        }
        let target_end = self.samples.checked_add(n).ok_or(PcmFaultReason::Range)?;
        let target = self
            .slab
            .get_mut(self.samples..target_end)
            .ok_or(PcmFaultReason::SourceShape)?;
        target.copy_from_slice(samples);
        self.pending = Some(PcmDescriptor {
            generation: span.generation,
            first,
            nominal: begin,
            frames,
            epoch: span.binding.epoch,
            format: span.format,
        });
        self.transition = transition;
        self.status = PcmCaptureStatus::Capturing;
        Ok(())
    }
    pub(crate) fn publish_quantum(&mut self, begin: SampleTime, observed: SampleTime) {
        if !matches!(
            self.status,
            PcmCaptureStatus::Armed | PcmCaptureStatus::Capturing
        ) {
            return;
        }
        if begin.checked_advance_quantum() != Ok(observed) {
            self.interrupt(begin, PcmFaultReason::Range);
            return;
        }
        let Some(pending) = self.pending else {
            return;
        };
        // Staging checked these extents and retained exclusive mutable custody.
        // All checks precede the fixed-size publication; nothing can fail after it.
        let Some(n) = usize::try_from(pending.frames.as_u64())
            .ok()
            .and_then(|n| n.checked_mul(pending.format.layout.channels()))
        else {
            self.interrupt(begin, PcmFaultReason::Range);
            return;
        };
        let Some(samples) = self
            .samples
            .checked_add(n)
            .filter(|n| *n <= self.slab.len())
        else {
            self.interrupt(begin, PcmFaultReason::Range);
            return;
        };
        let complete = pending.nominal.checked_add(pending.frames) == Ok(self.window.end());
        let Some(slot) = self.descriptors.get_mut(self.published) else {
            self.interrupt(begin, PcmFaultReason::DescriptorBudget);
            return;
        };
        *slot = Some(pending);
        self.samples = samples;
        self.published += 1;
        self.pending = None;
        if complete {
            self.status = PcmCaptureStatus::Complete;
        }
    }
}

impl PreparedPcmCapture {
    pub(crate) fn interrupt(&mut self, at: SampleTime, reason: PcmFaultReason) {
        self.storage.interrupt(at, reason);
    }
    pub(crate) fn stage(
        &mut self,
        binding: SessionBinding,
        at: SampleTime,
        state: PlaybackState,
        transition: Option<SessionCommandId>,
    ) {
        self.storage.stage(binding, at, state, transition);
    }
    pub(crate) fn publish_quantum(&mut self, begin: SampleTime, observed: SampleTime) {
        self.storage.publish_quantum(begin, observed);
    }
}
