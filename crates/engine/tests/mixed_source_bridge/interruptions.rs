//! Late classifications and raw halts.
use super::*;

// ---------------------------------------------------------------------------------------
// Raw-only interruption: a late raw refusal stops capture for both sources and nothing
// else. Sound keeps staging both sources under their source IDs.

/// One round of the interruption script for `source`; round 2 sends nothing. Two onsets
/// of key 60 on the first source are held across the interruption and released after
/// it, and both sources start and end notes once capture has stopped.
fn interruption_script(round: u64, source: usize) -> Vec<InputObservation> {
    match (round, source) {
        (0, FIRST) => vec![
            message(100, note_on(60)),
            message(200, note_on(62)),
            message(300, note_off(62)),
            frontier(700),
        ],
        (0, _) => vec![message(150, note_on(64)), frontier(700)],
        (1, FIRST) => vec![
            message(1_124, note_on(60)),
            message(1_200, bend(12_288)),
            frontier(1_724),
        ],
        (1, _) => vec![
            message(1_150, note_off(64)),
            message(1_174, note_on(65)),
            frontier(1_724),
        ],
        (3, FIRST) => vec![
            message(3_172, note_off(60)),
            message(3_272, note_off(60)),
            message(3_372, bend(8_192)),
            frontier(3_796),
        ],
        (3, _) => vec![
            message(3_222, note_off(65)),
            message(3_322, note_on(67)),
            frontier(3_796),
        ],
        (4, FIRST) => vec![frontier(4_820)],
        (4, _) => vec![message(4_196, note_off(67)), frontier(4_820)],
        _ => Vec::new(),
    }
}

/// Six 1024-frame rounds of the interruption script. `late` withholds every raw packet
/// in round 1, so raw audio receives them in round 2, after it rendered their stamps.
/// Nothing else differs, so the run without it is the ample-raw reference.
fn interruption_run(late: bool) -> (Trace, Joined) {
    let mut rig = Rig::new(Setup::default());
    for round in 0..6 {
        rig.raw_withheld = late && round == 1;
        for source in [FIRST, SECOND] {
            rig.send_all(source, &interruption_script(round, source));
        }
        rig.service();
        if late && round == 3 {
            assert!(rig.raw_interrupted(), "the real late receipt was collected");
            let raw = rig
                .raw_publisher
                .interrupted_publication(&rig.raw.control, &rig.raw_policy)
                .expect("classified raw-only proof");
            assert!(
                raw.through() < rig.control.audio_boundary(),
                "raw ended before current sound"
            );
            let sound = rig.control.publication().expect("fresh source promises");
            let (mut sender, mut receiver) = rig.control.publication_mailbox();
            sender.publish(sound, raw).expect("publish interruption");
            let (sound, raw) = receiver.try_read().expect("complete mode copy");
            assert!(raw.is_interrupted());
            let mut gate = rig.control.publication_gate();
            let MixedHostAudio::Direct(audio, _) = rig
                .callback
                .as_ref()
                .expect("callback")
                .mixed
                .as_ref()
                .expect("mixed")
            else {
                panic!("direct fixture");
            };
            audio
                .offer_publication(&mut gate, sound, raw)
                .expect("same source lifetimes");
            audio
                .check_publication(&mut gate, FrameCount::QUANTUM)
                .expect("raw-only interruption cannot close an otherwise ready sound prefix");
        }
        rig.render(BLOCK as usize)
            .expect("raw capture never faults a sound callback");
        rig.collect();
    }
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    assert!(
        rig.frontiers.iter().all(|(_, advanced)| advanced.is_ok()),
        "{:?}",
        rig.frontiers
    );
    let trace = trace(&rig, None);
    let joined = rig.join();
    joined.assert_each_packet_once();
    (trace, joined)
}

#[test]
fn a_late_raw_refusal_stops_capture_for_both_sources_while_sound_matches_ample_raw() {
    let (reference, ample) = interruption_run(false);
    let (trace, late) = interruption_run(true);

    // Raw: the ample reference captured every message on time and never halted.
    assert!(!ample.raw_halted && !ample.host_halted);
    for (packet, state, _) in ample.ledger() {
        assert_eq!(
            state,
            RawState::Published(CaptureDisposition::Recorded),
            "{packet:?}"
        );
    }
    // The withheld round reached raw late, the recorder refused it, and capture stopped
    // for both sources. No source, host or bridge fault followed.
    assert!(
        late.raw_halted && !late.host_halted,
        "raw interrupted itself"
    );
    assert_eq!(late.teardown.fault(), None);
    assert!(late.halted_sends.is_empty(), "both sources kept sending");
    let mut refused = 0;
    let mut continued = [false; 2];
    for admitted in late
        .admitted
        .iter()
        .filter(|admitted| admitted.is_message())
    {
        let InputObservation::Message { tick, .. } = admitted.observation else {
            continue;
        };
        let state = late.raw_state(admitted.packet);
        match tick.as_u64() {
            0..1_024 => assert_eq!(state, RawState::Published(CaptureDisposition::Recorded)),
            1_024..2_048 => {
                assert!(admitted.raw_id().is_some(), "raw ran when it was offered");
                assert!(
                    matches!(
                        state,
                        RawState::Refused
                            | RawState::Published(CaptureDisposition::Late)
                            | RawState::Cancelled
                    ),
                    "{admitted:?} {state:?}"
                );
                refused += usize::from(state == RawState::Refused);
            }
            _ => {
                assert_eq!(admitted.raw, RawAdmission::Interrupted, "{admitted:?}");
                assert_eq!(state, RawState::NotOffered);
                continued[admitted.source] = true;
            }
        }
    }
    assert!(refused > 0, "the recorder refused a late packet");
    let late_refusals: Vec<_> = late
        .receipts
        .iter()
        .filter(|receipt| {
            matches!(
                &receipt.outcome,
                InputOutcome::Refused(LoopSessionError::Session(SessionError::SourceOrder))
            )
        })
        .collect();
    assert!(
        !late_refusals.is_empty(),
        "the exact late reason is retained"
    );
    for receipt in late_refusals {
        assert!(
            late.admitted.iter().any(|admitted| {
                admitted.raw_id() == Some(receipt.id) && admitted.observation == receipt.observation
            }),
            "the refused receipt names its original source packet"
        );
    }
    assert_eq!(
        continued,
        [true, true],
        "both sources reached sound after the stop"
    );

    // Sound: the same reports, splits, identities and samples as the ample reference.
    assert_eq!(trace, reference);
    assert_eq!(late.rendered.len(), ample.rendered.len());
    assert!(
        late.rendered
            .iter()
            .zip(&ample.rendered)
            .all(|(late, ample)| late.to_bits() == ample.to_bits()),
        "raw capture changed the sound"
    );
    assert!(late.teardown.held().is_empty());
    assert!(late.teardown.open().is_empty(), "no note stayed held");
    assert!(late.teardown.tombstones().is_empty());
    // Notes held across the stop release by their source IDs alone, and the two key-ups
    // of key 60 end the two key-60 notes first in, first out.
    let report = |source, frames| {
        late.report_of(late.packet_of(source, frames))
            .unwrap_or_else(|| panic!("source {source} at {frames} was reported"))
    };
    for (source, onset, key_up) in [
        (FIRST, 100, 3_172),
        (FIRST, 1_124, 3_272),
        (SECOND, 150, 1_150),
        (SECOND, 1_174, 3_222),
        (SECOND, 3_322, 4_196),
    ] {
        let onset = report(source, onset);
        assert_eq!(
            report(source, key_up).outcome(),
            MixedBridgeOutcome::KeyUp {
                onset: onset.packet().expect("a source report"),
                result: Ok(MixedKeyUpRetired::Released(identity_of(onset))),
            },
            "source {source} key-up at {key_up}"
        );
    }
}

#[test]
fn a_raw_self_halt_without_a_collected_late_reason_stops_the_whole_host() {
    let mut rig = Rig::new(Setup::default());
    rig.raw.halt.request_invalid();
    rig.service();
    assert!(rig.host_halt.is_requested());
    assert_eq!(rig.raw_policy.decision(), Some(RawHaltClass::Terminal));
    rig.raw_policy
        .observe(
            rig.generation(FIRST),
            &InputOutcome::Delivered(SessionSourceOutcome::Refused(
                NoteCaptureError::PastBoundary,
            )),
        )
        .expect("late outcome arriving after terminal classification");
    assert_eq!(rig.raw_policy.decision(), Some(RawHaltClass::Terminal));
    assert_eq!(
        rig.render(64),
        Err(MixedHostRenderError::Host(
            MixedTransferRenderError::RemoteHalt
        ))
    );
    assert!(rig.rendered.iter().all(|sample| *sample == 0.0));
    let joined = rig.join();
    assert!(joined.host_halted && joined.raw_halted);
    assert_eq!(joined.teardown.fault(), Some(MixedBridgeFault::RawSelfHalt));
}

#[test]
fn a_late_classification_cannot_hide_direct_raw_errors() {
    let mut render_fault = Rig::new(Setup::default());
    render_fault
        .raw_policy
        .observe(
            render_fault.generation(FIRST),
            &InputOutcome::Delivered(SessionSourceOutcome::Refused(
                NoteCaptureError::PastBoundary,
            )),
        )
        .expect("own raw source");
    render_fault.raw.halt.request_invalid();
    let mut samples = [0.25_f32; 64];
    assert!(
        render_fault
            .callback
            .as_mut()
            .expect("callback")
            .record_raw_render_error(
                LoopSessionError::Session(SessionError::SourceOrder),
                &mut samples,
            )
    );
    assert!(samples.iter().all(|sample| *sample == 0.0));
    render_fault.reconcile_raw_halt();
    let joined = render_fault.join();
    assert!(joined.host_halted);
    assert_eq!(joined.teardown.fault(), Some(MixedBridgeFault::RawSelfHalt));
    assert!(matches!(
        joined.raw_render_error,
        Some(LoopSessionError::Session(SessionError::SourceOrder))
    ));

    let mut prepare_fault = Rig::new(Setup::default());
    prepare_fault
        .raw_policy
        .observe(
            prepare_fault.generation(FIRST),
            &InputOutcome::Delivered(SessionSourceOutcome::Refused(
                NoteCaptureError::PastBoundary,
            )),
        )
        .expect("own raw source");
    prepare_fault.raw.halt.request_invalid();
    prepare_fault.record_raw_packet_error(InputCaptureError::Recording(LoopSessionError::Session(
        SessionError::SourceOrder,
    )));
    let joined = prepare_fault.join();
    assert!(joined.host_halted);
    assert_eq!(joined.teardown.fault(), Some(MixedBridgeFault::RawSelfHalt));
    assert!(matches!(
        joined.raw_packet_errors.as_slice(),
        [InputCaptureError::Recording(LoopSessionError::Session(
            SessionError::SourceOrder
        ))]
    ));
}

#[test]
fn both_sources_can_fill_their_declared_raw_hold_entitlements_together() {
    let mut rig = Rig::new(Setup::default());
    for note in 0..64_u8 {
        let stamp = u64::from(note) * 64 + 1;
        rig.send(FIRST, message(stamp, note_on(60 + note)));
        rig.send(SECOND, message(stamp, note_on(60 + note)));
        rig.send(FIRST, frontier(stamp + 1));
        rig.send(SECOND, frontier(stamp + 1));
        rig.service();
        let rendered = rig.render(Q);
        assert!(
            rendered.is_ok(),
            "legal hold {note} rendered {rendered:?}, errors {:?}, raw decision {:?}",
            rig.errors,
            rig.raw_policy.decision()
        );
        rig.collect();
        assert!(!rig.raw.halt.is_requested(), "raw hold {note}");
        assert!(!rig.host_halt.is_requested(), "host hold {note}");
    }
    rig.render(Q).expect("flush the raw owner's final quantum");
    rig.collect();
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert_eq!(
        joined
            .receipts
            .iter()
            .filter(|receipt| receipt.state == RawState::Published(CaptureDisposition::Recorded))
            .count(),
        128,
        "states: {:?}",
        joined
            .receipts
            .iter()
            .take(8)
            .map(|receipt| receipt.state)
            .collect::<Vec<_>>()
    );
}

// ---------------------------------------------------------------------------------------
// Arm refusals return every input untouched.

#[test]
fn arm_refuses_duplicate_sources_and_unusable_lanes_or_pairing_tables_with_inputs_returned() {
    let raw = raw_owner(64);
    assert_eq!(
        MixedTransferSources::new(raw.generations[FIRST], raw.generations[FIRST]).unwrap_err(),
        MixedTransferSourcesError::Duplicate
    );
    let sources =
        MixedTransferSources::new(raw.generations[FIRST], raw.generations[SECOND]).unwrap();
    assert_eq!(
        (sources.first(), sources.second()),
        (raw.generations[FIRST], raw.generations[SECOND])
    );
    let fence = |cells, holds| MixedTransferFence {
        stage_cells: MixedTransferPlaces::new(cells),
        held_onsets: MixedTransferPlaces::new(holds),
        peer_wait: FrameCount::new(64),
    };
    let (mut owner, mut candidate) = prepared();
    let mut commands: Commands = HostQueue::new(places());
    let mut results: Results = HostQueue::new(places());
    for cells in [0, 1, 257] {
        let refusal = owner
            .arm_bridge_rehearsal(
                candidate,
                &profile(),
                sources,
                fence(cells, 64),
                commands,
                results,
            )
            .expect_err("unusable lane");
        assert_eq!(
            refusal.reason(),
            MixedTransferArmError::StageCells {
                cells: MixedTransferPlaces::new(cells),
                maximum: MixedTransferPlaces::new(256),
            }
        );
        (owner, candidate, commands, results) = refusal.into_parts();
    }
    for holds in [0, 65_537] {
        let refusal = owner
            .arm_bridge_rehearsal(
                candidate,
                &profile(),
                sources,
                fence(2, holds),
                commands,
                results,
            )
            .expect_err("unusable pairing table");
        assert_eq!(
            refusal.reason(),
            MixedTransferArmError::HeldOnsets {
                onsets: MixedTransferPlaces::new(holds),
                maximum: MixedTransferPlaces::new(65_536),
            }
        );
        (owner, candidate, commands, results) = refusal.into_parts();
    }
    // A queue of exactly the admitted bound has no place for Panic's protected command
    // or result.
    let undersized: Commands = HostQueue::new(depth());
    let refusal = owner
        .arm_bridge_rehearsal(
            candidate,
            &profile(),
            sources,
            fence(2, 64),
            undersized,
            results,
        )
        .expect_err("undersized command queue");
    assert_eq!(
        refusal.reason(),
        MixedTransferArmError::CommandCapacity {
            required: MixedTransferPlaces::new(places()),
            reported: MixedTransferPlaces::new(depth()),
        }
    );
    let (owner, candidate, _undersized, results) = refusal.into_parts();
    let undersized: Results = HostQueue::new(depth());
    let refusal = owner
        .arm_bridge_rehearsal(
            candidate,
            &profile(),
            sources,
            fence(2, 64),
            commands,
            undersized,
        )
        .expect_err("undersized result queue");
    assert_eq!(
        refusal.reason(),
        MixedTransferArmError::ResultCapacity {
            required: MixedTransferPlaces::new(places()),
            reported: MixedTransferPlaces::new(depth()),
        }
    );
    let (owner, candidate, commands, _undersized) = refusal.into_parts();
    let armed = owner
        .arm_bridge_rehearsal(
            candidate,
            &profile(),
            sources,
            fence(2, 64),
            commands,
            results,
        )
        .expect("the returned inputs arm");
    assert_eq!(armed.control.fault(), None);
}
