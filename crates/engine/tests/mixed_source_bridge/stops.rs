//! Stops, cancellations and rejoined owners.
use super::*;

#[test]
fn a_foreign_raw_completion_returns_with_its_owner_and_stops_the_host() {
    let mut donor = Rig::new(Setup::default());
    let mut completion = None;
    for _ in 0..8 {
        donor.render(64).expect("donor callback");
        if let Some(ready) = donor.raw_completions.try_pop() {
            completion = Some(ready);
            break;
        }
    }
    let completion = completion.expect("donor Play completion");
    let mut host = Rig::new(Setup::default());
    host.settle_raw(completion);
    assert!(host.host_halt.is_requested());
    let mut joined = host.join();
    assert_eq!(joined.errors.len(), 1);
    assert_eq!(joined.raw_collect_refusals.len(), 1);
    let (completion, reason) = *joined
        .raw_collect_refusals
        .pop()
        .expect("foreign completion retained");
    assert_eq!(reason, LoopTransferError::Origin);
    donor.settle_raw(completion);
    donor.collect_raw();
    assert!(donor.raw_collect_refusals.is_empty());
    donor.join().assert_each_packet_once();
}

#[test]
fn an_uncollected_raw_credit_returns_both_owners_for_recovery() {
    let mut rig = Rig::new(Setup::default());
    let mut completion = None;
    for _ in 0..8 {
        rig.render(64).expect("raw callback");
        if let Some(ready) = rig.raw_completions.try_pop() {
            completion = Some(ready);
            break;
        }
    }
    let completion = completion.expect("Play completion withheld");
    let joined = rig.join();
    let Some(RawJoinError::Reunion(error)) = joined.raw_join_error else {
        panic!("unresolved transfer must return its owners");
    };
    assert!(matches!(
        error.error(),
        InputCaptureError::Transfer(LoopTransferError::Outstanding)
    ));
    let (mut control, audio) = error.into_split().expect("split owners retained");
    assert!(matches!(control.collect(completion), Ok(Some(_))));
    assert!(
        audio.reunite(control).is_ok(),
        "the retained owners recover"
    );
}

#[test]
fn a_refused_raw_cancel_returns_the_packet_to_its_original_owner() {
    let mut donor = Rig::new(Setup::default());
    let packet = donor
        .callback
        .as_mut()
        .expect("donor callback")
        .packets
        .try_pop()
        .expect("donor Play packet");
    let mut host = Rig::new(Setup::default());
    host.raw_unsent = Some(packet);
    let mut joined = host.join();
    assert_eq!(joined.raw_cancel_refusals.len(), 1);
    let (packet, reason) = joined
        .raw_cancel_refusals
        .pop()
        .expect("foreign packet retained");
    assert_eq!(reason, LoopTransferError::Origin);
    assert!(donor.raw.control.cancel(packet).is_ok());
    let donor = donor.join();
    assert!(donor.raw_join_error.is_none());
}

#[test]
fn joined_stop_can_cancel_an_admitted_unrendered_raw_play() {
    let mut rig = Rig::new(Setup::default());
    rig.callback.as_mut().expect("callback").admit_raw();
    let joined = rig.join();
    assert!(!joined.host_halted);
    assert!(!joined.raw_unexpected_command);
    assert!(matches!(
        joined.raw_command_outcomes.as_slice(),
        [(id, LoopTransferOutcome::Command(receipt))]
            if *id == joined.raw_play_id
                && receipt.boundary.command == SessionCommand::Play
                && receipt.outcome == SessionOutcome::Cancelled
    ));
    assert!(joined.raw_join_error.is_none());
    assert!(joined.errors.is_empty());
}
