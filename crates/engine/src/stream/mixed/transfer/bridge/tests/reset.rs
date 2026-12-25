//! Notes and commands across a sealed reset.
use super::*;

#[test]
fn an_old_onset_key_up_staged_while_sealed_is_consumed_as_reset_and_never_reaches_the_successor() {
    for running in [false, true] {
        let mut rig = ResetRig::with_running(running);
        let on = sounding_old_note(&mut rig);
        rig.seal().expect("seal");
        assert_eq!(rig.control.reset_ready(), Some(B));

        // The key-up arrives before `B`, but the old transfer takes nothing while sealed.
        let off = rig.first.handoff(B_FRAMES - 20, OFF);
        assert_eq!(rig.stage(off), Ok(MixedStaged::Staged));
        assert_eq!(
            rig.pump(),
            Ok(MixedPumpStep::Idle(MixedBridgeWait::ResetSealed { at: B }))
        );
        assert_eq!(rig.control.last_stamp(), Some(SampleTime::new(100)));

        let (retired, old_port) = reset_at_b(&mut rig);
        let receipt = retired.receipt();
        assert_eq!(receipt.at(), B);
        assert_eq!(receipt.ended_at(), SampleTime::new(B_FRAMES + Q));
        let ended: Vec<_> = receipt.ended().collect();
        assert!(matches!(ended[..], [MixedBridgeResetEnd::Tombstoned(_)]));

        // At commit the staged key-up carries the reset; it leaves its lane as a split.
        assert_eq!(
            rig.pump(),
            Ok(MixedPumpStep::Split {
                packet: off.packet,
                split: MixedSplit::AfterRefusedOnset {
                    onset: on.packet,
                    reason: MixedOnsetRefusal::Reset,
                },
            })
        );
        assert_eq!(rig.pump(), Ok(MixedPumpStep::Idle(MixedBridgeWait::Empty)));
        assert_eq!(
            rig.control.lane_charge(rig.first.generation),
            Some((MixedTransferPlaces::NONE, MixedTransferPlaces::NONE))
        );

        let (live, old) = rig.join_committed(retired, old_port);
        assert_eq!(
            old.handles(),
            [(on.packet, MixedRetiredHandle::Ended(ended[0]))],
            "the old handle is ended by the reset group, not by a key-up"
        );
        assert!(old.unclassified().is_empty() && old.unmatched().is_empty());
        assert!(old.bridge().held().is_empty());
        assert_eq!(live.fault(), None);
        assert!(live.held().is_empty() && live.open().is_empty());
        assert!(
            live.transfer().outstanding().is_empty() && live.transfer().handles().is_empty(),
            "the successor never received a release"
        );
    }
}

#[test]
fn an_onset_staged_while_sealed_sounds_in_the_successor_and_its_key_up_releases_it() {
    let mut rig = ResetRig::new();
    rig.release_peer(1 << 16);
    rig.render_to(B_FRAMES - Q);
    rig.seal().expect("seal");
    let on = rig.first.handoff(B_FRAMES - 30, ON);
    assert_eq!(rig.stage(on), Ok(MixedStaged::Staged));
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Idle(MixedBridgeWait::ResetSealed { at: B }))
    );
    let (retired, old_port) = reset_at_b(&mut rig);
    assert_eq!(retired.receipt().ended().count(), 0);

    let boundary = rig.control.audio_boundary();
    assert!(boundary > B, "the live clock is now the successor's");
    let Ok(MixedPumpStep::Forwarded { packet, stamp, .. }) = rig.pump() else {
        panic!("the staged onset goes to the successor");
    };
    assert_eq!((packet, stamp), (on.packet, boundary));
    rig.render(Q).expect("successor callback");
    let reports = rig.collect();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].nominal_at(), SampleTime::new(B_FRAMES - 30));
    assert!(reports[0].executed_at() >= B);
    assert!(matches!(
        reports[0].outcome(),
        MixedBridgeOutcome::NoteOn(Ok(_))
    ));

    let off = rig
        .first
        .handoff(rig.control.audio_boundary().as_u64() + 10, OFF);
    assert_eq!(rig.stage(off), Ok(MixedStaged::Staged));
    assert!(
        matches!(rig.pump(), Ok(MixedPumpStep::Forwarded { packet, .. }) if packet == off.packet)
    );
    rig.render(Q).expect("successor callback");
    let reports = rig.collect();
    assert!(matches!(
        reports[..],
        [MixedBridgeReport {
            outcome: MixedBridgeOutcome::KeyUp {
                result: Ok(MixedKeyUpRetired::Released(_)),
                onset,
            },
            ..
        }] if onset == on.packet
    ));
    let (live, old) = rig.join_committed(retired, old_port);
    assert!(live.open().is_empty() && live.tombstones().is_empty());
    assert!(old.handles().is_empty() && old.unclassified().is_empty());
}

#[test]
fn same_key_old_up_new_down_new_up_pair_each_key_up_with_its_own_onset_across_commit() {
    let mut rig = ResetRig::new();
    let old_on = sounding_old_note(&mut rig);
    rig.seal().expect("seal");
    let old_up = rig.first.handoff(B_FRAMES - 30, OFF);
    let new_on = rig.first.handoff(B_FRAMES - 20, ON);
    let new_up = rig.first.handoff(B_FRAMES - 10, OFF);
    for handoff in [old_up, new_on, new_up] {
        assert_eq!(rig.stage(handoff), Ok(MixedStaged::Staged));
    }
    let (retired, old_port) = reset_at_b(&mut rig);
    let steps = pump_all(&mut rig);
    assert_eq!(steps.len(), 3);
    assert_eq!(
        steps[0],
        MixedPumpStep::Split {
            packet: old_up.packet,
            split: MixedSplit::AfterRefusedOnset {
                onset: old_on.packet,
                reason: MixedOnsetRefusal::Reset,
            },
        }
    );
    assert!(matches!(steps[1], MixedPumpStep::Forwarded { packet, .. } if packet == new_on.packet));
    assert!(matches!(steps[2], MixedPumpStep::Forwarded { packet, .. } if packet == new_up.packet));
    rig.render(Q).expect("successor callback");
    let pairs: Vec<_> = rig
        .collect()
        .iter()
        .filter_map(|report| match report.outcome() {
            MixedBridgeOutcome::KeyUp { onset, result } => Some((
                report.packet().expect("a source report"),
                onset,
                result.is_ok(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(pairs, [(new_up.packet, new_on.packet, true)]);
    let (live, old) = rig.join_committed(retired, old_port);
    assert!(live.open().is_empty());
    assert_eq!(old.handles().len(), 1);
    assert_eq!(old.handles()[0].0, old_on.packet);
}

#[test]
fn a_sealed_command_unserved_by_the_old_owner_refuses_the_offer_until_audio_serves_it() {
    let mut rig = ResetRig::new();
    rig.release_peer(1 << 16);
    rig.render_to(B_FRAMES - Q);
    let late = rig.first.handoff(B_FRAMES - 10, ON);
    assert_eq!(rig.stage(late), Ok(MixedStaged::Staged));
    assert!(matches!(rig.pump(), Ok(MixedPumpStep::Forwarded { .. })));
    rig.seal().expect("a stamp before B may be sealed");
    assert_eq!(
        rig.control.reset_ready(),
        None,
        "the command is outstanding"
    );
    assert_eq!(rig.offer(), Err(MixedBridgeResetRefusal::IngressPending));

    // The callback before `B` serves it; once collected the bridge reports ready.
    rig.render(Q).expect("callback before B");
    assert_eq!(rig.control.reset_ready(), None, "not yet collected");
    assert_eq!(rig.collect().len(), 1);
    assert_eq!(rig.control.reset_ready(), Some(B));
    let (retired, old_port) = reset_at_b(&mut rig);
    assert_eq!(
        retired.receipt().ended().count(),
        1,
        "the late onset sounded"
    );
    let (_, old) = rig.join_committed(retired, old_port);
    assert!(matches!(
        old.handles(),
        [(packet, MixedRetiredHandle::Ended(_))] if *packet == late.packet
    ));
}

#[test]
fn a_withdrawn_successor_is_abandoned_and_waiting_heads_forward_to_the_old_owner_in_order() {
    let mut rig = ResetRig::new();
    rig.release_peer(1 << 16);
    rig.render_to(B_FRAMES - 2 * Q);
    rig.seal().expect("seal");
    let first_on = rig.first.handoff(B_FRAMES - 100, ON);
    let second_on = rig.first.handoff(B_FRAMES - 90, [0x90, 62, 100]);
    for handoff in [first_on, second_on] {
        assert_eq!(rig.stage(handoff), Ok(MixedStaged::Staged));
    }
    rig.offer().expect("offer");
    let returned = rig.wrapper.withdraw_pending().expect("pending successor");
    let next = rig
        .control
        .abandon_reset(&returned)
        .expect("a withdrawn successor is fresh");
    assert_eq!(rig.control.reset_ready(), None);
    let steps = pump_all(&mut rig);
    let forwarded: Vec<_> = steps
        .iter()
        .map(|step| match step {
            MixedPumpStep::Forwarded { packet, .. } => *packet,
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(forwarded, [first_on.packet, second_on.packet]);
    rig.render(Q).expect("old callback");
    assert_eq!(rig.collect().len(), 2, "the old owner served both");

    let (audio, audio_port) = returned.into_parts();
    let next_port = rig.next_port.take().expect("successor port");
    let teardown = next
        .join(audio, Some(next_port), Some(audio_port))
        .expect("the abandoned successor joins");
    assert_eq!(
        teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );
    assert!(teardown.held().is_empty() && teardown.transfer().unserved().is_empty());
}

#[test]
fn staging_never_waits_while_sealed_and_only_a_refused_key_up_leaves_its_lane() {
    let mut rig = ResetRig::new();
    rig.release_peer(1 << 16);
    rig.render_to(B_FRAMES - Q);
    rig.seal().expect("seal");
    // Eight cells hold four onsets with their protected key-up places.
    let onsets: Vec<_> = (0..4_u8)
        .map(|offset| {
            rig.first
                .handoff(400 + u64::from(offset), [0x90, 60 + offset, 100])
        })
        .collect();
    for &onset in &onsets {
        assert_eq!(rig.stage(onset), Ok(MixedStaged::Staged));
    }
    let refused = rig.first.handoff(410, [0x90, 70, 100]);
    assert_eq!(
        rig.stage(refused),
        Ok(MixedStaged::Split(MixedSplit::StageFull))
    );
    let bend = rig.first.handoff(411, [0xE0, 0, 0x40]);
    assert_eq!(
        rig.stage(bend),
        Ok(MixedStaged::Split(MixedSplit::StageFull))
    );
    // Key-ups spend their onsets' protected places and are never refused for capacity.
    for (offset, onset) in onsets.iter().enumerate() {
        let key = 60 + u8::try_from(offset).expect("key");
        let up = rig.first.handoff(420 + offset as u64, [0x80, key, 0]);
        assert_eq!(rig.stage(up), Ok(MixedStaged::Staged), "{onset:?}");
    }
    let refused_up = rig.first.handoff(430, [0x80, 70, 0]);
    assert_eq!(
        rig.stage(refused_up),
        Ok(MixedStaged::Split(MixedSplit::AfterRefusedOnset {
            onset: refused.packet,
            reason: MixedOnsetRefusal::StageFull,
        }))
    );
    assert_eq!(
        rig.control.lane_charge(rig.first.generation),
        Some((MixedTransferPlaces::new(8), MixedTransferPlaces::NONE))
    );
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Idle(MixedBridgeWait::ResetSealed { at: B }))
    );
    assert_eq!(rig.control.last_stamp(), None, "nothing was forwarded");
}

#[test]
fn a_refused_key_up_head_leaves_its_lane_while_sealed() {
    let mut rig = ResetRig::new();
    rig.release_peer(1 << 16);
    rig.render_to(B_FRAMES - Q);
    // The handle table holds no cell, so the onset is split with its key-up staged.
    let limit = rig.control.state.handles.limit;
    rig.control.state.handles.limit = 0;
    let on = rig.first.handoff(400, ON);
    let up = rig.first.handoff(401, OFF);
    assert_eq!(rig.stage(on), Ok(MixedStaged::Staged));
    assert_eq!(rig.stage(up), Ok(MixedStaged::Staged));
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Split {
            packet: on.packet,
            split: MixedSplit::CommandsFull,
        })
    );
    rig.control.state.handles.limit = limit;
    rig.seal().expect("seal");
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Split {
            packet: up.packet,
            split: MixedSplit::AfterRefusedOnset {
                onset: on.packet,
                reason: MixedOnsetRefusal::CommandsFull,
            },
        })
    );
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Idle(MixedBridgeWait::ResetSealed { at: B }))
    );
}

#[test]
fn a_seal_refusal_returns_the_successor_and_leaves_the_bridge_open() {
    let mut rig = ResetRig::new();
    let sources = rig.sources;
    let refuse = |rig: &mut ResetRig, next: MixedBridgeControl, at: SampleTime| {
        let refused = rig.control.seal_reset(next, at).expect_err("refused seal");
        (refused.reason(), refused.into_successor())
    };
    let next = rig.next_control.take().expect("successor");

    let (reason, next) = refuse(&mut rig, next, SampleTime::new(B_FRAMES + 1));
    assert_eq!(
        reason,
        MixedBridgeSealRefusal::NotBoundary {
            at: SampleTime::new(B_FRAMES + 1)
        }
    );

    // Swapped tie order.
    let swapped = MixedTransferSources::new(sources.second(), sources.first()).expect("sources");
    let (other, _, _) = {
        let MixedBridgeArmed {
            control,
            audio,
            control_port,
            audio_port,
        } = arm_at(B, swapped, fence());
        (
            control,
            control_port,
            Owner::new(audio, audio_port).expect("own port"),
        )
    };
    assert_eq!(
        refuse(&mut rig, other, B).0,
        MixedBridgeSealRefusal::Sources
    );

    // Other bounds.
    let narrower = MixedTransferFence {
        stage_cells: MixedTransferPlaces::new(4),
        ..fence()
    };
    let MixedBridgeArmed { control: other, .. } = arm_at(B, sources, narrower);
    assert_eq!(refuse(&mut rig, other, B).0, MixedBridgeSealRefusal::Bounds);

    // A successor that consumed a source packet.
    let (mut busy, _, _) = successor(sources);
    let packet = MixedSourcePacketId::new(sources.first(), 1).expect("first serial");
    busy.advance_frontier(packet, SampleTime::new(10))
        .expect("frontier");
    assert_eq!(
        refuse(&mut rig, busy, B).0,
        MixedBridgeSealRefusal::SuccessorBusy
    );

    // A command already forwarded at or after `B`.
    rig.release_peer(1 << 16);
    let on = rig.first.handoff(B_FRAMES, ON);
    assert_eq!(rig.stage(on), Ok(MixedStaged::Staged));
    rig.render_to(B_FRAMES - Q);
    assert!(matches!(rig.pump(), Ok(MixedPumpStep::Forwarded { .. })));
    let (reason, next) = refuse(&mut rig, next, B);
    assert_eq!(reason, MixedBridgeSealRefusal::Forwarded { last: B, at: B });
    rig.render(Q).expect("callback before B");
    assert_eq!(rig.collect().len(), 1);

    // The audio clock has passed the boundary.
    rig.render(Q).expect("callback after B");
    let (reason, next) = refuse(&mut rig, next, B);
    assert_eq!(
        reason,
        MixedBridgeSealRefusal::Passed {
            at: B,
            boundary: SampleTime::new(B_FRAMES + Q)
        }
    );

    // A later boundary seals once; a second seal is refused.
    let later = SampleTime::new(B_FRAMES + 4 * Q);
    rig.control.seal_reset(next, later).expect("seal");
    let (third, _, _) = successor(sources);
    assert_eq!(
        refuse(&mut rig, third, later).0,
        MixedBridgeSealRefusal::AlreadySealed { at: later }
    );
    assert_eq!(rig.control.reset_ready(), Some(later));

    // A faulted bridge.
    let mut faulted = ResetRig::new();
    let _halt = faulted.control.report_raw_self_halt();
    let next = faulted.next_control.take().expect("successor");
    assert_eq!(
        refuse(&mut faulted, next, B).0,
        MixedBridgeSealRefusal::Faulted
    );
}

#[test]
fn a_sealed_bridge_refuses_to_join_and_returns_every_part() {
    let mut rig = ResetRig::new();
    rig.seal().expect("seal");
    let ResetRig {
        control,
        port,
        wrapper,
        ..
    } = rig;
    let (active, _) = wrapper.into_owners();
    let (audio, audio_port) = active.into_parts();
    let refused = control
        .join(audio, Some(port), Some(audio_port))
        .expect_err("sealed");
    assert_eq!(
        refused.reason(),
        MixedBridgeJoinError::ResetSealed { at: B }
    );
    let (control, audio, port, audio_port) = refused.into_parts();
    assert_eq!(
        control.reset_ready(),
        Some(B),
        "the bridge came back still sealed"
    );
    assert!(port.is_some() && audio_port.is_some());
    drop(audio);
}

/// Every staged source ID is settled exactly once across stage and pump returns, both
/// collections and both joined teardowns, including an old onset whose result is still
/// uncollected when the old arm joins.
#[test]
fn every_staged_packet_is_accounted_exactly_once_across_both_teardowns() {
    let mut rig = ResetRig::new();
    let mut staged = Vec::new();
    let mut settled = Vec::new();
    let mut stage = |rig: &mut ResetRig, handoff: MixedSourceHandoff, settled: &mut Vec<_>| {
        staged.push(handoff.packet);
        match rig.stage(handoff).expect("stage") {
            MixedStaged::Staged => {}
            MixedStaged::Split(_) => settled.push(handoff.packet),
            MixedStaged::Coalesced { superseded } => settled.push(superseded),
        }
    };
    let record = |steps: Vec<MixedPumpStep>, settled: &mut Vec<_>| {
        for step in steps {
            if let MixedPumpStep::Split { packet, .. }
            | MixedPumpStep::ControllerSplit { packet, .. } = step
            {
                settled.push(packet);
            }
        }
    };
    rig.release_peer(300);
    let held_60 = rig.first.handoff(100, ON);
    let held_62 = rig.first.handoff(110, [0x90, 62, 100]);
    stage(&mut rig, held_60, &mut settled);
    stage(&mut rig, held_62, &mut settled);
    let steps = pump_all(&mut rig);
    record(steps, &mut settled);
    rig.render_to(B_FRAMES - 2 * Q);
    // One old result is collected before the reset, the other never by the bridge.
    let first = rig
        .control
        .collect(&mut rig.port)
        .expect("collect")
        .expect("a served onset");
    settled.push(first.packet().expect("a source report"));

    rig.seal().expect("seal");
    rig.render(Q).expect("callback before B");
    // Staged while sealed: the old key 60's key-up, a new onset on the second source
    // and a bend that will wait outside the successor's window.
    let old_up = rig.first.handoff(420, OFF);
    let new_on = rig.second.handoff(430, [0x91, 64, 100]);
    stage(&mut rig, old_up, &mut settled);
    stage(&mut rig, new_on, &mut settled);
    let (retired, old_port) = reset_at_b(&mut rig);
    // The first source promises nothing before the live clock, so the second's onset
    // need not wait for it.
    let live_at = rig.control.audio_boundary().as_u64();
    let (packet, at) = rig.first.frontier(live_at);
    rig.control.advance_frontier(packet, at).expect("frontier");
    let steps = pump_all(&mut rig);
    record(steps, &mut settled);
    // After commit: key 62's key-up meets its reset tombstone at stage, the new note's
    // key-up goes to the successor and a far onset stays staged.
    let old_up_62 = rig.first.handoff(live_at + 1, [0x80, 62, 0]);
    stage(&mut rig, old_up_62, &mut settled);
    let new_up = rig.second.handoff(live_at + 2, [0x81, 64, 0]);
    stage(&mut rig, new_up, &mut settled);
    let far = rig.first.handoff(live_at + 8 * WINDOW, [0x90, 65, 100]);
    stage(&mut rig, far, &mut settled);
    let steps = pump_all(&mut rig);
    record(steps, &mut settled);
    rig.render(Q).expect("successor callback");
    settled.extend(rig.collect().iter().filter_map(MixedBridgeReport::packet));
    assert_eq!(retired.outstanding(), MixedTransferPlaces::new(1));
    assert_eq!(
        rig.control.held_onsets(rig.first.generation),
        Some(MixedTransferPlaces::new(1))
    );

    let (live, old) = rig.join_committed(retired, old_port);
    settled.extend(live.held().iter().map(|(packet, _)| *packet));
    settled.extend(old.bridge().held().iter().map(|(packet, _)| *packet));
    assert_eq!(staged.len(), 7);
    assert_eq!(settled.len(), staged.len(), "{settled:?}");
    for packet in &staged {
        assert_eq!(
            settled.iter().filter(|settled| *settled == packet).count(),
            1,
            "{packet:?} is settled exactly once"
        );
    }
    assert!(matches!(
        old.bridge().held(),
        [(packet, MixedSourceCustody::Command { place: MixedCommandPlace::Uncollected, .. })]
            if *packet == held_62.packet
    ));
    let mut old_handles: Vec<_> = old
        .handles()
        .iter()
        .map(|(packet, class)| (packet.serial(), *class))
        .collect();
    old_handles.sort_by_key(|(serial, _)| *serial);
    assert_eq!(old_handles.len(), 2);
    assert!(
        old_handles
            .iter()
            .all(|(_, class)| matches!(class, MixedRetiredHandle::Ended(_)))
    );
    assert!(old.unclassified().is_empty() && old.unmatched().is_empty());
    assert_eq!(live.held(), [(far.packet, MixedSourceCustody::Staged)]);
    assert!(live.open().is_empty() && live.tombstones().is_empty());
}
