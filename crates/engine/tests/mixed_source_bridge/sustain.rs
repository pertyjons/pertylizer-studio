//! Sustain, saturation and fenced peers.
use super::*;

#[test]
fn redundant_pedal_edges_and_unpaired_key_ups_are_split_for_sound_and_kept_by_raw() {
    let mut rig = Rig::new(Setup::default());
    rig.prime();
    // A lift while up, an unpaired key-up, and a second down while down each settle at
    // the stage and spend nothing; the effective down and lift are forwarded.
    rig.send_all(
        FIRST,
        &[
            message(100, sustain(false)),
            message(110, note_off(70)),
            message(120, sustain(true)),
            message(130, sustain(true)),
            message(140, sustain(false)),
            message(150, sustain(false)),
            frontier(1_000),
        ],
    );
    rig.send(SECOND, frontier(1_000));
    rig.service();
    for (frames, split) in [
        (100, MixedSplit::RedundantPedal),
        (110, MixedSplit::Unpaired),
        (130, MixedSplit::RedundantPedal),
        (150, MixedSplit::RedundantPedal),
    ] {
        assert_eq!(
            rig.settled_of(rig.packet_of(FIRST, frames)),
            [Settled::Stage(Ok(MixedStaged::Split(split)))],
            "message at {frames}"
        );
    }
    assert_eq!(rig.forwarded.len(), 2, "only the effective down and lift");
    rig.render(Q).expect("serving callback");
    rig.collect();
    let down = rig.packet_of(FIRST, 120);
    assert_eq!(
        rig.report_of(down).map(|report| report.outcome()),
        Some(MixedBridgeOutcome::PedalDown {
            channel: MidiChannel::CH1,
            result: Ok(MixedTransferPedalDown::Pressed),
        })
    );
    let lift = rig.report_of(rig.packet_of(FIRST, 140)).expect("lift");
    assert!(matches!(
        lift.outcome(),
        MixedBridgeOutcome::Lift { down: paired, result: Ok(lifted), .. }
            if paired == down && lifted.count().get() == 0
    ));
    // Raw records each packet once its own callback renders past the stamp.
    rig.render_all(&[1_024]);
    rig.collect();
    assert!(rig.raw_refused.is_empty() && rig.errors.is_empty());
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(joined.teardown.pedals().is_empty());
    for (packet, state, _) in joined.ledger() {
        assert_eq!(
            state,
            RawState::Published(CaptureDisposition::Recorded),
            "raw keeps {packet:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// Rule 1.1: raw capture is never refused or delayed by the sound path; a silent peer is
// fenced after `W` for sound only.

#[test]
fn a_silent_peer_never_delays_raw_capture_and_is_fenced_after_its_wait_bound() {
    const WAIT: u64 = 256;
    let mut rig = Rig::new(Setup {
        cells: 4,
        peer_wait: WAIT,
        ..Setup::default()
    });
    // The first source floods eight onsets then their key-ups; the second sends nothing,
    // not even a frontier. The host services the ring after every observation.
    for note in 0..8_u8 {
        rig.send(
            FIRST,
            message(100 + 10 * u64::from(note), note_on(60 + note)),
        );
        rig.stage_all();
    }
    for note in 0..8_u8 {
        rig.send(
            FIRST,
            message(200 + 10 * u64::from(note), note_off(60 + note)),
        );
        rig.stage_all();
    }
    rig.pump();
    assert!(
        rig.admitted
            .iter()
            .all(|admitted| admitted.raw_id().is_some()),
        "every observation was raw-admitted"
    );
    assert_eq!(rig.admitted.len(), 16);
    assert!(rig.raw_refused.is_empty());
    assert_eq!(
        rig.waits.last(),
        Some(&MixedBridgeWait::Peer {
            source: rig.generation(SECOND)
        })
    );
    // Two onsets and their key-ups hold the four cells; the other six onsets were split
    // at once and their key-ups consumed by the tombstones.
    let staged = rig
        .admitted
        .iter()
        .filter(|admitted| rig.settled_of(admitted.packet).is_empty())
        .count();
    assert_eq!(staged, 4);
    for note in 2..8_u8 {
        let onset = rig.packet_of(FIRST, 100 + 10 * u64::from(note));
        let key_up = rig.packet_of(FIRST, 200 + 10 * u64::from(note));
        assert_eq!(
            rig.settled_of(onset),
            [Settled::Stage(Ok(MixedStaged::Split(
                MixedSplit::StageFull
            )))]
        );
        assert_eq!(
            rig.settled_of(key_up),
            [Settled::Stage(Ok(MixedStaged::Split(
                MixedSplit::AfterRefusedOnset {
                    onset,
                    reason: MixedOnsetRefusal::StageFull,
                }
            )))]
        );
    }
    let charge = rig.control.lane_charge(rig.generation(FIRST));
    assert_eq!(
        charge,
        Some((MixedTransferPlaces::new(4), MixedTransferPlaces::NONE))
    );

    // Until the audio boundary passes `W` the peer is not fenced and nothing forwards.
    while rig.control.audio_boundary() <= at(WAIT) {
        rig.pump();
        assert!(rig.forwarded.is_empty(), "forwarded before the fence");
        rig.render(Q).expect("unfenced callback");
    }
    rig.pump();
    let fenced_at = rig.control.audio_boundary();
    assert_eq!(fenced_at, at(WAIT + Q as u64), "the first boundary past W");
    assert_eq!(
        rig.forwarded.len(),
        4,
        "the fenced peer no longer blocks sound"
    );
    rig.render(Q).expect("serving callback");
    rig.collect();
    assert!(
        rig.errors.is_empty(),
        "peer silence is no fault: {:?}",
        rig.errors
    );
    for note in 0..2_u8 {
        let onset = rig.report_of(rig.packet_of(FIRST, 100 + 10 * u64::from(note)));
        let key_up = rig.report_of(rig.packet_of(FIRST, 200 + 10 * u64::from(note)));
        let (onset, key_up) = (onset.expect("onset report"), key_up.expect("key-up report"));
        for report in [onset, key_up] {
            assert_eq!(
                report.stamp(),
                fenced_at,
                "the offer uses the audio boundary"
            );
            assert_eq!(
                report.executed_at(),
                fenced_at,
                "executed at the fencing boundary"
            );
            let delay = report.executed_at().as_u64() - report.nominal_at().as_u64();
            assert!(
                delay <= WAIT + Q as u64,
                "the silent peer delayed sound by {delay}, beyond W and one callback"
            );
        }
        assert_eq!(
            key_up.outcome(),
            MixedBridgeOutcome::KeyUp {
                onset: onset.packet().expect("a source report"),
                result: Ok(MixedKeyUpRetired::Released(identity_of(onset))),
            }
        );
    }
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert_eq!(joined.teardown.fault(), None);
    assert!(joined.teardown.tombstones().is_empty());
}

// ---------------------------------------------------------------------------------------
// Rule 1.2: every onset admitted with its release's place keeps that place.

#[test]
fn saturated_stage_commands_and_results_still_release_every_accepted_onset() {
    let mut rig = Rig::new(Setup {
        cells: 10,
        ..Setup::default()
    });
    assert_eq!(depth(), 32, "the fixture saturates a 32-place command ring");
    // Sixteen onsets alternate between the sources, so each forwards as soon as its
    // peer's next message passes it. Together they fill the ring: sixteen commands and
    // sixteen reserved key-up places.
    for note in 0..8_u8 {
        let base = 10 + 2 * u64::from(note);
        rig.send(FIRST, message(base, note_on(60 + note)));
        rig.service();
        rig.send(SECOND, message(base + 1, note_on(80 + note)));
        rig.service();
    }
    // A ninth first-source onset finds no command place, and stays staged at the head.
    rig.send(FIRST, message(30, note_on(68)));
    rig.service();
    rig.send(SECOND, frontier(31));
    rig.service();
    assert_eq!(rig.forwarded.len(), 16);
    assert_eq!(rig.waits.last(), Some(&MixedBridgeWait::Commands));
    // The first lane is now full: eight protected key-up places, the waiting onset and
    // its own. A tenth onset is split, but every key-up still takes its reserved place.
    rig.send(FIRST, message(32, note_on(69)));
    for note in 0..10_u8 {
        rig.send(FIRST, message(40 + u64::from(note), note_off(60 + note)));
    }
    for note in 0..8_u8 {
        rig.send(SECOND, message(50 + u64::from(note), note_off(80 + note)));
    }
    rig.send(FIRST, frontier(10_000));
    rig.send(SECOND, frontier(10_000));
    rig.stage_all();
    let tenth = rig.packet_of(FIRST, 32);
    assert_eq!(
        rig.settled_of(tenth),
        [Settled::Stage(Ok(MixedStaged::Split(
            MixedSplit::StageFull
        )))]
    );
    assert_eq!(
        rig.control.lane_charge(rig.generation(FIRST)),
        Some((MixedTransferPlaces::new(10), MixedTransferPlaces::NONE)),
        "the waiting onset and nine key-ups fill the lane"
    );
    for admitted in rig.admitted.clone() {
        if let InputObservation::Message { input, .. } = admitted.observation
            && matches!(input.event(), Midi1Event::KeyRelease { .. })
            && admitted.packet != rig.packet_of(FIRST, 49)
        {
            assert!(
                rig.settled_of(admitted.packet).is_empty(),
                "a key-up of a staged onset is never refused at the stage"
            );
        }
    }
    // Audio serves the sixteen commands; their results stay uncollected, so the ring
    // stays saturated and the head keeps waiting.
    rig.render(Q).expect("serving callback");
    rig.pump();
    assert_eq!(rig.forwarded.len(), 16);
    assert_eq!(rig.waits.last(), Some(&MixedBridgeWait::Commands));
    // Collection frees the places; everything drains in stamp order.
    for _ in 0..8 {
        rig.collect();
        rig.pump();
        let rendered = rig.render(Q);
        assert!(
            rendered.is_ok(),
            "draining callback: {rendered:?}, raw halt {:?}, errors {:?}, receipts {:?}",
            rig.raw_policy.decision(),
            rig.errors,
            rig.receipts
                .iter()
                .map(|receipt| (&receipt.id, &receipt.outcome))
                .collect::<Vec<_>>()
        );
    }
    rig.collect();
    assert!(
        rig.errors.is_empty(),
        "no shortage is terminal: {:?}",
        rig.errors
    );
    assert!(
        rig.callbacks
            .iter()
            .all(|(_, _, rendered)| rendered.is_ok()),
        "sound-path shortages never fault a callback"
    );
    let mut accepted = 0;
    for admitted in rig.admitted.clone() {
        let packet = admitted.packet;
        let Some(report) = rig.report_of(packet) else {
            continue;
        };
        if let MixedBridgeOutcome::NoteOn(result) = report.outcome() {
            let key_up = rig
                .settled
                .iter()
                .find_map(|(_, settled)| match settled {
                    Settled::Report(up) => match up.outcome() {
                        MixedBridgeOutcome::KeyUp { onset, result } if onset == packet => {
                            Some(result)
                        }
                        _ => None,
                    },
                    _ => None,
                })
                .expect("every forwarded onset's key-up was reported");
            match result {
                Ok(identity) => {
                    accepted += 1;
                    assert_eq!(key_up, Ok(MixedKeyUpRetired::Released(identity)));
                }
                Err(refused) => assert_eq!(key_up, Ok(MixedKeyUpRetired::AfterRefusal(refused))),
            }
        }
    }
    assert_eq!(accepted, 4, "audio accepted the four live holds");
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(joined.teardown.held().is_empty());
    assert!(joined.teardown.open().is_empty());
    assert_eq!(joined.teardown.transfer().counters().non_monotone(), 0);
}

// ---------------------------------------------------------------------------------------
// Rule 1.3: a stage that refuses an onset consumes its key-up, paired by same-key FIFO.

#[test]
fn a_refused_then_accepted_onset_on_one_key_pairs_each_key_up_with_its_own_onset() {
    let mut rig = Rig::new(Setup {
        cells: 2,
        ..Setup::default()
    });
    rig.send(SECOND, frontier(5_000));
    // Key 61 fills the first lane, so the first onset of key 60 is refused at the stage.
    rig.send_all(
        FIRST,
        &[message(100, note_on(61)), message(110, note_on(60))],
    );
    rig.stage_all();
    let refused = rig.packet_of(FIRST, 110);
    assert_eq!(
        rig.settled_of(refused),
        [Settled::Stage(Ok(MixedStaged::Split(
            MixedSplit::StageFull
        )))]
    );
    // Key 61's key-up uses its onset's protected cell; both forward and free the lane.
    rig.send(FIRST, message(120, note_off(61)));
    rig.service();
    assert_eq!(rig.forwarded.len(), 2);
    // A second onset of key 60 is accepted; same-key FIFO pairs the first key-up with the
    // refused onset and the second with the accepted one, as the raw owner links them.
    rig.send_all(
        FIRST,
        &[
            message(130, note_on(60)),
            message(140, note_off(60)),
            message(150, note_off(60)),
            frontier(5_000),
        ],
    );
    rig.service();
    let accepted = rig.packet_of(FIRST, 130);
    let first_up = rig.packet_of(FIRST, 140);
    let second_up = rig.packet_of(FIRST, 150);
    assert_eq!(
        rig.settled_of(first_up),
        [Settled::Stage(Ok(MixedStaged::Split(
            MixedSplit::AfterRefusedOnset {
                onset: refused,
                reason: MixedOnsetRefusal::StageFull,
            }
        )))]
    );
    rig.render_all(&[512, 512]);
    rig.collect();
    let onset = rig.report_of(accepted).expect("accepted onset report");
    let identity = identity_of(onset);
    let key_up = rig.report_of(second_up).expect("second key-up report");
    assert_eq!(
        key_up.outcome(),
        MixedBridgeOutcome::KeyUp {
            onset: accepted,
            result: Ok(MixedKeyUpRetired::Released(identity)),
        },
        "the second key-up ends the second note"
    );
    assert_eq!(key_up.executed_at(), at(150));
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(joined.teardown.tombstones().is_empty());
    assert!(
        joined.teardown.open().is_empty(),
        "the second note did not stay held"
    );
}

// ---------------------------------------------------------------------------------------
// Rules 1.4 and 1.5a: sustain through both source rings. A key-up under its scope's
// pedal redeems no hold; the scope's one lift redeems every sustained hold at once.

/// One source's sustain script, one message per quantum: a sustained key-up, a second
/// sustained note, the first key again under the pedal, one lift, and a key-up after it.
fn sustain_script() -> [(u64, Midi1Input); 8] {
    [
        (100, note_on(60)),
        (170, sustain(true)),
        (230, note_off(60)),
        (300, note_on(62)),
        (360, note_off(62)),
        (420, note_on(60)),
        (490, sustain(false)),
        (550, note_off(60)),
    ]
}

#[test]
fn sustain_holds_key_ups_until_one_lift_redeems_every_sustained_hold() {
    // The same script with no sound path is the raw reference.
    let reference = {
        let mut rig = Rig::new(Setup {
            bridge: false,
            ..Setup::default()
        });
        rig.prime();
        rig.send(SECOND, frontier(5_000));
        for (frames, input) in sustain_script() {
            rig.send(FIRST, message(frames, input));
            rig.step();
        }
        rig.render_all(&[1_024]);
        rig.collect();
        let joined = rig.join();
        joined.assert_each_packet_once();
        raw_trace(&joined.admitted, &joined.receipts)
    };
    let mut rig = Rig::new(Setup::default());
    rig.prime();
    rig.send(SECOND, frontier(5_000));
    let holds = [1, 1, 1, 2, 2, 3, 1, 0];
    for ((frames, input), holds) in sustain_script().into_iter().zip(holds) {
        rig.send(FIRST, message(frames, input));
        rig.step();
        assert!(
            rig.report_of(rig.packet_of(FIRST, frames)).is_some(),
            "audio served the message at {frames}: {:?}",
            rig.waits
        );
        assert_eq!(
            rig.holds(),
            EventCount::measured(holds),
            "live holds after the message at {frames}"
        );
    }
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let outcome = |frames| {
        rig.report_of(rig.packet_of(FIRST, frames))
            .expect("served")
            .outcome()
    };
    let first = rig.packet_of(FIRST, 100);
    let second = rig.packet_of(FIRST, 300);
    let again = rig.packet_of(FIRST, 420);
    let down = rig.packet_of(FIRST, 170);
    assert_eq!(
        outcome(170),
        MixedBridgeOutcome::PedalDown {
            channel: MidiChannel::CH1,
            result: Ok(MixedTransferPedalDown::Pressed),
        }
    );
    for (frames, onset) in [(230, first), (360, second)] {
        assert_eq!(
            outcome(frames),
            MixedBridgeOutcome::KeyUp {
                onset,
                result: Ok(MixedKeyUpRetired::Sustained),
            },
            "the key-up at {frames} writes no edge"
        );
    }
    let again_identity = identity_of(rig.report_of(again).expect("repeated key"));
    assert_ne!(
        again_identity,
        identity_of(rig.report_of(first).expect("first key")),
        "the repeated key is a new occurrence beside the sustained one"
    );
    let MixedBridgeOutcome::Lift {
        channel,
        down: paired,
        result: Ok(lifted),
    } = outcome(490)
    else {
        panic!("the lift was refused: {:?}", outcome(490));
    };
    assert_eq!((channel, paired), (MidiChannel::CH1, down));
    let mut ended: Vec<_> = lifted.onsets().collect();
    ended.sort_unstable_by_key(|onset| onset.serial());
    assert_eq!(
        ended,
        [first, second],
        "one group ends both sustained notes and not the held key"
    );
    assert_eq!(
        outcome(550),
        MixedBridgeOutcome::KeyUp {
            onset: again,
            result: Ok(MixedKeyUpRetired::Released(again_identity)),
        },
        "a key-up after the lift releases its own note"
    );
    rig.render_all(&[1_024]);
    rig.collect();
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(joined.teardown.held().is_empty());
    assert!(joined.teardown.open().is_empty(), "no hold is stranded");
    assert!(joined.teardown.pedals().is_empty());
    assert_eq!(
        joined.teardown.transfer().holds_outstanding(),
        EventCount::NONE
    );
    assert_eq!(
        joined.teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );
    assert_eq!(
        raw_trace(&joined.admitted, &joined.receipts),
        reference,
        "carrying sustain for sound changes no raw outcome"
    );
}

#[test]
fn a_lift_ends_only_its_own_source_and_channel_sustained_notes() {
    let mut rig = Rig::new(Setup::default());
    rig.prime();
    let script = [
        (FIRST, 100, channel_note_on(0, 60)),
        (SECOND, 110, channel_note_on(0, 64)),
        (FIRST, 120, channel_note_on(1, 62)),
        (FIRST, 130, channel_sustain(0, true)),
        (SECOND, 140, channel_sustain(0, true)),
        (FIRST, 150, channel_sustain(1, true)),
        (FIRST, 160, channel_note_off(0, 60)),
        (SECOND, 170, channel_note_off(0, 64)),
        (FIRST, 180, channel_note_off(1, 62)),
    ];
    for (source, frames, input) in script {
        rig.send(source, message(frames, input));
    }
    rig.send(FIRST, frontier(300));
    rig.send(SECOND, frontier(300));
    rig.step();
    assert_eq!(
        rig.holds(),
        EventCount::measured(3),
        "three sustained notes keep their holds"
    );
    for (source, frames) in [(FIRST, 160), (SECOND, 170), (FIRST, 180)] {
        assert!(matches!(
            rig.report_of(rig.packet_of(source, frames))
                .expect("key-up")
                .outcome(),
            MixedBridgeOutcome::KeyUp {
                result: Ok(MixedKeyUpRetired::Sustained),
                ..
            }
        ));
    }
    // Lift the three scopes one at a time: the first source's first channel shares a
    // channel with the second source and a source with the first source's second
    // channel, and ends neither.
    for (source, channel, frames, onset, remaining) in [
        (FIRST, 0, 400, (FIRST, 100), 2),
        (SECOND, 0, 500, (SECOND, 110), 1),
        (FIRST, 1, 600, (FIRST, 120), 0),
    ] {
        rig.send(source, message(frames, channel_sustain(channel, false)));
        rig.send(FIRST, frontier(frames + 50));
        rig.send(SECOND, frontier(frames + 50));
        rig.step();
        let lift = rig.report_of(rig.packet_of(source, frames)).expect("lift");
        let MixedBridgeOutcome::Lift {
            result: Ok(lifted), ..
        } = lift.outcome()
        else {
            panic!("lift at {frames} was refused: {lift:?}");
        };
        assert_eq!(
            lifted.onsets().collect::<Vec<_>>(),
            [rig.packet_of(onset.0, onset.1)],
            "the lift at {frames} ends exactly its scope's note"
        );
        assert_eq!(rig.holds(), EventCount::measured(remaining));
    }
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(joined.teardown.open().is_empty());
    assert!(joined.teardown.pedals().is_empty());
    assert_eq!(
        joined.teardown.transfer().holds_outstanding(),
        EventCount::NONE
    );
}

#[test]
fn uncollected_results_never_refuse_a_sustained_key_up_or_its_lift() {
    let mut rig = Rig::new(Setup {
        cells: 40,
        ..Setup::default()
    });
    assert_eq!(depth(), 32, "the fixture saturates a 32-place command ring");
    rig.prime();
    // The onset and the down charge four places: two commands, a key-up place and a lift
    // place. Fourteen second-source onsets take the other twenty-eight.
    rig.send_all(
        FIRST,
        &[
            message(100, note_on(60)),
            message(101, sustain(true)),
            frontier(200),
        ],
    );
    for note in 0..14_u8 {
        rig.send(SECOND, message(102 + u64::from(note), note_on(70 + note)));
    }
    rig.service();
    assert_eq!(rig.forwarded.len(), 16, "{:?}", rig.waits);
    // Audio serves all sixteen; their results stay uncollected, so every place stays
    // charged.
    rig.render(Q).expect("serving callback");
    assert_eq!(rig.holds(), EventCount::measured(4), "four live holds");
    rig.send_all(
        FIRST,
        &[
            message(300, note_off(60)),
            message(310, sustain(false)),
            frontier(1_000),
        ],
    );
    rig.send(SECOND, message(320, bend(12_288)));
    rig.stage_all();
    rig.pump();
    assert_eq!(
        rig.forwarded.len(),
        18,
        "the key-up and lift take their reserved places"
    );
    assert_eq!(
        rig.waits.last(),
        Some(&MixedBridgeWait::Commands),
        "an ordinary bend waits for a place"
    );
    rig.render(Q).expect("serving callback");
    assert_eq!(
        rig.holds(),
        EventCount::measured(3),
        "the lift redeemed the sustained hold"
    );
    rig.collect();
    let onset = rig.packet_of(FIRST, 100);
    assert_eq!(
        rig.report_of(rig.packet_of(FIRST, 300))
            .expect("key-up")
            .outcome(),
        MixedBridgeOutcome::KeyUp {
            onset,
            result: Ok(MixedKeyUpRetired::Sustained),
        }
    );
    assert!(matches!(
        rig.report_of(rig.packet_of(FIRST, 310)).expect("lift").outcome(),
        MixedBridgeOutcome::Lift { result: Ok(lifted), .. } if lifted.onsets().eq([onset])
    ));
    for note in 0..14_u8 {
        rig.send(SECOND, message(400 + u64::from(note), note_off(70 + note)));
    }
    rig.send(FIRST, frontier(2_000));
    rig.send(SECOND, frontier(2_000));
    for _ in 0..6 {
        rig.step();
    }
    assert!(rig.report_of(rig.packet_of(SECOND, 320)).is_some());
    assert_eq!(rig.holds(), EventCount::NONE);
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(joined.teardown.held().is_empty());
    assert!(joined.teardown.open().is_empty());
    assert!(joined.teardown.pedals().is_empty());
    assert_eq!(joined.teardown.transfer().counters().non_monotone(), 0);
}

#[test]
fn a_quiescent_full_command_ring_refuses_a_pedal_down_whole_and_consumes_its_staged_lift() {
    let mut rig = Rig::new(Setup {
        cells: 40,
        ..Setup::default()
    });
    // Thirty-one onsets reserve every place but one, so a down can never take its own
    // place and its lift's.
    for note in 0..16_u8 {
        let base = 10 + 2 * u64::from(note);
        rig.send(FIRST, message(base, note_on(30 + note)));
        if note < 15 {
            rig.send(SECOND, message(base + 1, note_on(60 + note)));
        }
        rig.service();
    }
    // The lift is staged before the down meets the ring, so the refusal moves into the
    // lift's own cell.
    rig.send_all(
        SECOND,
        &[message(41, sustain(true)), message(43, sustain(false))],
    );
    rig.stage_all();
    rig.send(FIRST, frontier(100));
    let down = rig.packet_of(SECOND, 41);
    for _ in 0..8 {
        rig.step();
        if !rig.settled_of(down).is_empty() {
            break;
        }
    }
    assert!(
        rig.waits.contains(&MixedBridgeWait::Commands),
        "while any command was outstanding the down waited"
    );
    assert_eq!(
        rig.settled_of(down),
        [Settled::Pump(MixedSplit::CommandsFull)]
    );
    assert_eq!(
        rig.settled_of(rig.packet_of(SECOND, 43)),
        [Settled::Pump(MixedSplit::AfterRefusedPedal {
            down,
            reason: MixedOnsetRefusal::CommandsFull,
        })]
    );
    assert_eq!(rig.forwarded.len(), 31);
    for note in 0..16_u8 {
        rig.send(FIRST, message(200 + u64::from(note), note_off(30 + note)));
        if note < 15 {
            rig.send(SECOND, message(200 + u64::from(note), note_off(60 + note)));
        }
    }
    rig.send(FIRST, frontier(1_000));
    rig.send(SECOND, frontier(1_000));
    for _ in 0..4 {
        rig.step();
    }
    assert_eq!(rig.holds(), EventCount::NONE);
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(joined.teardown.held().is_empty());
    assert!(joined.teardown.open().is_empty());
    assert!(joined.teardown.tombstones().is_empty());
    assert!(joined.teardown.pedals().is_empty());
}

#[test]
fn a_stopped_reset_retires_sustained_notes_and_consumes_the_old_lift() {
    const B: SampleTime = SampleTime::new(448);
    let mut rig = Rig::new(Setup::default());
    let callback = rig.callback.as_mut().expect("callback");
    let MixedHostAudio::Direct(audio, port) = callback.mixed.take().expect("direct owner") else {
        panic!("fresh rig is direct");
    };
    let owner = MixedBridgeResetOwner::new(*audio, port).expect("matching audio port");
    let mut wrapper = MixedBridgeResetAudio::new(owner);
    wrapper.schedule_stop(at(192)).expect("compiled Stop");
    callback.mixed = Some(MixedHostAudio::Reset(Box::new(wrapper)));
    rig.render(Q).expect("start raw capture and mixed plan");
    rig.collect();

    // The key-up is served under the pedal before the reset: the note is sustained.
    rig.send_all(
        FIRST,
        &[
            message(100, note_on(60)),
            message(110, sustain(true)),
            message(120, note_off(60)),
            frontier(150),
        ],
    );
    rig.send(SECOND, frontier(150));
    rig.service();
    while rig.control.audio_boundary() < at(320) {
        rig.render(Q).expect("whole callback");
        rig.collect();
    }
    let onset = rig.packet_of(FIRST, 100);
    let down = rig.packet_of(FIRST, 110);
    assert_eq!(
        rig.report_of(rig.packet_of(FIRST, 120))
            .expect("sustained key-up")
            .outcome(),
        MixedBridgeOutcome::KeyUp {
            onset,
            result: Ok(MixedKeyUpRetired::Sustained),
        }
    );

    let MixedBridgeArmed {
        control,
        audio,
        control_port,
        audio_port,
    } = arm_at(&rig.raw, Setup::default(), B);
    rig.control.seal_reset(control, B).expect("sealed bridge");
    assert_eq!(rig.control.reset_ready(), Some(B));
    let successor = MixedBridgeResetOwner::new(audio, audio_port).expect("successor port");
    let Some(MixedHostAudio::Reset(wrapper)) =
        rig.callback.as_mut().expect("callback").mixed.as_mut()
    else {
        panic!("reset wrapper");
    };
    wrapper
        .offer_reset(successor, B)
        .expect("stopped owner accepts reset");

    // The lift arrives while sealed; it waits in its cell for the commit.
    rig.send_all(FIRST, &[message(420, sustain(false)), frontier(480)]);
    rig.send(SECOND, frontier(480));
    rig.service();
    assert_eq!(
        rig.waits.last(),
        Some(&MixedBridgeWait::ResetSealed { at: B })
    );
    while rig.control.audio_boundary() < B {
        rig.render(Q).expect("whole callback");
        rig.collect();
    }
    rig.render(8).expect("open reset boundary");
    let Some(MixedHostAudio::Reset(wrapper)) =
        rig.callback.as_mut().expect("callback").mixed.as_mut()
    else {
        panic!("reset wrapper");
    };
    let MixedBridgeResetState::Fading { receipt, .. } = wrapper.state() else {
        panic!("reset did not enter its fade: {:?}", wrapper.state());
    };
    let ended: Vec<_> = receipt.ended().collect();
    assert!(
        matches!(ended.as_slice(), [MixedBridgeResetEnd::Retired(_)]),
        "the reset group retires the sustained cell: {ended:?}"
    );
    let old = rig
        .control
        .commit_reset(receipt)
        .expect("commit bridge handoff");
    rig.reset_old
        .push((old, std::mem::replace(&mut rig.control_port, control_port)));

    // The successor's pedal starts up: a fresh down sustains a fresh note there.
    rig.send_all(
        FIRST,
        &[
            message(530, sustain(true)),
            message(540, note_on(62)),
            message(550, note_off(62)),
            message(560, sustain(false)),
            frontier(640),
        ],
    );
    rig.send(SECOND, frontier(640));
    rig.service();
    rig.render(56).expect("fade remainder");
    rig.collect();
    for _ in 0..3 {
        rig.service();
        rig.render(Q).expect("later callback");
        rig.collect();
    }

    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(
        !joined.host_halted && !joined.raw_halted && joined.errors.is_empty(),
        "errors: {:?}",
        joined.errors
    );
    assert_eq!(
        joined.sound(joined.packet_of(FIRST, 420)),
        Settled::Pump(MixedSplit::AfterRefusedPedal {
            down,
            reason: MixedOnsetRefusal::Reset,
        }),
        "the old lift never reaches the successor"
    );
    let new_down = joined
        .report_of(joined.packet_of(FIRST, 530))
        .expect("new down");
    assert_eq!(
        new_down.outcome(),
        MixedBridgeOutcome::PedalDown {
            channel: MidiChannel::CH1,
            result: Ok(MixedTransferPedalDown::Pressed),
        }
    );
    assert!(new_down.executed_at() >= B);
    let new_onset = joined.packet_of(FIRST, 540);
    assert!(matches!(
        joined.report_of(joined.packet_of(FIRST, 550)).expect("new key-up").outcome(),
        MixedBridgeOutcome::KeyUp { onset: found, result: Ok(MixedKeyUpRetired::Sustained) }
            if found == new_onset
    ));
    assert!(matches!(
        joined.report_of(joined.packet_of(FIRST, 560)).expect("new lift").outcome(),
        MixedBridgeOutcome::Lift { result: Ok(lifted), .. } if lifted.onsets().eq([new_onset])
    ));
    let [retired] = joined.retired_reset.as_slice() else {
        panic!("one retired owner joined");
    };
    assert!(matches!(
        retired.handles(),
        [(packet, MixedRetiredHandle::Ended(MixedBridgeResetEnd::Retired(_)))]
            if *packet == onset
    ));
    assert_eq!(
        retired.bridge().transfer().holds_outstanding(),
        EventCount::NONE,
        "the reset group redeemed the sustained hold"
    );
    assert!(retired.bridge().held().is_empty());
    assert!(joined.teardown.open().is_empty());
    assert!(joined.teardown.pedals().is_empty());
    assert_eq!(
        joined.teardown.transfer().holds_outstanding(),
        EventCount::NONE
    );
    for (packet, state, _) in joined.ledger() {
        assert_eq!(
            state,
            RawState::Published(CaptureDisposition::Recorded),
            "raw packet {packet:?} did not record across reset"
        );
    }
}

// ---------------------------------------------------------------------------------------
// R1: a fenced peer's message executes at the monotone execution stamp.

#[test]
fn a_fenced_peer_message_executes_behind_the_release_it_follows_with_both_stamps() {
    const WAIT: u64 = 128;
    let mut rig = Rig::new(Setup {
        peer_wait: WAIT,
        ..Setup::default()
    });
    // The second source is silent while the first plays one note.
    rig.send_all(
        FIRST,
        &[
            message(100, note_on(60)),
            message(300, note_off(60)),
            frontier(350),
        ],
    );
    rig.stage_all();
    while rig.control.audio_boundary() <= at(WAIT) {
        rig.pump();
        rig.render(Q).expect("callback");
    }
    rig.pump();
    rig.render(Q).expect("serving callback");
    rig.collect();
    let first_off = rig
        .report_of(rig.packet_of(FIRST, 300))
        .expect("first source key-up");
    let rig_first_on = rig.packet_of(FIRST, 100);
    assert_eq!(rig.control.last_stamp(), Some(at(300)));
    // Now the fenced peer delivers an onset stamped before that forwarded key-up.
    rig.send_all(
        SECOND,
        &[
            message(150, note_on(64)),
            message(400, note_off(64)),
            frontier(500),
        ],
    );
    rig.send(FIRST, frontier(500));
    let execution_boundary = rig.control.audio_boundary();
    assert!(
        execution_boundary < at(300),
        "the merger fence must dominate"
    );
    rig.service();
    rig.render_all(&[Q, Q, Q, Q]);
    rig.collect();
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let late = rig
        .report_of(rig.packet_of(SECOND, 150))
        .expect("late onset");
    assert_eq!(late.nominal_at(), at(150), "raw keeps the nominal stamp");
    assert_eq!(
        late.stamp(),
        at(300).max(execution_boundary),
        "the offer respects both the merger and audio boundaries"
    );
    assert!(late.executed_at() >= first_off.executed_at());
    assert!(matches!(late.outcome(), MixedBridgeOutcome::NoteOn(Ok(_))));
    let late_off = rig
        .report_of(rig.packet_of(SECOND, 400))
        .expect("late key-up");
    assert_eq!(
        late_off.outcome(),
        MixedBridgeOutcome::KeyUp {
            onset: late.packet().expect("a source report"),
            result: Ok(MixedKeyUpRetired::Released(identity_of(late))),
        }
    );
    assert!(late_off.executed_at() >= late.executed_at());
    let joined = rig.join();
    joined.assert_each_packet_once();
    // Split outcomes: raw capture keeps its own frontier law. The silent peer held raw
    // delivery back until its frontier arrived, so the recorder refused both onsets as
    // late and interrupted capture, while the sound path played both notes. The raw
    // interruption is not charged to the bridge or the host: that would blame the
    // waiting source for its peer's silence.
    assert!(
        joined.raw_halted && !joined.host_halted,
        "raw interrupted itself under its own late rule"
    );
    assert!(joined.halted_sends.is_empty(), "no source was halted");
    assert_eq!(
        joined.raw_state(late.packet().expect("a source report")),
        RawState::Refused
    );
    assert_eq!(joined.raw_state(rig_first_on), RawState::Refused);
    assert_eq!(
        joined.teardown.fault(),
        None,
        "peer silence is no bridge fault"
    );
    let counters = joined.teardown.transfer().counters();
    assert_eq!(
        counters.non_monotone(),
        0,
        "no forwarded packet met the store's fence"
    );
    assert_eq!(counters.beyond_horizon(), 0);
}
