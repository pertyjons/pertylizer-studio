//! Records the keys played over a loop, from the worker to the recorder.
//!
//! Core owns capture, pass boundaries and note lengths. This only decides when
//! recording starts and ends, and hands the finished take to the recorder.
use super::sequence::{Input, MidiLane, MidiSlot, PASSES_USED};
use super::take::Part;
use crate::app::phrase::Tone;
use perty_core::midi::MidiNote;
use perty_engine::time::{FrameCount, SampleTime};
use perty_project::{
    authoring::{
        operations::NoteCommitMode,
        recording::{
            LoopNoteArmContext, OwnedLoopNoteProjection, ProjectedLoopSegment, RecordedNoteCount,
            RecordedPassCount, RecordedPassId, RecordingQuantization, SourceInterval,
        },
        revision::ProjectSnapshot,
    },
    automation::SongTick,
    identity::PatternId,
    notes::{ClipTick, NoteVelocity, TickSpan},
};
use perty_render::owned_patch::jobs::JobError;
use perty_render::owned_patch::jobs::{
    CaptureEventDisposition, CaptureSourceEvent, CaptureSourceInitialState, LoopPassIndex,
    LoopRecordConfig, MonitorDispatchOutcome, PatternLoopPlayback, RecordingSourceId,
    SealedLoopTake,
};
use std::collections::BTreeMap;
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};

/// Passes one take can hold. Recording ends by itself after the last one.
pub(in crate::app) const PASSES: usize = 32;

/// The most note segments one take can hold. A key held from the first pass reserves
/// one in every later pass, so this covers full chords.
pub(in crate::app) const TAKE_NOTES: RecordedNoteCount = RecordedNoteCount::new(2048);

type Shared = Arc<Mutex<Option<Finished>>>;

/// A take that has ended.
#[derive(Clone)]
pub(in crate::app) struct Finished {
    /// Some keys were lost. The notes that arrived are whole.
    pub lost: bool,
    pub projection: OwnedLoopNoteProjection,
}

/// The recorder's end. It sees nothing until the worker has let go.
#[must_use]
pub(in crate::app) struct TakeSource(Shared);

impl TakeSource {
    /// The take, once it has ended.
    pub fn finished(&mut self) -> Result<Option<&Finished>, &'static str> {
        let Some(slot) = Arc::get_mut(&mut self.0) else {
            return Ok(None);
        };
        match slot.get_mut() {
            Ok(Some(finished)) => Ok(Some(finished)),
            Ok(None) => Err("Recording ended without a take"),
            Err(_) => Err("Recording failed"),
        }
    }
}

/// The worker's end. Dropping it always tells the UI that recording is over.
pub(in crate::app) struct Handoff {
    shared: Option<Shared>,
    done: pert_ui::UiSender<String>,
    reason: String,
}

pub(in crate::app) fn handoff(done: pert_ui::UiSender<String>) -> (TakeSource, Handoff) {
    let shared = Shared::default();
    let source = TakeSource(shared.clone());
    let handoff = Handoff {
        shared: Some(shared),
        done,
        reason: String::new(),
    };
    (source, handoff)
}

impl Handoff {
    pub(super) fn refuse(mut self, reason: impl std::fmt::Display) {
        self.reason = reason.to_string();
    }

    fn finish(mut self, take: &SealedLoopTake, lost: bool, max_notes: RecordedNoteCount) {
        match take.project(max_notes) {
            Ok(projection) => {
                if let Some(shared) = &self.shared {
                    *shared
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some(Finished { lost, projection });
                }
            }
            Err(error) => self.reason = error.to_string(),
        }
    }
}

impl Drop for Handoff {
    fn drop(&mut self) {
        // The recorder can only read the take once this end is gone.
        drop(self.shared.take());
        match self.done.send(std::mem::take(&mut self.reason)) {
            // Only one take exists at a time, so its single message always fits.
            Ok(()) | Err(pert_ui::SendError::Full(_) | pert_ui::SendError::Closed(_)) => {}
        }
    }
}

/// A request to record, waiting for the loop to sound.
pub(in crate::app) struct Arm {
    pub count_in: bool,
    pub max_notes: RecordedNoteCount,
    pub handoff: Handoff,
}

/// Where the recorded keys come from. One source pairs its keys by pitch, so each MIDI
/// press that is down at the same time as another needs its own.
struct Sources {
    /// The keys of the user interface, and every controller.
    ui: RecordingSourceId,
    midi: BTreeMap<MidiLane, RecordingSourceId>,
}

impl Sources {
    fn bind(
        plan: &mut PatternLoopPlayback,
        held_keys: BTreeSet<(Option<MidiSlot>, MidiNote)>,
        sustain: bool,
    ) -> Result<Self, JobError> {
        let mut midi = BTreeMap::new();
        let mut ui = BTreeSet::new();
        for (slot, key) in held_keys {
            if let Some(slot) = slot {
                midi.insert(slot.lane, bind(plan, BTreeSet::from([key]), false)?);
            } else {
                ui.insert(key);
            }
        }
        let ui = bind(plan, ui, sustain)?;
        Ok(Self { ui, midi })
    }

    fn of(
        &mut self,
        plan: &mut PatternLoopPlayback,
        slot: Option<MidiSlot>,
    ) -> Result<RecordingSourceId, JobError> {
        let Some(slot) = slot else {
            return Ok(self.ui);
        };
        if let Some(source) = self.midi.get(&slot.lane) {
            return Ok(*source);
        }
        let source = bind(plan, BTreeSet::new(), false)?;
        self.midi.insert(slot.lane, source);
        Ok(source)
    }
}

fn bind(
    plan: &mut PatternLoopPlayback,
    held_keys: BTreeSet<MidiNote>,
    sustain: bool,
) -> Result<RecordingSourceId, JobError> {
    plan.bind_recording_source(CaptureSourceInitialState::known(held_keys, sustain))
}

/// Recording on the worker.
pub(super) struct Active {
    sources: Sources,
    max_notes: RecordedNoteCount,
    /// The first loop frame that is recorded.
    origin: FrameCount,
    beat: FrameCount,
    /// Input was lost, so the take is not a complete account of what was played.
    gap: bool,
    handoff: Handoff,
}

/// What the editors and the status line show while recording.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Live {
    pattern: PatternId,
    /// Beats left before recording starts.
    pub count_in: Option<u64>,
    pub pass: u64,
    pub notes: usize,
    segments: Vec<ProjectedLoopSegment>,
    held: Vec<(MidiNote, NoteVelocity, RecordedPassId, ClipTick)>,
}

impl Active {
    pub fn start(
        arm: Arm,
        plan: &mut PatternLoopPlayback,
        base: &ProjectSnapshot,
        pattern: PatternId,
        held_keys: BTreeSet<(Option<MidiSlot>, MidiNote)>,
        sustain: bool,
        // Runs before a refusal is told.
        refused: impl FnOnce(),
    ) -> Option<Self> {
        match Self::prepare(&arm, plan, base, pattern, held_keys, sustain) {
            Ok((sources, origin, beat)) => Some(Self {
                sources,
                max_notes: arm.max_notes,
                origin,
                beat,
                gap: false,
                handoff: arm.handoff,
            }),
            Err(error) => {
                refused();
                arm.handoff.refuse(error);
                None
            }
        }
    }

    fn prepare(
        arm: &Arm,
        plan: &mut PatternLoopPlayback,
        base: &ProjectSnapshot,
        pattern: PatternId,
        held_keys: BTreeSet<(Option<MidiSlot>, MidiNote)>,
        sustain: bool,
    ) -> Result<(Sources, FrameCount, FrameCount), JobError> {
        let refused = |error: &dyn std::fmt::Display| JobError::Preparation(error.to_string());
        let clock = plan.clock();
        let window = clock.window();
        let beat_tick = SongTick::TICKS_PER_QUARTER.min(window.length().as_u64());
        let beat = clock.tick_to_frame(ClipTick::new(beat_tick))?;
        let lead = if arm.count_in {
            let position = clock.producer_position()?;
            count_in(
                clock.loop_frames().as_u64(),
                position.frame_in_pass().as_u64(),
                beat.as_u64(),
            )
        } else {
            FrameCount::ZERO
        };
        // Keys carry the frames already played, so they only wait for this worker's
        // next block. One second is far beyond the longest audio queue.
        let lateness_allowance = FrameCount::new(u64::from(clock.rate().as_u32()));
        let song =
            |tick: ClipTick| SongTick::new(clock.anchor().as_u64().saturating_add(tick.as_u64()));
        // The recorder keeps the armed mode and grid. Capture itself is never snapped.
        let context = LoopNoteArmContext {
            base: base.clone(),
            pattern,
            source: SourceInterval::new(song(window.start()), song(window.end()))
                .map_err(|e| refused(&e))?,
            destination: window.start(),
            mode: NoteCommitMode::Overdub,
            quantization: RecordingQuantization::Off,
            max_passes: RecordedPassCount::try_new(PASSES).map_err(|e| refused(&e))?,
        };
        plan.arm_recording(LoopRecordConfig {
            arm: context,
            max_notes: arm.max_notes,
            lateness_allowance,
            monitor_input: true,
            count_in_frames: lead,
        })?;
        let origin = plan.recording_origin().ok_or(JobError::State)?;
        match Sources::bind(plan, held_keys, sustain) {
            Ok(sources) => Ok((sources, origin, beat)),
            Err(error) => {
                let _unused = plan.disarm_recording()?;
                let _unused = plan.take_sealed_recording();
                Err(error)
            }
        }
    }

    /// How many of the frames from `rendered` come before the recording.
    pub fn counting_in(&self, rendered: FrameCount) -> u64 {
        self.origin.as_u64().saturating_sub(rendered.as_u64())
    }

    /// Records a key and plays it. Returns how playing it went and why the take must end.
    pub fn key(
        &mut self,
        plan: &mut PatternLoopPlayback,
        input: &Input,
    ) -> Result<(Option<MonitorDispatchOutcome>, Option<&'static str>), JobError> {
        let Input {
            midi,
            key,
            velocity,
            at,
        } = *input;
        let source = self.sources.of(plan, midi)?;
        let event = velocity.map_or(CaptureSourceEvent::NoteOff { key }, |velocity| {
            CaptureSourceEvent::NoteOn { key, velocity }
        });
        let stamp = at.unwrap_or_else(|| plan.clock().input_time());
        let outcome = plan.push_channel_input(
            source,
            SampleTime::new(stamp.as_u64()),
            event,
            midi.map(|slot| slot.channel),
        )?;
        let end = match outcome.capture {
            // Nothing before this key was lost, so the take is complete up to here.
            CaptureEventDisposition::RefusedCapacityExhausted => {
                Some("The take is full. Recording stopped")
            }
            CaptureEventDisposition::RefusedLateInput { .. }
            | CaptureEventDisposition::RefusedUnmappableTimestamp
            | CaptureEventDisposition::RefusedOutOfOrder => {
                self.gap = true;
                Some("A key arrived too late. Recording stopped")
            }
            // A release after the last pass. The keys that are held last to the end of it.
            CaptureEventDisposition::RefusedPassLimitReached => {
                if let Some(at) = at {
                    plan.end_recording_passes_before(SampleTime::new(at.as_u64()))?;
                }
                Some(PASSES_USED)
            }
            _ => None,
        };
        Ok((outcome.monitor, end))
    }

    /// Records a pedal or a controller. Returns whether it keeps the take from being applied.
    pub fn control(
        &mut self,
        plan: &mut PatternLoopPlayback,
        event: CaptureSourceEvent,
        at: Option<FrameCount>,
    ) -> Result<bool, JobError> {
        let stamp = at.unwrap_or_else(|| plan.clock().input_time());
        let outcome =
            plan.push_recording_input(self.sources.ui, SampleTime::new(stamp.as_u64()), event)?;
        match outcome.capture {
            CaptureEventDisposition::RefusedUnknownSource => Err(JobError::State),
            CaptureEventDisposition::RefusedUnsupportedData { .. } => Ok(true),
            CaptureEventDisposition::CountInIgnored
            | CaptureEventDisposition::RefusedBeforeWindow => Ok(false),
            _ => Ok(matches!(
                event,
                CaptureSourceEvent::SustainPedal { pressed: true }
            )),
        }
    }

    pub fn lost_input(&mut self) {
        self.gap = true;
    }

    /// Ends the recording and leaves the loop playing.
    pub fn finish(mut self, plan: &mut PatternLoopPlayback, reason: &str) -> Result<(), JobError> {
        self.handoff.reason = reason.to_owned();
        if plan.is_recording_armed() {
            // Every key of the take has arrived now, so the recorder can learn of a wrap
            // that was heard since the last render. Otherwise what follows it is cut off.
            plan.record_consumed_frames(plan.clock().consumed_frames())?;
        }
        if plan.is_recording_armed() {
            let _sealed = plan.disarm_recording()?;
        }
        let Some(take) = plan.take_sealed_recording() else {
            self.handoff.refuse("Recording ended without a take");
            return Ok(());
        };
        self.handoff.finish(&take, self.gap, self.max_notes);
        Ok(())
    }

    pub fn live(
        &self,
        plan: &PatternLoopPlayback,
        pattern: PatternId,
    ) -> Result<Option<Live>, JobError> {
        let Some(preview) = plan.live_recording_preview()? else {
            return Ok(None);
        };
        let consumed = plan.clock().consumed_frames();
        let left = self.origin.as_u64().saturating_sub(consumed.as_u64());
        let attacks = preview.completed_segments.iter().filter(|s| s.attack);
        // A key held over the wrap has its onset among the completed segments.
        let pass = preview.passes.last().map_or(0, |pass| pass.as_u64());
        let fresh = preview
            .held_notes
            .iter()
            .filter(|n| n.start_pass.as_u64() == pass);
        Ok(Some(Live {
            pattern,
            count_in: (left > 0).then(|| left.div_ceil(self.beat.as_u64().max(1))),
            pass,
            notes: attacks.count() + fresh.count(),
            held: preview
                .held_notes
                .iter()
                .map(|n| {
                    let start = ClipTick::new(n.start_tick.as_u64());
                    (n.pitch, n.velocity, n.start_pass, start)
                })
                .collect(),
            segments: preview.completed_segments,
        }))
    }
}

/// Frames until the next loop start that leaves time to get ready, about one bar.
fn count_in(loop_frames: u64, position: u64, beat: u64) -> FrameCount {
    let least = beat.saturating_mul(3);
    let mut lead = loop_frames.saturating_sub(position);
    while loop_frames > 0 && lead < least {
        lead = lead.saturating_add(loop_frames);
    }
    FrameCount::new(lead)
}

/// The parts to draw for some recorded passes. The loop starts at tick zero.
pub(in crate::app) fn parts(
    segments: &[ProjectedLoopSegment],
    latest: Option<u64>,
    shown: impl Fn(RecordedPassId) -> bool,
) -> Vec<Part> {
    segments
        .iter()
        .filter(|s| shown(s.pass))
        .map(|s| Part {
            tone: Tone {
                start: ClipTick::new(s.start.as_u64()),
                length: TickSpan::new(s.end.as_u64().saturating_sub(s.start.as_u64())),
                pitch: s.pitch,
                velocity: s.velocity,
            },
            pass: LoopPassIndex::new(s.pass.as_u64().saturating_sub(1)),
            latest: latest.is_none_or(|pass| s.pass.as_u64() == pass),
            held: false,
            continued: !s.attack,
            recorded: true,
        })
        .collect()
}

impl Live {
    /// The pass being recorded and the one before it.
    pub fn parts(&self, pattern: PatternId, now: Option<ClipTick>) -> Vec<Part> {
        if pattern != self.pattern {
            return Vec::new();
        }
        let mut all = parts(&self.segments, Some(self.pass), |pass| {
            pass.as_u64().saturating_add(1) >= self.pass
        });
        all.extend(self.held.iter().map(|&(pitch, velocity, began, start)| {
            let reached = now.map_or(0, |now| now.as_u64().saturating_sub(start.as_u64()));
            Part {
                tone: Tone {
                    start,
                    length: TickSpan::new(reached.max(1)),
                    pitch,
                    velocity,
                },
                pass: LoopPassIndex::new(self.pass.saturating_sub(1)),
                latest: true,
                held: true,
                continued: began.as_u64() != self.pass,
                recorded: true,
            }
        }));
        all
    }
}

#[cfg(test)]
mod tests;
