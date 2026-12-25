//! Finite exact-input loop capture on a cold producer thread. No device callback
//! enters this owner. The single non-cloneable producer must retire before the
//! application can observe a terminal outcome, project or discard the raw log.
use perty_core::DeviceSampleRate;
use perty_engine::{
    host::ConnectionGeneration,
    profile::{CaptureLimits, CaptureLimitsInput, RecordingLimits as EngineLimits},
    quantities::{
        CapturePassCount, CaptureResultCount, CaptureSourceCount, ChannelLayout, EventCount,
        HeldNoteCount, PreparedBytes, ProjectionTickCount, TrackedInputNoteCount,
    },
    recording::{
        CaptureOutcome,
        notes::{
            AuditionTrace, CaptureMode, CaptureQuantization, CaptureStamp, ControllerSnapshot,
            FixtureRevision, FixtureTargetId, Midi1Input, PublicationReceipt,
            loop_capture::{LoopCaptureSession, LoopNoteArmInput},
        },
    },
    render::AudioBlockMut,
    time::{FrameCount, SampleTime},
};
use perty_project::{
    authoring::{operations::NoteCommitMode, recording::*},
    identity::InstrumentId,
};
use perty_render::owned_patch::jobs::loop_take::{prepare_capture_stream, project_loop_capture};
use std::sync::{Arc, Mutex};

const RAW: u64 = 16 << 20;
const JOURNAL: u64 = 1 << 20;
const LOOP_STORAGE: u64 = 32 << 20;
fn failure(error: impl std::fmt::Display) -> BackendError {
    BackendError::Message(error.to_string())
}

struct Capture {
    session: LoopCaptureSession,
    generation: ConnectionGeneration,
    terminal: Option<LoopSourceProgress>,
    charge: RecordingBytes,
}
struct Source {
    instrument: InstrumentId,
    rate: DeviceSampleRate,
    prepared: Option<Box<Capture>>,
    shared: Arc<Mutex<Option<Box<Capture>>>>,
}

/// Exact, zero-lateness software source for cold loop rehearsals. Input is
/// supplied in publication order; no wall-clock or hardware timing is inferred.
#[must_use]
pub(super) struct ExactLoopProducer(Arc<Mutex<Option<Box<Capture>>>>);

pub(super) fn exact_loop_source(
    instrument: InstrumentId,
    rate: DeviceSampleRate,
) -> (Box<dyn NativeLoopSource>, ExactLoopProducer) {
    let shared = Arc::new(Mutex::new(None));
    let source = Source {
        instrument,
        rate,
        prepared: None,
        shared: Arc::clone(&shared),
    };
    (Box::new(source), ExactLoopProducer(shared))
}

fn prepare(
    arm: &LoopNoteArmContext,
    instrument: InstrumentId,
    rate: DeviceSampleRate,
) -> Result<Capture, BackendError> {
    let (stream, tempo, interval) = prepare_capture_stream(
        arm,
        instrument,
        rate,
        PreparedBytes::limit(LOOP_STORAGE).map_err(failure)?,
    )?;
    // RAW covers the inline session and its projection scratch. Charge the
    // renderer, both plan views, routing, minter and publication arrays too.
    let shared = std::alloc::Layout::new::<[std::sync::atomic::AtomicUsize; 2]>()
        .extend(std::alloc::Layout::new::<Mutex<Option<Box<Capture>>>>())
        .map_err(failure)?
        .0
        .pad_to_align();
    let headers =
        size_of::<Source>() + size_of::<Capture>() + shared.size() + size_of::<ExactLoopProducer>();
    let charge = stream
        .retained_backing_bound()
        .map_err(failure)?
        .get()
        .checked_add(RAW + JOURNAL)
        .and_then(|bytes| bytes.checked_add(u64::try_from(headers).ok()?))
        .map(RecordingBytes::new)
        .ok_or(BackendError::State("Loop storage overflow"))?;
    let passes = u32::try_from(arm.max_passes.get()).map_err(failure)?;
    let capture = CaptureLimits::new(CaptureLimitsInput {
        max_tracked_input_notes: TrackedInputNoteCount::limit(128).map_err(failure)?,
        max_capture_sources: CaptureSourceCount::limit(1).map_err(failure)?,
        max_capture_passes: CapturePassCount::limit(passes).map_err(failure)?,
        max_pending_capture_results: CaptureResultCount::limit(1).map_err(failure)?,
        max_capture_bytes: PreparedBytes::limit(RAW).map_err(failure)?,
        max_audio_capture_frames: FrameCount::new(1),
        max_projection_ticks: ProjectionTickCount::limit(1_048_576).map_err(failure)?,
        capture_lateness_allowance: FrameCount::ZERO,
    })
    .map_err(failure)?;
    let storage = EngineLimits::new(
        HeldNoteCount::limit(128).map_err(failure)?,
        EventCount::limit(4096).map_err(failure)?,
    )
    .map_err(failure)?
    .with_capture(capture)
    .map_err(failure)?;
    let mut session = LoopCaptureSession::prepare(
        stream,
        storage,
        PreparedBytes::limit(JOURNAL).map_err(failure)?,
    )
    .map_err(failure)?;
    let generation = session
        .bind_source(ControllerSnapshot::neutral())
        .map_err(failure)?;
    let input = LoopNoteArmInput {
        target: FixtureTargetId::new(arm.pattern.as_u64()).map_err(failure)?,
        expected_revision: FixtureRevision::new(arm.base.revision().ordinal().as_u64()),
        interval,
        tempo,
        mode: match arm.mode {
            NoteCommitMode::Overdub => CaptureMode::Overdub,
            NoteCommitMode::Replace => CaptureMode::Replace,
        },
        // Only Application may snap the joined unrolled note.
        quantization: CaptureQuantization::Off,
    };
    let _ticket = session.arm(input, &[generation]).map_err(failure)?;
    session
        .fence(
            generation,
            SampleTime::ZERO,
            session.source_sequence(generation).map_err(failure)?,
        )
        .map_err(failure)?;
    session.start().map_err(failure)?;
    Ok(Capture {
        session,
        generation,
        terminal: None,
        charge,
    })
}

impl ExactLoopProducer {
    fn access<T>(
        &mut self,
        work: impl FnOnce(&mut Capture) -> Result<T, BackendError>,
    ) -> Result<T, BackendError> {
        let mut slot = self
            .0
            .lock()
            .map_err(|_| BackendError::State("Loop producer poisoned"))?;
        let capture = slot
            .as_mut()
            .ok_or(BackendError::State("Loop source is not armed"))?;
        if capture.terminal.is_some() {
            return Err(BackendError::State("Loop producer retired"));
        }
        let result = work(capture);
        if result.is_err() {
            capture.terminal = Some(LoopSourceProgress::Failed("Loop producer operation failed"));
        }
        result
    }

    pub fn publish(
        &mut self,
        at: SampleTime,
        input: Midi1Input,
    ) -> Result<PublicationReceipt, BackendError> {
        self.access(|c| {
            let stamp =
                CaptureStamp::exact_fixture(c.session.initial().epoch, at, at).map_err(failure)?;
            c.session
                .publish(c.generation, stamp, input, AuditionTrace::NotOffered)
                .map_err(failure)
        })
    }

    /// Render a stereo block. The input owner must explicitly cover the last
    /// rendered frame with a publication fence before sealing.
    pub fn render(&mut self, stereo: &mut [f32]) -> Result<(), BackendError> {
        self.access(|c| {
            let frames = stereo.len() / 2;
            let block =
                AudioBlockMut::new(stereo, frames, ChannelLayout::Stereo).map_err(failure)?;
            c.session.render(block).map_err(failure)
        })
    }

    pub fn fence(&mut self, frontier: SampleTime) -> Result<(), BackendError> {
        self.access(|c| {
            let through = c.session.source_sequence(c.generation).map_err(failure)?;
            c.session
                .fence(c.generation, frontier, through)
                .map_err(failure)
        })
    }

    pub fn finish(mut self) -> Result<CaptureState, BackendError> {
        self.access(|c| {
            use perty_engine::looping::journal::LoopJournalEndReason;
            match c.session.finish_observation().reason {
                // access already retires a failed render. Guard against a
                // deferred fault too if the journal ever reports one here.
                LoopJournalEndReason::RenderFault(fault) => return Err(failure(fault)),
                // Reaching the armed pass limit is a normal finite endpoint.
                // Finalization still checks input fences and sticky quality.
                LoopJournalEndReason::Finished | LoopJournalEndReason::PassLimit => {}
            }
            c.session.finalize().map_err(failure)?;
            let state = match c.session.result().map_err(failure)?.effective_outcome() {
                CaptureOutcome::Complete => CaptureState::Complete,
                CaptureOutcome::Partial => CaptureState::Partial,
                CaptureOutcome::Interrupted => CaptureState::Interrupted,
            };
            c.terminal = Some(LoopSourceProgress::State(state));
            Ok(state)
        })
    }
}

impl NativeLoopSource for Source {
    fn prepare(&mut self, arm: &LoopNoteArmContext) -> Result<(), BackendError> {
        self.prepared = Some(Box::new(prepare(arm, self.instrument, self.rate)?));
        Ok(())
    }
    fn reserved_bytes(&self) -> RecordingBytes {
        self.prepared
            .as_ref()
            .map_or(RecordingBytes::new(u64::MAX), |c| c.charge)
    }
    fn activate(&mut self) -> Result<(), BackendError> {
        let mut slot = self
            .shared
            .lock()
            .map_err(|_| BackendError::State("Loop producer poisoned"))?;
        if slot.is_some() || self.prepared.is_none() {
            return Err(BackendError::State("Invalid loop source activation"));
        }
        *slot = self.prepared.take();
        Ok(())
    }
    fn poll(&mut self) -> Result<LoopSourceProgress, BackendError> {
        let Some(slot) = Arc::get_mut(&mut self.shared) else {
            return Ok(LoopSourceProgress::State(CaptureState::ArmedOrActive));
        };
        Ok(match slot.get_mut() {
            Err(_) => LoopSourceProgress::Failed("Loop producer poisoned"),
            Ok(None) => LoopSourceProgress::Failed("Loop source was never activated"),
            Ok(Some(capture)) => match capture.terminal {
                Some(progress) => progress,
                None => LoopSourceProgress::Failed("Loop producer dropped before finish"),
            },
        })
    }
    fn project(
        &mut self,
        limits: RecordingLimits,
    ) -> Result<OwnedLoopNoteProjection, BackendError> {
        let c = Arc::get_mut(&mut self.shared)
            .and_then(|s| s.get_mut().ok())
            .and_then(Option::as_mut)
            .ok_or(BackendError::State("Loop input is not quiescent"))?;
        if c.terminal != Some(LoopSourceProgress::State(CaptureState::Complete)) {
            return Err(BackendError::State("Incomplete loop"));
        }
        project_loop_capture(&mut c.session, limits)
    }
}
