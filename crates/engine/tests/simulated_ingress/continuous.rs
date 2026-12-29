use super::*;
use perty_engine::{
    host::{
        ConnectionGeneration, EndpointId,
        input::{InputCapacity, InputLimits, SimulatedNoteInput},
        live::{
            AuditionId, AuditionOutcome, LiveInputError, LiveInputStream, PreparedLivePlan,
            SwappingLiveStream, UpdateStatus, UpdateVersion,
        },
    },
    ingress::ReleaseCause,
    profile::HostProfile,
    quantities::{ParameterValue, PreparedBytes},
    recording::notes::Midi1Input,
    time::FrameCount,
};
fn source() -> ConnectionGeneration {
    SimulatedNoteInput::new(
        EndpointId::new("continuous".into()).unwrap(),
        InputLimits {
            cells: InputCapacity::new(4).unwrap(),
            bytes: PreparedBytes::measured(65536),
        },
    )
    .unwrap()
    .begin()
    .unwrap()
}
fn live(plan: CompiledPlan, source: ConnectionGeneration, capacity: u32) -> LiveInputStream {
    let note = plan.resolve_note(ENVELOPE).unwrap();
    LiveInputStream::prepare(
        plan,
        common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
        note,
        &[source],
        EventCount::measured(capacity),
        PreparedBytes::measured(2_000_000),
    )
    .unwrap()
}
fn offer(
    live: &mut LiveInputStream,
    source: ConnectionGeneration,
    serial: u64,
    at: u64,
    bytes: [u8; 3],
) -> AuditionId {
    let id = AuditionId::new(source, serial).unwrap();
    live.queue(
        id,
        SampleTime::new(at),
        Midi1Input::from_bytes(bytes).unwrap(),
    )
    .unwrap();
    id
}
fn render(live: &mut LiveInputStream, frames: usize) -> Vec<f32> {
    let mut pcm = vec![0.0; frames];
    live.render(AudioBlockMut::new(&mut pcm, frames, ChannelLayout::Mono).unwrap())
        .unwrap();
    pcm
}
#[test]
fn a_live_host_stamps_keys_as_arrivals() {
    let source = source();
    let plan = plan();
    let mut live = live(plan, source, 4);
    let _on = offer(&mut live, source, 1, 0, [0x90, 60, 100]);
    let _off = offer(&mut live, source, 2, 17, [0x80, 60, 0]);
    // The first quantum is the output carry, before any event.
    let _pcm = render(&mut live, 128);
    assert_eq!(live.diagnostics().arrival_stamped_events(), 2);
}
#[test]
fn ten_thousand_cycles_reuse_storage_without_reusing_audition_ids_or_fifo_position() {
    let source = source();
    let mut live = live(plan(), source, 4);
    let bytes = live.bytes();
    render(&mut live, 64);
    for cycle in 0..10_000 {
        let at = live.clock().as_u64();
        let on = offer(&mut live, source, cycle * 2 + 1, at, [0x90, 60, 100]);
        let off = offer(&mut live, source, cycle * 2 + 2, at + 17, [0x80, 60, 0]);
        let pcm = render(&mut live, 64);
        assert!(pcm[0] > 0.0);
        assert!(pcm[17..].iter().all(|v| *v == 0.0));
        assert!(matches!(
            live.take_outcome(on),
            Some(AuditionOutcome::Executed { .. })
        ));
        assert!(matches!(
            live.take_outcome(off),
            Some(AuditionOutcome::Executed { .. })
        ));
        assert_eq!(live.holds(), EventCount::NONE);
        assert_eq!(live.bytes(), bytes);
    }
    assert!(
        live.queue(
            AuditionId::new(source, 1).unwrap(),
            live.clock(),
            Midi1Input::from_bytes([0x90, 60, 100]).unwrap()
        )
        .is_err()
    );
}
#[test]
fn held_credit_is_reserved_before_a_new_onset_receipt() {
    let source = source();
    let mut live = live(plan(), source, 2);
    render(&mut live, 64);

    let at = live.clock().as_u64();
    let first = offer(&mut live, source, 1, at, [0x90, 60, 100]);
    render(&mut live, 64);
    assert!(matches!(
        live.take_outcome(first),
        Some(AuditionOutcome::Executed { .. })
    ));
    assert_eq!(live.holds(), EventCount::measured(1));

    let second = AuditionId::new(source, 2).unwrap();
    live.queue(
        second,
        live.clock(),
        Midi1Input::from_bytes([0x90, 62, 100]).unwrap(),
    )
    .unwrap();
    let third = AuditionId::new(source, 3).unwrap();
    assert!(matches!(
        live.queue(
            third,
            live.clock(),
            Midi1Input::from_bytes([0x90, 64, 100]).unwrap(),
        ),
        Err(perty_engine::host::live::LiveInputError::Capacity)
    ));
    assert_eq!(live.holds(), EventCount::measured(1));
    render(&mut live, 64);
    assert!(matches!(
        live.take_outcome(second),
        Some(AuditionOutcome::Executed { .. })
    ));
    assert_eq!(live.holds(), EventCount::measured(2));
    assert!(matches!(
        live.queue(
            third,
            live.clock(),
            Midi1Input::from_bytes([0x90, 64, 100]).unwrap(),
        ),
        Err(perty_engine::host::live::LiveInputError::Capacity)
    ));

    let at = live.clock().as_u64();
    let release = offer(&mut live, source, 4, at, [0x80, 60, 0]);
    let second_release = offer(&mut live, source, 5, at, [0x80, 62, 0]);
    render(&mut live, 64);
    assert!(matches!(
        live.take_outcome(release),
        Some(AuditionOutcome::Executed { .. })
    ));
    assert!(matches!(
        live.take_outcome(second_release),
        Some(AuditionOutcome::Executed { .. })
    ));
    assert_eq!(live.holds(), EventCount::NONE);

    let at = live.clock().as_u64();
    let next = offer(&mut live, source, 6, at, [0x90, 62, 100]);
    render(&mut live, 64);
    assert!(matches!(
        live.take_outcome(next),
        Some(AuditionOutcome::Executed { .. })
    ));
}
#[test]
fn earlier_release_reuses_held_credit_only_when_sustain_allows_it() {
    let source = source();
    let mut live = live(plan(), source, 2);
    render(&mut live, 64);
    let at = live.clock().as_u64();
    let first = offer(&mut live, source, 1, at, [0x90, 60, 100]);
    let second = offer(&mut live, source, 2, at, [0x90, 62, 100]);
    render(&mut live, 64);
    assert!(live.take_outcome(first).is_some());
    assert!(live.take_outcome(second).is_some());
    assert_eq!(live.holds(), EventCount::measured(2));

    let at = live.clock().as_u64();
    let first_release = offer(&mut live, source, 3, at, [0x80, 60, 0]);
    let third = offer(&mut live, source, 4, at, [0x90, 64, 100]);
    render(&mut live, 64);
    assert!(matches!(
        live.take_outcome(first_release),
        Some(AuditionOutcome::Executed { .. })
    ));
    assert!(matches!(
        live.take_outcome(third),
        Some(AuditionOutcome::Executed { .. })
    ));
    assert_eq!(live.holds(), EventCount::measured(2));

    let at = live.clock().as_u64();
    let pedal_down = offer(&mut live, source, 5, at, [0xb0, 64, 127]);
    render(&mut live, 64);
    assert!(live.take_outcome(pedal_down).is_some());

    let at = live.clock();
    let second_release = offer(&mut live, source, 6, at.as_u64(), [0x80, 62, 0]);
    assert!(matches!(
        live.queue(
            AuditionId::new(source, 7).unwrap(),
            at,
            Midi1Input::from_bytes([0x90, 65, 100]).unwrap(),
        ),
        Err(perty_engine::host::live::LiveInputError::Capacity)
    ));
    render(&mut live, 64);
    assert!(matches!(
        live.take_outcome(second_release),
        Some(AuditionOutcome::Executed { .. })
    ));
    assert_eq!(live.holds(), EventCount::measured(2));

    let at = live.clock().as_u64();
    let pedal_up = offer(&mut live, source, 8, at, [0xb0, 64, 0]);
    let fourth = offer(&mut live, source, 9, at, [0x90, 65, 100]);
    render(&mut live, 64);
    assert!(live.take_outcome(pedal_up).is_some());
    assert!(matches!(
        live.take_outcome(fourth),
        Some(AuditionOutcome::Executed { .. })
    ));
    assert_eq!(live.holds(), EventCount::measured(2));
}
#[test]
fn later_release_cannot_credit_an_earlier_onset() {
    let source = source();
    let mut live = live(plan(), source, 2);
    render(&mut live, 64);

    let at = live.clock().as_u64();
    let first = offer(&mut live, source, 1, at, [0x90, 60, 100]);
    let second = offer(&mut live, source, 2, at, [0x90, 62, 100]);
    render(&mut live, 64);
    assert!(live.take_outcome(first).is_some());
    assert!(live.take_outcome(second).is_some());

    let at = live.clock().as_u64();
    let release = offer(&mut live, source, 3, at + 64, [0x80, 60, 0]);
    let onset = AuditionId::new(source, 4).unwrap();
    assert!(matches!(
        live.queue(
            onset,
            SampleTime::new(at),
            Midi1Input::from_bytes([0x90, 64, 100]).unwrap(),
        ),
        Err(perty_engine::host::live::LiveInputError::Capacity)
    ));
    render(&mut live, 128);
    assert!(matches!(
        live.take_outcome(release),
        Some(AuditionOutcome::Executed { .. })
    ));
    assert_eq!(live.holds(), EventCount::measured(1));
}
#[test]
fn later_queued_pedal_cannot_revoke_an_admitted_onset_credit() {
    let source = source();
    let mut live = live(plan(), source, 3);
    render(&mut live, 64);

    let at = live.clock().as_u64();
    for (serial, key) in [(1, 60), (2, 62), (3, 64)] {
        let id = offer(&mut live, source, serial, at, [0x90, key, 100]);
        render(&mut live, 64);
        assert!(matches!(
            live.take_outcome(id),
            Some(AuditionOutcome::Executed { .. })
        ));
    }
    assert_eq!(live.holds(), EventCount::measured(3));

    let at = live.clock().as_u64();
    let release = offer(&mut live, source, 4, at + 64, [0x80, 60, 0]);
    let onset = offer(&mut live, source, 5, at + 128, [0x90, 65, 100]);
    let pedal = AuditionId::new(source, 6).unwrap();
    assert!(matches!(
        live.queue(
            pedal,
            SampleTime::new(at),
            Midi1Input::from_bytes([0xb0, 64, 127]).unwrap(),
        ),
        Err(perty_engine::host::live::LiveInputError::Capacity)
    ));
    render(&mut live, 192);
    assert!(matches!(
        live.take_outcome(release),
        Some(AuditionOutcome::Executed { .. })
    ));
    assert!(matches!(
        live.take_outcome(onset),
        Some(AuditionOutcome::Executed { .. })
    ));
    assert_eq!(live.holds(), EventCount::measured(3));
}
#[test]
fn a_post_stop_onset_is_cancelled_without_held_credit() {
    let source = source();
    let mut live = live(plan(), source, 1);
    render(&mut live, 64);
    let at = live.clock().as_u64();
    let first = offer(&mut live, source, 1, at, [0x90, 60, 100]);
    render(&mut live, 64);
    assert!(live.take_outcome(first).is_some());

    let end = live.clock().as_u64() + 64;
    live.end_at(SampleTime::new(end), ReleaseCause::Stop)
        .unwrap();
    let cancelled = offer(&mut live, source, 2, end, [0x90, 62, 100]);
    render(&mut live, 128);
    assert_eq!(
        live.take_outcome(cancelled),
        Some(AuditionOutcome::Cancelled)
    );

    let mut immediate = self::live(plan(), source, 1);
    render(&mut immediate, 64);
    let past = immediate.clock().as_u64();
    let first = offer(&mut immediate, source, 1, past, [0x90, 60, 100]);
    render(&mut immediate, 64);
    assert!(immediate.take_outcome(first).is_some());
    immediate
        .end_at(immediate.clock(), ReleaseCause::Stop)
        .unwrap();
    let cancelled = offer(&mut immediate, source, 2, past, [0x90, 62, 100]);
    render(&mut immediate, 64);
    assert_eq!(
        immediate.take_outcome(cancelled),
        Some(AuditionOutcome::Cancelled)
    );
}
#[test]
fn full_uncollected_outcomes_do_not_block_protected_stop() {
    let source = source();
    let mut live = live(plan(), source, 2);
    render(&mut live, 64);
    let _id = offer(&mut live, source, 1, 0, [0x90, 60, 100]);
    let _id = offer(&mut live, source, 2, 1, [0xb0, 64, 127]);
    render(&mut live, 64);
    assert!(
        live.queue(
            AuditionId::new(source, 3).unwrap(),
            live.clock(),
            Midi1Input::from_bytes([0x80, 60, 0]).unwrap()
        )
        .is_err()
    );
    live.end_at(live.clock(), ReleaseCause::Panic).unwrap();
    assert!(render(&mut live, 64).iter().all(|v| *v == 0.0));
    assert_eq!(live.holds(), EventCount::NONE);
    assert!(!live.has_sounding_obligations());
}
#[test]
fn bend_tracks_channel_sustain_and_is_inherited_by_new_notes() {
    fn run(channel: u8, bend_before: bool, partition: usize, sustained_bend: bool) -> Vec<f32> {
        let source = source();
        let mut live = live(pitched(live_only(4, 4)), source, 16);
        render(&mut live, 64);
        let events = if bend_before {
            vec![(0, [0xe0 | channel, 127, 127]), (0, [0x90, 60, 127])]
        } else {
            vec![(0, [0x90, 60, 127]), (0, [0xe0 | channel, 127, 127])]
        };
        for (index, (at, bytes)) in events.into_iter().enumerate() {
            let _id = offer(&mut live, source, index as u64 + 1, at, bytes);
        }
        let _id = offer(&mut live, source, 3, 64, [0xb0, 64, 127]);
        let _id = offer(&mut live, source, 4, 80, [0x80, 60, 0]);
        if sustained_bend {
            let _id = offer(&mut live, source, 5, 128, [0xe0 | channel, 0, 0]);
        }
        let _id = offer(&mut live, source, 6, 192, [0xb0, 64, 0]);
        let mut pcm = Vec::new();
        while pcm.len() < 256 {
            pcm.extend(render(&mut live, partition.min(256 - pcm.len())));
        }
        assert!(pcm[80..192].iter().any(|v| *v != 0.0));
        assert!(pcm[192..].iter().all(|v| *v == 0.0));
        pcm
    }
    let bent = run(0, true, 64, true);
    let unbent_sustain = run(0, true, 64, false);
    assert_eq!(&bent[..128], &unbent_sustain[..128]);
    assert_ne!(
        &bent[128..192],
        &unbent_sustain[128..192],
        "bend must move a sustained key-up voice"
    );
    assert_eq!(bent, run(0, false, 37, true));
    assert_ne!(
        bent,
        run(1, true, 64, true),
        "another MIDI channel cannot move this voice"
    );
}
#[test]
fn parameter_flood_coalesces_without_spending_release_custody_and_cancels_at_stop() {
    let source = source();
    let plan = plan();
    let slot = plan
        .resolve_parameter(ENVELOPE, parameters::ENVELOPE_SUSTAIN)
        .unwrap();
    let gate = plan.note_targets()[0].parameter;
    let mut live = live(plan, source, 4);
    assert!(
        live.prepare_parameters(&[gate], PreparedBytes::measured(2_000_000))
            .is_err()
    );
    live.prepare_parameters(&[slot], PreparedBytes::measured(2_000_000))
        .unwrap();
    render(&mut live, 64);
    let _id = offer(&mut live, source, 1, 0, [0x90, 60, 127]);
    for version in 1..=10_000 {
        let replaced = live
            .update_parameter(
                slot,
                UpdateVersion::new(version).unwrap(),
                ParameterValue::new(0.5).unwrap(),
            )
            .unwrap();
        assert_eq!(
            replaced.map(UpdateVersion::as_u64),
            (version > 1).then_some(version - 1)
        );
    }
    let pcm = render(&mut live, 64);
    assert_eq!(pcm[0], 0.5);
    assert_eq!(
        live.parameter_status(slot),
        Some(UpdateStatus::Applied(UpdateVersion::new(10_000).unwrap()))
    );
    assert!(
        live.update_parameter(slot, UpdateVersion::new(1).unwrap(), ParameterValue::ZERO)
            .is_err()
    );
    live.update_parameter(
        slot,
        UpdateVersion::new(10_001).unwrap(),
        ParameterValue::ONE,
    )
    .unwrap();
    live.end_at(live.clock(), ReleaseCause::Stop).unwrap();
    assert!(render(&mut live, 64).iter().all(|v| *v == 0.0));
    assert_eq!(
        live.parameter_status(slot),
        Some(UpdateStatus::Cancelled(UpdateVersion::new(10_001).unwrap()))
    );
}
#[test]
fn running_swap_fades_releases_retires_and_preserves_old_key_tombstones() {
    let source = source();
    let graph = gated_constant(live_only(4, 4));
    let mut live = SwappingLiveStream::prepare(
        &graph,
        common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
        ENVELOPE,
        &[source],
        &[],
        EventCount::measured(16),
        PreparedBytes::measured(8_000_000),
    )
    .unwrap();
    let mut pcm = [0.0; 64];
    live.render(AudioBlockMut::new(&mut pcm, 64, ChannelLayout::Mono).unwrap())
        .unwrap();
    live.queue(
        AuditionId::new(source, 1).unwrap(),
        SampleTime::ZERO,
        Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
    )
    .unwrap();
    live.render(AudioBlockMut::new(&mut pcm, 64, ChannelLayout::Mono).unwrap())
        .unwrap();
    assert_eq!(pcm, [1.0; 64]);
    let epoch = live.active().epoch();
    let old_plan = live.active().plan_id();
    let invalid = GraphIr::builder()
        .node(NodeId::new(99), IrNodeKind::Silence, ExecutionScope::Global)
        .build()
        .unwrap();
    assert!(live.prepare_candidate(&invalid, ENVELOPE, &[]).is_err());
    assert_eq!(live.active().plan_id(), old_plan);
    let new_plan = live.prepare_candidate(&graph, ENVELOPE, &[]).unwrap();
    assert!(live.prepare_candidate(&graph, ENVELOPE, &[]).is_err());
    live.render(AudioBlockMut::new(&mut pcm, 64, ChannelLayout::Mono).unwrap())
        .unwrap();
    assert_eq!(live.active().plan_id(), new_plan);
    assert_ne!(live.active().epoch(), epoch);
    assert_eq!(pcm[0], 63.0 / 64.0);
    assert_eq!(pcm[63], 0.0);
    assert!(pcm.windows(2).all(|p| p[0] >= p[1]));
    assert!(
        live.prepare_candidate(&graph, ENVELOPE, &[]).is_err(),
        "retirement holds its candidate credit"
    );
    assert!(
        matches!(live.take_outcome(AuditionId::new(source, 1).unwrap()),
        Some(AuditionOutcome::Executed { epoch: executed_epoch, .. }) if executed_epoch == epoch)
    );
    assert!(live.collect_retired(|old| {
        assert_eq!(old.holds(), EventCount::NONE);
        assert!(!old.has_sounding_obligations());
        assert_eq!(old.outcomes().count(), 0);
    }));
    let at = live.active().clock();
    for (serial, bytes) in [(2, [0x90, 60, 127]), (3, [0x80, 60, 0])] {
        live.queue(
            AuditionId::new(source, serial).unwrap(),
            at,
            Midi1Input::from_bytes(bytes).unwrap(),
        )
        .unwrap();
    }
    live.render(AudioBlockMut::new(&mut pcm, 64, ChannelLayout::Mono).unwrap())
        .unwrap();
    assert_eq!(
        pcm, [1.0; 64],
        "old physical release consumes the inherited tombstone"
    );
    live.end_at(live.active().clock(), ReleaseCause::Panic)
        .unwrap();
    live.render(AudioBlockMut::new(&mut pcm, 64, ChannelLayout::Mono).unwrap())
        .unwrap();
    assert_eq!(pcm, [0.0; 64]);
}

/// Phase 9A: a failed compile and a refused prepared candidate leave the active plan's
/// audio bit-identical to a stream that never saw either, not merely its plan id.
#[test]
fn failed_compile_and_refused_candidate_keep_the_active_plan_sounding() {
    let source = source();
    let graph = gated_constant(live_only(4, 4));
    let prepare = || {
        SwappingLiveStream::prepare(
            &graph,
            common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
            ENVELOPE,
            &[source],
            &[],
            EventCount::measured(16),
            PreparedBytes::measured(8_000_000),
        )
        .unwrap()
    };
    let render = |live: &mut SwappingLiveStream| {
        let mut pcm = [0.0; 64];
        live.render(AudioBlockMut::new(&mut pcm, 64, ChannelLayout::Mono).unwrap())
            .unwrap();
        pcm
    };
    let mut reference = prepare();
    let mut live = prepare();
    for stream in [&mut reference, &mut live] {
        render(stream);
        stream
            .queue(
                AuditionId::new(source, 1).unwrap(),
                SampleTime::ZERO,
                Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
            )
            .unwrap();
        assert_eq!(render(stream), [1.0; 64]);
    }
    let plan = live.active().plan_id();

    let invalid = GraphIr::builder()
        .node(NodeId::new(99), IrNodeKind::Silence, ExecutionScope::Global)
        .build()
        .unwrap();
    assert!(live.prepare_candidate(&invalid, ENVELOPE, &[]).is_err());
    assert_eq!(render(&mut live), render(&mut reference));

    let wrong_rate = HostProfile::harness(
        common::rate(44_100.0),
        FrameCount::new(TOTAL_FRAMES as u64),
        ChannelLayout::Mono,
    )
    .unwrap();
    let mut cell = Some(
        PreparedLivePlan::prepare(
            &graph,
            wrong_rate,
            ENVELOPE,
            &[source],
            &[],
            EventCount::measured(16),
            PreparedBytes::measured(4_000_000),
        )
        .unwrap(),
    );
    assert!(matches!(
        live.accept_prepared(&mut cell),
        Err(LiveInputError::Configuration)
    ));
    assert!(cell.is_some(), "the refused payload stays with its sender");

    for _ in 0..4 {
        let (actual, expected) = (render(&mut live), render(&mut reference));
        assert_eq!(actual, [1.0; 64]);
        assert_eq!(actual, expected);
    }
    assert_eq!(live.active().plan_id(), plan);
    assert_eq!(live.swap_outcome(), None);
}
#[test]
fn bend_overload_is_terminal_silent_and_never_reports_partial_execution() {
    let source = source();
    let mut live = live(pitched(live_only(8, 8)), source, 128);
    render(&mut live, 64);
    for serial in 1..=8 {
        let _id = offer(&mut live, source, serial, 0, [0x90, 60, 127]);
    }
    render(&mut live, 64);
    for serial in 9..=72 {
        let _id = offer(&mut live, source, serial, 64, [0xe0, 127, 127]);
    }
    let mut pcm = [1.0; 64];
    assert!(
        live.render(AudioBlockMut::new(&mut pcm, 64, ChannelLayout::Mono).unwrap())
            .is_err()
    );
    assert_eq!(pcm, [0.0; 64]);
    assert!(
        live.outcomes()
            .filter(|(id, _)| id.serial() >= 9)
            .all(|(_, outcome)| outcome == AuditionOutcome::Cancelled)
    );
    assert!(
        live.render(AudioBlockMut::new(&mut pcm, 64, ChannelLayout::Mono).unwrap())
            .is_err()
    );
}
#[test]
fn swap_output_and_release_are_equal_under_small_and_irregular_callbacks() {
    fn run(maximum: u64, partitions: &[usize]) -> Vec<f32> {
        let source = source();
        let graph = gated_constant(live_only(4, 4));
        let mut live = SwappingLiveStream::prepare(
            &graph,
            common::profile(maximum, ChannelLayout::Mono),
            ENVELOPE,
            &[source],
            &[],
            EventCount::measured(16),
            PreparedBytes::measured(8_000_000),
        )
        .unwrap();
        let mut step = 0;
        let mut render = |live: &mut SwappingLiveStream, count: usize| {
            let mut pcm = vec![0.0; count];
            let mut offset = 0;
            while offset < count {
                let frames = partitions[step % partitions.len()].min(count - offset);
                step += 1;
                live.render(
                    AudioBlockMut::new(
                        &mut pcm[offset..offset + frames],
                        frames,
                        ChannelLayout::Mono,
                    )
                    .unwrap(),
                )
                .unwrap();
                offset += frames;
            }
            pcm
        };
        render(&mut live, 64);
        live.queue(
            AuditionId::new(source, 1).unwrap(),
            SampleTime::ZERO,
            Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
        )
        .unwrap();
        render(&mut live, 64);
        let _plan = live.prepare_candidate(&graph, ENVELOPE, &[]).unwrap();
        let pcm = render(&mut live, 128);
        assert!(live.collect_retired(|old| assert!(!old.has_sounding_obligations())));
        pcm
    }
    assert_eq!(run(256, &[128]), run(16, &[3, 16, 1, 7]));
}

#[test]
fn outer_callback_failure_cancels_earlier_quantum_outcomes_and_parameter_versions() {
    let source = source();
    let graph = gated_constant(live_only(8, 8));
    let mut live = SwappingLiveStream::prepare(
        &graph,
        common::profile(256, ChannelLayout::Mono),
        ENVELOPE,
        &[source],
        &[(ENVELOPE, parameters::ENVELOPE_SUSTAIN)],
        EventCount::measured(128),
        PreparedBytes::measured(8_000_000),
    )
    .unwrap();
    let mut pcm = [0.0; 64];
    live.render(AudioBlockMut::new(&mut pcm, 64, ChannelLayout::Mono).unwrap())
        .unwrap();
    for serial in 1..=7 {
        live.queue(
            AuditionId::new(source, serial).unwrap(),
            SampleTime::ZERO,
            Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
        )
        .unwrap();
    }
    live.render(AudioBlockMut::new(&mut pcm, 64, ChannelLayout::Mono).unwrap())
        .unwrap();
    let on = AuditionId::new(source, 8).unwrap();
    live.queue(
        on,
        SampleTime::new(64),
        Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
    )
    .unwrap();
    for serial in 9..=72 {
        live.queue(
            AuditionId::new(source, serial).unwrap(),
            SampleTime::new(128),
            Midi1Input::from_bytes([0xe0, 127, 127]).unwrap(),
        )
        .unwrap();
    }
    let slot = live
        .active()
        .resolve_parameter(ENVELOPE, parameters::ENVELOPE_SUSTAIN)
        .unwrap();
    let version = UpdateVersion::new(1).unwrap();
    live.update_parameter(slot, version, ParameterValue::new(0.5).unwrap())
        .unwrap();
    let mut pcm = [1.0; 128];
    assert!(
        live.render(AudioBlockMut::new(&mut pcm, 128, ChannelLayout::Mono).unwrap())
            .is_err()
    );
    assert_eq!(pcm, [0.0; 128]);
    assert_eq!(live.take_outcome(on), Some(AuditionOutcome::Cancelled));
    assert_eq!(
        live.active().parameter_status(slot),
        Some(UpdateStatus::Cancelled(version))
    );
    assert!(
        matches!(
            live.take_outcome(AuditionId::new(source, 1).unwrap()),
            Some(AuditionOutcome::Executed { .. })
        ),
        "a previous successful callback keeps its outcome"
    );
}
#[test]
fn normal_stop_keeps_parameter_execution_from_an_earlier_quantum_of_the_same_callback() {
    let source = source();
    let plan = plan();
    let slot = plan
        .resolve_parameter(ENVELOPE, parameters::ENVELOPE_SUSTAIN)
        .unwrap();
    let mut live = live(plan, source, 4);
    live.prepare_parameters(&[slot], PreparedBytes::measured(2_000_000))
        .unwrap();
    render(&mut live, 64);
    let version = UpdateVersion::new(1).unwrap();
    live.update_parameter(slot, version, ParameterValue::new(0.5).unwrap())
        .unwrap();
    live.end_at(SampleTime::new(64), ReleaseCause::Stop)
        .unwrap();
    render(&mut live, 128);
    assert_eq!(
        live.parameter_status(slot),
        Some(UpdateStatus::Applied(version))
    );
}
#[test]
fn external_quality_factor_updates_require_the_positive_resonance_domain() {
    use perty_engine::quantities::{CutoffFrequency, Resonance};
    let graph = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Filter {
                cutoff: CutoffFrequency::new(1000.0).unwrap(),
                resonance: Resonance::BUTTERWORTH,
            },
            ExecutionScope::Global,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(live_only(4, 4))
        .build()
        .unwrap();
    let plan = common::admit(
        &graph,
        common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
    );
    let slot = plan
        .resolve_parameter(SOURCE, parameters::FILTER_RESONANCE)
        .unwrap();
    let mut live = live(plan, source(), 4);
    live.prepare_parameters(&[slot], PreparedBytes::measured(2_000_000))
        .unwrap();
    let version = UpdateVersion::new(1).unwrap();
    for invalid in [0.0, -0.5] {
        assert!(
            live.update_parameter(slot, version, ParameterValue::new(invalid).unwrap())
                .is_err()
        );
    }
    assert!(
        live.update_parameter(slot, version, ParameterValue::new(0.01).unwrap())
            .is_ok()
    );
}

#[test]
fn one_million_real_note_identity_generations_reject_stale_handles() {
    use perty_engine::identity::{IdentityTable, ProducerId, Resolution};
    let plan = plan();
    let note = plan.resolve_note(ENVELOPE).unwrap();
    let mut identities =
        IdentityTable::new(HeldNoteCount::measured(4), &[HeldNoteCount::measured(4)]).unwrap();
    let first = identities.mint(ProducerId::new(0), note).unwrap();
    assert_eq!(identities.release(first), Resolution::Live);
    let mut previous = first;
    for _ in 0..1_000_000 {
        let current = identities.mint(ProducerId::new(0), note).unwrap();
        assert_ne!(current, previous);
        assert_ne!(identities.resolve(first), Resolution::Live);
        assert_ne!(identities.resolve(previous), Resolution::Live);
        assert_eq!(identities.release(current), Resolution::Live);
        previous = current;
    }
    assert_eq!(identities.live(), 0);
    // The finite-space control must fail closed when the same mechanism exhausts.
    let mut finite = IdentityTable::with_generation_ceiling(
        HeldNoteCount::measured(1),
        &[HeldNoteCount::measured(1)],
        3,
    )
    .unwrap();
    for _ in 0..4 {
        let identity = finite.mint(ProducerId::new(0), note).unwrap();
        assert_eq!(finite.release(identity), Resolution::Live);
    }
    assert!(finite.mint(ProducerId::new(0), note).is_err());
    println!(
        "real_note_generations=1000000 stale_matches=0 finite_space_control=refused production_width_qualification=pending_representative_workload"
    );
}

#[test]
fn live_swap_preserves_pending_stereo_capture_through_the_fade() {
    let graph = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::AudioInput {
                settings: perty_engine::quantities::Gain::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(live_only(4, 4))
        .build()
        .unwrap();
    let mut live = SwappingLiveStream::prepare(
        &graph,
        common::profile(128, ChannelLayout::Stereo),
        ENVELOPE,
        &[source()],
        &[],
        EventCount::measured(16),
        PreparedBytes::measured(8_000_000),
    )
    .unwrap();
    let mut candidate = None;
    let mut offset = 0_u16;
    for frames in [37_u16, 27, 11, 34, 83, 64] {
        if offset == 37 {
            candidate = Some(live.prepare_candidate(&graph, ENVELOPE, &[]).unwrap());
        }
        let mut input = Vec::new();
        for index in offset..offset + frames {
            input.extend([f32::from(index) / 256.0, -0.5]);
        }
        let mut output = vec![0.0; input.len()];
        let block = AudioBlockMut::new(&mut output, usize::from(frames), ChannelLayout::Stereo)
            .unwrap()
            .with_input(&input)
            .unwrap();
        live.render(block).unwrap();
        for (frame, stereo) in (offset..offset + frames).zip(output.as_chunks::<2>().0) {
            let expected = frame
                .checked_sub(64)
                .map_or(0.0, |captured| (f32::from(captured) / 256.0 - 0.5) * 0.5);
            assert_eq!(
                stereo,
                &[expected, expected],
                "capture at output frame {frame}"
            );
        }
        offset += frames;
    }
    assert_eq!(Some(live.active().plan_id()), candidate);
    assert!(live.collect_retired(|_| {}));
}

#[test]
fn live_freeze_gate_parameters_accept_booleans_and_reject_fractions() {
    use perty_engine::compile::{RenderConfig, compile};
    use perty_engine::inserts::{FftSizeOption, GranularFxSettings, SpectralBlurSettings};
    use perty_engine::quantities::{Milliseconds, NormalizedValue, Seconds};

    const SINE: NodeId = NodeId::new(40);
    const BLUR: NodeId = NodeId::new(41);
    const GRAN: NodeId = NodeId::new(42);
    const VOICE_AMP: NodeId = NodeId::new(43);
    const CHAN: NodeId = NodeId::new(45);

    let graph = GraphIr::builder()
        .node(
            SINE,
            IrNodeKind::Sine {
                frequency: perty_engine::quantities::Hertz::new(375.0).unwrap(),
                amplitude: Amplitude::new(0.5).unwrap(),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(VOICE_AMP, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(
            CHAN,
            IrNodeKind::Channel {
                fader: Amplitude::UNITY,
                pan: perty_engine::controller::BipolarValue::ZERO,
                muted: false,
            },
            ExecutionScope::Channel(perty_engine::ir::ChannelTag::FIRST),
        )
        .node(
            BLUR,
            IrNodeKind::SpectralBlur {
                settings: SpectralBlurSettings {
                    fft_size: FftSizeOption::Fft512,
                    blur_time: NormalizedValue::new(0.2).unwrap(),
                    blur_freq: NormalizedValue::ZERO,
                    freeze: false,
                    mix: NormalizedValue::FULL,
                },
            },
            ExecutionScope::Global,
        )
        .node(
            GRAN,
            IrNodeKind::GranularFx {
                settings: GranularFxSettings {
                    buffer: Seconds::new(0.5).unwrap(),
                    grain_size: Milliseconds::new(30.0).unwrap(),
                    density: NormalizedValue::new(0.7).unwrap(),
                    position: NormalizedValue::ZERO,
                    pos_spread: NormalizedValue::ZERO,
                    pitch_spread: NormalizedValue::ZERO,
                    pan_spread: NormalizedValue::ZERO,
                    freeze: false,
                    mix: NormalizedValue::FULL,
                },
            },
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SINE, PortId::FIRST),
            (VOICE_AMP, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (VOICE_AMP, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (VOICE_AMP, PortId::FIRST),
            (CHAN, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (CHAN, PortId::FIRST),
            (BLUR, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (BLUR, PortId::FIRST),
            (GRAN, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (GRAN, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(ExecutionScope::Voice, common::twelve_tet())
        .declaring(live_only(4, 4))
        .build()
        .expect("valid live freeze graph");

    let profile = common::profile(128, ChannelLayout::Stereo);
    let plan = compile(&graph, &RenderConfig::new(profile))
        .into_plan()
        .expect("compile");
    let note_slot = plan.resolve_note(ENVELOPE).expect("note slot");
    let blur_freeze = plan
        .resolve_parameter(BLUR, parameters::SPECTRAL_BLUR_FREEZE)
        .expect("blur freeze slot");
    let gran_freeze = plan
        .resolve_parameter(GRAN, parameters::GRANULAR_FX_FREEZE)
        .expect("granular freeze slot");
    let fader_slot = plan.channels().first().expect("channel").fader;
    let src = source();

    let mut live = LiveInputStream::prepare(
        plan,
        profile,
        note_slot,
        &[src],
        EventCount::measured(16),
        PreparedBytes::measured(8_000_000),
    )
    .expect("live stream");
    live.prepare_parameters(
        &[blur_freeze, gran_freeze, fader_slot],
        PreparedBytes::measured(12_000_000),
    )
    .expect("quantum-rate freeze controls must register for live parameter updates");

    // Non-boolean values must be rejected with Configuration without advancing version.
    for invalid in [-1.0_f32, 0.25, 0.5, 2.0] {
        assert!(
            matches!(
                live.update_parameter(
                    blur_freeze,
                    UpdateVersion::new(1).unwrap(),
                    ParameterValue::new(invalid).unwrap(),
                ),
                Err(LiveInputError::Configuration)
            ),
            "non-boolean {invalid} must be rejected for Gate freeze parameter"
        );
        assert!(matches!(
            live.update_parameter(
                gran_freeze,
                UpdateVersion::new(1).unwrap(),
                ParameterValue::new(invalid).unwrap(),
            ),
            Err(LiveInputError::Configuration)
        ));
    }

    // Start a held note and warm up unfrozen audio across a full 512-frame FFT window and capture buffer.
    let _id = offer(&mut live, src, 1, 0, [0x90, 69, 127]);
    let mut buf = vec![0.0_f32; 64 * 2];
    for _ in 0..40 {
        let block = AudioBlockMut::new(&mut buf, 64, ChannelLayout::Stereo).unwrap();
        live.render(block).unwrap();
    }

    // Publish live boolean freeze=1.0 on both effects and mute upstream channel fader.
    live.update_parameter(
        blur_freeze,
        UpdateVersion::new(1).unwrap(),
        ParameterValue::ONE,
    )
    .expect("freeze=1.0 must succeed");
    live.update_parameter(
        gran_freeze,
        UpdateVersion::new(1).unwrap(),
        ParameterValue::ONE,
    )
    .expect("freeze=1.0 must succeed");
    live.update_parameter(
        fader_slot,
        UpdateVersion::new(1).unwrap(),
        ParameterValue::ZERO,
    )
    .expect("fader=0.0 must succeed");

    let mut frozen_peak = 0.0_f32;
    for _ in 0..80 {
        let block = AudioBlockMut::new(&mut buf, 64, ChannelLayout::Stereo).unwrap();
        live.render(block).unwrap();
        for &s in &buf {
            assert!(s.is_finite());
            frozen_peak = frozen_peak.max(s.abs());
        }
    }
    assert_eq!(
        live.parameter_status(blur_freeze),
        Some(UpdateStatus::Applied(UpdateVersion::new(1).unwrap()))
    );
    assert_eq!(
        live.parameter_status(gran_freeze),
        Some(UpdateStatus::Applied(UpdateVersion::new(1).unwrap()))
    );
    // One key and three parameters.
    assert_eq!(live.diagnostics().arrival_stamped_events(), 4);
    assert!(
        frozen_peak > 0.01,
        "live freeze=1.0 must sustain audible output while upstream input is muted (peak={frozen_peak})"
    );

    // Unfreeze both effects via live parameter updates; output must decay cleanly to silence.
    live.update_parameter(
        blur_freeze,
        UpdateVersion::new(2).unwrap(),
        ParameterValue::ZERO,
    )
    .expect("freeze=0.0 must succeed");
    live.update_parameter(
        gran_freeze,
        UpdateVersion::new(2).unwrap(),
        ParameterValue::ZERO,
    )
    .expect("freeze=0.0 must succeed");
    for _ in 0..600 {
        let block = AudioBlockMut::new(&mut buf, 64, ChannelLayout::Stereo).unwrap();
        live.render(block).unwrap();
    }
    assert_eq!(
        live.parameter_status(blur_freeze),
        Some(UpdateStatus::Applied(UpdateVersion::new(2).unwrap()))
    );
    assert_eq!(
        live.parameter_status(gran_freeze),
        Some(UpdateStatus::Applied(UpdateVersion::new(2).unwrap()))
    );
    assert!(
        buf.iter().all(|v| v.abs() < 1e-4),
        "live freeze=0.0 must release and decay to silence"
    );
}
