//! Panics around an applied reset.
use super::*;

// ---------------------------------------------------------------------------------------
// Item 2 step 2: a due Panic cancels a sealed stopped-owner reset; a later one follows it.

/// The reset boundary both Panic-precedence scripts seal.
pub(super) const RESET_B: u64 = 448;

/// Every partition a reset-precedence script runs in: the profile's largest callback,
/// one quantum, eight frames and an irregular split. Control acts at the same samples in
/// each, because [`advance_output`] cuts a callback wherever the script acts.
pub(super) const RESET_PARTITIONS: [&[usize]; 4] = [&[1_024], &[Q], &[8], &[37, 91, 13, 5, 110]];

/// Render through `partition` until the output holds engine sample `to - 1`, cutting the
/// last callback there, without reading the bridge's boundary: after an applied reset the
/// old transfer's boundary stays at `B`.
pub(super) fn advance_output(rig: &mut Rig, to: SampleTime, partition: &[usize], next: &mut usize) {
    let output = usize::try_from(to.as_u64()).expect("fits") + Q;
    while rig.output_frames() < output {
        let chunk = partition[*next % partition.len()].min(output - rig.output_frames());
        *next += 1;
        rig.render(chunk).expect("whole callback");
        rig.collect();
    }
}

/// What one reset-precedence script produced that must not depend on the partition or,
/// for a cancelled reset, on whether a reset was sealed at all.
#[derive(Debug, PartialEq)]
struct PrecedenceRun {
    audio: Vec<u32>,
    raw: Vec<String>,
    reports: Vec<String>,
    /// The joined old owner's counts: holds outstanding, open handles, pedals, held
    /// source IDs, outstanding commands and the Panic's custody.
    old_owner: String,
}

/// One two-source script on a stopped owner, with or without a reset sealed at `B`.
/// The first source holds key 60 from 100; the second sustains key 64 under its pedal
/// from 110. At 384 a reset is sealed and its successor offered, or not. Then the first
/// source plays key 62 at 400 and the second key 67 at 430, both staged while sealed,
/// and a host Panic stamped 420 is accepted before audio reaches `B`. The Panic cancels
/// the sealed reset, so both runs must be identical: it ends 60, 62 and 64 at 420, and
/// 67 sounds until its own key-up.
fn cancel_run(seal: bool, partition: &[usize]) -> PrecedenceRun {
    let b = at(RESET_B);
    let mut next = 0;
    let mut rig = Rig::new(Setup::default());
    rig.wrap_for_reset(at(192));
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
    advance(&mut rig, at(384), partition, &mut next);
    let successor_port = seal.then(|| rig.seal_and_offer(b));

    rig.send_all(FIRST, &[message(400, note_on(62)), frontier(440)]);
    rig.send_all(SECOND, &[message(430, note_on(67)), frontier(440)]);
    rig.stage_all();
    if seal {
        assert_eq!(
            rig.control.pump(&mut rig.control_port),
            Ok(MixedPumpStep::Idle(MixedBridgeWait::ResetSealed { at: b })),
            "both onsets wait while sealed"
        );
    }
    let panic = at(420);
    assert_eq!(rig.control.panic(panic), Ok(()));
    assert_eq!(
        rig.control.reset_phase(),
        if seal {
            MixedBridgeResetPhase::Cancelled { at: b, panic }
        } else {
            MixedBridgeResetPhase::Open
        }
    );
    rig.service();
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
        [
            (Some(rig.packet_of(FIRST, 400)), at(400)),
            (None, panic),
            (Some(rig.packet_of(SECOND, 430)), at(430)),
        ],
        "the earlier onset, the Panic, then the later onset, each at its nominal stamp"
    );
    advance(&mut rig, at(512), partition, &mut next);
    if seal {
        assert_eq!(
            rig.reset_wrapper().state(),
            MixedBridgeResetState::Refused {
                at: b,
                reason: MixedBridgeResetRefusal::PanicCancelled,
            }
        );
    } else {
        assert_eq!(rig.reset_wrapper().state(), MixedBridgeResetState::Empty);
    }
    let (report, ended) = only_panic(&rig);
    assert_eq!(
        (report.nominal_at(), report.stamp(), report.executed_at()),
        (panic, panic, panic),
        "accepted and pumped before audio reached 420, the Panic is sample-exact"
    );
    assert_eq!(
        ended,
        [
            MixedBridgePanicEnd::Tombstoned(rig.packet_of(FIRST, 100)),
            MixedBridgePanicEnd::Tombstoned(rig.packet_of(FIRST, 400)),
            MixedBridgePanicEnd::Retired(rig.packet_of(SECOND, 120)),
        ],
        "the old owner ends the held, the staged earlier and the sustained note once"
    );

    rig.send_all(
        FIRST,
        &[
            message(520, note_off(60)),
            message(530, note_off(62)),
            frontier(700),
        ],
    );
    rig.send_all(
        SECOND,
        &[
            message(540, sustain(false)),
            message(600, note_off(67)),
            frontier(700),
        ],
    );
    rig.service();
    advance(&mut rig, at(768), partition, &mut next);
    let outcome = |source, frames| {
        rig.report_of(rig.packet_of(source, frames))
            .expect("served")
            .outcome()
    };
    for (on, off) in [(100, 520), (400, 530)] {
        assert!(
            matches!(
                outcome(FIRST, off),
                MixedBridgeOutcome::KeyUp {
                    result: Ok(MixedKeyUpRetired::AfterPanic(_)),
                    ..
                }
            ),
            "the key-up at {off} finds its note already ended by the Panic"
        );
        assert_eq!(rig.settled_of(rig.packet_of(FIRST, on)).len(), 1);
    }
    assert!(matches!(
        outcome(SECOND, 540),
        MixedBridgeOutcome::Lift { result: Ok(lifted), .. } if lifted.onsets().count() == 0
    ));
    assert!(
        matches!(
            outcome(SECOND, 600),
            MixedBridgeOutcome::KeyUp {
                result: Ok(MixedKeyUpRetired::Released(_)),
                ..
            }
        ),
        "the later staged onset sounds until its own key-up"
    );

    let reports = normalized_reports(&rig);
    let audio: Vec<_> = rig.rendered.iter().map(|sample| sample.to_bits()).collect();
    let successor = if seal {
        let refused = rig
            .reset_wrapper()
            .take_refused()
            .expect("the refused successor");
        assert_eq!(refused.reason(), MixedBridgeResetRefusal::PanicCancelled);
        let owner = refused.into_owner();
        let next = rig
            .control
            .abandon_reset(&owner)
            .expect("a cancelled reset is abandoned");
        assert_eq!(rig.control.reset_phase(), MixedBridgeResetPhase::Open);
        Some((next, owner, successor_port.expect("successor port")))
    } else {
        None
    };
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(
        !joined.host_halted && !joined.raw_halted && joined.errors.is_empty(),
        "errors: {:?}",
        joined.errors
    );
    assert!(joined.retired_reset.is_empty());
    let teardown = &joined.teardown;
    let transfer = teardown.transfer();
    assert_eq!(transfer.custody(), MixedTransferCustody::Complete);
    let old_owner = format!(
        "holds {:?} open {} pedals {} held {} outstanding {} panic {:?}",
        transfer.holds_outstanding(),
        teardown.open().len(),
        teardown.pedals().len(),
        teardown.held().len(),
        transfer.outstanding().len(),
        teardown.panic(),
    );
    if let Some((next, owner, port)) = successor {
        let (audio, audio_port) = owner.into_parts();
        let successor = next
            .join(audio, Some(port), Some(audio_port))
            .expect("the abandoned successor joins");
        assert_eq!(successor.panic(), None, "the successor never had the Panic");
        assert!(successor.held().is_empty() && successor.open().is_empty());
        let transfer = successor.transfer();
        assert_eq!(transfer.custody(), MixedTransferCustody::Complete);
        assert!(transfer.outstanding().is_empty() && transfer.handles().is_empty());
    }
    for (packet, state, _) in joined.ledger() {
        assert_eq!(
            state,
            RawState::Published(CaptureDisposition::Recorded),
            "raw packet {packet:?} did not record"
        );
    }
    PrecedenceRun {
        audio,
        raw: raw_trace(&joined.admitted, &joined.receipts),
        reports,
        old_owner,
    }
}

#[test]
fn a_due_panic_cancels_the_sealed_reset_and_ends_the_old_owners_notes_once_in_every_partition() {
    let reference = cancel_run(false, &[Q]);
    // Output index `i` holds engine sample `i - 64`.
    let b_output = usize::try_from(RESET_B).expect("fits") + Q;
    assert!(
        audible(&reference.audio[b_output..]),
        "the later onset sounds after B"
    );
    for partition in RESET_PARTITIONS {
        assert_eq!(
            cancel_run(false, partition),
            reference,
            "partition {partition:?} changed the run without a reset"
        );
        assert_eq!(
            cancel_run(true, partition),
            reference,
            "partition {partition:?}: the cancelled reset changed sound, reports, raw \
             capture or the old owner's teardown"
        );
    }
}

/// What one applied-reset Panic script produced that must not depend on the partition.
#[derive(Debug, PartialEq)]
struct AppliedRun {
    audio: Vec<u32>,
    raw: Vec<String>,
    reports: Vec<String>,
    retired: String,
}

/// The first source holds key 60 from 100; the second sustains key 64 from 110. A reset
/// sealed at 384 is applied at `B`, with key 62 staged on the first source at 440 while
/// sealed. A host Panic stamped 450, inside `B`'s quantum, is accepted only after the
/// callback that opened `B`: audio already acquired the seal, so the cancel loses and the
/// reset commits. The `Reset` group ends 60 and 64 at `B + Q`; the Panic reaches only the
/// successor, ending key 62 there. Neither the onset nor the Panic is sample-exact: both
/// were pumped after audio opened `B`, so both execute at the successor's first open
/// sample, 512.
fn applied_panic_run(partition: &[usize]) -> AppliedRun {
    let b = at(RESET_B);
    let mut next = 0;
    let mut rig = Rig::new(Setup::default());
    rig.wrap_for_reset(at(192));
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
    advance(&mut rig, at(384), partition, &mut next);
    let successor_port = rig.seal_and_offer(b);
    rig.send_all(FIRST, &[message(440, note_on(62)), frontier(470)]);
    rig.send(SECOND, frontier(470));
    rig.service();
    advance_output(&mut rig, at(456), partition, &mut next);
    let MixedBridgeResetState::Fading { receipt, .. } = rig.reset_wrapper().state() else {
        panic!("the reset did not apply: {:?}", rig.reset_wrapper().state());
    };

    // Due inside `B`'s quantum, but audio decided first: the reset stays sealed.
    let panic = at(450);
    assert_eq!(rig.control.panic(panic), Ok(()));
    assert_eq!(
        rig.control.reset_phase(),
        MixedBridgeResetPhase::Sealed { at: b }
    );
    rig.pump();
    assert_eq!(
        rig.waits.last(),
        Some(&MixedBridgeWait::ResetSealed { at: b })
    );
    let retired = rig.control.commit_reset(receipt).expect("commit");
    rig.reset_old.push((
        retired,
        std::mem::replace(&mut rig.control_port, successor_port),
    ));
    rig.service();
    let opened = at(512);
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
        [(Some(rig.packet_of(FIRST, 440)), opened), (None, opened)],
        "pumped after B opened, both go to the successor at its first open sample"
    );
    advance_output(&mut rig, at(576), partition, &mut next);
    let (report, ended) = only_panic(&rig);
    assert_eq!(
        (report.nominal_at(), report.stamp(), report.executed_at()),
        (panic, opened, opened),
        "accepted after audio opened B, the Panic is late, not sample-exact"
    );
    assert_eq!(
        ended,
        [MixedBridgePanicEnd::Tombstoned(rig.packet_of(FIRST, 440))],
        "the Panic ends only the successor's note"
    );
    let after_fade: Vec<_> = rig
        .frame_samples((512 + Q)..(576 + Q))
        .iter()
        .map(|sample| sample.to_bits())
        .collect();
    assert!(
        !audible(&after_fade),
        "the Reset group and the Panic leave nothing sounding from B + Q"
    );

    rig.send_all(
        FIRST,
        &[
            message(600, note_off(60)),
            message(610, note_off(62)),
            frontier(700),
        ],
    );
    rig.send_all(SECOND, &[message(620, sustain(false)), frontier(700)]);
    rig.service();
    advance_output(&mut rig, at(768), partition, &mut next);
    let joined_reports = normalized_reports(&rig);
    let audio: Vec<_> = rig.rendered.iter().map(|sample| sample.to_bits()).collect();
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(
        !joined.host_halted && !joined.raw_halted && joined.errors.is_empty(),
        "errors: {:?}",
        joined.errors
    );
    assert_eq!(
        joined.sound(joined.packet_of(FIRST, 600)),
        Settled::Stage(Ok(MixedStaged::Split(MixedSplit::AfterRefusedOnset {
            onset: joined.packet_of(FIRST, 100),
            reason: MixedOnsetRefusal::Reset,
        }))),
        "the old key-up never reaches the successor"
    );
    assert!(matches!(
        joined
            .report_of(joined.packet_of(FIRST, 610))
            .expect("new key-up")
            .outcome(),
        MixedBridgeOutcome::KeyUp {
            result: Ok(MixedKeyUpRetired::AfterPanic(_)),
            ..
        }
    ));
    let [retired] = joined.retired_reset.as_slice() else {
        panic!("one retired owner joined");
    };
    assert_eq!(
        retired.bridge().panic(),
        None,
        "the old arm never had the Panic"
    );
    let handles: Vec<_> = retired
        .handles()
        .iter()
        .map(|(packet, _)| *packet)
        .collect();
    assert_eq!(
        handles,
        [joined.packet_of(FIRST, 100), joined.packet_of(SECOND, 120)],
        "the Reset group ended each old note once"
    );
    assert!(
        retired
            .handles()
            .iter()
            .all(|(_, handle)| matches!(handle, MixedRetiredHandle::Ended(_)))
    );
    assert_eq!(
        retired.bridge().transfer().holds_outstanding(),
        EventCount::NONE
    );
    assert_eq!(joined.teardown.panic(), None);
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
    AppliedRun {
        audio,
        raw: raw_trace(&joined.admitted, &joined.receipts),
        reports: joined_reports,
        retired: format!("{:?}", retired.handles().len()),
    }
}

#[test]
fn a_panic_after_an_applied_reset_reaches_only_the_successor_in_every_partition() {
    let reference = applied_panic_run(&[Q]);
    for partition in RESET_PARTITIONS {
        assert_eq!(
            applied_panic_run(partition),
            reference,
            "partition {partition:?} changed the applied reset's Panic"
        );
    }
}
