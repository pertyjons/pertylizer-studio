//! Bounded stereo output callback. The device and queue owners stay on the worker.
use perty_engine::time::FrameCount;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Zero is reserved for silence. Only the cold render owner advances the sequence.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[must_use]
pub(super) struct Generation(u64);

impl Generation {
    pub const FIRST: Self = Self(1);
    pub fn next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub generation: Generation,
    pub stereo: [f32; 2],
}

#[derive(Default)]
pub(super) struct Gate {
    pub(super) request: super::settings::Output,
    pub(super) details: std::sync::Mutex<String>,
    active: AtomicU64,
    period: AtomicU64,
    malformed: AtomicBool,
    observed: AtomicU64,
    failed: AtomicBool,
    // Only the cold worker accesses the diagnostic across queued retriggers.
    reason: std::sync::OnceLock<String>,
    cancelled: std::sync::Arc<AtomicBool>,
    overflow: AtomicBool,
    missing: AtomicU64,
    consumed: AtomicU64,
}

impl Gate {
    pub fn requested(request: super::settings::Output) -> Self {
        Self {
            request,
            ..Self::default()
        }
    }
    // Sequential calibration trials share Stop, but never counters or faults.
    pub(super) fn trial(&self, request: super::settings::Output) -> Self {
        Self {
            request,
            cancelled: self.cancelled.clone(),
            ..Self::default()
        }
    }
    pub fn mute(&self) {
        self.active.store(0, Ordering::Release);
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.mute();
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub fn reason(&self) -> Option<&str> {
        self.reason.get().map(String::as_str).or_else(|| {
            self.malformed
                .load(Ordering::Acquire)
                .then_some("Audio callback size changed. Reopen the output.")
        })
    }

    pub fn record_failure(&self, reason: impl FnOnce() -> String) -> &str {
        self.fault();
        self.reason.get_or_init(reason)
    }

    pub fn fault(&self) {
        self.failed.store(true, Ordering::Release);
        self.mute();
    }

    pub fn overflow(&self) {
        self.overflow.store(true, Ordering::Release);
    }

    pub fn overflowed(&self) -> bool {
        self.overflow.load(Ordering::Acquire)
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub fn start(&self, generation: Generation) {
        self.active.store(generation.0, Ordering::Release);
    }

    pub fn missing(&self) -> FrameCount {
        FrameCount::new(self.missing.load(Ordering::Relaxed))
    }

    /// Frames of the current stream the device has taken, without silence it
    /// played while the queue was empty.
    pub fn consumed(&self) -> FrameCount {
        FrameCount::new(self.consumed.load(Ordering::Acquire))
    }

    /// Counts from zero for a new stream. The previous stream must be closed.
    pub fn rewind(&self) {
        self.consumed.store(0, Ordering::Release);
        self.period.store(0, Ordering::Release);
        self.observed.store(0, Ordering::Release);
    }

    pub fn admit(&self, period: FrameCount) {
        self.period.store(period.as_u64(), Ordering::Release);
    }
    pub fn observed(&self) -> FrameCount {
        FrameCount::new(self.observed.load(Ordering::Acquire))
    }

    /// The pinned ALSA worker always supplies one negotiated stereo period.
    pub fn callback(&self, samples: &mut [f32], pop: impl FnMut() -> Option<Frame>) {
        let period = self.period.load(Ordering::Acquire);
        if period == 0 || self.failed() || self.cancelled() {
            samples.fill(0.);
            return;
        }
        if u64::try_from(samples.len()).ok() != period.checked_mul(2) {
            samples.fill(0.);
            self.malformed.store(true, Ordering::Release);
            self.fault();
            return;
        }
        self.observed.store(period, Ordering::Release);
        self.fill(samples, pop);
    }

    /// The caller supplies a nonblocking, allocation-free pop. Preserve
    /// preload until start. Each stream has its own queue.
    pub fn fill(&self, samples: &mut [f32], mut pop: impl FnMut() -> Option<Frame>) {
        let active = self.active.load(Ordering::Acquire);
        let streaming = active != 0 && !self.failed() && !self.cancelled();
        let mut missing = 0;
        let mut consumed = 0;
        samples.fill(0.);
        if !streaming {
            return;
        }
        let gain = perty_core::units::Gain::new(0.125).unwrap_or(perty_core::units::Gain::SILENT);
        for stereo in samples.as_chunks_mut::<2>().0 {
            let frame = pop();
            let Some(frame) = frame else {
                missing += 1;
                continue;
            };
            consumed += u64::from(frame.generation.0 == active);
            let [left, right] = frame.stereo;
            if frame.generation.0 == active && left.is_finite() && right.is_finite() {
                // Leave headroom for preview and bound even an overloaded patch.
                stereo[0] = (left * gain.as_f32()).clamp(-1., 1.);
                stereo[1] = (right * gain.as_f32()).clamp(-1., 1.);
            }
        }
        self.consumed.fetch_add(consumed, Ordering::Release);
        if self.failed() || self.cancelled() || self.active.load(Ordering::Acquire) != active {
            samples.fill(0.);
        } else if missing != 0 {
            self.missing.fetch_add(missing, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests;
