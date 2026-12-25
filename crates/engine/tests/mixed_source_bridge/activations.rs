//! Later activations across two sources.
use super::*;

// ---------------------------------------------------------------------------------------
// Later compiled activation through the concrete host.

/// Render through `partition`'s callback sizes in turn until the output reaches `to`'s
/// engine sample one quantum later, each callback cut short at that point. Every
/// partition then reaches the same host operation points with the same audio boundary.
pub(super) fn advance(rig: &mut Rig, to: SampleTime, partition: &[usize], next: &mut usize) {
    let output = usize::try_from(to.as_u64()).expect("fits") + Q;
    while rig.output_frames() < output {
        let chunk = partition[*next % partition.len()].min(output - rig.output_frames());
        *next += 1;
        rig.render(chunk).expect("whole callback");
        rig.collect();
    }
    assert_eq!(rig.control.audio_boundary(), to);
}

pub(super) fn adopted(
    slot: MixedActivationSlot,
) -> (MixedActivationReceipt, MixedActivationAdopted) {
    match slot {
        MixedActivationSlot::Retired(receipt) => match receipt.outcome() {
            MixedActivationOutcome::Adopted(adopted) => (receipt, adopted),
            other => panic!("the candidate did not adopt: {other:?}"),
        },
        other => panic!("no retired candidate: {other:?}"),
    }
}

/// One script on the two-source host, with or without its compiled transport. With it:
/// a seek at 256 adopts beside two held live notes; a Start at 512 resumes the program a
/// Stop at 384 suspended, after the pending Stop first refused it; a seek offered for 704
/// is cancelled by a Stop at 640 and stays uncollected until joined teardown. A foreign
/// offer, a duplicate, an uncollected retired candidate and a stale one are each refused
/// and handed back whole; a foreign control refuses a retired candidate and hands it
/// back. Live note ingress and raw capture run throughout.
fn activation_run(activate: bool, partition: &[usize]) -> (Vec<u32>, Vec<String>) {
    fn require_send<T: Send>() {}
    require_send::<MixedActivationOffer>();
    require_send::<MixedActivationRetired>();

    let initial = ActivationSequence::INITIAL.next().expect("armed sequence");
    let seek = initial.next().expect("seek sequence");
    let start = seek.next().expect("start sequence");
    let mut next = 0;
    let mut rig = Rig::new(Setup::default());
    rig.prime();
    assert_eq!(rig.control.audio_boundary(), SampleTime::ZERO);
    rig.send_all(FIRST, &[message(100, note_on(60)), frontier(150)]);
    rig.send_all(SECOND, &[message(110, note_on(64)), frontier(150)]);
    rig.service();
    advance(&mut rig, at(192), partition, &mut next);

    // The seek is prepared and sealed by control, then carried to audio by the host.
    let other = arm_at(&rig.raw, Setup::default(), at(64));
    let mut other_control = other.control;
    let mut stale = None;
    if activate {
        let offer = rig
            .control
            .prepare_activation(
                at(256),
                PlanPosition::ZERO,
                at(256),
                MixedActivationKind::Seek,
            )
            .expect("seek prepares");
        assert_eq!(offer.supersedes(), initial);
        let duplicate = rig
            .control
            .prepare_activation(
                at(256),
                PlanPosition::ZERO,
                at(256),
                MixedActivationKind::Seek,
            )
            .expect("an identical seek prepares from the same in-force sequence");
        let foreign = other_control
            .prepare_activation(
                at(256),
                PlanPosition::ZERO,
                at(256),
                MixedActivationKind::Seek,
            )
            .expect("another transfer's seek prepares");
        let audio = rig.direct_audio();
        audio.offer_activation(offer).expect("audio takes the seek");
        let (reason, duplicate) = audio
            .offer_activation(duplicate)
            .expect_err("one slot holds one candidate");
        assert_eq!(reason, MixedActivationRefusal::AlreadyPending);
        let (reason, foreign) = audio
            .offer_activation(foreign)
            .expect_err("another transfer's offer is refused");
        assert_eq!(reason, MixedActivationRefusal::ForeignTransfer);
        assert_eq!(
            foreign.effective(),
            at(256),
            "the foreign offer came back whole"
        );
        assert_eq!(
            audio.activation(),
            MixedActivationSlot::Pending {
                supersedes: initial,
                effective: at(256),
                kind: MixedActivationKind::Seek,
                loop_interval: None,
            }
        );
        stale = Some(duplicate);
    }
    rig.send_all(SECOND, &[message(300, note_off(64)), frontier(330)]);
    rig.send(FIRST, frontier(330));
    rig.service();
    advance(&mut rig, at(320), partition, &mut next);

    if activate {
        let audio = rig.direct_audio();
        let (receipt, seeked) = adopted(audio.activation());
        assert_eq!(receipt.sequence(), seek);
        assert_eq!(seeked.effective(), at(256));
        assert_eq!(seeked.anchor().time(), at(256));
        assert_eq!(seeked.anchor().position(), PlanPosition::ZERO);
        assert!(!seeked.stopped());
        assert_eq!(
            seeked.released(),
            HeldNoteCount::measured(1),
            "the boundary release ends the compiled note and no live one"
        );
        let (reason, stale_offer) = audio
            .offer_activation(stale.take().expect("duplicate"))
            .expect_err("the retired seek still holds the slot");
        assert_eq!(reason, MixedActivationRefusal::RetiredUncollected);
        let retired = audio.take_retired_activation().expect("retired seek");
        assert_eq!(audio.activation(), MixedActivationSlot::Empty);
        let refused = other_control
            .collect_activation(retired)
            .expect_err("another control refuses the retired seek");
        assert_eq!(
            refused.reason(),
            MixedActivationCollectError::ForeignTransfer
        );
        let collected = rig
            .control
            .collect_activation(refused.into_retired())
            .expect("its own control collects it");
        assert_eq!(collected, receipt);
        let (reason, _stale) = rig
            .direct_audio()
            .offer_activation(stale_offer)
            .expect_err("a candidate of the superseded sequence is stale");
        assert_eq!(
            reason,
            MixedActivationRefusal::Superseded {
                supersedes: initial,
                in_force: seek,
            }
        );
        // The stale offer is dropped here, off the audio thread; it minted nothing.

        assert_eq!(
            rig.direct_audio().schedule_stop(at(384)),
            Ok(MixedBridgeStopAccepted::Scheduled)
        );
        let offer = rig
            .control
            .prepare_activation(
                at(512),
                PlanPosition::new(10),
                at(512),
                MixedActivationKind::Start,
            )
            .expect("Start prepares");
        let (reason, offer) = rig
            .direct_audio()
            .offer_activation(offer)
            .expect_err("a pending Stop before the boundary refuses the Start");
        assert_eq!(
            reason,
            MixedActivationRefusal::StopPending {
                stop: at(384),
                effective: at(512),
            }
        );
        stale = Some(offer);
    }
    drop(other_control);
    advance(&mut rig, at(448), partition, &mut next);

    if activate {
        rig.direct_audio()
            .offer_activation(stale.take().expect("returned Start"))
            .expect("the stopped program takes the same Start");
    }
    advance(&mut rig, at(576), partition, &mut next);
    assert_eq!(
        rig.holds(),
        EventCount::measured(1),
        "the first source's note is held"
    );

    if activate {
        let audio = rig.direct_audio();
        let (receipt, started) = adopted(audio.activation());
        assert_eq!(receipt.kind(), MixedActivationKind::Start);
        assert_eq!(receipt.supersedes(), seek);
        assert_eq!(started.effective(), at(512));
        assert_eq!(
            started.released(),
            HeldNoteCount::NONE,
            "Stop already ended it"
        );
        assert!(!started.stopped(), "Start resumes the program");
        let retired = audio.take_retired_activation().expect("retired Start");
        assert_eq!(
            rig.control.collect_activation(retired).expect("collected"),
            receipt
        );
        let offer = rig
            .control
            .prepare_activation(
                at(704),
                PlanPosition::ZERO,
                at(704),
                MixedActivationKind::Seek,
            )
            .expect("later seek prepares");
        assert_eq!(offer.supersedes(), start);
        let audio = rig.direct_audio();
        audio.offer_activation(offer).expect("audio takes the seek");
        assert_eq!(
            audio.schedule_stop(at(640)),
            Ok(MixedBridgeStopAccepted::Scheduled)
        );
    }
    rig.send_all(FIRST, &[message(720, note_off(60)), frontier(750)]);
    rig.send(SECOND, frontier(750));
    rig.service();
    advance(&mut rig, at(832), partition, &mut next);
    if activate {
        let MixedActivationSlot::Retired(receipt) = rig.direct_audio().activation() else {
            panic!("the Stop retires the pending seek");
        };
        assert_eq!(
            receipt.outcome(),
            MixedActivationOutcome::Cancelled { stop: at(640) }
        );
    }
    rig.service();
    advance(&mut rig, at(960), partition, &mut next);
    assert_eq!(rig.holds(), EventCount::NONE);

    let audio: Vec<_> = rig.rendered.iter().map(|sample| sample.to_bits()).collect();
    let joined = rig.join();
    joined.assert_each_packet_once();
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
    if activate {
        assert!(
            matches!(
                transfer.activation(),
                MixedActivationSlot::Retired(receipt)
                    if receipt.outcome() == MixedActivationOutcome::Cancelled { stop: at(640) }
            ),
            "joined teardown names the uncollected cancelled seek"
        );
    } else {
        assert_eq!(transfer.activation(), MixedActivationSlot::Empty);
    }
    for (source, on, off) in [(FIRST, 100, 720), (SECOND, 110, 300)] {
        let onset = joined
            .report_of(joined.packet_of(source, on))
            .expect("onset");
        let identity = identity_of(onset);
        assert!(
            matches!(
                joined.report_of(joined.packet_of(source, off)).expect("key-up").outcome(),
                MixedBridgeOutcome::KeyUp { result: Ok(MixedKeyUpRetired::Released(ended)), .. }
                    if ended == identity
            ),
            "the live note held across activation ends at its own key-up"
        );
    }
    for (packet, state, _) in joined.ledger() {
        assert_eq!(
            state,
            RawState::Published(CaptureDisposition::Recorded),
            "raw packet {packet:?} did not record across activation"
        );
    }
    (audio, raw_trace(&joined.admitted, &joined.receipts))
}

#[test]
fn later_compiled_activation_crosses_the_two_source_host_beside_live_notes_and_raw_capture() {
    let (reference_audio, reference_raw) = activation_run(false, &[Q]);
    let (whole_audio, whole_raw) = activation_run(true, &[Q]);
    let (irregular_audio, irregular_raw) = activation_run(true, &[37, 91, 13, 5, 110]);
    assert_eq!(whole_raw, reference_raw, "activation changed raw capture");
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
        "partition changed activation audio"
    );
    // Output lags the engine clock by one quantum. Before the seek at engine sample 256
    // the activations change nothing; after it the compiled note restarts.
    assert_eq!(whole_audio[..320], reference_audio[..320]);
    assert_ne!(whole_audio[320..448], reference_audio[320..448]);
    // While the program is stopped, engine [384, 512), only the held live note sounds.
    assert!(
        whole_audio[464..576]
            .iter()
            .any(|bits| bits & 0x7fff_ffff != 0),
        "the held live note was silenced by Stop"
    );
}
