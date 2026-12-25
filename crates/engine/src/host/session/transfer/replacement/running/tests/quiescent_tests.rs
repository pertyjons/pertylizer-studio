//! Fenced interruption proves the actual begun pair before changing either owner.
use super::*;
use crate::host::session::transfer::replacement::ObservationReplacementOutcome;

#[test]
fn fenced_reset_interruption_keeps_actual_owners_until_collection_without_fake_rendering() {
    for prefix in [0, 1, 17, 63] {
        for health in 0..3 {
            let (mut control, mut audio) = playing();
            let old_plan = audio.plan_id();
            let at = audio.clock();
            let mut next = begin(&mut audio, candidate(&mut control, at, None));
            if prefix != 0 {
                fade(&mut audio, &mut next, prefix);
            }
            match health {
                0 => {}
                1 => audio.close_after_quiescence().unwrap(),
                2 => {
                    // The public ordinary entry faults instead of bypassing a fade.
                    let mut output = [9.0; 1];
                    assert!(
                        audio
                            .render(
                                AudioBlockMut::new(&mut output, 1, ChannelLayout::Mono).unwrap()
                            )
                            .is_err()
                    );
                    assert_eq!(output, [0.0]);
                }
                _ => unreachable!(),
            }
            let original_fault = audio.fault;
            let clocks = (audio.clock(), next.audio.clock());
            let carry = (
                audio.renderer.carry_frames(),
                next.audio.renderer.carry_frames(),
            );
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| audio
                    .interrupt_running_reset_after_quiescence(&mut next)
                    .unwrap()),
                0
            );
            assert_eq!(audio.fault, original_fault);
            assert_eq!((audio.clock(), next.audio.clock()), clocks);
            assert_eq!(
                (
                    audio.renderer.carry_frames(),
                    next.audio.renderer.carry_frames()
                ),
                carry
            );
            assert_eq!(next.audio.plan_id(), old_plan);
            assert!(next.audio.runtime.closed);
            assert!(audio.runtime.closed);
            assert!(!audio.running_transition);
            assert!(control.has_replacements());
            assert_eq!(
                next.outcome(),
                Some(PlanReplacementOutcome::Interrupted(SessionSnapshot {
                    clock: clocks.0,
                    playback: PlaybackState::Unavailable
                }))
            );
            let receipt = control.collect_replacement(next).unwrap();
            assert!(matches!(
                receipt.outcome,
                PlanReplacementOutcome::Interrupted(_)
            ));
            assert_eq!(control.plan_id(), audio.plan_id());
            assert_ne!(control.plan_id(), old_plan);
            assert!(!control.has_replacements());
            assert!(matches!(
                control.prepare_play(audio.clock()),
                Err(SessionError::Closed)
            ));
        }
    }
}

#[test]
fn fenced_reset_interruption_refuses_unbegun_foreign_observed_and_inconsistent_pairs_unchanged() {
    let (mut control, mut audio) = playing();
    let mut next = candidate(&mut control, audio.clock(), None);
    assert!(matches!(
        audio.interrupt_running_reset_after_quiescence(&mut next),
        Err(PlanReplacementError::State)
    ));
    assert!(next.outcome().is_none());
    assert_eq!(next.running.as_ref().unwrap().stage, RunningStage::Ready);
    let mut next = begin(&mut audio, next);
    let (mut foreign_control, mut foreign) = playing();
    let foreign_at = foreign.clock();
    let mut foreign_packet = begin(
        &mut foreign,
        candidate(&mut foreign_control, foreign_at, None),
    );
    assert!(foreign.running_transition);
    let foreign_state = (
        foreign.origin,
        foreign.state(),
        foreign.clock(),
        foreign.fault,
    );
    assert!(
        foreign
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    assert_eq!(
        (
            foreign.origin,
            foreign.state(),
            foreign.clock(),
            foreign.fault
        ),
        foreign_state
    );
    assert!(next.outcome().is_none());
    assert_eq!(next.running.as_ref().unwrap().stage, RunningStage::Fading);

    // Each deliberately inconsistent proof must refuse before touching state.
    let original_outcome = next.observation_outcome;
    next.observation_outcome = ObservationReplacementOutcome::NotAttempted;
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    next.observation_outcome = original_outcome;
    let original_table = next.outgoing_table.take();
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    next.outgoing_table = original_table;
    audio.running_transition = false;
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    audio.running_transition = true;
    let origin = next.control.origin;
    next.control.origin = foreign.origin;
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    next.control.origin = origin;
    let old_plan = next.old_plan;
    next.old_plan = audio.plan_id();
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    next.old_plan = old_plan;
    let incoming_plan = next.plan;
    next.plan = next.audio.plan_id();
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    next.plan = incoming_plan;
    let outgoing_origin = next.audio.origin;
    next.audio.origin.generation = foreign.origin.generation;
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    next.audio.origin = outgoing_origin;
    next.audio.origin.epoch = foreign.origin.epoch;
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    next.audio.origin = outgoing_origin;
    next.audio.origin.table = foreign.origin.table;
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    next.audio.origin = outgoing_origin;
    let old_serial = next.audio.publication_serial;
    next.audio.publication_serial += 1;
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    next.audio.publication_serial = old_serial;
    let watermark = next.command_watermark;
    next.command_watermark += 1;
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    next.command_watermark = watermark;
    audio.runtime.held = 1;
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    audio.runtime.held = 0;
    let faded = next.running.as_ref().unwrap().faded;
    next.running.as_mut().unwrap().faded = FrameCount::new(17);
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    next.running.as_mut().unwrap().faded = faded;
    assert!(next.outcome().is_none());
    assert!(audio.fault.is_none());
    assert!(!audio.runtime.closed);
    assert!(audio.running_transition);
    fade(&mut audio, &mut next, 64);
    let outcome = next.outcome();
    assert!(
        audio
            .interrupt_running_reset_after_quiescence(&mut next)
            .is_err()
    );
    assert_eq!(next.outcome(), outcome);
    let receipt = control.collect_replacement(next).unwrap();
    assert!(matches!(
        receipt.outcome,
        PlanReplacementOutcome::Installed(_)
    ));
    assert!(render(&mut audio, 64).iter().all(|sample| *sample == 1.0));
    fade(&mut foreign, &mut foreign_packet, 64);
    let receipt = foreign_control.collect_replacement(foreign_packet).unwrap();
    assert!(matches!(
        receipt.outcome,
        PlanReplacementOutcome::Installed(_)
    ));
    assert!(render(&mut foreign, 64).iter().all(|sample| *sample == 1.0));
}
