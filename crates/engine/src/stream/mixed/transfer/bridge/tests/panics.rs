//! Panics around a reset boundary.
use super::*;

#[test]
fn a_pending_panic_refuses_the_seal_and_a_due_panic_cancels_a_sealed_reset() {
    for running in [false, true] {
        let mut rig = ResetRig::with_running(running);
        rig.release_peer(1 << 16);
        let (packet, frontier) = rig.first.frontier(1 << 16);
        rig.control
            .advance_frontier(packet, frontier)
            .expect("frontier");
        rig.render_to(256);
        let at = SampleTime::new(300);
        assert_eq!(rig.control.panic(at), Ok(()));
        let refuse = |rig: &mut ResetRig| {
            let next = rig.next_control.take().expect("successor");
            let refused = rig
                .control
                .seal_reset(next, B)
                .expect_err("a pending Panic");
            let reason = refused.reason();
            rig.next_control = Some(refused.into_successor());
            reason
        };
        assert_eq!(
            refuse(&mut rig),
            MixedBridgeSealRefusal::PanicPending { at }
        );
        assert!(matches!(rig.pump(), Ok(MixedPumpStep::Panic { stamp, .. }) if stamp == at));
        assert_eq!(
            refuse(&mut rig),
            MixedBridgeSealRefusal::PanicPending { at }
        );
        rig.render(Q).expect("the Panic's callback");
        assert_eq!(
            refuse(&mut rig),
            MixedBridgeSealRefusal::PanicPending { at }
        );
        let reports = rig.collect();
        assert!(
            matches!(
                reports.as_slice(),
                [report] if report.packet().is_none()
                    && matches!(report.outcome(), MixedBridgeOutcome::Panic(Ok(_)))
            ),
            "{reports:?}"
        );
        // Collection frees the cell, so the reset seals.
        rig.seal().expect("the Panic cell is free");
        rig.render(Q).expect("a later quantum opens");
        assert_eq!(
            rig.control.reset_phase(),
            MixedBridgeResetPhase::Sealed { at: B }
        );
        // Stamped inside `B`'s own quantum, so still due there: it cancels the reset.
        let due = SampleTime::new(B_FRAMES + 10);
        assert_eq!(rig.control.panic(due), Ok(()));
        assert_eq!(
            rig.control.reset_phase(),
            MixedBridgeResetPhase::Cancelled { at: B, panic: due }
        );
        assert_eq!(rig.control.reset_ready(), None);
        assert_eq!(rig.control.panic_pending(), Some(due));
        assert_eq!(rig.offer(), Err(MixedBridgeResetRefusal::PanicCancelled));
        let mut applied = ResetRig::with_running(running);
        applied.render_to(B_FRAMES - Q);
        applied.seal().expect("seal");
        applied.offer().expect("offer");
        applied.open_b();
        assert_eq!(
            rig.control.commit_reset(applied.receipt()).map(drop),
            Err(MixedBridgeCommitRefusal::Cancelled { at: B })
        );
        let (third, _, _) = successor(rig.sources);
        let refused = rig.control.seal_reset(third, B).expect_err("cancelled");
        assert_eq!(
            refused.reason(),
            MixedBridgeSealRefusal::Cancelled { at: B }
        );
        assert_eq!(
            rig.control.reset_phase(),
            MixedBridgeResetPhase::Cancelled { at: B, panic: due },
            "every refusal left the cancelled reset as it was"
        );

        // The Panic forwards to the old transfer, which serves it at its stamp inside `B`.
        let Ok(MixedPumpStep::Panic { id, stamp }) = rig.pump() else {
            panic!("the Panic forwards to the old transfer");
        };
        assert_eq!(stamp, due);
        rig.render_to(B_FRAMES + Q);
        let reports = rig.collect();
        assert!(
            matches!(
                reports.as_slice(),
                [report] if report.id() == id
                    && report.executed_at() == due
                    && matches!(report.outcome(), MixedBridgeOutcome::Panic(Ok(_)))
            ),
            "{reports:?}"
        );
        assert_eq!(rig.wrapper.state(), MixedBridgeResetState::Empty);

        // A cancelled reset refuses the join until abandon returns the successor.
        let ResetRig {
            control,
            port,
            wrapper,
            next_port,
            next_owner,
            ..
        } = rig;
        let (active, secondary) = wrapper.into_owners();
        assert!(secondary.is_none());
        let (audio, audio_port) = active.into_parts();
        let refused = control
            .join(audio, Some(port), Some(audio_port))
            .expect_err("cancelled");
        assert_eq!(
            refused.reason(),
            MixedBridgeJoinError::ResetCancelled { at: B }
        );
        let (mut control, audio, port, audio_port) = refused.into_parts();
        let owner = next_owner.expect("the successor the offer refused");
        let next = control
            .abandon_reset(&owner)
            .expect("a cancelled reset is abandoned");
        assert_eq!(control.reset_phase(), MixedBridgeResetPhase::Open);
        let teardown = control
            .join(audio, port, audio_port)
            .expect("the old arm joins");
        assert_eq!(teardown.panic(), None);
        assert_eq!(
            teardown.transfer().custody(),
            MixedTransferCustody::Complete
        );
        let (next_audio, next_audio_port) = owner.into_parts();
        let teardown = next
            .join(next_audio, next_port, Some(next_audio_port))
            .expect("the abandoned successor joins");
        assert_eq!(teardown.panic(), None);
        assert!(teardown.held().is_empty());
        assert_eq!(
            teardown.transfer().custody(),
            MixedTransferCustody::Complete
        );
    }
}

/// Assert that one collected Panic report ended exactly `expected`, in any group order.
fn assert_panic_ended(report: &MixedBridgeReport, expected: &[MixedSourcePacketId]) {
    let MixedBridgeOutcome::Panic(Ok(panicked)) = report.outcome() else {
        panic!("not an applied Panic: {report:?}");
    };
    let ended: Vec<_> = panicked.ended().map(MixedBridgePanicEnd::onset).collect();
    assert_eq!(ended.len(), expected.len(), "{ended:?}");
    assert!(
        expected.iter().all(|onset| ended.contains(onset)),
        "{ended:?} is not {expected:?}"
    );
}

#[test]
fn a_panic_stamped_after_the_fade_quantum_follows_the_reset_outcome() {
    for running in [false, true] {
        for commit in [true, false] {
            let mut rig = ResetRig::with_running(running);
            let old_on = sounding_old_note(&mut rig);
            rig.seal().expect("seal");
            let new_on = rig.first.handoff(B_FRAMES + 20, [0x90, 64, 100]);
            assert_eq!(rig.stage(new_on), Ok(MixedStaged::Staged));
            rig.offer().expect("offer");
            // The first sample after `B`'s quantum: never due at `B`, so it never cancels.
            let late = SampleTime::new(B_FRAMES + Q);
            assert_eq!(rig.control.panic(late), Ok(()));
            assert_eq!(
                rig.control.reset_phase(),
                MixedBridgeResetPhase::Sealed { at: B }
            );
            assert_eq!(
                rig.pump(),
                Ok(MixedPumpStep::Idle(MixedBridgeWait::ResetSealed { at: B }))
            );
            let (packet, at) = rig.first.frontier(B_FRAMES + 2 * Q);
            rig.control.advance_frontier(packet, at).expect("frontier");
            if commit {
                rig.open_b();
                let (retired, old_port) = rig.commit();
                assert_eq!(
                    retired.receipt().ended().count(),
                    1,
                    "the Reset group ends the old note at B + Q"
                );
                let steps = pump_all(&mut rig);
                assert!(
                    matches!(
                        steps.as_slice(),
                        [
                            MixedPumpStep::Forwarded { packet, .. },
                            MixedPumpStep::Panic { stamp, .. },
                        ] if *packet == new_on.packet && *stamp == late
                    ),
                    "{steps:?}"
                );
                for _ in 0..2 {
                    rig.render(Q).expect("successor callback");
                }
                let reports = rig.collect();
                let [onset, panic] = reports.as_slice() else {
                    panic!("the successor served both: {reports:?}");
                };
                assert_eq!(onset.packet(), Some(new_on.packet));
                assert_eq!(panic.executed_at(), late);
                // The Panic ends only the successor's note.
                assert_panic_ended(panic, &[new_on.packet]);
                let (live, old) = rig.join_committed(retired, old_port);
                assert_eq!(live.panic(), None);
                assert_eq!(old.bridge().panic(), None);
                assert!(matches!(
                    old.handles(),
                    [(packet, MixedRetiredHandle::Ended(_))] if *packet == old_on.packet
                ));
            } else {
                let returned = rig.wrapper.withdraw_pending().expect("pending successor");
                let next = rig
                    .control
                    .abandon_reset(&returned)
                    .expect("the withdrawn successor is fresh");
                let steps = pump_all(&mut rig);
                assert!(
                    matches!(
                        steps.as_slice(),
                        [
                            MixedPumpStep::Forwarded { packet, .. },
                            MixedPumpStep::Panic { stamp, .. },
                        ] if *packet == new_on.packet && *stamp == late
                    ),
                    "{steps:?}"
                );
                rig.render_to(B_FRAMES + 2 * Q);
                let reports = rig.collect();
                let [onset, panic] = reports.as_slice() else {
                    panic!("the old owner served both: {reports:?}");
                };
                assert_eq!(onset.packet(), Some(new_on.packet));
                assert_eq!(panic.executed_at(), late);
                // The Panic ends both notes on the old owner.
                assert_panic_ended(panic, &[old_on.packet, new_on.packet]);
                let ResetRig {
                    control,
                    port,
                    wrapper,
                    next_port,
                    ..
                } = rig;
                let (active, secondary) = wrapper.into_owners();
                assert!(secondary.is_none());
                let (audio, audio_port) = active.into_parts();
                let teardown = control
                    .join(audio, Some(port), Some(audio_port))
                    .expect("the old arm joins");
                assert_eq!(teardown.panic(), None);
                let (next_audio, next_audio_port) = returned.into_parts();
                let teardown = next
                    .join(next_audio, next_port, Some(next_audio_port))
                    .expect("the abandoned successor joins");
                assert_eq!(teardown.panic(), None);
            }
        }
    }
}

/// Audio refuses the successor at `B` for another reason first, and declines the seal. A
/// due Panic accepted after that loses its cancel, waits for the abandon and reaches the
/// old owner. The successor's halt is injected as the successor-fault tests above do:
/// with the old owner stopped and nothing forwarded while sealed, no other boundary
/// refusal can follow an accepted offer through the bridge.
#[test]
fn a_panic_after_a_boundary_refusal_waits_for_abandon_and_reaches_the_old_owner() {
    let mut rig = ResetRig::new();
    let old_on = sounding_old_note(&mut rig);
    let (packet, at) = rig.first.frontier(B_FRAMES + Q);
    rig.control.advance_frontier(packet, at).expect("frontier");
    rig.seal().expect("seal");
    rig.offer().expect("offer");
    let BridgeReset::Sealed { successor, .. } = &rig.control.state.reset else {
        panic!("reset remains sealed");
    };
    successor
        .transfer
        .inner
        .ingress_halt
        .store(true, Ordering::Release);
    rig.open_b();
    assert_eq!(
        rig.wrapper.state(),
        MixedBridgeResetState::Refused {
            at: B,
            reason: MixedBridgeResetRefusal::SuccessorNotFresh,
        }
    );

    // Due inside `B`'s quantum, but audio already declined the seal: the cancel loses.
    let due = SampleTime::new(B_FRAMES + 10);
    assert_eq!(rig.control.panic(due), Ok(()));
    assert_eq!(
        rig.control.reset_phase(),
        MixedBridgeResetPhase::Sealed { at: B }
    );
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Idle(MixedBridgeWait::ResetSealed { at: B }))
    );
    let owner = rig
        .wrapper
        .take_refused()
        .expect("refused successor")
        .into_owner();
    let next = rig
        .control
        .abandon_reset(&owner)
        .expect("the refused successor is fresh");
    assert_eq!(rig.control.reset_phase(), MixedBridgeResetPhase::Open);
    // Audio served `B`'s quantum when it opened it, so the first sample the bridge can
    // still stamp is the next quantum's: the Panic is late, not sample-exact.
    let served = rig.control.audio_boundary();
    assert_eq!(served, SampleTime::new(B_FRAMES + Q));
    let steps = pump_all(&mut rig);
    assert!(
        matches!(steps.as_slice(), [MixedPumpStep::Panic { stamp, .. }] if *stamp == served),
        "{steps:?}"
    );
    rig.render(Q).expect("old callback");
    let reports = rig.collect();
    let [panic] = reports.as_slice() else {
        panic!("the old owner served the Panic: {reports:?}");
    };
    assert_eq!(panic.nominal_at(), due);
    assert_eq!(panic.executed_at(), served);
    assert_panic_ended(panic, &[old_on.packet]);

    let ResetRig {
        control,
        port,
        wrapper,
        next_port,
        ..
    } = rig;
    let (active, secondary) = wrapper.into_owners();
    assert!(secondary.is_none());
    let (audio, audio_port) = active.into_parts();
    let teardown = control
        .join(audio, Some(port), Some(audio_port))
        .expect("the old arm joins");
    assert_eq!(teardown.panic(), None);
    assert_eq!(
        teardown.fault(),
        None,
        "the successor's halt stayed its own"
    );
    let (next_audio, next_audio_port) = owner.into_parts();
    let teardown = next
        .join(next_audio, next_port, Some(next_audio_port))
        .expect("the abandoned successor joins");
    assert_eq!(teardown.panic(), None);
}

/// No successor was offered, so `B` passes undecided and a Panic due there still wins
/// the seal. Accepted after audio rendered its stamp, it reaches the old owner late: the
/// report keeps its nominal stamp and names the later sample it executed at.
#[test]
fn a_due_panic_accepted_after_an_unoffered_boundary_cancels_and_executes_late() {
    let mut rig = ResetRig::new();
    let old_on = sounding_old_note(&mut rig);
    let (packet, at) = rig.first.frontier(B_FRAMES + Q);
    rig.control.advance_frontier(packet, at).expect("frontier");
    rig.seal().expect("seal");
    rig.render_to(B_FRAMES + Q);
    let nominal = SampleTime::new(B_FRAMES - 8);
    assert_eq!(rig.control.panic(nominal), Ok(()));
    assert_eq!(
        rig.control.reset_phase(),
        MixedBridgeResetPhase::Cancelled {
            at: B,
            panic: nominal
        }
    );
    assert!(matches!(
        rig.offer(),
        Err(MixedBridgeResetRefusal::BoundaryPassed { at: B, .. })
    ));
    let opened = SampleTime::new(B_FRAMES + Q);
    let steps = pump_all(&mut rig);
    assert!(
        matches!(steps.as_slice(), [MixedPumpStep::Panic { stamp, .. }] if *stamp == opened),
        "{steps:?}"
    );
    rig.render(Q).expect("old callback");
    let reports = rig.collect();
    let [panic] = reports.as_slice() else {
        panic!("the old owner served the Panic: {reports:?}");
    };
    assert_eq!(panic.nominal_at(), nominal);
    assert_eq!(
        panic.executed_at(),
        opened,
        "accepted after audio rendered its stamp, the Panic is late, not sample-exact"
    );
    assert_panic_ended(panic, &[old_on.packet]);
    let owner = rig.next_owner.take().expect("the never-offered successor");
    let next = rig
        .control
        .abandon_reset(&owner)
        .expect("the never-offered successor is fresh");
    let (audio, audio_port) = owner.into_parts();
    let teardown = next
        .join(audio, rig.next_port.take(), Some(audio_port))
        .expect("the abandoned successor joins");
    assert_eq!(teardown.panic(), None);
}

/// Where a cancelling Panic waits when its two arms are torn down.
#[derive(Clone, Copy, Debug)]
enum CancelledPanic {
    /// Waiting for a silent peer, never forwarded.
    Staged,
    /// Forwarded and not yet served.
    Unserved,
    /// Served into audio's park for a later quantum.
    Parked,
    /// Served with its result never collected.
    Uncollected,
}

#[test]
fn a_cancelled_reset_refuses_join_until_abandon_and_every_owner_tears_down_with_the_panic_once() {
    for place in [
        CancelledPanic::Staged,
        CancelledPanic::Unserved,
        CancelledPanic::Parked,
        CancelledPanic::Uncollected,
    ] {
        let mut rig = ResetRig::new();
        if !matches!(place, CancelledPanic::Staged) {
            rig.release_peer(1 << 16);
            let (packet, at) = rig.first.frontier(1 << 16);
            rig.control.advance_frontier(packet, at).expect("frontier");
        }
        rig.render_to(B_FRAMES - 2 * Q);
        rig.seal().expect("seal");
        rig.offer().expect("offer");
        let at = match place {
            CancelledPanic::Parked => SampleTime::new(B_FRAMES + 10),
            _ => SampleTime::new(B_FRAMES - 48),
        };
        assert_eq!(rig.control.panic(at), Ok(()));
        assert!(matches!(
            rig.control.reset_phase(),
            MixedBridgeResetPhase::Cancelled { at: B, .. }
        ));
        let forwarded = match rig.pump() {
            Ok(MixedPumpStep::Panic { id, .. }) => Some(id),
            Ok(MixedPumpStep::Idle(MixedBridgeWait::Peer { .. })) => None,
            other => panic!("{place:?}: {other:?}"),
        };
        let expected = match place {
            CancelledPanic::Staged => MixedSourceCustody::Staged,
            CancelledPanic::Unserved => MixedSourceCustody::Command {
                id: forwarded.expect("forwarded"),
                place: MixedCommandPlace::Unserved,
            },
            CancelledPanic::Parked => {
                rig.render(Q).expect("the callback that parks it");
                MixedSourceCustody::Command {
                    id: forwarded.expect("forwarded"),
                    place: MixedCommandPlace::Parked,
                }
            }
            CancelledPanic::Uncollected => {
                rig.render_to(B_FRAMES + Q);
                assert_eq!(
                    rig.wrapper.state(),
                    MixedBridgeResetState::Refused {
                        at: B,
                        reason: MixedBridgeResetRefusal::PanicCancelled,
                    }
                );
                MixedSourceCustody::Command {
                    id: forwarded.expect("forwarded"),
                    place: MixedCommandPlace::Uncollected,
                }
            }
        };

        let ResetRig {
            control,
            port,
            wrapper,
            next_port,
            ..
        } = rig;
        let (active, secondary) = wrapper.into_owners();
        let successor = secondary.expect("the pending or refused successor");
        let (audio, audio_port) = active.into_parts();
        let refused = control
            .join(audio, Some(port), Some(audio_port))
            .expect_err("cancelled");
        assert_eq!(
            refused.reason(),
            MixedBridgeJoinError::ResetCancelled { at: B }
        );
        let (mut control, audio, port, audio_port) = refused.into_parts();
        let next = control
            .abandon_reset(&successor)
            .expect("the successor is fresh");
        let old = control
            .join(audio, port, audio_port)
            .expect("the old arm joins");
        let (next_audio, next_audio_port) = successor.into_parts();
        let new = next
            .join(next_audio, next_port, Some(next_audio_port))
            .expect("the successor arm joins");
        assert_eq!(old.panic(), Some(expected), "{place:?}");
        assert_eq!(new.panic(), None, "{place:?}: the successor never had it");
        assert!(new.held().is_empty() && new.transfer().outstanding().is_empty());
        for teardown in [&old, &new] {
            assert_eq!(
                teardown.transfer().custody(),
                MixedTransferCustody::Complete,
                "{place:?}"
            );
        }
        let ids: Vec<_> = old
            .transfer()
            .outstanding()
            .iter()
            .chain(new.transfer().outstanding())
            .copied()
            .collect();
        assert_eq!(ids, forwarded.into_iter().collect::<Vec<_>>(), "{place:?}");
    }
}

#[test]
fn the_bridge_arm_requires_the_release_share_for_one_compiled_panic_cut() {
    let profile = history_tests::mixed_profile();
    let depth = MixedJoinedPrepared::transfer_capacity(&profile).get();
    let events = profile.limits().events();
    let capacity = events.queues().performance_ingress_capacity();
    let holds = events.shares().release_hold_capacity();
    // The live backlog's share alone, with nothing left for a compiled Panic cut.
    let below = history_tests::profile_with_release_limits(
        capacity,
        EventCount::measured(holds.get().min(capacity.get())),
    );
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let first = Source::new("first");
    let second = Source::new("second");
    let sources = MixedTransferSources::new(first.generation, second.generation).expect("sources");
    let refusal = prepared
        .arm_bridge_rehearsal(
            candidate,
            &below,
            sources,
            fence(),
            Ring(HeapRb::new(depth + 1)),
            Ring(HeapRb::new(depth + 1)),
        )
        .expect_err("below the Panic share");
    assert!(
        matches!(
            refusal.reason(),
            MixedTransferArmError::Owner(MixedTransferOwnerRefusal(
                MixedOneShotArmError::CompiledPanicReleaseShare { share, .. }
            )) if share == capacity
        ),
        "{:?}",
        refusal.reason()
    );
    // The single-source rehearsal carries no Panic and arms under the same share.
    let (prepared, candidate, commands, results) = refusal.into_parts();
    let _armed = prepared
        .arm_transfer_rehearsal(candidate, &below, commands, results)
        .expect("the single-source arm needs no Panic share");
}
