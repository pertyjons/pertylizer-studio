//! Actual grouped software handoffs, callback reports and independently retained raw input.
use super::*;
use crate::{
    host::software_input::SoftwareInputPair,
    profile::{CaptureLimits, CaptureLimitsInput, HostProfile, RecordingLimits},
    quantities::{
        CapturePassCount, CaptureResultCount, CaptureSourceCount, HeldNoteCount,
        ProjectionTickCount, SampleRate, TrackedInputNoteCount,
    },
    recording::{
        CaptureOutcome, CaptureWindow, TakeReservation,
        notes::{
            AuditionTrace, CaptureDisposition, CaptureInputOrigin, CaptureStamp, CaptureStopReason,
            NoteArmContext, SimulatedNoteRecorder, SoftwareSoundOutcome,
        },
    },
    stream::{MixedJoinedStream, MixedKeyUpRetired},
    time::StreamEpoch,
};
fn grouped_rig(sources: &SoftwareInputPair) -> Rig {
    grouped_rig_at(sources, SampleTime::new(64))
}
fn grouped_rig_at(sources: &SoftwareInputPair, requested: SampleTime) -> Rig {
    let plan = crate::identity::grouped_mixed_groups_plan();
    let note = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
    let stream = crate::schedule::AdmittedCompiledStream::admit(&plan, &[]).unwrap();
    let binding =
        crate::host::mixed_targets::MixedTargetAdmission::admit(plan, stream, note).unwrap();
    let prepared = MixedJoinedStream::open(
        binding,
        crate::time::StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap()
    .prepare_initial()
    .unwrap();
    let history = prepared
        .prepare_history(requested, PlanPosition::ZERO)
        .unwrap();
    let suffix = prepared.prepare_suffix(history).unwrap();
    let candidate = prepared.stamp_suffix(suffix).unwrap();
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let depth = MixedJoinedPrepared::transfer_capacity(&profile).get();
    let armed = prepared
        .arm_software_bridge(
            candidate,
            &profile,
            sources,
            MixedTransferFence {
                stage_cells: MixedTransferPlaces::new(16),
                held_onsets: MixedTransferPlaces::new(16),
                peer_wait: FrameCount::new(1024),
            },
            Ring(HeapRb::new(depth + 1)),
            Ring(HeapRb::new(depth + 1)),
        )
        .unwrap();
    let rig = Rig {
        armed,
        first: Source {
            generation: sources.sources().first(),
            serial: 0,
        },
        second: Source {
            generation: sources.sources().second(),
            serial: 0,
        },
    };
    assert_group_budget(&rig);
    rig
}
fn assert_group_budget(rig: &Rig) {
    let plan = rig.armed.control.plan();
    let audio = &rig.armed.audio.inner.audio;
    assert_eq!(audio.live_minter.instrument_policy_plan(), Some(plan.id()));
    assert_eq!(audio.live_minter.span().len, 2);
    assert_eq!(audio.compiled_minter.span().len, 2);
    assert!(audio.live_minter.untouched_for_test());
    assert!(audio.compiled_minter.untouched_for_test());
    let a = plan.note_voice_group(audio.note).unwrap();
    let b = plan
        .note_voice_group(plan.resolve_note(crate::ir::NodeId::new(12)).unwrap())
        .unwrap();
    assert_ne!(a, b);
    for (producer, instrument) in [
        (audio.live_minter.producer(), a),
        (audio.live_minter.producer(), b),
        (audio.compiled_minter.producer(), a),
    ] {
        let grant = plan
            .voice_group_grants()
            .iter()
            .find(|grant| grant.producer() == producer && grant.instrument() == instrument)
            .unwrap();
        assert_eq!(grant.notes(), HeldNoteCount::measured(1));
    }
}
fn recorder(
    sources: &SoftwareInputPair,
    epoch: StreamEpoch,
) -> (SimulatedNoteRecorder, TakeReservation) {
    recorder_until(sources, epoch, SampleTime::new(192))
}
fn recorder_until(
    sources: &SoftwareInputPair,
    epoch: StreamEpoch,
    end: SampleTime,
) -> (SimulatedNoteRecorder, TakeReservation) {
    let capture = CaptureLimits::new(CaptureLimitsInput {
        max_tracked_input_notes: TrackedInputNoteCount::limit(8).unwrap(),
        max_capture_sources: CaptureSourceCount::limit(2).unwrap(),
        max_capture_passes: CapturePassCount::limit(1).unwrap(),
        max_pending_capture_results: CaptureResultCount::limit(2).unwrap(),
        max_capture_bytes: PreparedBytes::measured(1 << 20),
        max_audio_capture_frames: FrameCount::new(1),
        max_projection_ticks: ProjectionTickCount::limit(1).unwrap(),
        capture_lateness_allowance: FrameCount::ZERO,
    })
    .unwrap();
    let limits = RecordingLimits::new(
        HeldNoteCount::limit(8).unwrap(),
        EventCount::limit(32).unwrap(),
    )
    .unwrap()
    .with_capture(capture)
    .unwrap();
    let mut recorder = SimulatedNoteRecorder::prepare_software(
        epoch,
        limits,
        sources,
        SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap();
    let context = NoteArmContext::software_performance(
        crate::recording::notes::SessionInstrumentId::FIRST,
        CaptureWindow::new(epoch, SampleTime::new(64), end).unwrap(),
        SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap();
    let ticket = recorder
        .arm(
            context,
            &[sources.sources().first(), sources.sources().second()],
        )
        .unwrap();
    fence(&mut recorder, sources, epoch, SampleTime::new(64));
    recorder.start(ticket).unwrap();
    (recorder, ticket)
}
fn fence(
    recorder: &mut SimulatedNoteRecorder,
    sources: &SoftwareInputPair,
    epoch: StreamEpoch,
    at: SampleTime,
) {
    for source in [sources.sources().first(), sources.sources().second()] {
        let sequence = recorder.source_sequence(source).unwrap();
        recorder.fence(source, epoch, at, sequence).unwrap();
    }
}
fn render(rig: &mut Rig) {
    let mut samples = [0.0; 512];
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            rig.armed
                .audio
                .render(
                    &mut rig.armed.audio_port,
                    AudioBlockMut::new(&mut samples, 256, ChannelLayout::Stereo).unwrap(),
                )
                .unwrap();
        }),
        0
    );
    assert!(samples.iter().any(|sample| sample.abs() > 0.000_1));
}
fn perform(
    rig: &mut Rig,
    recorder: &mut SimulatedNoteRecorder,
    epoch: StreamEpoch,
) -> Vec<MixedSourcePacketId> {
    // Host-owned handoffs pass through a real ring before the same owned packet
    // reaches raw capture and sound. No native endpoint/physical clock is implied.
    let (mut producer, mut consumer) = HeapRb::new(8).split();
    for (at, bytes) in [
        (100, ON),
        (101, ON),
        (102, OFF),
        (103, ON),
        (104, OFF),
        (105, OFF),
    ] {
        producer.try_push(rig.first.handoff(at, bytes)).unwrap();
    }
    let mut packets = Vec::new();
    while let Some(handoff) = consumer.try_pop() {
        let mut receipt = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                receipt = Some(
                    recorder
                        .publish(
                            handoff.packet.connection(),
                            CaptureStamp::software_arrival(
                                epoch,
                                handoff.at,
                                CaptureInputOrigin::Performed,
                            ),
                            handoff.input,
                            AuditionTrace::SoftwarePending(handoff.packet),
                        )
                        .unwrap(),
                );
            }),
            0
        );
        assert_eq!(receipt.unwrap().capture, CaptureDisposition::Recorded);
        packets.push(handoff.packet);
        assert_eq!(rig.stage(handoff), Ok(MixedStaged::Staged));
    }
    for first in [true, false] {
        let (packet, at) = if first {
            rig.first.frontier(192)
        } else {
            rig.second.frontier(192)
        };
        rig.armed.control.advance_frontier(packet, at).unwrap();
    }
    let mut forwarded = 0;
    while matches!(rig.pump().unwrap(), MixedPumpStep::Forwarded { .. }) {
        forwarded += 1;
    }
    assert_eq!(forwarded, 6);
    render(rig);
    packets
}
fn assert_distinct_input_occurrences(
    records: &[crate::recording::notes::RecordedInput],
    onsets: [usize; 3],
) {
    assert!(records.iter().all(|record| record.occurrence().is_some()));
    let ids = onsets.map(|index| records[index].occurrence().unwrap());
    for first in 0..ids.len() {
        for second in 0..first {
            assert_ne!(ids[first], ids[second]);
        }
    }
}
#[test]
fn group_refused_onset_is_captured_and_its_same_key_release_cannot_end_the_next_generation() {
    let sources = SoftwareInputPair::open().unwrap();
    let mut rig = grouped_rig(&sources);
    let epoch = rig.armed.control.epoch();
    let (mut recorder, ticket) = recorder(&sources, epoch);
    let packets = perform(&mut rig, &mut recorder, epoch);
    let reports = rig.collect();
    assert_eq!(reports.len(), 6);
    let outcome = |packet| {
        reports
            .iter()
            .find(|report| report.packet() == Some(packet))
            .unwrap()
            .outcome()
    };
    let MixedBridgeOutcome::NoteOn(Ok(first)) = outcome(packets[0]) else {
        panic!("first onset accepted");
    };
    let refused = crate::ingress::IngressRefused::Dropped {
        resource: crate::ingress::ExhaustedResource::Identity,
    };
    assert_eq!(
        outcome(packets[1]),
        MixedBridgeOutcome::NoteOn(Err(refused))
    );
    let MixedBridgeOutcome::NoteOn(Ok(next)) = outcome(packets[3]) else {
        panic!("later onset accepted after original release");
    };
    assert_ne!(first, next);
    assert_eq!(
        first.index(),
        next.index(),
        "the accepted replacement reuses the group's sole index"
    );
    assert_eq!(
        outcome(packets[2]),
        MixedBridgeOutcome::KeyUp {
            onset: packets[0],
            result: Ok(MixedKeyUpRetired::Released(first))
        }
    );
    assert_eq!(
        outcome(packets[4]),
        MixedBridgeOutcome::KeyUp {
            onset: packets[1],
            result: Ok(MixedKeyUpRetired::AfterRefusal(refused))
        }
    );
    assert_eq!(
        outcome(packets[5]),
        MixedBridgeOutcome::KeyUp {
            onset: packets[3],
            result: Ok(MixedKeyUpRetired::Released(next))
        }
    );
    assert_eq!(
        rig.armed
            .audio
            .inner
            .test_ingress
            .counters()
            .dropped_identity(),
        1
    );
    assert_eq!(
        rig.armed.audio.inner.test_ingress.counters().dropped_hold(),
        0
    );
    assert_eq!(
        rig.armed.audio.inner.test_ingress.holds_outstanding(),
        EventCount::NONE
    );
    assert!(
        rig.armed
            .audio
            .inner
            .audio
            .live_minter
            .live_identities_for_test()
            .is_empty()
    );
    recorder
        .stop(ticket, SampleTime::new(192), CaptureStopReason::Disarm)
        .unwrap();
    fence(&mut recorder, &sources, epoch, SampleTime::new(192));
    assert!(
        recorder.result(ticket).is_err(),
        "pending real audition reports must retain the take"
    );
    for report in &reports {
        assert_eq!(
            recorder
                .resolve_software_audition(
                    report.packet().unwrap(),
                    SoftwareSoundOutcome::reported(*report)
                )
                .unwrap(),
            EventCount::measured(1)
        );
    }
    let result = recorder.result(ticket).unwrap();
    assert_eq!(result.effective_outcome(), CaptureOutcome::Complete);
    let raw = result.records().copied().collect::<Vec<_>>();
    assert_eq!(raw.len(), 6);
    assert_distinct_input_occurrences(&raw, [0, 1, 3]);
    assert_eq!(raw[0].occurrence(), raw[2].occurrence());
    assert_eq!(raw[1].occurrence(), raw[4].occurrence());
    assert_eq!(raw[3].occurrence(), raw[5].occurrence());
    assert_ne!(raw[1].occurrence(), raw[3].occurrence());
    for (index, record) in raw.iter().enumerate() {
        assert_eq!(
            record.stamp().nominal(),
            SampleTime::new(100 + u64::try_from(index).unwrap())
        );
        assert_eq!(
            record.audition(),
            AuditionTrace::SoftwareResolved(packets[index])
        );
        assert_eq!(
            result.software_outcome(packets[index]).unwrap().report(),
            Some(
                reports
                    .iter()
                    .find(|report| report.packet() == Some(packets[index]))
                    .copied()
                    .unwrap()
            )
        );
    }
    let teardown = rig.join();
    assert_eq!(teardown.fault(), None);
    assert!(
        teardown.held().is_empty()
            && teardown.open().is_empty()
            && teardown.tombstones().is_empty()
    );
}

#[test]
fn grouped_callback_results_lost_at_join_remain_unknown_while_original_raw_take_survives() {
    for retain_first_report in [false, true] {
        let sources = SoftwareInputPair::open().unwrap();
        let mut rig = grouped_rig(&sources);
        let epoch = rig.armed.control.epoch();
        let (mut recorder, ticket) = recorder(&sources, epoch);
        let packets = perform(&mut rig, &mut recorder, epoch);
        let cached = retain_first_report.then(|| {
            rig.armed
                .control
                .collect(&mut rig.armed.control_port)
                .unwrap()
                .unwrap()
        });
        if let Some(report) = cached {
            assert_eq!(report.packet(), Some(packets[0]));
            assert!(matches!(
                report.outcome(),
                MixedBridgeOutcome::NoteOn(Ok(_))
            ));
            assert_eq!(
                recorder
                    .resolve_software_audition(packets[0], SoftwareSoundOutcome::reported(report))
                    .unwrap(),
                EventCount::measured(1)
            );
        }
        recorder
            .stop(ticket, SampleTime::new(192), CaptureStopReason::Disarm)
            .unwrap();
        fence(&mut recorder, &sources, epoch, SampleTime::new(192));
        assert!(recorder.result(ticket).is_err());
        let teardown = rig.join();
        let unknown = 6 - usize::from(retain_first_report);
        assert_eq!(teardown.fault(), None);
        assert_eq!(
            teardown.transfer().custody(),
            MixedTransferCustody::Complete
        );
        assert_eq!(teardown.transfer().uncollected().len(), unknown);
        assert_eq!(teardown.held().len(), unknown);
        for packet in packets.iter().skip(usize::from(retain_first_report)) {
            assert_eq!(
                teardown
                    .held()
                    .iter()
                    .filter(|(held, place)| held == packet
                        && matches!(
                            place,
                            MixedSourceCustody::Command {
                                place: MixedCommandPlace::Uncollected,
                                ..
                            }
                        ))
                    .count(),
                1
            );
        }
        // Joined custody knows where results were lost, but its aggregate drop
        // counter cannot identify the lost packet's individual sound outcome.
        assert_eq!(teardown.transfer().counters().dropped_identity(), 1);
        recorder
            .close_software(CaptureStopReason::DeviceLost)
            .unwrap();
        let result = recorder.result(ticket).unwrap();
        assert_eq!(result.effective_outcome(), CaptureOutcome::Complete);
        assert_eq!(result.records().count(), 6);
        for (index, packet) in packets.iter().copied().enumerate() {
            let sidecar = result.software_outcome(packet).unwrap();
            if index == 0 && retain_first_report {
                assert_eq!(sidecar.report(), cached);
            } else {
                assert_eq!(
                    sidecar.kind(),
                    crate::recording::notes::SoftwareSoundKind::UnresolvedAtShutdown
                );
                assert!(sidecar.report().is_none());
            }
        }
        let records = result.records().copied().collect::<Vec<_>>();
        assert_distinct_input_occurrences(&records, [0, 1, 3]);
        assert_eq!(records[0].occurrence(), records[2].occurrence());
        assert_eq!(records[1].occurrence(), records[4].occurrence());
        assert_eq!(records[3].occurrence(), records[5].occurrence());
    }
}

fn record(recorder: &mut SimulatedNoteRecorder, handoff: MixedSourceHandoff) {
    let stamp = recorder
        .software_stamp(handoff.at, CaptureInputOrigin::Performed)
        .unwrap();
    assert_eq!(
        recorder
            .publish(
                handoff.packet.connection(),
                stamp,
                handoff.input,
                AuditionTrace::SoftwarePending(handoff.packet)
            )
            .unwrap()
            .capture,
        CaptureDisposition::Recorded
    );
}
fn render_reset(wrapper: &mut Wrapper, frames: usize) {
    let mut samples = vec![0.0; frames * 2];
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            wrapper
                .render(AudioBlockMut::new(&mut samples, frames, ChannelLayout::Stereo).unwrap())
                .unwrap();
        }),
        0
    );
}
#[test]
fn grouped_running_reset_keeps_raw_epoch_and_separates_old_releases_from_new_sound() {
    for delayed_split in [false, true] {
        run_grouped_reset(delayed_split);
    }
}
fn run_grouped_reset(delayed_split: bool) {
    let sources = SoftwareInputPair::open().unwrap();
    let mut rig = grouped_rig(&sources);
    let raw_epoch = rig.armed.control.epoch();
    let old_plan = rig.armed.control.plan().id();
    let (mut recorder, ticket) = recorder_until(&sources, raw_epoch, SampleTime::new(640));
    let accepted = rig.first.handoff(100, ON);
    let refused = rig.first.handoff(101, ON);
    for handoff in [accepted, refused] {
        record(&mut recorder, handoff);
        assert_eq!(rig.stage(handoff), Ok(MixedStaged::Staged));
    }
    for first in [true, false] {
        let (packet, at) = if first {
            rig.first.frontier(192)
        } else {
            rig.second.frontier(192)
        };
        rig.armed.control.advance_frontier(packet, at).unwrap();
    }
    while matches!(rig.pump().unwrap(), MixedPumpStep::Forwarded { .. }) {}
    render(&mut rig);
    let initial = rig.collect();
    assert_eq!(initial.len(), 2);
    let accepted_report = initial
        .iter()
        .find(|report| report.packet() == Some(accepted.packet))
        .unwrap();
    let refused_report = initial
        .iter()
        .find(|report| report.packet() == Some(refused.packet))
        .unwrap();
    let MixedBridgeOutcome::NoteOn(Ok(old_identity)) = accepted_report.outcome() else {
        panic!("old onset accepted");
    };
    let accepted_occurrence = rig
        .armed
        .control
        .state
        .handles
        .iter()
        .find(|handle| handle.onset == accepted.packet)
        .unwrap()
        .occurrence;
    assert!(rig.armed.audio.inner.occurrences.occupied().contains(&(
        accepted_occurrence,
        crate::stream::mixed::occurrence::MixedOccurrenceState::Sounding(old_identity)
    )));
    let identity_refusal = crate::ingress::IngressRefused::Dropped {
        resource: crate::ingress::ExhaustedResource::Identity,
    };
    assert_eq!(
        refused_report.outcome(),
        MixedBridgeOutcome::NoteOn(Err(identity_refusal))
    );
    for report in initial {
        assert_eq!(
            recorder
                .resolve_software_audition(
                    report.packet().unwrap(),
                    SoftwareSoundOutcome::reported(report)
                )
                .unwrap(),
            EventCount::measured(1)
        );
    }
    let successor = grouped_rig_at(&sources, B);
    let new_epoch = successor.armed.control.epoch();
    let new_plan = successor.armed.control.plan().id();
    assert_ne!(raw_epoch, new_epoch);
    assert_ne!(old_plan, new_plan);
    let MixedBridgeArmed {
        mut control,
        audio,
        control_port: mut old_port,
        audio_port,
    } = rig.armed;
    let mut wrapper = Wrapper::new(Owner::new(audio, audio_port).unwrap());
    let MixedBridgeArmed {
        control: next_control,
        audio: next_audio,
        control_port: mut next_port,
        audio_port: next_audio_port,
    } = successor.armed;
    let next_owner = Owner::new(next_audio, next_audio_port).unwrap();
    control.seal_reset(next_control, B).unwrap();
    let next_on = rig.first.handoff(540, ON);
    record(&mut recorder, next_on);
    assert_eq!(control.stage(next_on).unwrap(), MixedStaged::Staged);
    assert_eq!(
        control.pump(&mut old_port),
        Ok(MixedPumpStep::Idle(MixedBridgeWait::ResetSealed { at: B }))
    );
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            wrapper.offer_running_reset(next_owner, B).unwrap();
        }),
        0
    );
    while control.audio_boundary() < B {
        render_reset(&mut wrapper, 64);
    }
    assert_eq!(control.epoch(), raw_epoch);
    render_reset(&mut wrapper, 8);
    let MixedBridgeResetState::Fading { receipt, .. } = wrapper.state() else {
        panic!("real running fade opened");
    };
    assert_eq!(receipt.at(), B);
    assert_eq!(control.epoch(), raw_epoch);
    assert_eq!(control.plan().id(), old_plan);
    let expected_end = crate::stream::MixedBridgeResetEnd::Tombstoned(
        crate::stream::MixedKeyUpHandle::of(receipt.old_binding(), accepted_occurrence),
    );
    assert!(receipt.ended().any(|end| end == expected_end));
    let retired = control.commit_reset(receipt).unwrap();
    assert_eq!(control.epoch(), new_epoch);
    assert_eq!(control.plan().id(), new_plan);
    let old_off = rig.first.handoff(560, OFF);
    let refused_off = rig.first.handoff(561, OFF);
    let next_off = rig.first.handoff(580, OFF);
    let sequence = recorder
        .source_sequence(old_off.packet.connection())
        .unwrap();
    assert!(matches!(
        recorder.publish(
            old_off.packet.connection(),
            CaptureStamp::software_arrival(
                control.epoch(),
                old_off.at,
                CaptureInputOrigin::Performed
            ),
            old_off.input,
            AuditionTrace::SoftwarePending(old_off.packet)
        ),
        Err(crate::recording::notes::NoteCaptureError::ForeignEpoch)
    ));
    assert_eq!(
        recorder
            .source_sequence(old_off.packet.connection())
            .unwrap(),
        sequence
    );
    let mut splits = Vec::new();
    for handoff in [old_off, refused_off, next_off] {
        record(&mut recorder, handoff);
        match control.stage(handoff).unwrap() {
            MixedStaged::Staged => {}
            MixedStaged::Split(split) => splits.push((handoff.packet, split)),
            _ => panic!("note packets cannot coalesce"),
        }
    }
    for first in [true, false] {
        let (packet, at) = if first {
            rig.first.frontier(640)
        } else {
            rig.second.frontier(640)
        };
        control.advance_frontier(packet, at).unwrap();
    }
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            assert!(wrapper.take_retired().is_none());
        }),
        0
    );
    let mut forwarded = 0;
    loop {
        match control.pump(&mut next_port).unwrap() {
            MixedPumpStep::Forwarded { .. } => forwarded += 1,
            MixedPumpStep::Split { packet, split } => splits.push((packet, split)),
            MixedPumpStep::Idle(_) => break,
            _ => panic!("only note messages are staged"),
        }
    }
    assert_eq!(
        forwarded, 2,
        "only the new onset and its release reach the successor"
    );
    assert_eq!(splits.len(), 2);
    for (packet, onset) in [
        (old_off.packet, accepted.packet),
        (refused_off.packet, refused.packet),
    ] {
        assert!(splits.contains(&(
            packet,
            MixedSplit::AfterRefusedOnset {
                onset,
                reason: MixedOnsetRefusal::Reset
            }
        )));
    }
    for _ in 0..16 {
        if control.audio_boundary() >= SampleTime::new(640) {
            break;
        }
        render_reset(&mut wrapper, 64);
    }
    assert!(control.audio_boundary() >= SampleTime::new(640));
    let mut reports = Vec::new();
    while let Some(report) = control.collect(&mut next_port).unwrap() {
        reports.push(report);
    }
    assert_eq!(reports.len(), 2);
    let MixedBridgeOutcome::NoteOn(Ok(new_identity)) = reports[0].outcome() else {
        panic!("new owner accepted its own target");
    };
    assert_eq!(reports[0].packet(), Some(next_on.packet));
    assert_eq!(
        reports[1].outcome(),
        MixedBridgeOutcome::KeyUp {
            onset: next_on.packet,
            result: Ok(MixedKeyUpRetired::Released(new_identity))
        }
    );
    let mut old_owner = None;
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            old_owner = wrapper.take_retired();
        }),
        0
    );
    let (old_audio, old_audio_port) = old_owner.unwrap().into_owner().into_parts();
    let old = retired
        .join(old_audio, Some(old_port), Some(old_audio_port))
        .unwrap();
    assert!(old.unclassified().is_empty() && old.unmatched().is_empty());
    assert_eq!(old.handles().len(), 2);
    assert!(
        old.handles()
            .contains(&(accepted.packet, MixedRetiredHandle::Ended(expected_end)))
    );
    assert!(
        old.handles()
            .contains(&(refused.packet, MixedRetiredHandle::RefusedOnset))
    );
    let (active, secondary) = wrapper.into_owners();
    assert!(secondary.is_none());
    let (audio, audio_port) = active.into_parts();
    let live = control
        .join(audio, Some(next_port), Some(audio_port))
        .unwrap();
    assert_eq!(live.fault(), None);
    assert!(live.held().is_empty() && live.open().is_empty() && live.tombstones().is_empty());
    recorder
        .stop(ticket, SampleTime::new(640), CaptureStopReason::Disarm)
        .unwrap();
    fence(&mut recorder, &sources, raw_epoch, SampleTime::new(640));
    assert!(recorder.result(ticket).is_err());
    let delayed_packet = if delayed_split {
        old_off.packet
    } else {
        next_off.packet
    };
    let outcomes = splits
        .into_iter()
        .map(|(packet, split)| (packet, SoftwareSoundOutcome::split(split)))
        .chain(reports.into_iter().map(|report| {
            (
                report.packet().unwrap(),
                SoftwareSoundOutcome::reported(report),
            )
        }))
        .collect::<Vec<_>>();
    let mut delayed = None;
    for (packet, outcome) in outcomes {
        if packet == delayed_packet {
            assert!(delayed.replace(outcome).is_none());
        } else {
            assert_eq!(
                recorder.resolve_software_audition(packet, outcome).unwrap(),
                EventCount::measured(1)
            );
        }
    }
    assert!(
        recorder.result(ticket).is_err(),
        "exactly one real post-reset split or report is still pending"
    );
    assert_eq!(
        recorder
            .resolve_software_audition(delayed_packet, delayed.unwrap())
            .unwrap(),
        EventCount::measured(1)
    );
    let result = recorder.result(ticket).unwrap();
    assert_eq!(result.effective_outcome(), CaptureOutcome::Complete);
    let records = result.records().copied().collect::<Vec<_>>();
    assert_eq!(records.len(), 6);
    assert_distinct_input_occurrences(&records, [0, 1, 2]);
    assert!(
        records
            .iter()
            .all(|record| record.stamp().epoch() == raw_epoch)
    );
    assert_eq!(records[0].occurrence(), records[3].occurrence());
    assert_eq!(records[1].occurrence(), records[4].occurrence());
    assert_eq!(records[2].occurrence(), records[5].occurrence());
}
