//! Raw capture beside the bridge.
use super::*;

// ---------------------------------------------------------------------------------------
// Smoke: two sources, real rings, raw links and both stamps.

#[test]
fn two_real_source_rings_feed_raw_and_the_bridge_into_settled_reports() {
    let mut rig = Rig::new(Setup::default());
    rig.send_all(
        FIRST,
        &[
            message(100, note_on(60)),
            message(300, bend(12_288)),
            message(400, note_off(60)),
            frontier(2_000),
        ],
    );
    rig.send_all(
        SECOND,
        &[
            message(150, note_on(64)),
            message(500, note_off(64)),
            frontier(2_000),
        ],
    );
    rig.service();
    assert_eq!(rig.forwarded.len(), 5, "{:?}", rig.waits);
    rig.render_all(&[1_024]);
    rig.collect();
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let on = rig
        .report_of(rig.packet_of(FIRST, 100))
        .expect("onset report");
    let peer = rig
        .report_of(rig.packet_of(SECOND, 150))
        .expect("peer onset");
    let up = rig
        .report_of(rig.packet_of(FIRST, 400))
        .expect("key-up report");
    assert_eq!(
        (on.nominal_at(), on.stamp(), on.executed_at()),
        (at(100), at(100), at(100))
    );
    assert!(on.id() < peer.id(), "stamp order across sources");
    assert_eq!(
        up.outcome(),
        MixedBridgeOutcome::KeyUp {
            onset: rig.packet_of(FIRST, 100),
            result: Ok(MixedKeyUpRetired::Released(identity_of(on))),
        }
    );
    assert!(!silent(&rig.rendered));
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(matches!(
        joined.raw_command_outcomes.as_slice(),
        [(id, LoopTransferOutcome::Command(receipt))]
            if *id == joined.raw_play_id
                && receipt.boundary.command == SessionCommand::Play
                && matches!(receipt.outcome, SessionOutcome::Applied { .. })
    ));
    assert_eq!(
        joined.teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );
    assert!(joined.teardown.held().is_empty());
}

/// Ten 1024-frame rounds from both sources: two overlapping notes each, a bend, their
/// key-ups and a frontier that lets raw deliver the round before it is rendered.
fn round(source: usize, round: u64) -> Vec<InputObservation> {
    let base = 1_024 * round + 64 + 10 * source as u64;
    let low = 48 + 24 * source as u8 + round as u8;
    let high = low + 12;
    vec![
        message(base, note_on(low)),
        message(base + 50, bend(8_192 + 256 * round as u16)),
        message(base + 100, note_on(high)),
        message(base + 400, note_off(low)),
        message(base + 500, note_off(high)),
        frontier(1_024 * round + 700),
    ]
}

/// One run of the rounds. `collect_sound` false never collects a bridge result, so the
/// command ring saturates; raw completions and receipts are collected either way.
fn raw_run(setup: Setup, collect_sound: bool) -> (Joined, Vec<MixedBridgeWait>) {
    let mut rig = Rig::new(setup);
    for number in 0..10 {
        rig.send_all(FIRST, &round(FIRST, number));
        rig.send_all(SECOND, &round(SECOND, number));
        rig.stage_all();
        rig.pump();
        rig.render(1_024)
            .expect("no sound shortage faults a callback");
        if collect_sound {
            rig.collect();
        } else {
            rig.collect_raw();
        }
    }
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    assert!(
        rig.raw_callbacks.iter().all(|ok| *ok),
        "raw rendered every callback"
    );
    let waits = rig.waits.clone();
    let joined = rig.join();
    joined.assert_each_packet_once();
    (joined, waits)
}

#[test]
fn raw_capture_is_identical_without_a_bridge_and_beside_a_starved_one() {
    let (reference, _) = raw_run(
        Setup {
            bridge: false,
            ..Setup::default()
        },
        true,
    );
    let (ample, _) = raw_run(
        Setup {
            cells: 64,
            ..Setup::default()
        },
        true,
    );
    // Two cells per lane, and no result is ever collected.
    let (starved, waits) = raw_run(
        Setup {
            cells: 2,
            ..Setup::default()
        },
        false,
    );
    let raw = raw_trace(&reference.admitted, &reference.receipts);
    assert_eq!(raw_trace(&ample.admitted, &ample.receipts), raw);
    assert_eq!(raw_trace(&starved.admitted, &starved.receipts), raw);
    // Every message was captured on time and every frontier applied: raw was never
    // refused or delayed, whatever the sound path did.
    for receipt in &starved.receipts {
        let expected = match receipt.observation {
            InputObservation::Message { .. } => RawState::Published(CaptureDisposition::Recorded),
            InputObservation::Frontier { .. } => RawState::Fenced,
        };
        assert_eq!(receipt.state, expected, "{receipt:?}");
    }
    assert!(!reference.raw_halted && !starved.raw_halted);
    // The starved bridge really was short: the stage split onsets and consumed their
    // key-ups, and the uncollected ring made heads wait, while the ample one split none.
    let splits = |joined: &Joined| {
        joined
            .ledger()
            .iter()
            .filter(|(_, _, sound)| {
                matches!(
                    sound,
                    Settled::Stage(Ok(MixedStaged::Split(
                        MixedSplit::StageFull | MixedSplit::AfterRefusedOnset { .. }
                    )))
                )
            })
            .count()
    };
    assert!(splits(&starved) > 0, "the starved stage split onsets");
    assert_eq!(splits(&ample), 0);
    assert!(waits.contains(&MixedBridgeWait::Commands), "{waits:?}");
    assert!(
        starved
            .ledger()
            .iter()
            .any(|(_, _, sound)| matches!(sound, Settled::Held(MixedSourceCustody::Staged))),
        "heads were still waiting at teardown"
    );
}

// ---------------------------------------------------------------------------------------
// The publication window: a future head waits in its stage cell, not in the ingress queue.

#[test]
fn a_head_beyond_the_next_publication_window_waits_in_its_cell_and_executes_on_time() {
    let window = FrameCount::new(BLOCK);
    assert!(
        profile().limits().events().forward_event_horizon() > FrameCount::new(4 * BLOCK),
        "this head lies inside the horizon, so only the window can hold it back"
    );
    let mut rig = Rig::new(Setup::default());
    let start = rig.control.audio_boundary();
    let far = start.as_u64() + 3 * BLOCK + 100;
    rig.send_all(
        FIRST,
        &[
            message(far, note_on(60)),
            message(far + 10, note_off(60)),
            frontier(far + 20),
        ],
    );
    rig.send(SECOND, frontier(far + 20));
    rig.service();
    assert!(rig.forwarded.is_empty(), "nothing entered the command ring");
    assert_eq!(
        rig.waits.last(),
        Some(&MixedBridgeWait::Window {
            stamp: at(far),
            end: start.checked_add(window).expect("representable"),
        })
    );
    assert_eq!(
        rig.control.lane_charge(rig.generation(FIRST)),
        Some((MixedTransferPlaces::new(2), MixedTransferPlaces::NONE)),
        "the onset and its key-up wait in their cells"
    );
    let mut waited = 0;
    while rig.forwarded.is_empty() {
        rig.render(BLOCK as usize).expect("callback");
        let boundary = rig.control.audio_boundary();
        rig.pump();
        let end = boundary.checked_add(window).expect("representable");
        if rig.forwarded.is_empty() {
            assert!(at(far) >= end, "a head inside the window was held back");
            waited += 1;
        } else {
            assert!(at(far) < end, "forwarded before its window opened");
        }
        assert!(waited < 8, "the window must open");
    }
    assert!(waited >= 2, "the head waited across callbacks");
    rig.render_all(&[BLOCK as usize, BLOCK as usize]);
    rig.collect();
    let on = rig
        .report_of(rig.packet_of(FIRST, far))
        .expect("onset report");
    let up = rig
        .report_of(rig.packet_of(FIRST, far + 10))
        .expect("key-up report");
    for (report, nominal) in [(on, far), (up, far + 10)] {
        assert_eq!(
            (report.nominal_at(), report.stamp(), report.executed_at()),
            (at(nominal), at(nominal), at(nominal)),
            "a waiting head still executes at its own stamp"
        );
    }
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert_eq!(joined.teardown.transfer().counters().beyond_horizon(), 0);
    for packet in [
        on.packet().expect("a source report"),
        up.packet().expect("a source report"),
    ] {
        assert_eq!(
            joined.raw_state(packet),
            RawState::Published(CaptureDisposition::Recorded)
        );
    }
}
