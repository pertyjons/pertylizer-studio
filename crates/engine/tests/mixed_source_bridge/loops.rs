//! Compiled loops across two sources.
use super::*;

// ---------------------------------------------------------------------------------------
// A later loop through the concrete host.

/// The loop `[0, 28)`: the compiled note at plan 10 sounds from offset 10 of each pass.
const LOOP_END: u64 = 28;
/// The loop is entered at plan 0 at this engine sample, and left by a seek at `EXIT`.
const LOOP_ENTRY: u64 = 256;
const LOOP_EXIT: u64 = 448;
/// The note's offset into a pass; each wrap ends it and the pass restarts it here.
const LOOP_ONSET: u64 = 10;

fn loop_interval() -> LoopInterval {
    LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(LOOP_END)).expect("loop")
}

/// The wraps the loop plays before its exit: 284 and 312 inside the quantum at 256,
/// then 340, 368, 396 and 424.
fn loop_wraps() -> Vec<u64> {
    (1..)
        .map(|pass| LOOP_ENTRY + pass * LOOP_END)
        .take_while(|wrap| *wrap < LOOP_EXIT)
        .collect()
}

/// Where each compiled pass begins: the entry, every wrap, and the exit seek to plan 0.
/// The note is silent for the first `LOOP_ONSET` frames after each.
fn loop_pass_starts() -> Vec<u64> {
    std::iter::once(LOOP_ENTRY)
        .chain(loop_wraps())
        .chain(std::iter::once(LOOP_EXIT))
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LoopMode {
    /// No compiled transport change: the note sounds from 64 to the end.
    Reference,
    /// A compiled Stop at the loop's entry: from there only live notes sound.
    Stop,
    /// Enter the loop at `LOOP_ENTRY` and leave it with an ordinary seek at `LOOP_EXIT`.
    Loop,
}

/// One script on the two-source host. Live notes: the first source holds key 60 from
/// 100 until after the exit; the second plays key 64 from 110 to 300, across the entry
/// and between two wraps, and key 67 from 330 to 400, inside the loop. Raw capture
/// records every packet throughout.
fn loop_run(mode: LoopMode, partition: &[usize]) -> (Vec<u32>, Vec<String>) {
    let initial = ActivationSequence::INITIAL.next().expect("armed sequence");
    let entered = initial.next().expect("loop sequence");
    let exited = entered.next().expect("exit sequence");
    let interval = loop_interval();
    let mut next = 0;
    let mut rig = Rig::new(Setup::default());
    rig.prime();
    rig.send_all(FIRST, &[message(100, note_on(60)), frontier(150)]);
    rig.send_all(SECOND, &[message(110, note_on(64)), frontier(150)]);
    rig.service();
    advance(&mut rig, at(192), partition, &mut next);

    match mode {
        LoopMode::Reference => {}
        LoopMode::Stop => assert_eq!(
            rig.direct_audio().schedule_stop(at(LOOP_ENTRY)),
            Ok(MixedBridgeStopAccepted::Scheduled)
        ),
        LoopMode::Loop => {
            assert!(
                rig.control
                    .prepare_loop_activation(
                        at(LOOP_ENTRY),
                        PlanPosition::new(LOOP_END + 1),
                        interval,
                        at(LOOP_ENTRY),
                        MixedActivationKind::Seek,
                    )
                    .is_err(),
                "an entry outside the loop is refused"
            );
            let offer = rig
                .control
                .prepare_loop_activation(
                    at(LOOP_ENTRY),
                    PlanPosition::ZERO,
                    interval,
                    at(LOOP_ENTRY),
                    MixedActivationKind::Seek,
                )
                .expect("the loop entry prepares and is admitted");
            assert_eq!(offer.supersedes(), initial);
            assert_eq!(offer.loop_interval(), Some(interval));
            let audio = rig.direct_audio();
            audio
                .offer_activation(offer)
                .expect("audio takes the entry");
            assert_eq!(
                audio.activation(),
                MixedActivationSlot::Pending {
                    supersedes: initial,
                    effective: at(LOOP_ENTRY),
                    kind: MixedActivationKind::Seek,
                    loop_interval: Some(interval),
                }
            );
            let state: MixedActivationLoop = audio.compiled_loop();
            assert_eq!(state.interval(), None, "nothing loops before the entry");
            assert_eq!(state.pass(), None);
            assert_eq!(state.wraps(), EventCount::NONE);
            assert_eq!(state.wrap_releases(), HeldNoteCount::NONE);
        }
    }
    rig.send_all(
        SECOND,
        &[
            message(300, note_off(64)),
            message(330, note_on(67)),
            frontier(350),
        ],
    );
    rig.send(FIRST, frontier(350));
    rig.service();
    advance(&mut rig, at(320), partition, &mut next);

    if mode == LoopMode::Loop {
        let audio = rig.direct_audio();
        let (receipt, entry) = adopted(audio.activation());
        assert_eq!(receipt.sequence(), entered);
        assert_eq!(receipt.kind(), MixedActivationKind::Seek);
        assert!(!receipt.late());
        assert_eq!(entry.effective(), at(LOOP_ENTRY));
        assert_eq!(
            entry.anchor(),
            StreamAnchor::new(at(LOOP_ENTRY), PlanPosition::ZERO)
        );
        assert_eq!(
            entry.released(),
            HeldNoteCount::measured(1),
            "the entry's boundary release ends the compiled note and no live one"
        );
        assert!(!entry.stopped());
        assert_eq!(entry.loop_interval(), Some(interval));
        assert_eq!(entry.retired_pass(), None, "the armed program did not loop");
        // Two wraps, at 284 and 312, inside the quantum the loop entered at.
        let state = audio.compiled_loop();
        assert_eq!(state.interval(), Some(interval));
        assert_eq!(state.pass().map(LoopPassId::as_u64), Some(3));
        assert_eq!(state.wraps(), EventCount::measured(2));
        assert_eq!(state.wrap_releases(), HeldNoteCount::measured(2));
        let retired = audio.take_retired_activation().expect("retired entry");
        assert_eq!(
            rig.control.collect_activation(retired).expect("collected"),
            receipt
        );
        // The exit is an ordinary seek, prepared against the loop now in force.
        let exit = rig
            .control
            .prepare_activation(
                at(LOOP_EXIT),
                PlanPosition::ZERO,
                at(LOOP_EXIT),
                MixedActivationKind::Seek,
            )
            .expect("the exit seek prepares");
        assert_eq!(exit.supersedes(), entered);
        assert_eq!(exit.loop_interval(), None);
        rig.direct_audio()
            .offer_activation(exit)
            .expect("audio takes the exit");
    }
    rig.send_all(SECOND, &[message(400, note_off(67)), frontier(470)]);
    rig.send(FIRST, frontier(470));
    rig.service();
    advance(&mut rig, at(512), partition, &mut next);
    assert_eq!(
        rig.holds(),
        EventCount::measured(1),
        "the first source's note is still held after the exit"
    );

    if mode == LoopMode::Loop {
        let audio = rig.direct_audio();
        let (receipt, exit) = adopted(audio.activation());
        assert_eq!(receipt.sequence(), exited);
        assert_eq!(receipt.supersedes(), entered);
        assert_eq!(exit.effective(), at(LOOP_EXIT));
        assert_eq!(
            exit.anchor(),
            StreamAnchor::new(at(LOOP_EXIT), PlanPosition::ZERO)
        );
        assert_eq!(
            exit.released(),
            HeldNoteCount::measured(1),
            "the exit ends the note the seventh pass restarted at 434"
        );
        assert_eq!(exit.loop_interval(), None);
        assert_eq!(exit.retired_pass().map(LoopPassId::as_u64), Some(7));
        let state = audio.compiled_loop();
        assert_eq!(state.interval(), None);
        assert_eq!(state.pass(), None);
        let wraps = loop_wraps().len();
        assert_eq!(wraps, 6);
        assert_eq!(state.wraps(), EventCount::measured(6));
        assert_eq!(state.wrap_releases(), HeldNoteCount::measured(6));
        let retired = audio.take_retired_activation().expect("retired exit");
        assert_eq!(
            rig.control.collect_activation(retired).expect("collected"),
            receipt
        );
    }
    rig.send_all(FIRST, &[message(560, note_off(60)), frontier(600)]);
    rig.send(SECOND, frontier(600));
    rig.service();
    advance(&mut rig, at(640), partition, &mut next);
    assert_eq!(rig.holds(), EventCount::NONE);
    if mode == LoopMode::Loop {
        assert_eq!(
            rig.direct_audio().compiled_loop().wraps(),
            EventCount::measured(6),
            "no wrap after the exit"
        );
    }

    let audio: Vec<_> = rig.rendered.iter().map(|sample| sample.to_bits()).collect();
    let joined = rig.join();
    joined.assert_each_packet_once();
    joined.assert_sound_pairs_as_raw_links();
    assert!(
        !joined.host_halted && !joined.raw_halted && joined.errors.is_empty(),
        "errors: {:?}",
        joined.errors
    );
    assert!(joined.teardown.held().is_empty());
    assert!(joined.teardown.open().is_empty());
    assert_eq!(joined.teardown.fault(), None);
    let transfer = joined.teardown.transfer();
    assert_eq!(transfer.custody(), MixedTransferCustody::Complete);
    assert_eq!(transfer.holds_outstanding(), EventCount::NONE);
    assert_eq!(transfer.activation(), MixedActivationSlot::Empty);
    for (source, on, off) in [(FIRST, 100, 560), (SECOND, 110, 300), (SECOND, 330, 400)] {
        let identity = identity_of(
            joined
                .report_of(joined.packet_of(source, on))
                .expect("onset"),
        );
        assert!(
            matches!(
                joined.report_of(joined.packet_of(source, off)).expect("key-up").outcome(),
                MixedBridgeOutcome::KeyUp { result: Ok(MixedKeyUpRetired::Released(ended)), .. }
                    if ended == identity
            ),
            "the live note at {on} ends at its own key-up across the loop"
        );
    }
    for (packet, state, _) in joined.ledger() {
        assert_eq!(
            state,
            RawState::Published(CaptureDisposition::Recorded),
            "raw packet {packet:?} did not record across the loop"
        );
    }
    (audio, raw_trace(&joined.admitted, &joined.receipts))
}

#[test]
fn a_later_loop_wraps_twice_in_one_quantum_and_exits_by_seek_beside_held_live_notes() {
    let (reference_audio, reference_raw) = loop_run(LoopMode::Reference, &[Q]);
    let (stop_audio, stop_raw) = loop_run(LoopMode::Stop, &[Q]);
    let (whole_audio, whole_raw) = loop_run(LoopMode::Loop, &[Q]);
    let (irregular_audio, irregular_raw) = loop_run(LoopMode::Loop, &[37, 91, 13, 5, 110]);
    assert_eq!(stop_raw, reference_raw, "Stop changed raw capture");
    assert_eq!(whole_raw, reference_raw, "the loop changed raw capture");
    assert_eq!(
        irregular_raw, reference_raw,
        "partition changed raw capture"
    );
    assert_eq!(irregular_audio.len(), whole_audio.len());
    assert_eq!(
        irregular_audio
            .iter()
            .zip(&whole_audio)
            .position(|(a, b)| a != b),
        None,
        "partition changed loop audio"
    );
    // Output index `i` holds engine sample `i - 64`. Before the entry nothing changed.
    let output = |engine: u64| usize::try_from(engine).expect("fits") + Q;
    assert_eq!(
        whole_audio[..output(LOOP_ENTRY)],
        reference_audio[..output(LOOP_ENTRY)]
    );
    // Wherever the entry, a wrap or the exit has the compiled note silent, the output
    // is exactly the live notes Stop leaves sounding: every wrap lands on its sample and
    // leaves the held live voices untouched. Between those gaps each pass's note sounds
    // over the live voices, until the next pass starts or, after the exit, to the end.
    let starts = loop_pass_starts();
    for (index, &from) in starts.iter().enumerate() {
        let gap = output(from)..output(from + LOOP_ONSET);
        assert_eq!(
            whole_audio[gap.clone()],
            stop_audio[gap.clone()],
            "the gap after {from} differs from the live-only output"
        );
        assert!(
            whole_audio[gap.clone()]
                .iter()
                .any(|bits| bits & 0x7fff_ffff != 0),
            "the held live notes were silent in the gap after {from}"
        );
        let until = starts.get(index + 1).copied().unwrap_or(640);
        let sounding = output(from + LOOP_ONSET)..output(until);
        assert_ne!(
            whole_audio[sounding.clone()],
            stop_audio[sounding.clone()],
            "the pass from {from} did not sound its compiled note"
        );
    }
}
