//! Voice-scoped multisegment envelope. Segment slots are canonical authoring addresses.
use super::{EnvelopeShaping, EnvelopeTimeScale, InvalidMsegSlot, StepCount};
use crate::controller::BipolarValue;
use crate::quantities::{NormalizedValue, Seconds, SegmentFrames};

/// Fixed slot within the sixteen-address MSEG.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct MsegSlot(u8);

impl MsegSlot {
    pub const fn new(slot: u8) -> Result<Self, InvalidMsegSlot> {
        if slot < 16 {
            Ok(Self(slot))
        } else {
            Err(InvalidMsegSlot(slot))
        }
    }
    fn next(self) -> Option<Self> {
        Self::new(self.0 + 1).ok()
    }
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MsegSegment {
    pub time: Seconds,
    pub level: NormalizedValue,
    pub curve: BipolarValue,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MsegSettings {
    pub segments: [MsegSegment; 16],
    pub active: StepCount,
    pub sustain: MsegSlot,
    pub loop_start: MsegSlot,
    pub loop_end: MsegSlot,
    pub loop_enabled: bool,
    pub time_scale: EnvelopeTimeScale,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MsegState {
    slot: Option<MsegSlot>,
    elapsed: SegmentFrames,
    /// How long the segment lasts and how it bends, from when it began.
    shape: Option<(SegmentFrames, f32)>,
    start: f32,
    value: f32,
    held: bool,
    pub(crate) note_gate: bool,
    pub(crate) previous_trigger: bool,
}

impl MsegState {
    fn begin(&mut self, slot: Option<MsegSlot>) {
        self.slot = slot;
        self.elapsed = SegmentFrames::NONE;
        self.shape = None;
        self.start = self.value;
    }

    pub(crate) fn update_gate(&mut self, gate: bool, trigger: bool, settings: &MsegSettings) {
        if trigger || (gate && !self.held) {
            self.value = 0.0;
            self.begin(Some(MsegSlot(0)));
        } else if self.held
            && !gate
            && settings.sustain.index() < settings.active.as_usize()
            && self
                .slot
                .is_some_and(|slot| slot.index() <= settings.sustain.index())
        {
            self.begin(settings.sustain.next());
        }
        self.held = gate;
    }

    pub(crate) fn sample(&mut self, settings: &MsegSettings, rate: f64) -> f32 {
        // Bound zero-duration chains and zero-duration loops within one frame.
        for _ in 0..=settings.active.as_usize() {
            let Some(slot) = self
                .slot
                .filter(|&slot| slot.index() < settings.active.as_usize())
            else {
                self.slot = None;
                self.value = 0.0;
                break;
            };
            let Some(segment) = settings.segments.get(slot.index()) else {
                break;
            };
            let (frames, curve) = if let Some(shape) = self.shape {
                shape
            } else {
                let (time, scale) = (segment.time.as_f32(), settings.time_scale.as_f32());
                let frames = crate::node::kernels::frames_of_scaled(time, scale, rate);
                (frames, segment.curve.as_f32())
            };
            self.shape = Some((frames, curve));
            let frames = frames.get();
            if frames != 0 && self.elapsed.get() < frames {
                self.elapsed = SegmentFrames::new(self.elapsed.get() + 1);
                let progress = (f64::from(self.elapsed.get()) / f64::from(frames)) as f32;
                let shaped = EnvelopeShaping::shape_progress(progress, curve);
                self.value = self.start + (segment.level.as_f32() - self.start) * shaped;
                break;
            }
            self.value = segment.level.as_f32();
            if self.held && slot == settings.sustain {
                break;
            }
            let looping = self.held
                && settings.loop_enabled
                && slot == settings.loop_end
                && settings.loop_start.index() <= slot.index();
            self.begin(if looping {
                Some(settings.loop_start)
            } else {
                slot.next()
            });
        }
        self.value
    }
}
