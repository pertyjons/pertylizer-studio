//! Stopped resets with two sources.
use super::*;

/// Exercise the stopped-owner reset with the same two source rings and raw recorder as
/// the ordinary bridge run. The direct-owner reference receives identical observations;
/// the whole-callback runs also share their callback boundaries.
pub(super) fn common_host_reset_run(reset: bool, irregular: bool) -> (Vec<u32>, Vec<String>) {
    common_host_reset_with_plan(reset, irregular, plan())
}

pub(super) fn common_host_reset_with_plan(
    reset: bool,
    irregular: bool,
    successor_plan: CompiledPlan,
) -> (Vec<u32>, Vec<String>) {
    const B: SampleTime = SampleTime::new(448);
    let mut rig = Rig::new(Setup::default());
    if reset {
        let callback = rig.callback.as_mut().expect("callback");
        let MixedHostAudio::Direct(audio, port) = callback.mixed.take().expect("direct owner")
        else {
            panic!("fresh rig is direct");
        };
        let owner = MixedBridgeResetOwner::new(*audio, port).expect("matching audio port");
        let mut wrapper = MixedBridgeResetAudio::new(owner);
        wrapper.schedule_stop(at(192)).expect("compiled Stop");
        callback.mixed = Some(MixedHostAudio::Reset(Box::new(wrapper)));
    }

    rig.render(Q).expect("start raw capture and mixed plan");
    rig.collect();

    rig.send(FIRST, message(100, note_on(60)));
    rig.send(FIRST, frontier(150));
    rig.send(SECOND, frontier(150));
    rig.service();
    while rig.control.audio_boundary() < at(320) {
        if irregular {
            rig.render(7).expect("first callback part");
            rig.render(57).expect("second callback part");
        } else {
            rig.render(Q).expect("whole callback");
        }
        rig.collect();
    }
    assert_eq!(rig.control.audio_boundary(), at(320));
    assert_eq!(
        rig.output_frames(),
        384,
        "the mixed output lags by one quantum"
    );

    let mut next_port = None;
    if reset {
        let MixedBridgeArmed {
            control,
            audio,
            control_port,
            audio_port,
        } = {
            let (prepared, candidate) = prepared_plan_at(successor_plan, B);
            arm_prepared(&rig.raw, Setup::default(), prepared, candidate, profile())
        };
        rig.control.seal_reset(control, B).expect("sealed bridge");
        assert_eq!(rig.control.reset_ready(), Some(B));
        let successor = MixedBridgeResetOwner::new(audio, audio_port).expect("successor port");
        let callback = rig.callback.as_mut().expect("callback");
        let Some(MixedHostAudio::Reset(wrapper)) = callback.mixed.as_mut() else {
            panic!("reset wrapper");
        };
        wrapper
            .offer_reset(successor, B)
            .expect("stopped owner accepts reset");
        next_port = Some(control_port);
    }

    // The second source's onset enters while the first source promises nothing before
    // 480. The reset bridge stages it during the seal; raw capture still receives it.
    rig.send(FIRST, frontier(480));
    rig.send(SECOND, message(420, note_on(62)));
    rig.send(SECOND, frontier(480));
    rig.service();
    if reset {
        assert_eq!(
            rig.waits.last(),
            Some(&MixedBridgeWait::ResetSealed { at: B })
        );
    }
    while rig.control.audio_boundary() < B {
        if irregular {
            rig.render(9).expect("first callback part");
            rig.render(55).expect("second callback part");
        } else {
            rig.render(Q).expect("whole callback");
        }
        rig.collect();
    }
    assert_eq!(rig.output_frames(), 512, "the reset opens at output 512");
    rig.render(8).expect("open reset boundary");
    let reset_receipt = if reset {
        let callback = rig.callback.as_mut().expect("callback");
        let Some(MixedHostAudio::Reset(wrapper)) = callback.mixed.as_mut() else {
            panic!("reset wrapper");
        };
        let MixedBridgeResetState::Fading { receipt, .. } = wrapper.state() else {
            panic!("reset did not enter its fade: {:?}", wrapper.state());
        };
        let ended: Vec<_> = receipt.ended().collect();
        assert!(matches!(
            ended.as_slice(),
            [MixedBridgeResetEnd::Tombstoned(_)]
        ));
        let old = rig
            .control
            .commit_reset(receipt)
            .expect("commit bridge handoff");
        rig.reset_old.push((
            old,
            std::mem::replace(&mut rig.control_port, next_port.expect("successor port")),
        ));
        Some(receipt)
    } else {
        None
    };

    rig.send(FIRST, message(530, note_off(60)));
    rig.send(FIRST, message(540, note_on(60)));
    rig.send(FIRST, message(550, note_off(60)));
    rig.send(FIRST, frontier(610));
    rig.send(SECOND, message(570, note_off(62)));
    rig.send(SECOND, frontier(610));
    rig.service();
    // Finish the old owner's fade and serve both sources' post-reset key-ups.
    if irregular {
        rig.render(5).expect("fade part");
        rig.render(51).expect("fade remainder");
    } else {
        rig.render(56).expect("fade remainder");
    }
    rig.collect();
    for _ in 0..3 {
        rig.service();
        if irregular {
            rig.render(11).expect("later callback part");
            rig.render(53).expect("later callback remainder");
        } else {
            rig.render(Q).expect("later callback");
        }
        rig.collect();
    }

    let audio: Vec<_> = rig.rendered.iter().map(|sample| sample.to_bits()).collect();
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(
        !joined.host_halted && !joined.raw_halted,
        "host={}, raw={}, errors={:?}, raw={:?}, receipts={:?}",
        joined.host_halted,
        joined.raw_halted,
        joined.errors,
        raw_trace(&joined.admitted, &joined.receipts),
        joined.receipts
    );
    assert!(
        joined.errors.is_empty(),
        "bridge errors: {:?}",
        joined.errors
    );
    assert!(joined.teardown.held().is_empty());
    assert_eq!(joined.teardown.fault(), None);
    for (packet, state, _) in joined.ledger() {
        assert_eq!(
            state,
            RawState::Published(CaptureDisposition::Recorded),
            "raw packet {packet:?} did not record across reset"
        );
    }
    let old_on = joined.packet_of(FIRST, 100);
    let old_off = joined.packet_of(FIRST, 530);
    let sealed_on = joined.packet_of(SECOND, 420);
    let new_on = joined.packet_of(FIRST, 540);
    let new_off = joined.packet_of(FIRST, 550);
    let sealed_off = joined.packet_of(SECOND, 570);
    assert!(matches!(
        joined.report_of(old_on).expect("old onset").outcome(),
        MixedBridgeOutcome::NoteOn(Ok(_))
    ));
    for packet in [sealed_on, new_on] {
        let report = joined.report_of(packet).expect("successor onset");
        assert!(matches!(
            report.outcome(),
            MixedBridgeOutcome::NoteOn(Ok(_))
        ));
        if reset {
            assert!(report.executed_at() >= B);
        }
    }
    for (up, onset) in [(new_off, new_on), (sealed_off, sealed_on)] {
        assert!(matches!(
            joined.report_of(up).expect("successor key-up").outcome(),
            MixedBridgeOutcome::KeyUp { onset: found, result: Ok(_) } if found == onset
        ));
    }
    if let Some(receipt) = reset_receipt {
        assert_eq!(receipt.at(), B);
        assert_eq!(receipt.ended_at(), at(512));
        assert_eq!(
            joined.sound(old_off),
            Settled::Stage(Ok(MixedStaged::Split(MixedSplit::AfterRefusedOnset {
                onset: old_on,
                reason: MixedOnsetRefusal::Reset,
            })))
        );
        let [retired] = joined.retired_reset.as_slice() else {
            panic!("one retired owner joined");
        };
        assert_eq!(retired.receipt(), receipt);
        assert!(retired.bridge().held().is_empty());
        assert_eq!(retired.bridge().fault(), None);
        assert!(matches!(
            retired.handles(),
            [(packet, MixedRetiredHandle::Ended(MixedBridgeResetEnd::Tombstoned(_)))]
                if *packet == old_on
        ));
    } else {
        assert!(joined.retired_reset.is_empty());
        assert!(joined.report_of(old_off).is_some());
    }
    (audio, raw_trace(&joined.admitted, &joined.receipts))
}

#[test]
fn stopped_reset_preserves_two_source_raw_capture_and_partitioned_sound_custody() {
    let (direct_audio, raw_reference) = common_host_reset_run(false, false);
    let (whole_audio, whole_raw) = common_host_reset_run(true, false);
    let (irregular_audio, irregular_raw) = common_host_reset_run(true, true);
    // The mixed output lags its engine clock by one quantum. Output [0, 256)
    // precedes the Stop at engine sample 192; output [448, 512) is the old
    // owner's final quantum before the reset at engine sample 448.
    assert_eq!(
        &whole_audio[..256],
        &direct_audio[..256],
        "the compiled sound before Stop changed"
    );
    for (name, window) in [
        (
            "old owner after Stop and before reset",
            &whole_audio[448..512],
        ),
        ("successor after reset fade", &whole_audio[576..640]),
    ] {
        assert!(
            window.iter().any(|bits| bits & 0x7fff_ffff != 0),
            "{name} was silent"
        );
    }
    assert_eq!(whole_raw, raw_reference, "reset changed raw capture");
    assert_eq!(
        irregular_raw, raw_reference,
        "partition changed raw capture"
    );
    assert_eq!(
        irregular_audio, whole_audio,
        "partition changed reset audio"
    );
}
