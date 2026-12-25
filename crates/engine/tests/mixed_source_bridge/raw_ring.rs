//! Source rings and protected raw releases.
use super::*;

// ---------------------------------------------------------------------------------------
// The concrete host: two source rings, the raw owner, the bridge and its queues.

#[test]
fn protected_key_and_pedal_releases_enter_a_saturated_source_ring() {
    let raw = raw_owner(64);
    let (mut producer, mut inbox) =
        SourceInbox::prepare(raw.generations[FIRST], raw.halt.clone(), raw.clocks[FIRST]);
    let mut observations = vec![message(100, note_on(60)), message(101, sustain(true))];
    for tick in 102..116 {
        observations.push(message(tick, bend(8192)));
    }
    assert_eq!(observations.len(), source_custody::SOURCE_CELLS);
    for observation in &observations {
        assert!(producer.submit_owned(*observation).is_ok());
    }
    assert_eq!(inbox.occupied_len(), source_custody::SOURCE_CELLS);

    let key_up = message(116, note_off(60));
    let lift = message(117, sustain(false));
    assert!(producer.submit_owned(key_up).is_ok());
    assert!(producer.submit_owned(lift).is_ok());
    assert_eq!(inbox.occupied_len(), source_custody::SOURCE_CELLS + 2);

    let ordinary = message(118, bend(8192));
    let retry = match producer.submit_owned(ordinary) {
        Err(SourceOwnedSendError::Retry(token)) => token,
        other => panic!("ordinary traffic must wait behind protected releases: {other:?}"),
    };
    let mut observed = Vec::new();
    while let Some(head) = inbox.peek_handoff() {
        observed.push(head.observation());
        assert_eq!(inbox.commit_handoff(head), Ok(head));
    }
    assert_eq!(observed, [observations, vec![key_up, lift]].concat());
    assert_eq!(inbox.occupied_len(), 0);
    assert!(producer.retry_owned(retry).is_ok());
    assert_eq!(
        inbox.peek_handoff().map(SourceHandoff::observation),
        Some(ordinary)
    );
}

#[test]
fn source_ring_keeps_all_eighty_protected_releases_under_ordinary_pressure() {
    let raw = raw_owner(64);
    let (mut producer, mut inbox) =
        SourceInbox::prepare(raw.generations[FIRST], raw.halt.clone(), raw.clocks[FIRST]);
    let mut tick = 100_u64;
    for key in 0..64_u8 {
        assert!(producer.submit_owned(message(tick, note_on(key))).is_ok());
        let head = inbox.peek_handoff().expect("accepted onset head");
        assert_eq!(inbox.commit_handoff(head), Ok(head));
        tick += 1;
    }
    for channel in 0..16_u8 {
        let down = Midi1Input::from_bytes([0xb0 + channel, 64, 127]).expect("pedal down");
        assert!(producer.submit_owned(message(tick, down)).is_ok());
        let head = inbox.peek_handoff().expect("accepted pedal head");
        assert_eq!(inbox.commit_handoff(head), Ok(head));
        tick += 1;
    }
    assert_eq!(inbox.occupied_len(), 0);
    for _ in 0..source_custody::SOURCE_CELLS {
        assert!(producer.submit_owned(message(tick, bend(8192))).is_ok());
        tick += 1;
    }
    for key in 0..64_u8 {
        assert!(producer.submit_owned(message(tick, note_off(key))).is_ok());
        tick += 1;
    }
    for channel in 0..16_u8 {
        let up = Midi1Input::from_bytes([0xb0 + channel, 64, 0]).expect("pedal lift");
        assert!(producer.submit_owned(message(tick, up)).is_ok());
        tick += 1;
    }
    assert_eq!(inbox.occupied_len(), source_custody::SOURCE_CELLS + 80);
    let next = message(tick, bend(8192));
    assert!(matches!(
        producer.submit_owned(next),
        Err(SourceOwnedSendError::Retry(_))
    ));
}

#[test]
fn retrying_an_ordinary_packet_keeps_fifo_before_its_protected_key_up() {
    let raw = raw_owner(64);
    let (mut producer, mut inbox) =
        SourceInbox::prepare(raw.generations[FIRST], raw.halt.clone(), raw.clocks[FIRST]);
    assert!(producer.submit_owned(message(100, note_on(60))).is_ok());
    for tick in 101..116 {
        assert!(producer.submit_owned(message(tick, bend(8192))).is_ok());
    }
    let ordinary = message(116, bend(12_288));
    let token = match producer.submit_owned(ordinary) {
        Err(SourceOwnedSendError::Retry(token)) => token,
        other => panic!("ordinary packet should wait for its FIFO place: {other:?}"),
    };
    let first = inbox.peek_handoff().expect("onset head");
    assert_eq!(inbox.commit_handoff(first), Ok(first));
    assert_eq!(first.observation(), message(100, note_on(60)));
    assert!(producer.retry_owned(token).is_ok());
    let key_up = message(117, note_off(60));
    assert!(producer.submit_owned(key_up).is_ok());
    let mut observed = Vec::new();
    while let Some(head) = inbox.peek_handoff() {
        observed.push(head.observation());
        assert_eq!(inbox.commit_handoff(head), Ok(head));
    }
    assert_eq!(observed[15], ordinary);
    assert_eq!(observed[16], key_up);
    assert!(!raw.halt.is_requested());
}

#[test]
fn a_sixty_fifth_held_note_reports_a_protected_overrun() {
    let mut raw = raw_owner(64);
    let (mut producer, mut inbox) =
        SourceInbox::prepare(raw.generations[FIRST], raw.halt.clone(), raw.clocks[FIRST]);
    for key in 0..64_u8 {
        assert!(
            producer
                .submit_owned(message(100 + u64::from(key), note_on(key)))
                .is_ok()
        );
        let head = inbox.peek_handoff().expect("accepted onset");
        assert_eq!(inbox.commit_handoff(head), Ok(head));
    }
    let excess = message(164, note_on(64));
    assert!(matches!(
        producer.submit_owned(excess),
        Err(SourceOwnedSendError::Refused(
            source_custody::SourceSendError::Invalid(original, InputError::ProtectedCapacity)
        )) if original == excess
    ));
    assert_eq!(
        inbox.unresolved_failure(),
        Some((excess, InputError::ProtectedCapacity))
    );
    assert_eq!(
        raw.control.record_pre_ring_failure(
            raw.generations[FIRST],
            excess,
            InputError::ProtectedCapacity
        ),
        Ok(())
    );
}

#[test]
fn source_reservation_overrun_is_not_reported_as_retry_expiry() {
    let mut rig = Rig::new(Setup::default());
    for key in 0..64_u8 {
        assert!(
            rig.producer(FIRST)
                .submit_owned(message(100 + u64::from(key), note_on(key)))
                .is_ok()
        );
        let head = rig.inboxes[FIRST].peek_handoff().expect("source head");
        assert_eq!(rig.inboxes[FIRST].commit_handoff(head), Ok(head));
    }
    let excess = message(164, note_on(64));
    assert!(matches!(
        rig.producer(FIRST).submit_owned(excess),
        Err(SourceOwnedSendError::Refused(
            source_custody::SourceSendError::Invalid(_, InputError::ProtectedCapacity)
        ))
    ));
    rig.stage_all();
    assert_eq!(
        rig.pre_ring,
        vec![(FIRST, excess, InputError::ProtectedCapacity)]
    );
    assert_eq!(rig.pre_ring_recorded, [Ok(())]);
    assert_eq!(
        rig.control.fault(),
        Some(MixedBridgeFault::Source {
            connection: rig.generation(FIRST),
            fault: MixedSourceFault::PreRing(InputError::ProtectedCapacity),
        })
    );
}

#[test]
fn a_full_stage_lane_keeps_its_protected_key_up_and_lift_and_refuses_a_new_down_whole() {
    let mut rig = Rig::new(Setup {
        cells: 4,
        ..Setup::default()
    });
    // The silent peer keeps every head staged while the onset and the effective down
    // fill the lane with their own cells and protected places.
    rig.send_all(
        FIRST,
        &[
            message(100, note_on(60)),
            message(110, sustain(true)),
            message(120, bend(12_288)),
            message(130, note_off(60)),
            message(140, sustain(false)),
            message(150, sustain(true)),
            message(160, note_on(62)),
            message(170, note_off(62)),
            message(180, sustain(false)),
        ],
    );
    rig.stage_all();
    let refused_down = rig.packet_of(FIRST, 150);
    let refused_onset = rig.packet_of(FIRST, 160);
    let split = |split| [Settled::Stage(Ok(MixedStaged::Split(split)))];
    for frames in [120, 150, 160] {
        assert_eq!(
            rig.settled_of(rig.packet_of(FIRST, frames)),
            split(MixedSplit::StageFull),
            "ordinary pressure refuses the message at {frames}"
        );
    }
    assert_eq!(
        rig.settled_of(rig.packet_of(FIRST, 170)),
        split(MixedSplit::AfterRefusedOnset {
            onset: refused_onset,
            reason: MixedOnsetRefusal::StageFull,
        })
    );
    assert_eq!(
        rig.settled_of(rig.packet_of(FIRST, 180)),
        split(MixedSplit::AfterRefusedPedal {
            down: refused_down,
            reason: MixedOnsetRefusal::StageFull,
        }),
        "the refused down's tombstone consumes its lift"
    );
    for frames in [130, 140] {
        assert!(
            rig.settled_of(rig.packet_of(FIRST, frames)).is_empty(),
            "the protected release at {frames} is staged"
        );
    }
    assert_eq!(
        rig.control.lane_charge(rig.generation(FIRST)),
        Some((MixedTransferPlaces::new(4), MixedTransferPlaces::NONE)),
        "the onset, down, key-up and lift fill the lane"
    );
    rig.send(FIRST, frontier(1_000));
    rig.send(SECOND, frontier(1_000));
    rig.step();
    rig.step();
    let onset = rig.packet_of(FIRST, 100);
    assert_eq!(
        rig.report_of(rig.packet_of(FIRST, 130))
            .expect("key-up")
            .outcome(),
        MixedBridgeOutcome::KeyUp {
            onset,
            result: Ok(MixedKeyUpRetired::Sustained),
        }
    );
    assert!(matches!(
        rig.report_of(rig.packet_of(FIRST, 140)).expect("lift").outcome(),
        MixedBridgeOutcome::Lift { result: Ok(lifted), .. }
            if lifted.onsets().eq([onset])
    ));
    assert_eq!(rig.holds(), EventCount::NONE);
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(joined.teardown.tombstones().is_empty());
    assert!(joined.teardown.pedals().is_empty());
    assert!(joined.teardown.open().is_empty());
}
