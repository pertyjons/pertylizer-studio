use super::*;
use crate::{
    host::session::SessionCommand,
    quantities::{ChannelLayout, SampleRate},
    recording::pcm::{PcmCaptureStatus, PcmFault, PcmFaultReason, tests::*},
    render::AudioBlockMut,
    time::{PlanPosition, SampleTime, StreamAnchor},
};

#[test]
fn real_owning_render_captures_original_bits_and_source_offsets_in_all_partitions() {
    let data = original();
    let req = request();
    let mut baseline = None;
    for partition in [1, 37, 64, 137, 512] {
        let (mut control, mut audio) = setup();
        attach(
            &mut audio,
            control
                .prepare_pcm_capture(req, &data, limits(1_000_000, 1024))
                .unwrap(),
        );
        play(&mut control, &mut audio, SampleTime::ZERO);
        let mut output = Vec::new();
        let mut left = 512;
        while left != 0 {
            let n = left.min(partition);
            output.extend(render(&mut audio, n));
            left -= n;
        }
        assert!(output[..64].iter().all(|v| *v == 0.0));
        assert!(output[64..].iter().all(|v| *v == 0.25));
        let capture = audio.pcm_capture().unwrap();
        capture.validate_complete().unwrap();
        assert_eq!(capture.status(), PcmCaptureStatus::Complete);
        assert_eq!(
            capture
                .qualified_samples()
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            data[32..372]
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>()
        );
        let descriptors = capture.descriptors().collect::<Vec<_>>();
        assert_eq!(descriptors[0].first().as_u64(), 33);
        assert_eq!(descriptors[0].nominal(), req.start);
        assert_eq!(
            descriptors
                .last()
                .unwrap()
                .nominal()
                .checked_add(descriptors.last().unwrap().frames())
                .unwrap(),
            req.end
        );
        let attribution = descriptors
            .iter()
            .map(|d| (d.first(), d.nominal(), d.frames(), d.format()))
            .collect::<Vec<_>>();
        if let Some(expected) = &baseline {
            assert_eq!(expected, &attribution);
        } else {
            baseline = Some(attribution);
        }
    }
}

#[test]
fn play_at_start_and_stop_at_exclusive_end_are_valid_but_early_stop_or_panic_interrupt() {
    for partition in [1, 37, 64, 512] {
        for (end, stop, command) in [
            (192, 192, SessionCommand::Stop),
            (192, 128, SessionCommand::Stop),
            (192, 128, SessionCommand::Panic),
        ] {
            let (mut control, mut audio) = setup();
            let mut req = request();
            req.source_at = SampleTime::ZERO;
            req.start = SampleTime::new(64);
            req.end = SampleTime::new(end);
            req.anchor = StreamAnchor::new(SampleTime::new(64), PlanPosition::ZERO);
            attach(
                &mut audio,
                control
                    .prepare_pcm_capture(req, &original(), limits(1_000_000, 1024))
                    .unwrap(),
            );
            play(&mut control, &mut audio, SampleTime::new(64));
            audio
                .enqueue(
                    (if command == SessionCommand::Panic {
                        control.prepare_panic(SampleTime::new(stop))
                    } else {
                        control.prepare_stop(SampleTime::new(stop))
                    })
                    .unwrap(),
                )
                .unwrap();
            let mut left = 320;
            while left != 0 {
                let n = left.min(partition);
                let _output = render(&mut audio, n);
                left -= n;
            }
            let capture = audio.pcm_capture().unwrap();
            if end == stop {
                capture.validate_complete().unwrap();
            } else {
                assert_eq!(
                    capture.status(),
                    PcmCaptureStatus::Interrupted(PcmFault {
                        at: SampleTime::new(128),
                        reason: PcmFaultReason::Transport
                    })
                );
                assert_eq!(capture.qualified_samples().len(), 128);
                assert!(capture.validate_complete().is_err());
            }
        }
    }
}

#[test]
fn foreign_attach_missed_start_wrong_rate_and_retained_owner_do_not_mutate_capture() {
    let (mut control, _) = setup();
    let (_, mut foreign) = setup();
    let capture = control
        .prepare_pcm_capture(request(), &original(), limits(1_000_000, 1024))
        .unwrap();
    let (capture, error) = foreign.attach_pcm_capture(capture).unwrap_err();
    assert_eq!(error, PcmCaptureError::Foreign);
    assert_eq!(capture.status(), PcmCaptureStatus::Armed);
    let mut wrong = request();
    wrong.format.rate = SampleRate::new(44_100.0).unwrap();
    assert!(matches!(
        control.prepare_pcm_capture(wrong, &original(), limits(1_000_000, 1024)),
        Err(PcmCaptureError::Rate)
    ));
    let (mut control, mut audio) = setup();
    let _output = render(&mut audio, 128);
    let capture = control
        .prepare_pcm_capture(request(), &original(), limits(1_000_000, 1024))
        .unwrap();
    let (capture, error) = audio.attach_pcm_capture(capture).unwrap_err();
    assert_eq!(error, PcmCaptureError::MissedStart);
    assert_eq!(capture.status(), PcmCaptureStatus::Armed);
    let (mut control, mut audio) = setup();
    let capture = control
        .prepare_pcm_capture(request(), &original(), limits(1_000_000, 1024))
        .unwrap();
    attach(&mut audio, capture);
    let second = control
        .prepare_pcm_capture(request(), &original(), limits(1_000_000, 1024))
        .unwrap();
    let (second, error) = audio.attach_pcm_capture(second).unwrap_err();
    assert_eq!(error, PcmCaptureError::Retained);
    assert_eq!(second.status(), PcmCaptureStatus::Armed);
    audio.close_after_quiescence().unwrap();
    assert!(matches!(
        audio.pcm_capture().unwrap().status(),
        PcmCaptureStatus::Interrupted(PcmFault {
            reason: PcmFaultReason::Closed,
            ..
        })
    ));
}

// Corrupt only an already-prepared test activation, cold. The actual publication
// scheduler rejects its deliberate over-emission at nominal quantum 128.
fn scheduled_fault_setup(end: u64) -> (SessionControl, SessionAudio) {
    use crate::{
        quantities::ParameterValue,
        render::{EventEnvelope, EventPayload, TimedEvent},
        time::TimeSource,
    };
    let (plan, stream) = super::super::tests::notes_plan();
    let slot = plan.parameter_addresses()[0].slot;
    let excess = usize::try_from(plan.compiled_event_share().get() + 1).unwrap();
    let (mut control, mut audio) = SessionControl::prepare(
        plan.into(),
        stream,
        super::super::tests::profile(),
        super::super::tests::limits(),
    )
    .unwrap();
    let mut req = request();
    req.source_at = SampleTime::ZERO;
    req.start = SampleTime::ZERO;
    req.end = SampleTime::new(end);
    attach(
        &mut audio,
        control
            .prepare_pcm_capture(req, &original(), limits(1_000_000, 1024))
            .unwrap(),
    );
    let mut command = control.prepare_play(SampleTime::ZERO).unwrap();
    let injected = TimedEvent::new(
        EventEnvelope::new(control.epoch(), SampleTime::new(128), TimeSource::Compiled),
        EventPayload::SetParameter {
            slot,
            value: ParameterValue::ZERO,
        },
    );
    let activation = command.entry.activation.as_mut().unwrap();
    activation
        .events
        .extend(std::iter::repeat_n(injected, excess));
    activation
        .events
        .sort_by_key(|event| event.envelope().time());
    audio.enqueue(command).unwrap();
    (control, audio)
}

#[test]
fn successful_nominal_quanta_survive_later_faults_in_same_or_different_callback() {
    for end in [96, 159] {
        for partition in [1, 37, 64, 512] {
            let (_control, mut audio) = scheduled_fault_setup(end);
            let mut output = vec![0.75; partition];
            let mut failed = false;
            for _ in 0..512 {
                let mut result = Ok(());
                assert_eq!(
                    crate::tests::render_allocation::count_allocs(|| {
                        result = audio.render(
                            AudioBlockMut::new(&mut output, partition, ChannelLayout::Mono)
                                .unwrap(),
                        );
                    }),
                    0
                );
                if let Err(error) = result {
                    assert!(
                        matches!(error, crate::schedule::ScheduledRenderError::EventWindowTooDense { clock, .. } if clock==SampleTime::new(128)),
                        "{error:?}"
                    );
                    assert!(output.iter().all(|v| *v == 0.0));
                    failed = true;
                    break;
                }
            }
            assert!(failed);
            assert_eq!(audio.clock(), SampleTime::new(128));
            let capture = audio.pcm_capture().unwrap();
            if end == 96 {
                capture.validate_complete().unwrap();
                assert_eq!(capture.qualified_samples().len(), 192);
                assert!(capture.tentative().is_none());
            } else {
                assert_eq!(
                    capture.status(),
                    PcmCaptureStatus::Interrupted(PcmFault {
                        at: SampleTime::new(128),
                        reason: PcmFaultReason::Render
                    })
                );
                assert_eq!(capture.qualified_samples().len(), 256);
                let (descriptor, bytes) = capture.tentative().unwrap();
                assert_eq!(descriptor.nominal(), SampleTime::new(128));
                assert_eq!(descriptor.frames().as_u64(), 31);
                assert_eq!(bytes.len(), 62);
                assert!(capture.validate_complete().is_err());
            }
        }
    }
}

#[test]
fn carry_only_calls_emit_nothing_and_geometry_fault_does_not_retract_complete_input() {
    for complete in [false, true] {
        let (mut control, mut audio) = setup();
        let mut req = request();
        req.source_at = SampleTime::ZERO;
        req.start = SampleTime::ZERO;
        req.end = SampleTime::new(if complete { 96 } else { 300 });
        attach(
            &mut audio,
            control
                .prepare_pcm_capture(req, &original(), limits(1_000_000, 1024))
                .unwrap(),
        );
        play(&mut control, &mut audio, SampleTime::ZERO);
        let _output = render(&mut audio, 129);
        let at = audio.clock();
        let samples = audio.pcm_capture().unwrap().qualified_samples().len();
        let _carry = render(&mut audio, 1);
        assert_eq!(audio.clock(), at);
        assert_eq!(
            audio.pcm_capture().unwrap().qualified_samples().len(),
            samples
        );
        let mut malformed = [1.0; 2];
        let mut result = Ok(());
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                result = audio
                    .render(AudioBlockMut::new(&mut malformed, 1, ChannelLayout::Stereo).unwrap());
            }),
            0
        );
        assert!(result.is_err());
        assert_eq!(malformed, [0.0; 2]);
        let capture = audio.pcm_capture().unwrap();
        if complete {
            capture.validate_complete().unwrap();
        } else {
            assert_eq!(
                capture.status(),
                PcmCaptureStatus::Interrupted(PcmFault {
                    at,
                    reason: PcmFaultReason::Render
                })
            );
        }
        assert_eq!(capture.qualified_samples().len(), samples);
    }
}
