//! Reduced two-source custody model with one local raw-input/recorder bridge probe.

use ringbuf::traits::{Consumer, Producer};
use std::collections::VecDeque;

use super::{
    EventPayload, MixedCollection, MixedCollectionEnd, MixedIngressCommandId, MixedIngressOriginId,
    MixedIngressOutcome, MixedIngressRequest, MixedIngressResult, MixedIngressResultCollectError,
    MixedIngressSubmitError, MixedOneShotControl, MixedOneShotRenderError, history_tests,
    occurrence::{
        LiveOccurrenceId, MixedHandleRefused, MixedOnsetSubmitError, MixedPanicSubmitError,
        MixedPedalSubmitError, MixedReleaseSubmitError, MixedRetireCause, MixedRetired,
    },
};
use crate::identity::NoteIdentity;
use crate::ingress::{ExhaustedResource, IngressRefused};
use crate::quantities::MidiChannel;
use crate::{
    host::{
        ConnectionGeneration, EndpointId,
        input::{
            InputCapacity, InputCaptureSession, InputError, InputEventId, InputLimits,
            InputObservation, InputOutcome, InputRate, InputReceipt, InputTick, InputTickSpan,
            SimulatedInputClock, SimulatedNoteInput,
        },
        session::{
            LoopRecordingSession, SessionCommand, SessionCommandCapacity, SessionLimits,
            SessionSourceCapacity, SessionSourceLimits, SessionSourceOutcome,
        },
    },
    profile::{CaptureLimits, CaptureLimitsInput, RecordingLimits},
    quantities::{
        CapturePassCount, CaptureResultCount, CaptureSourceCount, Cents, ChannelLayout, EventCount,
        HeldNoteCount, MidiNote, PreparedBytes, ProjectionTickCount, SampleRate,
        TrackedInputNoteCount, Velocity,
    },
    recording::CaptureOutcome,
    recording::notes::{
        AuditionTrace, CaptureDisposition, CaptureMode, CaptureQuantization, CaptureStamp,
        ControllerSnapshot, FixtureRevision, FixtureTargetId, Midi1Event, Midi1Input,
        MusicalInterval, NoteArmContext, NoteArmInput, SimulatedNoteRecorder,
        loop_capture::{LoopCaptureSession, tests as loop_test_support},
    },
    render::{AudioBlockMut, NoteEdge},
    tempo::{Bpm, MusicalTick, TempoMap},
    time::{FrameCount, PlanPosition, SampleTime, StreamAnchor, StreamEpoch, issue_epoch},
};

mod faults;
mod forged_results;
mod ingress_results;
mod merger;
mod model;
use model::*;
mod raw_credit;
use raw_credit::*;
mod refused_onsets;
mod retries;
mod types;
use types::*;

fn input(status: u8, key: u8, velocity: u8) -> Midi1Input {
    Midi1Input::from_bytes([status, key, velocity]).expect("valid test MIDI")
}

fn limits(count: usize) -> Counts {
    Counts {
        tracker: count,
        ingress: count,
        results: count,
        ledger: count,
    }
}

fn bridge_recorder_limits() -> RecordingLimits {
    RecordingLimits::new(
        HeldNoteCount::limit(4).unwrap(),
        EventCount::limit(16).unwrap(),
    )
    .unwrap()
    .with_capture(
        CaptureLimits::new(CaptureLimitsInput {
            max_tracked_input_notes: TrackedInputNoteCount::limit(6).unwrap(),
            max_capture_sources: CaptureSourceCount::limit(2).unwrap(),
            max_capture_passes: CapturePassCount::limit(4).unwrap(),
            max_pending_capture_results: CaptureResultCount::limit(1).unwrap(),
            max_capture_bytes: PreparedBytes::limit(1_048_576).unwrap(),
            max_audio_capture_frames: FrameCount::new(1),
            max_projection_ticks: ProjectionTickCount::limit(100).unwrap(),
            capture_lateness_allowance: FrameCount::ZERO,
        })
        .unwrap(),
    )
    .unwrap()
}

fn bridge_raw_input(
    epoch: StreamEpoch,
    source: usize,
) -> (SimulatedNoteInput, ConnectionGeneration) {
    let (mut raw, generation) = bridge_ready_input(epoch, source);
    raw.start(generation).unwrap();
    (raw, generation)
}

fn bridge_ready_input(
    epoch: StreamEpoch,
    source: usize,
) -> (SimulatedNoteInput, ConnectionGeneration) {
    bridge_ready_input_with_rate(
        epoch,
        source,
        InputRate::new(FrameCount::new(1), InputTickSpan::new(1)).unwrap(),
    )
}

fn bridge_ready_input_with_rate(
    epoch: StreamEpoch,
    source: usize,
    rate: InputRate,
) -> (SimulatedNoteInput, ConnectionGeneration) {
    bridge_ready_input_with_limits(epoch, source, rate, InputCapacity::new(8).unwrap())
}

fn bridge_ready_input_with_limits(
    epoch: StreamEpoch,
    source: usize,
    rate: InputRate,
    cells: InputCapacity,
) -> (SimulatedNoteInput, ConnectionGeneration) {
    let mut raw = SimulatedNoteInput::new(
        EndpointId::new(format!("bridge-{source}")).unwrap(),
        InputLimits {
            cells,
            bytes: PreparedBytes::measured(65_536),
        },
    )
    .unwrap();
    let generation = raw.begin().unwrap();
    raw.prepare(
        generation,
        SimulatedInputClock::new(
            epoch,
            SampleTime::ZERO,
            InputTick::new(0),
            rate,
            InputTickSpan::new(0),
        ),
    )
    .unwrap();
    (raw, generation)
}

pub(super) fn bridge_serial_owner(stop: u64) -> (InputCaptureSession, [ConnectionGeneration; 2]) {
    bridge_serial_owner_with_first_rate(
        stop,
        InputRate::new(FrameCount::new(1), InputTickSpan::new(1)).unwrap(),
    )
}

pub(super) fn bridge_serial_owner_with_first_rate(
    stop: u64,
    first_rate: InputRate,
) -> (InputCaptureSession, [ConnectionGeneration; 2]) {
    bridge_serial_owner_with_first_limits(stop, first_rate, InputCapacity::new(8).unwrap())
}

pub(super) fn bridge_serial_owner_with_first_limits(
    stop: u64,
    first_rate: InputRate,
    first_cells: InputCapacity,
) -> (InputCaptureSession, [ConnectionGeneration; 2]) {
    let mut capture = LoopCaptureSession::prepare(
        loop_test_support::stream(0, 2048),
        loop_test_support::limits(3, 64, 1_048_576),
        PreparedBytes::measured(8192),
    )
    .unwrap();
    let epoch = capture.initial().epoch;
    let mut inputs = [
        bridge_ready_input_with_limits(epoch, 0, first_rate, first_cells),
        bridge_ready_input(epoch, 1),
    ];
    let generations = [inputs[0].1, inputs[1].1];
    let sources = [
        inputs[0]
            .0
            .bind_capture(generations[0], &mut capture, ControllerSnapshot::neutral())
            .unwrap(),
        inputs[1]
            .0
            .bind_capture(generations[1], &mut capture, ControllerSnapshot::neutral())
            .unwrap(),
    ];
    let _ticket = capture.arm(loop_test_support::input(), &sources).unwrap();
    let session = LoopRecordingSession::prepare(
        capture,
        SessionLimits {
            commands: SessionCommandCapacity::new(4).unwrap(),
            command_bytes: PreparedBytes::measured(16_384),
        },
        SessionSourceLimits {
            actions: SessionSourceCapacity::new(32).unwrap(),
            bytes: PreparedBytes::measured(32_768),
        },
    )
    .unwrap();
    let mut owner = InputCaptureSession::prepare(
        session,
        inputs.map(|(input, _)| input).into(),
        PreparedBytes::measured(8192),
    )
    .unwrap();
    for generation in generations {
        owner.start_input(generation).unwrap();
    }
    let _play = owner.offer(SampleTime::ZERO, SessionCommand::Play).unwrap();
    let _stop = owner
        .offer(SampleTime::new(stop), SessionCommand::Stop)
        .unwrap();
    (owner, generations)
}

fn fill_physical_command_ring(
    control: &mut MixedOneShotControl,
    origin: MixedIngressOriginId,
    at: SampleTime,
) {
    loop {
        let forged = super::MixedIngressCommand {
            owner: control.ingress_owner,
            id: MixedIngressCommandId(u64::MAX),
            request: MixedIngressRequest::Panic { origin, at },
            bend_credits: super::MixedIngressQueueCount::NONE,
        };
        if control.ingress_commands.0.try_push(forged).is_err() {
            break;
        }
    }
}
