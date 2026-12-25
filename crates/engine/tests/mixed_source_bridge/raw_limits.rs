//! Raw key, queue and ring limits.
use super::*;

/// Exercise the raw owner's actual admission and release-link storage. No sound
/// entitlement is consulted, and every admitted item is recovered at joined stop.
pub(super) fn raw_reserved_key_control(
    config: &frozen_capacity::FrozenHostConfig,
    keys: u8,
    refuse_last: bool,
) {
    let raw = raw_owner_with_budgets(
        u32::try_from(config.raw_inputs.get()).expect("configured raw cells"),
        config.profile.capabilities().sample_rate(),
        config.profile.capabilities().maximum_block_size(),
        config.raw_commands,
        config.raw_actions,
        config.raw_action_bytes,
    );
    raw_reserved_key_control_owner(raw, keys, refuse_last);
}

fn raw_reserved_key_control_owner(mut raw: RawOwner, keys: u8, refuse_last: bool) {
    let mut accepted = Vec::new();
    'sources: for source in [FIRST, SECOND] {
        let generation = raw.generations[source];
        assert_eq!(
            raw.control
                .input(generation)
                .expect("input")
                .pressure()
                .occupied()
                .as_usize(),
            1,
            "capture binding retains one startup frontier"
        );
        let mut onsets = Vec::new();
        for note in 0..keys {
            let observation = message(100 + u64::from(note), note_on(note));
            let result = raw.control.offer_observation(generation, observation);
            if refuse_last && note + 1 == keys {
                assert_eq!(result, Err((observation, InputError::ProtectedCapacity)));
                // Actual raw overrun is terminal; do not fabricate later releases
                // on this negative path. Joined stop returns its admitted prefix.
                break 'sources;
            }
            onsets.push(result.expect("raw onset independent of sound G4"));
        }
        let pressure = raw.control.input(generation).expect("input").pressure();
        assert_eq!(pressure.release_reservations().as_usize(), onsets.len());
        for (note, onset) in onsets.into_iter().enumerate() {
            let note = u8::try_from(note).expect("MIDI note");
            let id = raw
                .control
                .offer_observation(generation, message(200 + u64::from(note), note_off(note)))
                .expect("reserved key-up despite retained onsets");
            assert_eq!(raw.control.matched_onset(id).expect("link"), Some(onset));
            accepted.push((id, onset));
        }
        assert_eq!(
            raw.control
                .input(generation)
                .expect("input")
                .pressure()
                .release_reservations()
                .as_usize(),
            0
        );
        let _frontier = raw
            .control
            .offer_observation(generation, frontier(300))
            .expect("frontier remains admissible");
    }
    raw.halt.request_stop();
    let mut audio = raw.audio.take().expect("audio");
    audio.synchronize_halt().expect("joined raw stop");
    let (receipts, error) = reunite_raw(audio, raw.control, raw.generations);
    assert!(error.is_none(), "all raw custody rejoins");
    for (id, onset) in accepted {
        let matches: Vec<_> = receipts.iter().filter(|receipt| receipt.id == id).collect();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].matched_onset, Some(onset));
    }
}

#[test]
fn raw_reserved_keys_control_prepares_every_reference_configuration() {
    for hz in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        let config = frozen_capacity::reference_host(
            perty_engine::quantities::SampleRate::new(hz).expect("rate"),
        )
        .expect("reference");
        raw_reserved_key_control(&config, 64, false);
    }
}

#[test]
fn raw_sixty_four_keys_per_source_preserve_all_keyups_and_frontiers() {
    raw_reserved_key_control_owner(raw_owner(136), 64, false);
}

#[test]
fn raw_admission_floor_controls_use_real_guards_not_rounded_selection_minus_one() {
    // Before the second onset: startup1 + onset1 + reservation1 =3;
    // onset's four-cell guard makes7 the exact boundary. Six refuses it.
    raw_reserved_key_control_owner(raw_owner(7), 2, false);
    raw_reserved_key_control_owner(raw_owner(6), 2, true);
    // Before onset64: startup1 +63*(onset1+reservation1)=127;
    // therefore131 admits and130 refuses.136 remains the preserved entitlement.
    raw_reserved_key_control_owner(raw_owner(131), 64, false);
    raw_reserved_key_control_owner(raw_owner(130), 64, true);
}

#[test]
fn raw_session_queue_limits_bound_real_prepared_credits_at_n_and_n_minus_one() {
    for capacity in [3, 4] {
        let mut raw = raw_owner_with_limits(
            136,
            profile().capabilities().sample_rate(),
            FrameCount::new(BLOCK),
            SessionCommandCapacity::new(capacity).expect("commands"),
            SessionSourceCapacity::new(256).expect("actions"),
        );
        let mut audio = raw.audio.take().expect("audio");
        for index in 0..capacity {
            let packet = raw
                .control
                .prepare_command(at(64 * (1 + u64::from(index))), SessionCommand::Stop)
                .expect("admitted command credit");
            audio.enqueue(packet).expect("real raw command queue");
            assert_eq!(
                audio.rehearsal_queue_occupancy().expect("usage").0.get(),
                index + 1
            );
        }
        let refused = raw.control.prepare_command(at(640), SessionCommand::Stop);
        assert!(
            matches!(
                refused,
                Err(InputCaptureError::Recording(LoopSessionError::Session(
                    SessionError::Full
                )))
            ),
            "N+1 has no command credit: {refused:?}"
        );
        raw.halt.request_stop();
        audio.synchronize_halt().expect("stop");
        assert_eq!(
            audio
                .rehearsal_queue_occupancy()
                .expect("retained completed slots")
                .0
                .get(),
            capacity
        );
        while let Some(completion) = audio.take_completed() {
            let _outcome = raw
                .control
                .collect(completion)
                .expect("exact command credit returned");
        }
        assert_eq!(
            audio.rehearsal_queue_occupancy().expect("drained slots"),
            (EventCount::NONE, EventCount::NONE)
        );
        let (_, error) = reunite_raw(audio, raw.control, raw.generations);
        assert!(error.is_none());
    }
    // The preserved default entitlement is256 source actions.255 must stop the
    // same256-action prepared prefix at255, with the remainder still in raw input.
    for capacity in [255, 256] {
        let mut raw = raw_owner_with_limits(
            136,
            profile().capabilities().sample_rate(),
            FrameCount::new(BLOCK),
            SessionCommandCapacity::new(4).expect("commands"),
            SessionSourceCapacity::new(capacity).expect("actions"),
        );
        for source in [FIRST, SECOND] {
            for index in 1..128 {
                let _id = raw
                    .control
                    .offer_observation(raw.generations[source], frontier(index))
                    .expect("retained frontier prefix");
            }
        }
        let mut audio = raw.audio.take().expect("audio");
        for expected in 1..=capacity {
            let packet = raw
                .control
                .next_packet()
                .expect("raw preparation")
                .expect("accepted source credit");
            audio.enqueue(packet).expect("real raw source queue");
            assert_eq!(
                audio.rehearsal_queue_occupancy().expect("usage").1.get(),
                expected
            );
        }
        assert!(raw.control.next_packet().expect("credit limit").is_none());
        raw.halt.request_stop();
        audio.synchronize_halt().expect("stop");
        assert_eq!(
            audio
                .rehearsal_queue_occupancy()
                .expect("retained completed slots")
                .1
                .get(),
            capacity
        );
        while let Some(completion) = audio.take_completed() {
            let _outcome = raw
                .control
                .collect(completion)
                .expect("exact source credit returned");
        }
        assert_eq!(
            audio.rehearsal_queue_occupancy().expect("drained slots"),
            (EventCount::NONE, EventCount::NONE)
        );
        let (_, error) = reunite_raw(audio, raw.control, raw.generations);
        assert!(error.is_none());
    }
}

#[test]
fn raw_ring_n_minus_one_retains_the_exact_packet_and_completion_under_backpressure() {
    // Frozen baseline entitlement N=64: Play plus two start fences and61
    // independently admitted source frontiers. Both peers advance to60 so the
    // raw merger can prepare the complete prefix before any callback. The 64th item remains owned when
    // the corresponding physical ring has only 63 places; backpressure is not
    // misreported as a source-admission refusal.
    for (packets, completions) in [(64, 64), (63, 64), (64, 63)] {
        let mut rig = Rig::new(Setup {
            raw_ring: MixedTransferPlaces::new(packets),
            raw_completion_ring: MixedTransferPlaces::new(completions),
            ..Setup::default()
        });
        for tick in 1..=60 {
            rig.send(FIRST, frontier(tick));
            rig.stage_all();
        }
        rig.send(SECOND, frontier(60));
        rig.stage_all();
        let RawAdmission::Admitted { id: tail_input, .. } =
            rig.admitted.last().expect("tail source frontier").raw
        else {
            panic!("raw admitted tail");
        };
        let returned_packet = rig.raw_unsent.as_ref().map(LoopTransferPacket::id);
        assert_eq!(rig.raw_packet_peak.get().get(), packets);
        assert_eq!(rig.raw_unsent.is_some(), packets == 63);
        // First callback consumes priming; the next executes the complete prefix.
        rig.render(Q).expect("priming");
        rig.render(Q).expect("raw prefix");
        assert_eq!(
            rig.raw_completion_peak.get().get(),
            completions.min(packets)
        );
        let callback = rig.callback.as_mut().expect("callback");
        // flush_raw checks capacity before taking. A full completion ring leaves
        // its exact last completion inside raw, rather than inventing a failed push.
        let retained_completion = callback.raw.take_completed();
        assert_eq!(retained_completion.is_some(), completions == 63);
        let returned_completion = retained_completion.as_ref().map(LoopTransferCompletion::id);
        callback.failed = retained_completion;
        let joined = rig.join();
        if let Some(id) = returned_packet {
            assert_eq!(id.serial(), 64, "exact last prepared packet returned");
        }
        if let Some(id) = returned_completion {
            assert_eq!(id.serial(), 64, "exact last prepared completion retained");
        }
        let tail: Vec<_> = joined
            .receipts
            .iter()
            .filter(|receipt| receipt.id == tail_input)
            .collect();
        assert_eq!(
            tail.len(),
            1,
            "last source observation returns exactly once"
        );
        assert_eq!(tail[0].observation, frontier(60));
        assert_eq!(
            tail[0].state,
            if packets == 63 {
                RawState::Cancelled
            } else {
                RawState::Fenced
            }
        );
        joined.assert_each_packet_once();
        assert!(joined.raw_errors.is_empty() && joined.raw_packet_errors.is_empty());
        assert!(joined.raw_collect_refusals.is_empty() && joined.raw_cancel_refusals.is_empty());
        assert!(joined.raw_receipt_errors.is_empty() && joined.raw_join_error.is_none());
    }
}

#[test]
fn an_edited_mixed_plan_changes_only_successor_audio_and_preserves_raw_and_reset_custody() {
    let (original, raw) = common_host_reset_run(true, false);
    let (edited, edited_raw) =
        common_host_reset_with_plan(true, false, plan_with(0.125, profile()));
    let (partitioned, partitioned_raw) =
        common_host_reset_with_plan(true, true, plan_with(0.125, profile()));
    assert_eq!(edited_raw, raw);
    assert_eq!(partitioned_raw, raw);
    assert_eq!(partitioned, edited);
    assert_eq!(&edited[..512], &original[..512]);
    assert!(original[576..].iter().any(|bits| bits & 0x7fff_ffff != 0));
    for (old, new) in original[576..].iter().zip(&edited[576..]) {
        assert_eq!(f32::from_bits(*new), f32::from_bits(*old) * 0.5);
    }
}

#[test]
fn mixed_reset_refuses_a_rate_change_and_returns_the_complete_successor() {
    let mut rig = Rig::new(Setup::default());
    rig.wrap_for_reset(at(192));
    rig.prime();
    rig.send(FIRST, frontier(2_000));
    rig.send(SECOND, frontier(2_000));
    rig.service();
    let mut next = 0;
    advance_output(&mut rig, at(320), &[64], &mut next);
    let other = HostProfile::harness(
        perty_engine::quantities::SampleRate::new(96_000.0).expect("rate"),
        FrameCount::new(BLOCK),
        ChannelLayout::Mono,
    )
    .expect("profile");
    let (prepared, candidate) = prepared_plan_at(plan_with(0.25, other), at(448));
    let MixedBridgeArmed {
        control,
        audio,
        control_port,
        audio_port,
    } = arm_prepared(&rig.raw, Setup::default(), prepared, candidate, other);
    rig.control.seal_reset(control, at(448)).expect("seal");
    let successor = MixedBridgeResetOwner::new(audio, audio_port).expect("bound owner");
    let (reason, successor) = rig
        .reset_wrapper()
        .offer_reset(successor, at(448))
        .expect_err("rate change requires device re-prepare");
    assert_eq!(reason, MixedBridgeResetRefusal::ForeignSuccessor);
    let unused = rig
        .control
        .abandon_reset(&successor)
        .expect("abandon retains control");
    let (audio, audio_port) = successor.into_parts();
    let joined = unused
        .join(audio, Some(control_port), Some(audio_port))
        .expect("complete refused successor custody");
    assert_eq!(joined.transfer().custody(), MixedTransferCustody::Complete);
    rig.join().assert_each_packet_once();
}
