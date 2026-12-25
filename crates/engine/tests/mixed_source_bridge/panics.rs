//! Panics across two sources.
use super::*;

// ---------------------------------------------------------------------------------------
// Rules 1.5a and 2.4: one host Panic through the bridge's protected cell and place.

/// What one Panic script produced that must not depend on the callback partition.
struct PanicRun {
    audio: Vec<u32>,
    raw: Vec<String>,
    reports: Vec<String>,
}

/// The host Panic reports a run collected, with ended onsets named by source and serial.
fn panic_trace(rig: &Rig) -> Vec<String> {
    rig.panics
        .iter()
        .map(|report| {
            let outcome = match report.outcome() {
                MixedBridgeOutcome::Panic(Ok(panicked)) => {
                    let ended: Vec<_> = panicked
                        .ended()
                        .map(|end| {
                            let onset = end.onset();
                            let source = admitted_in(&rig.admitted, onset).source;
                            let kind = match end {
                                MixedBridgePanicEnd::Retired(_) => "retired",
                                MixedBridgePanicEnd::Tombstoned(_) => "tombstoned",
                            };
                            format!("s{source}#{} {kind}", onset.serial())
                        })
                        .collect();
                    format!("ended {ended:?} at {}", panicked.executed_at())
                }
                other => format!("{other:?}"),
            };
            format!(
                "panic #{} {} {} {} {outcome}",
                report.id().get(),
                report.nominal_at(),
                report.stamp(),
                report.executed_at()
            )
        })
        .collect()
}

/// The sorted ended onsets of the run's only Panic report, and that report.
pub(super) fn only_panic(rig: &Rig) -> (MixedBridgeReport, Vec<MixedBridgePanicEnd>) {
    let [report] = rig.panics.as_slice() else {
        panic!("one Panic report: {:?}", rig.panics);
    };
    assert_eq!(report.packet(), None, "a host Panic names no source packet");
    let MixedBridgeOutcome::Panic(Ok(panicked)) = report.outcome() else {
        panic!("the Panic was refused: {report:?}");
    };
    assert_eq!(panicked.executed_at(), report.executed_at());
    let mut ended: Vec<_> = panicked.ended().collect();
    ended.sort_unstable_by_key(|end| {
        let onset = end.onset();
        (admitted_in(&rig.admitted, onset).source, onset.serial())
    });
    assert_eq!(panicked.count().get(), ended.len());
    (*report, ended)
}

/// Every source report, then every Panic report, with the run's fresh connection
/// generations and identity tables named alike.
pub(super) fn normalized_reports(rig: &Rig) -> Vec<String> {
    let mut reports = trace(rig, None).reports;
    reports.extend(panic_trace(rig));
    reports
        .into_iter()
        .map(|report| {
            let mut report = report
                .replace(&format!("{:?}", rig.generation(FIRST)), "first")
                .replace(&format!("{:?}", rig.generation(SECOND)), "second");
            while let Some(start) = report.find("TableId(") {
                let end = report[start..]
                    .find(')')
                    .map_or(report.len() - 1, |end| start + end);
                report.replace_range(start..=end, "table");
            }
            report
        })
        .collect()
}

pub(super) fn audible(bits: &[u32]) -> bool {
    bits.iter().any(|bits| bits & 0x7fff_ffff != 0)
}

/// One two-source script, with or without a host Panic stamped 200. The first source
/// holds key 60 from 100 and plays key 62 at 200, the Panic's own stamp. The second
/// source sustains key 64 under its pedal from 130. After the Panic the first source's
/// key-ups arrive at 270 and 300; the second source plays key 67 from 280 to 400 and
/// lifts its pedal at 290. A compiled seek at 384 replays the compiled note from plan 0
/// in both runs, and raw capture records every packet throughout.
fn panic_run(panic: bool, partition: &[usize]) -> PanicRun {
    let mut next = 0;
    let mut rig = Rig::new(Setup::default());
    rig.prime();
    rig.send_all(FIRST, &[message(100, note_on(60)), frontier(150)]);
    rig.send_all(
        SECOND,
        &[
            message(110, sustain(true)),
            message(120, note_on(64)),
            message(130, note_off(64)),
            frontier(150),
        ],
    );
    rig.service();
    advance(&mut rig, at(192), partition, &mut next);
    assert_eq!(
        rig.holds(),
        EventCount::measured(2),
        "key 60 held, 64 sustained"
    );
    let offer = rig
        .control
        .prepare_activation(
            at(384),
            PlanPosition::ZERO,
            at(384),
            MixedActivationKind::Seek,
        )
        .expect("the seek prepares");
    rig.direct_audio()
        .offer_activation(offer)
        .expect("audio takes the seek");

    if panic {
        assert_eq!(rig.control.panic(at(200)), Ok(()));
        assert_eq!(rig.control.panic_pending(), Some(at(200)));
    }
    rig.send_all(FIRST, &[message(200, note_on(62)), frontier(260)]);
    rig.send(SECOND, frontier(260));
    rig.service();
    if panic {
        let steps: Vec<_> = rig
            .forwarded
            .iter()
            .filter_map(|step| match step {
                MixedPumpStep::Forwarded { packet, stamp, .. } => Some((Some(*packet), *stamp)),
                MixedPumpStep::Panic { stamp, .. } => Some((None, *stamp)),
                _ => None,
            })
            .skip(4)
            .collect();
        assert_eq!(
            steps,
            [(Some(rig.packet_of(FIRST, 200)), at(200)), (None, at(200))],
            "a source edge at the Panic's stamp goes first"
        );
    }
    advance(&mut rig, at(256), partition, &mut next);
    if panic {
        assert_eq!(
            rig.holds(),
            EventCount::NONE,
            "the Panic redeemed all three live holds at 200"
        );
        let state = rig.direct_audio().panic_state();
        assert_eq!(state.compiled_ended(), HeldNoteCount::measured(1));
        assert_eq!(state.compiled_groups(), EventCount::measured(1));
        assert_eq!(state.compiled_tombstones(), HeldNoteCount::measured(1));
        assert_eq!(state.parked(), None);
        let (report, ended) = only_panic(&rig);
        assert_eq!(
            (report.nominal_at(), report.stamp(), report.executed_at()),
            (at(200), at(200), at(200))
        );
        assert_eq!(
            ended,
            [
                MixedBridgePanicEnd::Tombstoned(rig.packet_of(FIRST, 100)),
                MixedBridgePanicEnd::Tombstoned(rig.packet_of(FIRST, 200)),
                MixedBridgePanicEnd::Retired(rig.packet_of(SECOND, 120)),
            ],
            "one group ends both sources' held, tied and sustained notes"
        );
        let tied = rig
            .report_of(rig.packet_of(FIRST, 200))
            .expect("tied onset");
        assert!(tied.id() < report.id(), "the tied onset precedes the Panic");
        assert_eq!(
            rig.control.panic_pending(),
            None,
            "collection frees the cell"
        );
    } else {
        assert_eq!(rig.holds(), EventCount::measured(3));
    }
    rig.send_all(
        FIRST,
        &[
            message(270, note_off(60)),
            message(300, note_off(62)),
            frontier(450),
        ],
    );
    rig.send_all(
        SECOND,
        &[
            message(280, note_on(67)),
            message(290, sustain(false)),
            message(400, note_off(67)),
            frontier(450),
        ],
    );
    rig.service();
    advance(&mut rig, at(576), partition, &mut next);
    let audio = rig.direct_audio();
    let (receipt, seek) = adopted(audio.activation());
    assert_eq!(seek.effective(), at(384));
    assert_eq!(
        seek.released(),
        HeldNoteCount::measured(if panic { 0 } else { 1 }),
        "the seek's boundary release finds the compiled note only without the Panic"
    );
    let retired = audio.take_retired_activation().expect("retired seek");
    assert_eq!(
        rig.control.collect_activation(retired).expect("collected"),
        receipt
    );
    assert_eq!(rig.holds(), EventCount::NONE);
    let outcome = |source, frames| {
        rig.report_of(rig.packet_of(source, frames))
            .expect("served")
            .outcome()
    };
    let identity =
        |source, frames| identity_of(rig.report_of(rig.packet_of(source, frames)).expect("onset"));
    for (on, off) in [(100, 270), (200, 300)] {
        let ended = identity(FIRST, on);
        let expected = if panic {
            MixedKeyUpRetired::AfterPanic(ended)
        } else {
            MixedKeyUpRetired::Released(ended)
        };
        assert_eq!(
            outcome(FIRST, off),
            MixedBridgeOutcome::KeyUp {
                onset: rig.packet_of(FIRST, on),
                result: Ok(expected),
            },
            "the key-up at {off}"
        );
    }
    let MixedBridgeOutcome::Lift {
        result: Ok(lifted), ..
    } = outcome(SECOND, 290)
    else {
        panic!("the lift was refused: {:?}", outcome(SECOND, 290));
    };
    assert_eq!(
        lifted.onsets().collect::<Vec<_>>(),
        if panic {
            vec![]
        } else {
            vec![rig.packet_of(SECOND, 120)]
        },
        "the Panic left the pedal down and retired the sustained note"
    );
    assert_eq!(
        outcome(SECOND, 400),
        MixedBridgeOutcome::KeyUp {
            onset: rig.packet_of(SECOND, 280),
            result: Ok(MixedKeyUpRetired::Released(identity(SECOND, 280))),
        },
        "a note after the Panic sounds until its own key-up"
    );
    if panic {
        let state = rig.direct_audio().panic_state();
        assert_eq!(state.live_released_after_panic(), EventCount::measured(2));
        assert_eq!(state.compiled_ended(), HeldNoteCount::measured(1));
        assert_eq!(state.compiled_released_after_panic(), EventCount::NONE);
    } else {
        assert!(rig.panics.is_empty());
    }
    let reports = normalized_reports(&rig);
    let audio: Vec<_> = rig.rendered.iter().map(|sample| sample.to_bits()).collect();
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(
        !joined.host_halted && !joined.raw_halted && joined.errors.is_empty(),
        "errors: {:?}",
        joined.errors
    );
    assert!(joined.teardown.held().is_empty());
    assert!(joined.teardown.open().is_empty(), "no handle is stranded");
    assert!(joined.teardown.pedals().is_empty());
    assert_eq!(joined.teardown.panic(), None);
    assert_eq!(joined.teardown.fault(), None);
    let transfer = joined.teardown.transfer();
    assert_eq!(transfer.custody(), MixedTransferCustody::Complete);
    assert_eq!(transfer.holds_outstanding(), EventCount::NONE);
    assert_eq!(transfer.parked(), None);
    for (packet, state, _) in joined.ledger() {
        assert_eq!(
            state,
            RawState::Published(CaptureDisposition::Recorded),
            "raw packet {packet:?} did not record"
        );
    }
    PanicRun {
        audio,
        raw: raw_trace(&joined.admitted, &joined.receipts),
        reports,
    }
}

#[test]
fn panic_ends_both_sources_and_the_compiled_note_at_its_sample_while_raw_capture_continues() {
    let reference = panic_run(false, &[Q]);
    let whole = panic_run(true, &[Q]);
    let irregular = panic_run(true, &[37, 91, 13, 5, 110]);
    assert_eq!(whole.raw, reference.raw, "the Panic changed raw capture");
    assert_eq!(
        irregular.raw, reference.raw,
        "partition changed raw capture"
    );
    assert_eq!(
        irregular.reports, whole.reports,
        "partition changed reports"
    );
    assert_eq!(irregular.audio.len(), whole.audio.len());
    assert_eq!(
        irregular
            .audio
            .iter()
            .zip(&whole.audio)
            .position(|(a, b)| a != b),
        None,
        "partition changed the Panic's audio"
    );
    // Output index `i` holds engine sample `i - 64`.
    let output = |engine: u64| usize::try_from(engine).expect("fits") + Q;
    assert_eq!(
        whole.audio[..output(200)],
        reference.audio[..output(200)],
        "nothing changed before the Panic"
    );
    assert!(
        !audible(&whole.audio[output(200)..output(280)]),
        "every live and compiled note fell silent at the Panic's sample"
    );
    assert!(audible(&reference.audio[output(200)..output(280)]));
    assert!(
        audible(&whole.audio[output(280)..output(384)]),
        "a note after the Panic sounds"
    );
    assert!(
        audible(&whole.audio[output(394)..output(576)]),
        "the compiled transport kept running: the seek replays its note"
    );
}

#[test]
fn panic_waits_for_an_unfenced_peer_and_orders_by_nominal_stamp_across_sources() {
    let mut rig = Rig::new(Setup {
        peer_wait: 256,
        ..Setup::default()
    });
    let mut next = 0;
    rig.prime();
    let peer = MixedBridgeWait::Peer {
        source: rig.generation(SECOND),
    };
    rig.send(FIRST, frontier(1_000));
    assert_eq!(rig.control.panic(at(300)), Ok(()));
    rig.service();
    assert_eq!(
        rig.waits.last(),
        Some(&peer),
        "a silent peer holds the Panic"
    );
    // A peer whose frontier only reaches the Panic's stamp may still send at that stamp.
    rig.send(SECOND, frontier(300));
    rig.service();
    assert_eq!(rig.waits.last(), Some(&peer));
    assert!(rig.forwarded.is_empty());
    assert_eq!(rig.control.panic_pending(), Some(at(300)));
    // Its onset at the Panic's stamp goes first, and the Panic ends it.
    rig.send_all(SECOND, &[message(300, note_on(64)), frontier(350)]);
    rig.service();
    assert!(
        matches!(
            rig.forwarded.as_slice(),
            [
                MixedPumpStep::Forwarded { packet, stamp: onset, .. },
                MixedPumpStep::Panic { stamp, .. },
            ] if *packet == rig.packet_of(SECOND, 300) && *onset == at(300) && *stamp == at(300)
        ),
        "{:?}",
        rig.forwarded
    );
    advance(&mut rig, at(384), &[Q], &mut next);
    let (report, ended) = only_panic(&rig);
    assert_eq!(report.executed_at(), at(300));
    assert_eq!(
        ended,
        [MixedBridgePanicEnd::Tombstoned(rig.packet_of(SECOND, 300))]
    );
    assert_eq!(rig.holds(), EventCount::NONE);

    // A second Panic at 600 waits for the peer, whose frontier is 350, until the peer is
    // fenced: the audio boundary passes 350 + 256.
    assert_eq!(rig.control.panic(at(600)), Ok(()));
    rig.service();
    assert_eq!(rig.waits.last(), Some(&peer));
    advance(&mut rig, at(576), &[Q], &mut next);
    rig.service();
    assert_eq!(
        rig.waits.last(),
        Some(&peer),
        "the peer is not fenced at 576"
    );
    advance(&mut rig, at(640), &[Q], &mut next);
    rig.service();
    assert!(
        matches!(rig.forwarded.last(), Some(MixedPumpStep::Panic { stamp, .. }) if *stamp == at(640)),
        "the fenced peer no longer holds the Panic: {:?}",
        rig.forwarded
    );
    // The fenced peer's later onset, stamped before the Panic, executes behind it and
    // keeps sounding.
    rig.send_all(SECOND, &[message(500, note_on(66)), frontier(650)]);
    rig.service();
    advance(&mut rig, at(704), &[Q], &mut next);
    let second = rig.panics.last().copied().expect("second Panic");
    assert_eq!(
        (second.nominal_at(), second.stamp(), second.executed_at()),
        (at(600), at(640), at(640))
    );
    assert!(matches!(
        second.outcome(),
        MixedBridgeOutcome::Panic(Ok(panicked)) if panicked.count().get() == 0
    ));
    let late = rig
        .report_of(rig.packet_of(SECOND, 500))
        .expect("late onset");
    assert!(late.id() > second.id());
    assert_eq!(
        (late.nominal_at(), late.stamp()),
        (at(500), at(640)),
        "the fenced onset keeps both stamps"
    );
    let late_identity = identity_of(late);
    assert_eq!(
        rig.holds(),
        EventCount::measured(1),
        "the late onset survives"
    );
    rig.send_all(
        SECOND,
        &[
            message(700, note_off(64)),
            message(710, note_off(66)),
            frontier(800),
        ],
    );
    rig.service();
    advance(&mut rig, at(832), &[Q], &mut next);
    let outcome = |frames| {
        rig.report_of(rig.packet_of(SECOND, frames))
            .expect("key-up")
            .outcome()
    };
    assert!(matches!(
        outcome(700),
        MixedBridgeOutcome::KeyUp {
            result: Ok(MixedKeyUpRetired::AfterPanic(_)),
            ..
        }
    ));
    assert_eq!(
        outcome(710),
        MixedBridgeOutcome::KeyUp {
            onset: rig.packet_of(SECOND, 500),
            result: Ok(MixedKeyUpRetired::Released(late_identity)),
        }
    );
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(joined.teardown.open().is_empty());
    assert_eq!(joined.teardown.panic(), None);
    assert_eq!(
        joined.teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );
}

/// Sixteen onsets and their sixteen reserved key-up places charge every ordinary place;
/// audio serves them, every result stays uncollected and every live hold is out. A
/// later first-source onset at 60 waits at its lane's head for command places, and the
/// second source's frontier is `peer`.
fn saturated(peer: u64) -> Rig {
    let mut rig = Rig::new(Setup {
        cells: 10,
        ..Setup::default()
    });
    assert_eq!(depth(), 32, "the fixture saturates a 32-place command ring");
    rig.prime();
    for note in 0..8_u8 {
        let base = 10 + 2 * u64::from(note);
        rig.send(FIRST, message(base, note_on(60 + note)));
        rig.service();
        rig.send(SECOND, message(base + 1, note_on(80 + note)));
        rig.service();
    }
    rig.send(FIRST, message(60, note_on(70)));
    rig.send(SECOND, frontier(peer));
    rig.service();
    assert_eq!(rig.forwarded.len(), 16);
    assert_eq!(rig.waits.last(), Some(&MixedBridgeWait::Commands));
    rig.render(Q).expect("serving callback");
    assert_eq!(rig.holds(), EventCount::measured(4));
    rig.pump();
    assert_eq!(rig.waits.last(), Some(&MixedBridgeWait::Commands));
    rig
}

#[test]
fn an_earlier_source_head_waiting_for_places_holds_the_panic_until_a_collection() {
    let mut rig = saturated(100);
    rig.send(FIRST, frontier(100));
    rig.stage_all();
    assert_eq!(rig.control.panic(at(80)), Ok(()));
    rig.pump();
    assert_eq!(rig.forwarded.len(), 16, "order comes before capacity");
    assert_eq!(rig.waits.last(), Some(&MixedBridgeWait::Commands));
    // Two collected results give the onset its two places; the Panic follows it.
    for _ in 0..2 {
        let report = rig
            .control
            .collect(&mut rig.control_port)
            .expect("collect")
            .expect("a served onset");
        let packet = report.packet().expect("a source report");
        rig.settled.push((packet, Settled::Report(report)));
    }
    rig.pump();
    assert!(
        matches!(
            &rig.forwarded[16..],
            [
                MixedPumpStep::Forwarded { packet, .. },
                MixedPumpStep::Panic { stamp, .. },
            ] if *packet == rig.packet_of(FIRST, 60) && *stamp == at(80)
        ),
        "{:?}",
        &rig.forwarded[16..]
    );
    rig.render(Q).expect("the Panic's callback");
    rig.collect();
    let (panic, ended) = only_panic(&rig);
    let held = rig
        .report_of(rig.packet_of(FIRST, 60))
        .expect("the earlier onset");
    assert!(held.id() < panic.id(), "the earlier onset executes first");
    assert!(
        matches!(held.outcome(), MixedBridgeOutcome::NoteOn(Err(_))),
        "every live hold was out, so audio refused it: {held:?}"
    );
    assert_eq!(ended.len(), 4, "the Panic ends the four accepted notes");
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
}

#[test]
fn panic_takes_its_protected_place_with_commands_results_and_holds_saturated() {
    let mut rig = saturated(60);
    assert_eq!(rig.control.panic(at(40)), Ok(()));
    rig.pump();
    assert!(
        matches!(rig.forwarded.last(), Some(MixedPumpStep::Panic { stamp, .. }) if *stamp == at(64)),
        "the Panic takes its protected place at once: {:?}",
        rig.forwarded
    );
    assert_eq!(
        rig.waits.last(),
        Some(&MixedBridgeWait::Commands),
        "the Panic took no ordinary place"
    );
    rig.render(Q).expect("the Panic's callback");
    assert_eq!(rig.holds(), EventCount::NONE, "the Panic ended every hold");

    rig.collect();
    let (report, ended) = only_panic(&rig);
    assert_eq!(
        (report.nominal_at(), report.stamp(), report.executed_at()),
        (at(40), at(64), at(64))
    );
    let sounding = [(FIRST, 10), (FIRST, 12), (SECOND, 11), (SECOND, 13)];
    assert_eq!(
        ended,
        sounding
            .map(|(source, frames)| MixedBridgePanicEnd::Tombstoned(rig.packet_of(source, frames))),
        "only the four accepted notes sound; refusal tombstones are not members"
    );
    // Every key-up follows: the four ended notes' are consumed after the Panic, the others
    // after their audio refusals, and the waiting onset sounds behind the Panic.
    for note in 0..8_u8 {
        rig.send(FIRST, message(100 + u64::from(note), note_off(60 + note)));
        rig.send(SECOND, message(110 + u64::from(note), note_off(80 + note)));
    }
    rig.send(FIRST, message(120, note_off(70)));
    rig.send(FIRST, frontier(10_000));
    rig.send(SECOND, frontier(10_000));
    for _ in 0..8 {
        rig.service();
        rig.render(Q).expect("draining callback");
        rig.collect();
    }
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    for note in 0..8_u8 {
        for (source, on, off) in [
            (FIRST, 10 + 2 * u64::from(note), 100 + u64::from(note)),
            (SECOND, 11 + 2 * u64::from(note), 110 + u64::from(note)),
        ] {
            let onset = rig.report_of(rig.packet_of(source, on)).expect("onset");
            let key_up = rig.report_of(rig.packet_of(source, off)).expect("key-up");
            let MixedBridgeOutcome::KeyUp { result, .. } = key_up.outcome() else {
                panic!("not a key-up: {key_up:?}");
            };
            match onset.outcome() {
                MixedBridgeOutcome::NoteOn(Ok(identity)) => {
                    assert_eq!(result, Ok(MixedKeyUpRetired::AfterPanic(identity)));
                }
                MixedBridgeOutcome::NoteOn(Err(refused)) => {
                    assert_eq!(result, Ok(MixedKeyUpRetired::AfterRefusal(refused)));
                }
                other => panic!("not an onset: {other:?}"),
            }
        }
    }
    let waited = rig
        .report_of(rig.packet_of(FIRST, 60))
        .expect("waiting onset");
    assert!(waited.id() > report.id());
    assert_eq!(
        rig.report_of(rig.packet_of(FIRST, 120))
            .expect("its key-up")
            .outcome(),
        MixedBridgeOutcome::KeyUp {
            onset: rig.packet_of(FIRST, 60),
            result: Ok(MixedKeyUpRetired::Released(identity_of(waited))),
        }
    );
    assert_eq!(
        rig.direct_audio().panic_state().live_released_after_panic(),
        EventCount::measured(4)
    );
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(joined.teardown.held().is_empty());
    assert!(joined.teardown.open().is_empty());
    assert_eq!(
        joined.teardown.transfer().holds_outstanding(),
        EventCount::NONE
    );
    assert_eq!(
        joined.teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );
}

#[test]
fn a_second_panic_is_refused_at_the_bridge_until_collected_and_a_new_quantum_opens() {
    let mut rig = Rig::new(Setup::default());
    rig.prime();
    rig.send(FIRST, frontier(1_000));
    rig.send(SECOND, frontier(1_000));
    rig.stage_all();
    assert_eq!(rig.control.panic(at(100)), Ok(()));
    let pending = Err(MixedBridgePanicRefusal::Pending { at: at(100) });
    assert_eq!(rig.control.panic(at(120)), pending, "staged");
    rig.pump();
    assert!(matches!(
        rig.forwarded.as_slice(),
        [MixedPumpStep::Panic { stamp, .. }] if *stamp == at(100)
    ));
    assert_eq!(rig.control.panic(at(120)), pending, "forwarded");
    rig.render(Q).expect("callback");
    rig.render(Q).expect("the Panic's callback");
    assert_eq!(rig.control.panic(at(120)), pending, "served, uncollected");
    rig.collect();
    let (first, _) = only_panic(&rig);
    assert_eq!(first.executed_at(), at(100));
    assert_eq!(rig.control.panic_pending(), None);
    // Collection frees the cell, but audio has not opened the quantum after 100 yet.
    assert_eq!(
        rig.control.panic(at(90)),
        Err(MixedBridgePanicRefusal::BehindPanic {
            at: at(90),
            previous: at(100)
        })
    );
    assert_eq!(
        rig.control.panic(at(120)),
        Err(MixedBridgePanicRefusal::SameServiceQuantum { previous: at(100) })
    );
    rig.pump();
    assert_eq!(rig.forwarded.len(), 1, "no refusal accepted anything");
    assert_eq!(rig.control.panic_pending(), None);
    rig.render(Q).expect("the next quantum opens");
    assert_eq!(rig.control.panic(at(120)), Ok(()));
    rig.pump();
    assert!(matches!(
        rig.forwarded.last(),
        Some(MixedPumpStep::Panic { stamp, .. }) if *stamp == at(192)
    ));
    rig.render(Q).expect("the second Panic's callback");
    rig.collect();
    assert_eq!(rig.panics.len(), 2);
    let second = rig.panics[1];
    assert_eq!(
        (second.nominal_at(), second.stamp(), second.executed_at()),
        (at(120), at(192), at(192))
    );
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert_eq!(joined.teardown.panic(), None);
}

#[test]
fn a_parked_staged_or_uncollected_panic_at_join_keeps_its_custody() {
    // Forwarded inside the window but stamped in a later quantum: audio parks it.
    let mut rig = Rig::new(Setup::default());
    rig.prime();
    rig.send(FIRST, frontier(2_000));
    rig.send(SECOND, frontier(2_000));
    assert_eq!(rig.control.panic(at(500)), Ok(()));
    rig.service();
    let Some(&MixedPumpStep::Panic { id, stamp }) = rig.forwarded.last() else {
        panic!("forwarded Panic: {:?}", rig.forwarded);
    };
    assert_eq!(stamp, at(500));
    rig.render(Q).expect("callback");
    assert_eq!(rig.direct_audio().panic_state().parked(), Some(at(500)));
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert_eq!(
        joined.teardown.panic(),
        Some(MixedSourceCustody::Command {
            id,
            place: MixedCommandPlace::Parked
        })
    );
    let transfer = joined.teardown.transfer();
    assert_eq!(transfer.custody(), MixedTransferCustody::Complete);
    assert_eq!(transfer.parked(), Some(id));
    assert_eq!(transfer.outstanding(), [id]);

    // Accepted and still waiting for a silent peer.
    let mut rig = Rig::new(Setup::default());
    rig.prime();
    rig.send(FIRST, frontier(2_000));
    assert_eq!(rig.control.panic(at(500)), Ok(()));
    rig.service();
    assert!(rig.forwarded.is_empty());
    let joined = rig.join();
    assert_eq!(joined.teardown.panic(), Some(MixedSourceCustody::Staged));
    assert_eq!(
        joined.teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );

    // Served, with its result never collected.
    let mut rig = Rig::new(Setup::default());
    rig.prime();
    rig.send(FIRST, frontier(2_000));
    rig.send(SECOND, frontier(2_000));
    assert_eq!(rig.control.panic(at(100)), Ok(()));
    rig.service();
    let Some(&MixedPumpStep::Panic { id, .. }) = rig.forwarded.last() else {
        panic!("forwarded Panic: {:?}", rig.forwarded);
    };
    rig.render(Q).expect("callback");
    rig.render(Q).expect("the Panic's callback");
    let joined = rig.join();
    assert_eq!(
        joined.teardown.panic(),
        Some(MixedSourceCustody::Command {
            id,
            place: MixedCommandPlace::Uncollected
        })
    );
    assert_eq!(
        joined.teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );
}
