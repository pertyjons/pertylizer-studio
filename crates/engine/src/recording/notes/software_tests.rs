//! Software source custody, provenance and deliberate projection refusal.
use super::*;
use crate::{
    host::software_input::SoftwareInputPair,
    profile::{CaptureLimits, CaptureLimitsInput},
    quantities::{
        CapturePassCount, CaptureResultCount, CaptureSourceCount, EventCount, HeldNoteCount,
        ProjectionTickCount, TrackedInputNoteCount,
    },
    stream::MixedSourcePacketId,
    time::{FrameCount, TimeSource, issue_epoch},
};

fn prepared() -> (SimulatedNoteRecorder, SoftwareInputPair, StreamEpoch) {
    let epoch = issue_epoch().unwrap();
    let sources = SoftwareInputPair::open().unwrap();
    let limits = RecordingLimits::new(
        HeldNoteCount::limit(2).unwrap(),
        EventCount::limit(4).unwrap(),
    )
    .unwrap()
    .with_capture(
        CaptureLimits::new(CaptureLimitsInput {
            max_tracked_input_notes: TrackedInputNoteCount::limit(8).unwrap(),
            max_capture_sources: CaptureSourceCount::limit(2).unwrap(),
            max_capture_passes: CapturePassCount::limit(1).unwrap(),
            max_pending_capture_results: CaptureResultCount::limit(2).unwrap(),
            max_capture_bytes: PreparedBytes::measured(1 << 20),
            max_audio_capture_frames: FrameCount::new(1),
            max_projection_ticks: ProjectionTickCount::limit(1).unwrap(),
            capture_lateness_allowance: FrameCount::ZERO,
        })
        .unwrap(),
    )
    .unwrap();
    (
        SimulatedNoteRecorder::prepare_software(
            epoch,
            limits,
            &sources,
            crate::quantities::SampleRate::new(48_000.0).unwrap(),
        )
        .unwrap(),
        sources,
        epoch,
    )
}
fn fence(
    recorder: &mut SimulatedNoteRecorder,
    sources: &SoftwareInputPair,
    epoch: StreamEpoch,
    at: u64,
) {
    for source in [sources.sources().first(), sources.sources().second()] {
        let sequence = recorder.source_sequence(source).unwrap();
        recorder
            .fence(source, epoch, SampleTime::new(at), sequence)
            .unwrap();
    }
}
fn arm(
    recorder: &mut SimulatedNoteRecorder,
    sources: &SoftwareInputPair,
    epoch: StreamEpoch,
) -> TakeReservation {
    let context = NoteArmContext::software_performance(
        crate::recording::notes::SessionInstrumentId::FIRST,
        CaptureWindow::new(epoch, SampleTime::new(10), SampleTime::new(100)).unwrap(),
        crate::quantities::SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap();
    let ticket = recorder
        .arm(
            context,
            &[sources.sources().first(), sources.sources().second()],
        )
        .unwrap();
    fence(recorder, sources, epoch, 10);
    recorder.start(ticket).unwrap();
    ticket
}

#[test]
fn software_raw_cannot_borrow_simulated_provenance_or_fixture_source_rebinding() {
    let (mut recorder, sources, epoch) = prepared();
    assert!(matches!(
        recorder.publish(
            sources.sources().first(),
            CaptureStamp::exact_fixture(epoch, SampleTime::new(1), SampleTime::new(1)).unwrap(),
            Midi1Input::from_bytes([0x90, 60, 100]).unwrap(),
            AuditionTrace::NotOffered
        ),
        Err(NoteCaptureError::Provenance)
    ));
    assert!(matches!(
        recorder.bind_fixture_source(Some(ControllerSnapshot::neutral())),
        Err(NoteCaptureError::Provenance)
    ));
    assert!(matches!(
        recorder.rebind_fixture_source(
            sources.sources().first(),
            Some(ControllerSnapshot::neutral())
        ),
        Err(NoteCaptureError::Provenance)
    ));
    let other = SoftwareInputPair::open().unwrap();
    assert!(matches!(
        recorder.publish(
            other.sources().first(),
            CaptureStamp::software_arrival(
                epoch,
                SampleTime::new(1),
                CaptureInputOrigin::Performed
            ),
            Midi1Input::from_bytes([0x90, 60, 100]).unwrap(),
            AuditionTrace::NotOffered
        ),
        Err(NoteCaptureError::ForeignSource)
    ));
    assert_eq!(
        recorder
            .source_sequence(sources.sources().first())
            .unwrap()
            .as_u64(),
        0
    );
}

#[test]
fn a_pending_sound_packet_prevents_sealing_until_its_separate_refusal_is_resolved() {
    let (mut recorder, sources, epoch) = prepared();
    let ticket = arm(&mut recorder, &sources, epoch);
    let packet = MixedSourcePacketId::new(sources.sources().first(), 1).unwrap();
    let receipt = recorder
        .publish(
            sources.sources().first(),
            CaptureStamp::software_arrival(
                epoch,
                SampleTime::new(20),
                CaptureInputOrigin::Performed,
            ),
            Midi1Input::from_bytes([0x90, 60, 100]).unwrap(),
            AuditionTrace::SoftwarePending(packet),
        )
        .unwrap();
    assert_eq!(receipt.capture, CaptureDisposition::Recorded);
    recorder
        .stop(ticket, SampleTime::new(30), CaptureStopReason::Disarm)
        .unwrap();
    fence(&mut recorder, &sources, epoch, 30);
    assert!(recorder.result(ticket).is_err());
    assert_eq!(
        recorder
            .resolve_software_audition(packet, SoftwareSoundOutcome::stage_refused())
            .unwrap()
            .get(),
        1
    );
    let result = recorder.result(ticket).unwrap();
    assert_eq!(result.effective_outcome(), CaptureOutcome::Complete);
    let raw = result.records().next().unwrap();
    assert_eq!(raw.stamp().nominal(), SampleTime::new(20));
    assert_eq!(raw.stamp().provenance(), TimeSource::Arrival);
    assert_eq!(raw.audition(), AuditionTrace::SoftwareResolved(packet));
    assert_eq!(
        result.software_outcome(packet).unwrap().kind(),
        SoftwareSoundKind::StageRefused
    );
    assert_eq!(result.closures().count(), 1);
    assert!(matches!(
        recorder.project_notes(ticket),
        Err(projection::ProjectionError::SessionMapping)
    ));
    assert!(matches!(
        recorder.project_loop_notes(ticket),
        Err(projection::ProjectionError::SessionMapping)
    ));
}

#[test]
fn joined_software_closure_marks_unresolved_sound_without_claiming_cancellation() {
    let (mut recorder, sources, epoch) = prepared();
    let ticket = arm(&mut recorder, &sources, epoch);
    let packet = MixedSourcePacketId::new(sources.sources().first(), 1).unwrap();
    let _published = recorder
        .publish(
            sources.sources().first(),
            CaptureStamp::software_arrival(
                epoch,
                SampleTime::new(20),
                CaptureInputOrigin::Performed,
            ),
            Midi1Input::from_bytes([0x90, 60, 100]).unwrap(),
            AuditionTrace::SoftwarePending(packet),
        )
        .unwrap();
    fence(&mut recorder, &sources, epoch, 25);
    recorder
        .close_software(CaptureStopReason::DeviceLost)
        .unwrap();
    let result = recorder.result(ticket).unwrap();
    assert_eq!(result.effective_outcome(), CaptureOutcome::Interrupted);
    assert_eq!(result.records().count(), 1);
    assert_eq!(
        result.records().next().unwrap().audition(),
        AuditionTrace::SoftwareResolved(packet)
    );
    assert_eq!(
        result.software_outcome(packet).unwrap().kind(),
        SoftwareSoundKind::UnresolvedAtShutdown
    );
    assert!(matches!(
        recorder.publish(
            sources.sources().first(),
            CaptureStamp::software_arrival(
                epoch,
                SampleTime::new(26),
                CaptureInputOrigin::Performed
            ),
            Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
            AuditionTrace::NotOffered
        ),
        Err(NoteCaptureError::RebindRequired)
    ));
}

#[test]
fn initial_held_and_controller_state_is_retained_without_a_fake_project_context() {
    let (mut recorder, sources, epoch) = prepared();
    for bytes in [[0xb0, 64, 127], [0xe0, 0, 80], [0x90, 60, 100]] {
        let _published = recorder
            .publish(
                sources.sources().first(),
                CaptureStamp::software_arrival(
                    epoch,
                    SampleTime::new(1),
                    CaptureInputOrigin::Performed,
                ),
                Midi1Input::from_bytes(bytes).unwrap(),
                AuditionTrace::NotOffered,
            )
            .unwrap();
    }
    let ticket = arm(&mut recorder, &sources, epoch);
    recorder
        .stop(ticket, SampleTime::new(30), CaptureStopReason::Disarm)
        .unwrap();
    fence(&mut recorder, &sources, epoch, 30);
    let result = recorder.result(ticket).unwrap();
    assert_eq!(result.initial_held().count(), 1);
    assert!(
        result
            .initial_sources()
            .any(|source| source.controls.pedals()[0])
    );
    assert_eq!(result.context().target(), None);
    assert_eq!(result.context().expected_revision(), None);
    assert!(result.context().tempo().is_none());
    assert!(result.context().interval().is_none());
}

#[test]
fn full_software_outcome_storage_is_charged_before_source_admission() {
    let (recorder, sources, epoch) = prepared();
    let mut actual = size_of_val(&recorder)
        + size_of_val(&*recorder.sources)
        + size_of_val(&*recorder.tracker)
        + size_of_val(&*recorder.contexts)
        + size_of_val(&*recorder.store.slots);
    for slot in &recorder.store.slots {
        actual += size_of_val(&*slot.data) + size_of_val(&*slot.sources);
    }
    actual += size_of_val(&*recorder.software_outcomes.as_ref().unwrap().records);
    let required = recorder.bytes_reserved();
    assert_eq!(required.get(), u64::try_from(actual).unwrap());
    let prior = recorder.limits.capture().unwrap();
    let limits = recorder
        .limits
        .with_capture(
            CaptureLimits::new(CaptureLimitsInput {
                max_tracked_input_notes: prior.max_tracked_input_notes(),
                max_capture_sources: prior.max_capture_sources(),
                max_capture_passes: prior.max_capture_passes(),
                max_pending_capture_results: prior.max_pending_capture_results(),
                max_capture_bytes: PreparedBytes::measured(required.get() - 1),
                max_audio_capture_frames: prior.max_audio_capture_frames(),
                max_projection_ticks: prior.max_projection_ticks(),
                capture_lateness_allowance: prior.capture_lateness_allowance(),
            })
            .unwrap(),
        )
        .unwrap();
    assert!(matches!(
        SimulatedNoteRecorder::prepare_software(
            epoch,
            limits,
            &sources,
            crate::quantities::SampleRate::new(48_000.0).unwrap()
        ),
        Err(NoteCaptureError::Storage(CaptureError::ByteBudget { .. }))
    ));
    assert_eq!(
        recorder
            .source_sequence(sources.sources().first())
            .unwrap()
            .as_u64(),
        0
    );
}

#[test]
fn software_arm_rejects_another_frame_rate_without_consuming_a_take() {
    let (mut recorder, sources, epoch) = prepared();
    let context = NoteArmContext::software_performance(
        crate::recording::notes::SessionInstrumentId::FIRST,
        CaptureWindow::new(epoch, SampleTime::new(10), SampleTime::new(100)).unwrap(),
        crate::quantities::SampleRate::new(96_000.0).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        recorder.arm(
            context,
            &[sources.sources().first(), sources.sources().second()]
        ),
        Err(NoteCaptureError::HostSampleRate)
    ));
    assert!(!recorder.is_active());
    let ticket = arm(&mut recorder, &sources, epoch);
    recorder
        .close_software(CaptureStopReason::DeviceLost)
        .unwrap();
    assert_eq!(
        recorder.result(ticket).unwrap().context().sample_rate(),
        crate::quantities::SampleRate::new(48_000.0).unwrap()
    );
}

#[test]
fn late_capture_interruption_preserves_pending_sound_until_resolution_or_repeat_close() {
    for resolve in [false, true] {
        let (mut recorder, sources, epoch) = prepared();
        let ticket = arm(&mut recorder, &sources, epoch);
        let packet = MixedSourcePacketId::new(sources.sources().first(), 1).unwrap();
        let receipt = recorder
            .publish(
                sources.sources().first(),
                CaptureStamp::software_arrival(
                    epoch,
                    SampleTime::new(20),
                    CaptureInputOrigin::Performed,
                ),
                Midi1Input::from_bytes([0x90, 60, 100]).unwrap(),
                AuditionTrace::SoftwarePending(packet),
            )
            .unwrap();
        assert_eq!(receipt.capture, CaptureDisposition::Recorded);
        fence(&mut recorder, &sources, epoch, 25);
        // Negative control: actual software_arrival never invents an earlier nominal.
        let mut late = CaptureStamp::software_arrival(
            epoch,
            SampleTime::new(30),
            CaptureInputOrigin::Performed,
        );
        late.nominal = SampleTime::new(24);
        assert_eq!(
            recorder
                .publish(
                    sources.sources().first(),
                    late,
                    Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
                    AuditionTrace::NotOffered
                )
                .unwrap()
                .capture,
            CaptureDisposition::Late
        );
        recorder
            .interrupt_software(CaptureStopReason::LateInput)
            .unwrap();
        assert!(recorder.result(ticket).is_err());
        if resolve {
            assert_eq!(
                recorder
                    .resolve_software_audition(packet, SoftwareSoundOutcome::stage_refused())
                    .unwrap()
                    .get(),
                1
            );
        }
        recorder
            .close_software(CaptureStopReason::DeviceLost)
            .unwrap();
        recorder
            .close_software(CaptureStopReason::DeviceLost)
            .unwrap();
        let result = recorder.result(ticket).unwrap();
        assert_eq!(result.effective_outcome(), CaptureOutcome::Interrupted);
        assert_eq!(
            result.software_outcome(packet).unwrap().kind(),
            if resolve {
                SoftwareSoundKind::StageRefused
            } else {
                SoftwareSoundKind::UnresolvedAtShutdown
            }
        );
    }
}

#[test]
fn completed_raw_stop_does_not_become_interrupted_when_sound_is_unknown_at_shutdown() {
    let (mut recorder, sources, epoch) = prepared();
    let ticket = arm(&mut recorder, &sources, epoch);
    let packet = MixedSourcePacketId::new(sources.sources().first(), 1).unwrap();
    let receipt = recorder
        .publish(
            sources.sources().first(),
            CaptureStamp::software_arrival(
                epoch,
                SampleTime::new(20),
                CaptureInputOrigin::Performed,
            ),
            Midi1Input::from_bytes([0x90, 60, 100]).unwrap(),
            AuditionTrace::SoftwarePending(packet),
        )
        .unwrap();
    assert_eq!(receipt.capture, CaptureDisposition::Recorded);
    recorder
        .stop(ticket, SampleTime::new(30), CaptureStopReason::Disarm)
        .unwrap();
    fence(&mut recorder, &sources, epoch, 30);
    assert!(recorder.result(ticket).is_err());
    recorder
        .close_software(CaptureStopReason::DeviceReprepare)
        .unwrap();
    let result = recorder.result(ticket).unwrap();
    assert_eq!(result.effective_outcome(), CaptureOutcome::Complete);
    assert_eq!(result.selected_records().count(), 1);
    assert_eq!(
        result.software_outcome(packet).unwrap().kind(),
        SoftwareSoundKind::UnresolvedAtShutdown
    );
}

#[test]
fn raw_owner_software_stamp_requires_software_provenance_and_never_moves_publication_state() {
    let (recorder, sources, epoch) = prepared();
    let fixture = SimulatedNoteRecorder::prepare_fixture(epoch, recorder.limits).unwrap();
    let sequence = recorder.source_sequence(sources.sources().first()).unwrap();
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            let stamp = recorder
                .software_stamp(SampleTime::new(25), CaptureInputOrigin::Performed)
                .unwrap();
            assert_eq!(stamp.epoch(), epoch);
            assert_eq!(stamp.nominal(), SampleTime::new(25));
            assert_eq!(stamp.provenance(), TimeSource::Arrival);
            assert!(matches!(
                fixture.software_stamp(SampleTime::new(25), CaptureInputOrigin::Performed),
                Err(NoteCaptureError::Provenance)
            ));
        }),
        0
    );
    assert_eq!(
        recorder.source_sequence(sources.sources().first()).unwrap(),
        sequence
    );
}
