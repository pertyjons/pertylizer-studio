//! Actual take custody across packet preparation, refusal and cold destruction.
use super::*;
use crate::{
    host::session::transfer::replacement::{PlanReplacementOutcome, PlanReplacementRefusal},
    recording::pcm::{PcmCaptureStatus, PcmFault, PcmFaultReason, tests as pcm},
};

#[derive(Clone, Copy)]
enum SourceState {
    Armed,
    Capturing,
    Complete,
    Interrupted,
}

fn source(
    control: &mut SessionControl,
    audio: &mut SessionAudio,
    state: SourceState,
) -> Option<crate::recording::pcm::PreparedPcmCapture> {
    let mut request = pcm::request();
    let PlaybackState::Playing(anchor) = audio.state() else {
        panic!("playing fixture")
    };
    request.anchor = anchor;
    request.source_at = audio.clock();
    request.start = audio.clock();
    if matches!(state, SourceState::Armed | SourceState::Interrupted) {
        request.source_at = request.source_at.checked_advance_quantum().unwrap();
        request.start = request.source_at;
    }
    request.end = request
        .start
        .checked_add(FrameCount::new(if matches!(state, SourceState::Complete) {
            64
        } else {
            256
        }))
        .unwrap();
    let capture = control
        .prepare_pcm_capture(request, &pcm::original(), pcm::limits(1_000_000, 1024))
        .unwrap();
    if matches!(state, SourceState::Armed) {
        // Attach this real prepared owner AFTER the replacement becomes Ready.
        return Some(capture);
    }
    pcm::attach(audio, capture);
    if matches!(state, SourceState::Interrupted) {
        let capture = audio.take_pcm_capture().unwrap();
        assert!(matches!(capture.status(), PcmCaptureStatus::Interrupted(_)));
        pcm::attach(audio, capture);
    } else {
        render(audio, 64);
        assert_eq!(
            audio.pcm_capture().unwrap().status(),
            if matches!(state, SourceState::Complete) {
                PcmCaptureStatus::Complete
            } else {
                PcmCaptureStatus::Capturing
            }
        );
    }
    None
}

#[test]
fn reset_packet_never_hides_a_take_during_install_or_interruption() {
    for state in [
        SourceState::Armed,
        SourceState::Capturing,
        SourceState::Complete,
        SourceState::Interrupted,
    ] {
        for interruption in 0..3 {
            let (mut control, mut audio) = playing();
            let ready_capture = source(&mut control, &mut audio, state);
            let at = audio.clock();
            let next = candidate(&mut control, at, None);
            assert!(next.audio.pcm_capture().is_none());
            if let Some(capture) = ready_capture {
                pcm::attach(&mut audio, capture);
            }
            let before = audio.pcm_capture().unwrap();
            let original_binding = (
                before.plan_id(),
                before.window(),
                before.source_generation(),
            );
            let before_status = before.status();
            let bits = before
                .qualified_samples()
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>();
            let mut next = begin(&mut audio, next);
            assert!(next.audio.pcm_capture().is_none());
            let after = audio.pcm_capture().unwrap();
            let expected = match before_status {
                PcmCaptureStatus::Armed | PcmCaptureStatus::Capturing => {
                    PcmCaptureStatus::Interrupted(PcmFault {
                        at,
                        reason: PcmFaultReason::Binding,
                    })
                }
                terminal => terminal,
            };
            assert_eq!(after.status(), expected);
            if interruption == 1 {
                fade(&mut audio, &mut next, 17);
                // A real public render error terminates the in-flight reset.
                let frames =
                    usize::try_from(control.plan().maximum_block_size().as_u64()).unwrap() + 1;
                let mut output = vec![9.0; frames];
                assert!(
                    audio
                        .render_running_replacement(
                            &mut next,
                            crate::render::AudioBlockMut::new(
                                &mut output,
                                frames,
                                crate::quantities::ChannelLayout::Mono
                            )
                            .unwrap()
                        )
                        .is_err()
                );
                assert!(output.iter().all(|v| *v == 0.0));
                assert!(matches!(
                    next.outcome(),
                    Some(PlanReplacementOutcome::Interrupted(_))
                ));
            } else if interruption == 2 {
                fade(&mut audio, &mut next, 17);
                assert_eq!(
                    crate::tests::render_allocation::count_allocs(|| audio
                        .interrupt_running_reset_after_quiescence(&mut next)
                        .unwrap()),
                    0
                );
                assert!(matches!(
                    next.outcome(),
                    Some(PlanReplacementOutcome::Interrupted(_))
                ));
            } else {
                fade(&mut audio, &mut next, 64);
                assert!(matches!(
                    next.outcome(),
                    Some(PlanReplacementOutcome::Installed(_))
                ));
            }
            assert!(next.audio.pcm_capture().is_none());
            let receipt = control.collect_replacement(next).unwrap();
            assert!(matches!(
                receipt.outcome,
                PlanReplacementOutcome::Installed(_) | PlanReplacementOutcome::Interrupted(_)
            ));
            let capture = audio.pcm_capture().unwrap();
            assert_eq!(
                (
                    capture.plan_id(),
                    capture.window(),
                    capture.source_generation()
                ),
                original_binding
            );
            assert_eq!(capture.status(), expected);
            assert_eq!(
                capture
                    .qualified_samples()
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>(),
                bits
            );
            assert_eq!(
                control.pcm_capture_usage().unwrap().unwrap().retained.get(),
                1
            );
            let detached = audio.take_pcm_capture().unwrap();
            assert_eq!(detached.status(), expected);
            assert_eq!(
                detached
                    .qualified_samples()
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>(),
                bits
            );
            drop(detached);
            assert_eq!(
                control.pcm_capture_usage().unwrap().unwrap().retained.get(),
                0
            );
        }
    }
}

#[test]
fn cancelled_and_late_refused_reset_packets_leave_the_actual_take_with_the_old_owner() {
    for cancel in [false, true] {
        let (mut control, mut audio) = playing();
        source(&mut control, &mut audio, SourceState::Capturing);
        let next = candidate(&mut control, audio.clock(), None);
        assert!(next.audio.pcm_capture().is_none());
        if cancel {
            assert_eq!(
                control.cancel_replacement(next).unwrap().outcome,
                PlanReplacementOutcome::Cancelled
            );
        } else {
            render(&mut audio, 64);
            let next = begin(&mut audio, next);
            assert!(next.audio.pcm_capture().is_none());
            assert!(matches!(
                control.collect_replacement(next).unwrap().outcome,
                PlanReplacementOutcome::Refused(PlanReplacementRefusal::LateRunningBoundary { .. })
            ));
        }
        let capture = audio.pcm_capture().unwrap();
        assert_eq!(capture.status(), PcmCaptureStatus::Capturing);
        assert!(!capture.qualified_samples().is_empty());
        assert_eq!(
            control.pcm_capture_usage().unwrap().unwrap().retained.get(),
            1
        );
        assert!(!control.has_replacements());
        assert!(render(&mut audio, 64).iter().all(|sample| *sample == 0.25));
    }
}
