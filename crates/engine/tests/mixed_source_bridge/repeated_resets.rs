//! Repeated resets, loops and panics.
use super::*;

// ---------------------------------------------------------------------------------------
// Repeated successor plans: two committed resets and a later activation on each successor.

/// The second reset's boundary.
const RESET_C: u64 = 1_024;

/// How one repeated-reset script runs.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Repeated {
    /// The same sources on the first owner alone: no reset, Stop or activation.
    Reference,
    /// Both resets and both successor activations, and no stray offer.
    Quiet,
    /// As `Quiet`, plus every stray offer: each is refused and handed back whole.
    Probed,
}

/// What one repeated-reset run produced that must not depend on the partition or on the
/// refused stray offers.
#[derive(Debug, PartialEq)]
struct RepeatedRun {
    audio: Vec<u32>,
    raw: Vec<String>,
    reports: Vec<String>,
    splits: Vec<String>,
    /// Each retired owner's handles, holds, activation slot and custody, oldest first.
    retired: Vec<String>,
    /// The final owner's teardown summary.
    last: String,
}

/// Service the host at every quantum boundary up to `to`, rendering through `partition`
/// in between, so every partition stages, pumps and collects at the same samples.
pub(super) fn serve_to(rig: &mut Rig, to: SampleTime, partition: &[usize], next: &mut usize) {
    loop {
        let engine = u64::try_from(rig.output_frames() - Q).expect("fits");
        if engine >= to.as_u64() {
            return;
        }
        rig.service();
        let step = (engine / BLOCK_Q + 1) * BLOCK_Q;
        advance_output(rig, at(step.min(to.as_u64())), partition, next);
    }
}

const BLOCK_Q: u64 = QUANTUM_FRAMES as u64;

/// One retired or final owner's custody, with source packets named by source and serial.
fn owner_summary(rig_admitted: &[Admitted], teardown: &MixedBridgeTeardown) -> String {
    let transfer = teardown.transfer();
    let open: Vec<_> = teardown
        .open()
        .iter()
        .map(|(packet, state)| {
            let name = packet.map(|packet| {
                format!(
                    "s{}#{}",
                    admitted_in(rig_admitted, packet).source,
                    packet.serial()
                )
            });
            format!("{name:?} {state:?}")
        })
        .collect();
    format!(
        "custody {:?} holds {:?} open {open:?} pedals {} held {} outstanding {} \
         activation {:?} panic {:?} fault {:?}",
        transfer.custody(),
        transfer.holds_outstanding(),
        teardown.pedals().len(),
        teardown.held().len(),
        transfer.outstanding().len(),
        transfer.activation(),
        teardown.panic(),
        teardown.fault(),
    )
}

/// Two committed resets on the two-source host, each followed by a later activation on
/// its successor (draft Items 2 and 3).
///
/// Owner A stops at 192. The first source holds key 60 from 100 until 1100, across both
/// resets. The second source presses its pedal at 110 and plays key 64 from 120 to 130,
/// so 64 is sustained; it plays key 67 at 430 while the first reset is sealed for 448
/// and lifts its pedal at 500. Successor B takes over at 448: the old lift is consumed
/// as a reset tombstone, a Start at 640 runs B's compiled program, a Stop at 768 stops
/// it, and key 67 is still held when the second reset is sealed for 1024. Successor C
/// takes over at 1024 and seeks at 1216; the key-ups of 60 and 67 are consumed as reset
/// tombstones there, and C plays key 62 from 1150 to 1300.
///
/// The stray offers, all refused whole: A's seek offered while the first reset is
/// pending, an offer prepared between `B` and the commit, A's seek again after the
/// commit, though it supersedes the very sequence B holds in force, and a Start
/// prepared against stopped B, offered while the second reset is pending and again
/// after its commit (rule 3.5).
fn repeated_reset_run(mode: Repeated, partition: &[usize]) -> RepeatedRun {
    let reset = mode != Repeated::Reference;
    let probe = mode == Repeated::Probed;
    let initial = ActivationSequence::INITIAL.next().expect("armed sequence");
    let started = initial.next().expect("B's Start sequence");
    let b_seek = started.next().expect("B's seek sequence");
    let (b1, b2) = (at(RESET_B), at(RESET_C));
    let mut next = 0;
    let mut rig = Rig::new(Setup::default());
    if reset {
        rig.wrap_for_reset(at(192));
    }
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
    serve_to(&mut rig, at(384), partition, &mut next);

    // The first reset, sealed for `B1` and pending from 384.
    let mut stale_a = None;
    let mut b_port = None;
    if reset {
        let offer = rig
            .control
            .prepare_activation(
                at(640),
                PlanPosition::ZERO,
                at(640),
                MixedActivationKind::Seek,
            )
            .expect("A's seek prepares");
        assert_eq!(offer.supersedes(), initial);
        b_port = Some(rig.seal_and_offer(b1));
        if probe {
            let (reason, offer) = rig
                .reset_wrapper()
                .offer_activation(offer)
                .expect_err("a pending reset wins at the caller boundary");
            assert_eq!(reason, MixedActivationRefusal::ResetPending { at: b1 });
            assert_eq!(rig.reset_wrapper().activation(), MixedActivationSlot::Empty);
            stale_a = Some(offer);
        }
    }
    rig.send_all(SECOND, &[message(430, note_on(67)), frontier(470)]);
    rig.send(FIRST, frontier(470));
    serve_to(&mut rig, at(456), partition, &mut next);

    if reset {
        let MixedBridgeResetState::Fading { receipt, .. } = rig.reset_wrapper().state() else {
            panic!(
                "the first reset did not apply: {:?}",
                rig.reset_wrapper().state()
            );
        };
        assert_eq!(receipt.at(), b1);
        assert_eq!(
            receipt.ended().count(),
            2,
            "A ends held 60 and sustained 64"
        );
        if probe {
            // Prepared between `B` and the commit, it still names A's transfer.
            let window = rig
                .control
                .prepare_activation(
                    at(640),
                    PlanPosition::ZERO,
                    at(640),
                    MixedActivationKind::Seek,
                )
                .expect("the window offer prepares against A");
            let (reason, window) = rig
                .reset_wrapper()
                .offer_activation(window)
                .expect_err("the active successor refuses A's offer");
            assert_eq!(reason, MixedActivationRefusal::ForeignTransfer);
            assert_eq!(window.effective(), at(640), "returned whole");
        }
        let old = rig.control.commit_reset(receipt).expect("first commit");
        rig.reset_old.push((
            old,
            std::mem::replace(&mut rig.control_port, b_port.take().expect("B's port")),
        ));
    }
    rig.send_all(SECOND, &[message(530, sustain(false)), frontier(600)]);
    rig.send(FIRST, frontier(600));
    serve_to(&mut rig, at(576), partition, &mut next);

    if reset {
        assert!(matches!(
            rig.reset_wrapper().state(),
            MixedBridgeResetState::Retired(_)
        ));
        rig.retire_reset();
        assert_eq!(rig.reset_wrapper().state(), MixedBridgeResetState::Empty);
        let start = rig
            .control
            .prepare_activation(
                at(640),
                PlanPosition::ZERO,
                at(640),
                MixedActivationKind::Start,
            )
            .expect("B's Start prepares");
        assert_eq!(start.supersedes(), initial);
        if let Some(offer) = stale_a.take() {
            // The sharp case: A's seek supersedes the very sequence B holds in force.
            assert_eq!(offer.supersedes(), start.supersedes());
            let (reason, offer) = rig
                .reset_wrapper()
                .offer_activation(offer)
                .expect_err("A's seek is foreign to B");
            assert_eq!(reason, MixedActivationRefusal::ForeignTransfer);
            assert_eq!(
                (offer.effective(), offer.kind()),
                (at(640), MixedActivationKind::Seek),
                "returned whole"
            );
        }
        rig.reset_wrapper()
            .offer_activation(start)
            .expect("B takes its own Start");
    }
    serve_to(&mut rig, at(648), partition, &mut next);

    let mut kept = None;
    let mut c_port = None;
    if reset {
        let (receipt, adopted_start) = adopted(rig.reset_wrapper().activation());
        assert_eq!(receipt.kind(), MixedActivationKind::Start);
        assert_eq!(receipt.supersedes(), initial);
        assert_eq!(receipt.sequence(), started);
        assert_eq!(adopted_start.effective(), at(640));
        assert!(!adopted_start.stopped(), "the Start runs B's program");
        assert_eq!(
            adopted_start.released(),
            HeldNoteCount::NONE,
            "a reset successor starts stopped with no compiled note sounding"
        );
        let retired = rig
            .reset_wrapper()
            .take_retired_activation()
            .expect("B's retired Start");
        assert_eq!(
            rig.control.collect_activation(retired).expect("collected"),
            receipt
        );
        // B's compiled note sounds from 650; the seek restarts it beside held key 67.
        let seek = rig
            .control
            .prepare_activation(
                at(704),
                PlanPosition::ZERO,
                at(704),
                MixedActivationKind::Seek,
            )
            .expect("B's seek prepares");
        assert_eq!(seek.supersedes(), started);
        rig.reset_wrapper()
            .offer_activation(seek)
            .expect("B takes its own seek");
    }
    serve_to(&mut rig, at(712), partition, &mut next);
    if reset {
        let (receipt, seeked) = adopted(rig.reset_wrapper().activation());
        assert_eq!(receipt.kind(), MixedActivationKind::Seek);
        assert_eq!(seeked.effective(), at(704));
        assert!(!seeked.stopped());
        assert_eq!(
            seeked.released(),
            HeldNoteCount::measured(1),
            "the boundary release ends B's compiled note and not held key 67"
        );
        let retired = rig
            .reset_wrapper()
            .take_retired_activation()
            .expect("B's retired seek");
        assert_eq!(
            rig.control.collect_activation(retired).expect("collected"),
            receipt
        );
        assert_eq!(
            rig.reset_wrapper().schedule_stop(at(768)),
            Ok(MixedBridgeStopAccepted::Scheduled)
        );
    }
    rig.send_all(FIRST, &[frontier(900)]);
    rig.send_all(SECOND, &[frontier(900)]);
    serve_to(&mut rig, at(960), partition, &mut next);

    // The second reset, sealed for `B2` with key 67 still held by B.
    if reset {
        let start = rig
            .control
            .prepare_activation(
                at(1_088),
                PlanPosition::ZERO,
                at(1_088),
                MixedActivationKind::Start,
            )
            .expect("a Start prepares against stopped B");
        assert_eq!(start.supersedes(), b_seek);
        c_port = Some(rig.seal_and_offer(b2));
        if probe {
            let (reason, start) = rig
                .reset_wrapper()
                .offer_activation(start)
                .expect_err("a pending reset wins at the caller boundary");
            assert_eq!(reason, MixedActivationRefusal::ResetPending { at: b2 });
            kept = Some(start);
        }
    }
    rig.send_all(FIRST, &[frontier(1_000)]);
    rig.send_all(SECOND, &[frontier(1_000)]);
    serve_to(&mut rig, at(1_032), partition, &mut next);

    if reset {
        let MixedBridgeResetState::Fading { receipt, .. } = rig.reset_wrapper().state() else {
            panic!(
                "the second reset did not apply: {:?}",
                rig.reset_wrapper().state()
            );
        };
        assert_eq!(receipt.at(), b2);
        assert!(
            matches!(
                receipt.ended().collect::<Vec<_>>().as_slice(),
                [MixedBridgeResetEnd::Tombstoned(_)]
            ),
            "B ends only key 67"
        );
        let old = rig.control.commit_reset(receipt).expect("second commit");
        rig.reset_old.push((
            old,
            std::mem::replace(&mut rig.control_port, c_port.take().expect("C's port")),
        ));
    }
    rig.send_all(
        FIRST,
        &[
            message(1_120, note_off(60)),
            message(1_150, note_on(62)),
            message(1_300, note_off(62)),
            frontier(1_400),
        ],
    );
    rig.send_all(SECOND, &[message(1_130, note_off(67)), frontier(1_400)]);
    serve_to(&mut rig, at(1_152), partition, &mut next);

    if reset {
        rig.retire_reset();
        if let Some(start) = kept.take() {
            // Rule 3.5: the reset while stopped invalidated B's prepared Start.
            let (reason, start) = rig
                .reset_wrapper()
                .offer_activation(start)
                .expect_err("B's Start is foreign to C");
            assert_eq!(reason, MixedActivationRefusal::ForeignTransfer);
            assert_eq!(start.effective(), at(1_088), "returned whole");
        }
        let seek = rig
            .control
            .prepare_activation(
                at(1_216),
                PlanPosition::ZERO,
                at(1_216),
                MixedActivationKind::Seek,
            )
            .expect("C's seek prepares");
        assert_eq!(seek.supersedes(), initial);
        rig.reset_wrapper()
            .offer_activation(seek)
            .expect("C takes its own seek");
    }
    serve_to(&mut rig, at(1_280), partition, &mut next);
    if reset {
        let (receipt, seeked) = adopted(rig.reset_wrapper().activation());
        assert_eq!(receipt.kind(), MixedActivationKind::Seek);
        assert_eq!(seeked.effective(), at(1_216));
        assert!(
            seeked.stopped(),
            "C's program stays stopped across its seek"
        );
        assert_eq!(
            seeked.released(),
            HeldNoteCount::NONE,
            "stopped C sounds no compiled note, and held key 62 is not released"
        );
        let retired = rig
            .reset_wrapper()
            .take_retired_activation()
            .expect("C's retired seek");
        assert_eq!(
            rig.control.collect_activation(retired).expect("collected"),
            receipt
        );
    }
    serve_to(&mut rig, at(1_472), partition, &mut next);
    for source in [FIRST, SECOND] {
        assert_eq!(
            rig.control.tombstone_count(rig.generation(source)),
            Some(MixedTransferPlaces::new(0)),
            "every reset tombstone of source {source} was consumed"
        );
    }

    let reports = normalized_reports(&rig);
    let splits = trace(&rig, None).splits;
    let audio: Vec<_> = rig.rendered.iter().map(|sample| sample.to_bits()).collect();
    let failed: Vec<_> = rig
        .callbacks
        .iter()
        .filter(|(_, _, rendered)| rendered.is_err())
        .take(3)
        .copied()
        .collect();
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(
        !joined.host_halted && !joined.raw_halted && joined.errors.is_empty(),
        "{mode:?}: host {} raw {} errors {:?} callbacks {failed:?}",
        joined.host_halted,
        joined.raw_halted,
        joined.errors
    );
    let teardown = &joined.teardown;
    assert!(teardown.held().is_empty() && teardown.open().is_empty());
    assert_eq!(teardown.fault(), None);
    assert_eq!(teardown.transfer().holds_outstanding(), EventCount::NONE);
    assert_eq!(teardown.transfer().activation(), MixedActivationSlot::Empty);
    assert_eq!(
        teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );
    for (packet, state, _) in joined.ledger() {
        assert_eq!(
            state,
            RawState::Published(CaptureDisposition::Recorded),
            "raw packet {packet:?} did not record"
        );
    }
    let packet = |source, frames| joined.packet_of(source, frames);
    let refused_up = |onset| {
        Settled::Stage(Ok(MixedStaged::Split(MixedSplit::AfterRefusedOnset {
            onset,
            reason: MixedOnsetRefusal::Reset,
        })))
    };
    let new_on = packet(FIRST, 1_150);
    assert!(matches!(
        joined.report_of(packet(FIRST, 1_300)).expect("C's key-up").outcome(),
        MixedBridgeOutcome::KeyUp { onset, result: Ok(MixedKeyUpRetired::Released(_)) }
            if onset == new_on
    ));
    let retired: Vec<_> = joined
        .retired_reset
        .iter()
        .map(|old| {
            let handles: Vec<_> = old
                .handles()
                .iter()
                .map(|(packet, handle)| {
                    format!(
                        "s{}#{} {handle:?}",
                        admitted_in(&joined.admitted, *packet).source,
                        packet.serial()
                    )
                    .replace(&format!("{:?}", old.receipt().at()), "B")
                })
                .collect();
            format!(
                "at {} handles {} {}",
                old.receipt().at(),
                handles.len(),
                owner_summary(&joined.admitted, old.bridge())
            )
        })
        .collect();
    if reset {
        assert_eq!(
            joined.sound(packet(FIRST, 1_120)),
            refused_up(packet(FIRST, 100))
        );
        assert_eq!(
            joined.sound(packet(SECOND, 1_130)),
            refused_up(packet(SECOND, 430))
        );
        assert!(
            matches!(
                joined.sound(packet(SECOND, 530)),
                Settled::Stage(Ok(MixedStaged::Split(MixedSplit::AfterRefusedPedal {
                    down,
                    reason: MixedOnsetRefusal::Reset,
                })))
                    | Settled::Pump(MixedSplit::AfterRefusedPedal {
                        down,
                        reason: MixedOnsetRefusal::Reset,
                    }) if down == packet(SECOND, 110)
            ),
            "A's lift never reaches B: {:?}",
            joined.sound(packet(SECOND, 530))
        );
        let [a, b] = joined.retired_reset.as_slice() else {
            panic!("two retired owners joined");
        };
        assert_eq!((a.receipt().at(), b.receipt().at()), (b1, b2));
        let ended = |old: &MixedBridgeRetiredTeardown| {
            let mut ended: Vec<_> = old
                .handles()
                .iter()
                .map(|(packet, handle)| {
                    let kind = match handle {
                        MixedRetiredHandle::Ended(MixedBridgeResetEnd::Tombstoned(_)) => {
                            "tombstoned"
                        }
                        MixedRetiredHandle::Ended(MixedBridgeResetEnd::Retired(_)) => "retired",
                        other => panic!("an old handle was not ended by its reset: {other:?}"),
                    };
                    (*packet, kind)
                })
                .collect();
            ended.sort_unstable_by_key(|(packet, _)| packet.serial());
            ended
        };
        let mut a_ended = ended(a);
        a_ended.sort_unstable_by_key(|(packet, _)| admitted_in(&joined.admitted, *packet).source);
        assert_eq!(
            a_ended,
            [
                (packet(FIRST, 100), "tombstoned"),
                (packet(SECOND, 120), "retired")
            ],
            "A's Reset group ends held 60 and sustained 64, once"
        );
        assert_eq!(
            ended(b),
            [(packet(SECOND, 430), "tombstoned")],
            "B's Reset group ends only 67; 60 never reached B"
        );
        for old in [a, b] {
            let transfer = old.bridge().transfer();
            assert_eq!(transfer.holds_outstanding(), EventCount::NONE);
            assert_eq!(transfer.activation(), MixedActivationSlot::Empty);
            assert_eq!(transfer.custody(), MixedTransferCustody::Complete);
            assert!(old.bridge().held().is_empty());
            assert_eq!(old.bridge().fault(), None);
        }
        let on_67 = joined.report_of(packet(SECOND, 430)).expect("67 onset");
        assert!(matches!(on_67.outcome(), MixedBridgeOutcome::NoteOn(Ok(_))));
        assert!(on_67.executed_at() >= b1, "67 sounds in B, not A");
    } else {
        assert!(joined.retired_reset.is_empty());
    }
    let last = owner_summary(&joined.admitted, &joined.teardown);
    RepeatedRun {
        audio,
        raw: raw_trace(&joined.admitted, &joined.receipts),
        reports,
        splits,
        retired,
        last,
    }
}

#[test]
fn repeated_resets_carry_successor_activations_and_hand_off_live_obligations_in_every_partition() {
    let reference = repeated_reset_run(Repeated::Reference, &[Q]);
    let quiet = repeated_reset_run(Repeated::Quiet, &[Q]);
    assert_eq!(quiet.raw, reference.raw, "the resets changed raw capture");
    // Output index `i` holds engine sample `i - 64`. Each successor sounds after its fade.
    for (name, from, to) in [("B", 640, 704), ("C", 1_216, 1_280)] {
        assert!(
            audible(&quiet.audio[from + Q..to + Q]),
            "successor {name} was silent after its activation"
        );
    }
    for partition in RESET_PARTITIONS {
        assert_eq!(
            repeated_reset_run(Repeated::Reference, partition).raw,
            reference.raw,
            "partition {partition:?} changed the reference raw capture"
        );
        assert_eq!(
            repeated_reset_run(Repeated::Quiet, partition),
            quiet,
            "partition {partition:?} changed sound, reports, raw capture or custody"
        );
        assert_eq!(
            repeated_reset_run(Repeated::Probed, partition),
            quiet,
            "partition {partition:?}: a refused stray offer changed the run"
        );
    }
}
