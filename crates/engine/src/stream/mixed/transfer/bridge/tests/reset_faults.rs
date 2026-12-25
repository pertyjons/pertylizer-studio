//! Faults, foreign ports and halted successors.
use super::*;

#[test]
fn an_unsealed_or_foreign_sealed_successor_is_refused_at_offer_and_cannot_be_abandoned() {
    let mut rig = ResetRig::new();
    rig.render_to(B_FRAMES - Q);
    assert_eq!(rig.offer(), Err(MixedBridgeResetRefusal::Unsealed));

    // Sealed for another arm: the offered owner is not the one the seal names.
    let (other, other_port, other_owner) = successor(rig.sources);
    rig.control
        .seal_reset(other, B)
        .expect("seal for the other arm");
    assert_eq!(rig.offer(), Err(MixedBridgeResetRefusal::Unsealed));
    let foreign = rig.next_owner.as_ref().expect("refused owner");
    assert_eq!(
        rig.control.abandon_reset(foreign).map(drop),
        Err(MixedBridgeAbandonRefusal::ForeignOwner)
    );
    let other = rig
        .control
        .abandon_reset(&other_owner)
        .expect("the sealed arm comes back");
    assert_eq!(
        rig.control.abandon_reset(&other_owner).map(drop),
        Err(MixedBridgeAbandonRefusal::NotSealed)
    );
    assert_eq!(
        rig.offer(),
        Err(MixedBridgeResetRefusal::Unsealed),
        "abandon cleared the seal"
    );
    let (audio, audio_port) = other_owner.into_parts();
    let teardown = other
        .join(audio, Some(other_port), Some(audio_port))
        .expect("the abandoned arm joins");
    assert_eq!(
        teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );
}

#[test]
fn a_foreign_receipt_or_an_installed_successor_changes_nothing() {
    // Another reset's receipt.
    let mut other = ResetRig::new();
    other.render_to(B_FRAMES - Q);
    other.seal().expect("seal");
    other.offer().expect("offer");
    other.open_b();
    let foreign = other.receipt();

    let mut rig = ResetRig::new();
    let on = sounding_old_note(&mut rig);
    assert_eq!(
        rig.control.commit_reset(foreign).map(drop),
        Err(MixedBridgeCommitRefusal::NotSealed)
    );
    rig.seal().expect("seal");
    let off = rig.first.handoff(B_FRAMES - 20, OFF);
    assert_eq!(rig.stage(off), Ok(MixedStaged::Staged));
    let before = (
        rig.control.lane_charge(rig.first.generation),
        rig.control.held_onsets(rig.first.generation),
        rig.control.tombstone_count(rig.first.generation),
    );
    assert_eq!(
        rig.control.commit_reset(foreign).map(drop),
        Err(MixedBridgeCommitRefusal::ForeignReceipt)
    );
    let after = (
        rig.control.lane_charge(rig.first.generation),
        rig.control.held_onsets(rig.first.generation),
        rig.control.tombstone_count(rig.first.generation),
    );
    assert_eq!(before, after);
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Idle(MixedBridgeWait::ResetSealed { at: B }))
    );

    // Applied at `B`: the installed successor cannot be abandoned, only committed.
    rig.offer().expect("offer");
    rig.open_b();
    let receipt = rig.receipt();
    let ResetRig {
        mut control,
        mut port,
        wrapper,
        next_port,
        ..
    } = rig;
    let (active, secondary) = wrapper.into_owners();
    assert_eq!(
        control.abandon_reset(&active).map(drop),
        Err(MixedBridgeAbandonRefusal::Installed)
    );
    assert_eq!(
        control.pump(&mut port),
        Ok(MixedPumpStep::Idle(MixedBridgeWait::ResetSealed { at: B })),
        "a refused abandon left the bridge sealed"
    );
    let retired = control.commit_reset(receipt).expect("commit at teardown");
    assert_eq!(
        control.tombstone_count(on.packet.connection()),
        Some(MixedTransferPlaces::NONE),
        "the staged key-up, not the pairing table, carries the reset"
    );
    let (audio, audio_port) = active.into_parts();
    let live = control
        .join(audio, next_port, Some(audio_port))
        .expect("successor joins");
    assert_eq!(live.held(), [(off.packet, MixedSourceCustody::Staged)]);
    let (old_audio, old_audio_port) = secondary.expect("fading old owner").into_parts();
    let old = retired
        .join(old_audio, Some(port), Some(old_audio_port))
        .expect("old arm joins");
    assert!(
        matches!(old.handles(), [(packet, MixedRetiredHandle::Ended(_))] if *packet == on.packet)
    );
}

#[test]
fn a_fault_of_the_fading_old_owner_halts_the_live_bridge() {
    let mut rig = ResetRig::new();
    let _on = sounding_old_note(&mut rig);
    let (mut retired, old_port) = reset_at_b(&mut rig);
    // A foreign port is a terminal fault of the old transfer while its owner fades.
    let fault = MixedBridgeFault::Transfer(MixedTransferFault::ForeignEndpoint);
    assert_eq!(
        retired.collect(&mut rig.port),
        Err(MixedBridgeError::Fault(fault))
    );
    assert!(matches!(
        rig.render(Q),
        Err(
            MixedBridgeResetRenderError::Active(MixedTransferRenderError::RemoteHalt)
                | MixedBridgeResetRenderError::Fading(MixedTransferRenderError::RemoteHalt)
        )
    ));
    assert_eq!(
        rig.pump(),
        Err(MixedBridgeError::Halted(MixedBridgeFault::Transfer(
            MixedTransferFault::Remote
        ))),
        "the wrapper's fault reaches the successor's control (rule 1.8)"
    );
    assert_eq!(retired.fault(), Some(fault));
    // Teardown stays reachable.
    let ResetRig {
        control,
        port,
        wrapper,
        ..
    } = rig;
    let (active, secondary) = wrapper.into_owners();
    let (audio, audio_port) = active.into_parts();
    let live = control
        .join(audio, Some(port), Some(audio_port))
        .expect("successor joins");
    assert!(live.fault().is_some());
    let (old_audio, old_audio_port) = secondary.expect("fading old owner").into_parts();
    let old = retired
        .join(old_audio, Some(old_port), Some(old_audio_port))
        .expect("old arm joins");
    assert_eq!(old.bridge().fault(), Some(fault));
    assert!(old.unclassified().is_empty());
}

#[test]
fn a_fault_after_the_old_owner_retires_halts_the_live_bridge() {
    let mut rig = ResetRig::new();
    let _on = sounding_old_note(&mut rig);
    let (mut retired, _old_port) = reset_at_b(&mut rig);
    while !matches!(rig.wrapper.state(), MixedBridgeResetState::Retired(_)) {
        rig.render(Q).expect("the old owner retires");
    }

    let fault = MixedBridgeFault::Transfer(MixedTransferFault::ForeignEndpoint);
    assert_eq!(
        retired.collect(&mut rig.port),
        Err(MixedBridgeError::Fault(fault))
    );
    assert_eq!(
        rig.pump(),
        Err(MixedBridgeError::Halted(MixedBridgeFault::Transfer(
            MixedTransferFault::Remote
        )))
    );
    assert!(matches!(
        rig.render(Q),
        Err(MixedBridgeResetRenderError::Active(
            MixedTransferRenderError::RemoteHalt
        ))
    ));
}

#[test]
fn a_fault_after_retirement_before_commit_halts_the_sealed_successor() {
    let mut rig = ResetRig::new();
    rig.seal().expect("seal");
    rig.render_to(B.as_u64());
    rig.offer().expect("offer");
    rig.open_b();
    while !matches!(rig.wrapper.state(), MixedBridgeResetState::Retired(_)) {
        rig.render(Q).expect("the old owner retires");
    }
    let receipt = rig.receipt();

    let foreign = rig.next_port.as_mut().expect("successor port");
    let fault = MixedBridgeFault::Transfer(MixedTransferFault::ForeignEndpoint);
    assert_eq!(
        rig.control.collect(foreign),
        Err(MixedBridgeError::Fault(fault))
    );
    assert_eq!(rig.control.fault(), Some(fault));
    let BridgeReset::Sealed { successor, .. } = &rig.control.state.reset else {
        panic!("the reset remains sealed before commit");
    };
    assert_eq!(
        successor.fault(),
        Some(MixedBridgeFault::Transfer(MixedTransferFault::Remote))
    );
    assert!(matches!(
        rig.render(Q),
        Err(MixedBridgeResetRenderError::Active(
            MixedTransferRenderError::RemoteHalt
        ))
    ));
    let retired = rig
        .control
        .commit_reset(receipt)
        .expect("fault does not prevent custody commit");
    let old_port = core::mem::replace(&mut rig.port, rig.next_port.take().expect("successor port"));
    let (live, old) = rig.join_committed(retired, old_port);
    assert_eq!(live.fault(), Some(fault));
    assert_eq!(old.bridge().fault(), Some(fault));
    assert!(old.unclassified().is_empty());
}

#[test]
fn a_foreign_pump_while_sealed_halts_the_successor_before_commit() {
    let mut rig = ResetRig::new();
    rig.seal().expect("seal");
    rig.render_to(B.as_u64());
    rig.offer().expect("offer");
    rig.open_b();
    while !matches!(rig.wrapper.state(), MixedBridgeResetState::Retired(_)) {
        rig.render(Q).expect("the old owner retires");
    }

    let foreign = rig.next_port.as_mut().expect("successor port");
    let fault = MixedBridgeFault::Transfer(MixedTransferFault::ForeignEndpoint);
    assert_eq!(
        rig.control.pump(foreign),
        Err(MixedBridgeError::Fault(fault))
    );
    assert_eq!(rig.control.fault(), Some(fault));
    let BridgeReset::Sealed { successor, .. } = &rig.control.state.reset else {
        panic!("the reset remains sealed before commit");
    };
    assert_eq!(
        successor.fault(),
        Some(MixedBridgeFault::Transfer(MixedTransferFault::Remote))
    );
    assert!(matches!(
        rig.render(Q),
        Err(MixedBridgeResetRenderError::Active(
            MixedTransferRenderError::RemoteHalt
        ))
    ));
    let retired = rig
        .control
        .commit_reset(rig.receipt())
        .expect("the faulted reset still commits");
    let old_port = core::mem::replace(&mut rig.port, rig.next_port.take().expect("successor port"));
    let (live, old) = rig.join_committed(retired, old_port);
    assert_eq!(live.fault(), Some(fault));
    assert_eq!(old.bridge().fault(), Some(fault));
    assert!(old.unclassified().is_empty());
}

#[test]
fn an_inconsistent_old_handle_at_commit_keeps_the_ledger_cause_on_both_arms() {
    let mut rig = ResetRig::new();
    let on = sounding_old_note(&mut rig);
    rig.seal().expect("seal");
    rig.offer().expect("offer");
    rig.open_b();
    while !matches!(rig.wrapper.state(), MixedBridgeResetState::Retired(_)) {
        rig.render(Q).expect("the old owner retires");
    }
    let receipt = rig.receipt();
    rig.control.state.handles.items.clear();

    let retired = rig
        .control
        .commit_reset(receipt)
        .expect("custody still moves");
    assert_eq!(rig.control.fault(), Some(MixedBridgeFault::Ledger));
    assert_eq!(retired.fault(), Some(MixedBridgeFault::Ledger));
    let old_port = core::mem::replace(&mut rig.port, rig.next_port.take().expect("successor port"));
    let (live, old) = rig.join_committed(retired, old_port);
    assert_eq!(live.fault(), Some(MixedBridgeFault::Ledger));
    assert_eq!(live.tombstones(), &[(on.packet, MixedOnsetRefusal::Reset)]);
    assert_eq!(old.bridge().fault(), Some(MixedBridgeFault::Ledger));
    assert_eq!(old.unclassified().len(), 1);
    assert!(old.unmatched().is_empty());
    assert!(old.handles().is_empty());
}

#[test]
fn a_successor_fault_before_an_inconsistent_commit_keeps_its_first_cause() {
    let mut rig = ResetRig::new();
    let on = sounding_old_note(&mut rig);
    rig.seal().expect("seal");
    rig.offer().expect("offer");
    rig.open_b();
    while !matches!(rig.wrapper.state(), MixedBridgeResetState::Retired(_)) {
        rig.render(Q).expect("the old owner retires");
    }
    let receipt = rig.receipt();
    let BridgeReset::Sealed { successor, .. } = &rig.control.state.reset else {
        panic!("reset remains sealed");
    };
    successor
        .transfer
        .inner
        .ingress_halt
        .store(true, Ordering::Release);
    rig.control.state.handles.items.clear();

    let retired = rig.control.commit_reset(receipt).expect("custody moves");
    assert_eq!(
        rig.control.fault(),
        Some(MixedBridgeFault::Transfer(MixedTransferFault::Remote))
    );
    assert_eq!(retired.fault(), Some(MixedBridgeFault::Ledger));
    let old_port = core::mem::replace(&mut rig.port, rig.next_port.take().expect("successor port"));
    let (live, old) = rig.join_committed(retired, old_port);
    assert_eq!(
        live.fault(),
        Some(MixedBridgeFault::Transfer(MixedTransferFault::Remote))
    );
    assert_eq!(live.tombstones(), &[(on.packet, MixedOnsetRefusal::Reset)]);
    assert_eq!(old.bridge().fault(), Some(MixedBridgeFault::Ledger));
    assert_eq!(old.unclassified().len(), 1);
}

#[test]
fn a_successor_fault_before_an_old_fault_keeps_the_live_cause_at_commit() {
    let mut rig = ResetRig::new();
    rig.seal().expect("seal");
    rig.render_to(B.as_u64());
    rig.offer().expect("offer");
    rig.open_b();
    while !matches!(rig.wrapper.state(), MixedBridgeResetState::Retired(_)) {
        rig.render(Q).expect("the old owner retires");
    }
    let receipt = rig.receipt();
    let BridgeReset::Sealed { successor, .. } = &rig.control.state.reset else {
        panic!("reset remains sealed");
    };
    successor
        .transfer
        .inner
        .ingress_halt
        .store(true, Ordering::Release);

    let old_cause = MixedBridgeFault::Transfer(MixedTransferFault::ForeignEndpoint);
    assert_eq!(
        rig.control
            .pump(rig.next_port.as_mut().expect("successor port")),
        Err(MixedBridgeError::Fault(old_cause))
    );
    let live_cause = MixedBridgeFault::Transfer(MixedTransferFault::Remote);
    assert_eq!(rig.control.fault(), Some(old_cause));
    let retired = rig.control.commit_reset(receipt).expect("custody moves");
    assert_eq!(rig.control.fault(), Some(live_cause));
    assert_eq!(retired.fault(), Some(old_cause));
    let old_port = core::mem::replace(&mut rig.port, rig.next_port.take().expect("successor port"));
    let (live, old) = rig.join_committed(retired, old_port);
    assert_eq!(live.fault(), Some(live_cause));
    assert_eq!(old.bridge().fault(), Some(old_cause));
}

#[test]
fn a_successor_halted_at_collect_entry_keeps_its_live_cause() {
    let mut rig = ResetRig::new();
    rig.seal().expect("seal");
    rig.render_to(B.as_u64());
    rig.offer().expect("offer");
    rig.open_b();
    while !matches!(rig.wrapper.state(), MixedBridgeResetState::Retired(_)) {
        rig.render(Q).expect("the old owner retires");
    }
    let receipt = rig.receipt();
    let BridgeReset::Sealed { successor, .. } = &rig.control.state.reset else {
        panic!("reset remains sealed");
    };
    successor
        .transfer
        .inner
        .ingress_halt
        .store(true, Ordering::Release);

    let old_cause = MixedBridgeFault::Transfer(MixedTransferFault::ForeignEndpoint);
    assert_eq!(
        rig.control
            .collect(rig.next_port.as_mut().expect("successor port")),
        Err(MixedBridgeError::Fault(old_cause))
    );
    let BridgeReset::Sealed {
        successor_first, ..
    } = rig.control.state.reset
    else {
        panic!("reset remains sealed");
    };
    assert!(successor_first);
    let retired = rig.control.commit_reset(receipt).expect("custody moves");
    let live_cause = MixedBridgeFault::Transfer(MixedTransferFault::Remote);
    assert_eq!(rig.control.fault(), Some(live_cause));
    assert_eq!(retired.fault(), Some(old_cause));
    let old_port = core::mem::replace(&mut rig.port, rig.next_port.take().expect("successor port"));
    let (live, old) = rig.join_committed(retired, old_port);
    assert_eq!(live.fault(), Some(live_cause));
    assert_eq!(old.bridge().fault(), Some(old_cause));
}

#[test]
fn a_prior_old_audio_halt_wins_over_a_later_ledger_fault_while_sealed() {
    let mut rig = ResetRig::new();
    rig.seal().expect("seal");
    rig.control
        .transfer
        .inner
        .ingress_halt
        .store(true, Ordering::Release);
    let prior = MixedBridgeFault::Transfer(MixedTransferFault::Remote);
    assert_eq!(
        rig.control.halt(MixedBridgeFault::Ledger),
        MixedBridgeError::Fault(prior)
    );
    assert_eq!(rig.control.fault(), Some(prior));
    let BridgeReset::Sealed { successor, .. } = &rig.control.state.reset else {
        panic!("reset remains sealed");
    };
    assert_eq!(successor.fault(), Some(prior));
}

#[test]
fn a_successor_halt_after_collect_entry_does_not_relabel_the_old_fault() {
    let mut rig = ResetRig::new();
    rig.seal().expect("seal");
    let successor_was_halted = rig.control.sealed_successor_halted();
    assert!(!successor_was_halted);

    let old_cause = MixedTransferFault::ForeignEndpoint;
    rig.control.transfer.halt(old_cause);
    let BridgeReset::Sealed { successor, .. } = &rig.control.state.reset else {
        panic!("reset remains sealed");
    };
    successor
        .transfer
        .inner
        .ingress_halt
        .store(true, Ordering::Release);
    rig.control.record_sealed_fault(
        MixedBridgeFault::Transfer(old_cause),
        successor_was_halted,
        Some(MixedBridgeFault::Transfer(old_cause)),
    );
    assert_eq!(
        rig.control.fault(),
        Some(MixedBridgeFault::Transfer(old_cause))
    );
    let BridgeReset::Sealed {
        successor_first, ..
    } = rig.control.state.reset
    else {
        panic!("reset remains sealed");
    };
    assert!(!successor_first);
}

#[test]
fn pumping_with_the_old_port_after_commit_is_a_terminal_foreign_endpoint() {
    let mut rig = ResetRig::new();
    rig.render_to(B_FRAMES - Q);
    let (retired, mut old_port) = reset_at_b(&mut rig);
    let fault = MixedBridgeFault::Transfer(MixedTransferFault::ForeignEndpoint);
    assert_eq!(
        rig.control.pump(&mut old_port),
        Err(MixedBridgeError::Fault(fault))
    );
    assert_eq!(rig.pump(), Err(MixedBridgeError::Halted(fault)));
    assert_eq!(retired.fault(), None, "the old transfer is not blamed");
}
