//! Public Core admission and playback without an envelope or a synthetic gate.
use super::*;
use crate::sample::selection::{SelectionLimits, SelectionRequirements};

fn direct(
    samples: Vec<PreparedSample>,
    map: SampleMap,
    authored: Authored,
) -> (GraphIr, HostProfile) {
    direct_for_source(
        samples,
        map,
        authored,
        NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(1),
            simultaneous_holds: EventCount::NONE,
        },
    )
}
fn direct_for_source(
    samples: Vec<PreparedSample>,
    map: SampleMap,
    authored: Authored,
    producer: NoteProducerDeclaration,
) -> (GraphIr, HostProfile) {
    let req = SelectionRequirements::for_map(&map).unwrap();
    let host = profile().with_sampler_selection(
        SelectionLimits::new(
            req.zones(),
            req.work(),
            req.scratch(),
            req.prepared_map_bytes().unwrap(),
        )
        .unwrap(),
    );
    let mut builder = GraphIr::builder();
    for sample in samples {
        builder = builder.sample(sample);
    }
    let ir = builder
        .sample_map(map)
        .node(
            SAMPLER,
            IrNodeKind::NoteSampler {
                pitch_tracking: authored.pitch_tracking,
                fine_tune: authored.fine_tune,
                map: SampleMapRef::new(0),
                level: Amplitude::UNITY,
                velocity_sensitivity: authored.velocity_sensitivity,
                start_offset: authored.start_offset,
                play_mode: authored.play_mode,
                direction: authored.direction,
            },
            ExecutionScope::Voice,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SAMPLER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(ExecutionScope::Voice, twelve_tet())
        .declaring(PlanDeclarations {
            note_producers: vec![producer],
            held_notes: producer.simultaneous_notes,
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    (ir, host)
}
fn notes(
    plan: &CompiledPlan,
    key_raw: u8,
    velocity: f32,
    at: u64,
    duration: u64,
) -> Vec<PlanEvent> {
    let slot = plan.resolve_note(SAMPLER).unwrap();
    vec![
        PlanEvent::new(
            PlanPosition::new(at),
            CompiledPayload::NoteOn {
                slot,
                key: key(key_raw),
                velocity: Velocity::new(velocity).unwrap(),
            },
        ),
        PlanEvent::new(
            PlanPosition::new(at + duration),
            CompiledPayload::NoteOff {
                slot,
                key: key(key_raw),
            },
        ),
    ]
}
fn sample(frames: Vec<f32>) -> PreparedSample {
    PreparedSample::prepare(
        frames,
        ChannelLayout::Mono,
        SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap()
}
fn selected_zone(sample: SampleRef, end: u32) -> SampleZone {
    SampleZone::new(sample, key(60), region(0, end))
        .selected_by_keys(KeyRange::new(key(60), key(61)).unwrap())
        .selected_by_velocities(
            VelocityRange::new(Velocity::new(0.25).unwrap(), Velocity::new(0.75).unwrap()).unwrap(),
        )
}
fn admitted(ir: &GraphIr, host: HostProfile) -> CompiledPlan {
    compile(ir, &RenderConfig::new(host)).into_plan().unwrap()
}

#[test]
fn first_match_direct_address_has_one_selected_trigger_and_a_miss_cannot_revive_the_old_zone() {
    let first = selected_zone(SampleRef::new(0), 256);
    let second = selected_zone(SampleRef::new(1), 256)
        .selected_by_keys(KeyRange::new(key(62), key(64)).unwrap());
    let (ir, host) = direct(
        vec![sample(vec![0.25; 256]), sample(vec![-0.5; 256])],
        SampleMap::first_match(vec![first, second]),
        Authored {
            velocity_sensitivity: NormalizedValue::ZERO,
            ..PLAIN
        },
    );
    assert_eq!(ir.nodes().len(), 2);
    let plan = admitted(&ir, host);
    assert!(plan.resolve_note(ENVELOPE).is_none());
    let target = plan
        .note_targets()
        .get(plan.resolve_note(SAMPLER).unwrap().index())
        .unwrap();
    assert_eq!(
        target.delivery,
        crate::plan::NoteGateDelivery::TriggerMagnitude
    );
    assert_eq!(
        plan.note_magnitudes_of(plan.resolve_note(SAMPLER).unwrap())
            .iter()
            .filter(|m| m.node == target.node
                && m.control == target.control
                && m.magnitude == crate::node::NoteMagnitude::Trigger)
            .count(),
        1
    );
    let (audio, misses) = render_reporting(
        &plan,
        &[
            notes(&plan, 60, 0.5, 0, 10),
            notes(&plan, 60, 0.0, 12, 5),
            notes(&plan, 62, 0.5, 20, 10),
            notes(&plan, 65, 0.5, 32, 5),
            notes(&plan, 60, 0.5, 40, 4),
        ],
        2,
    );
    assert_eq!(misses, 2);
    assert_eq!(&audio[..10], &[0.25; 10]);
    assert!(audio[12..20].iter().all(|v| *v == 0.0));
    assert_eq!(&audio[20..30], &[-0.5; 10]);
    assert!(audio[32..40].iter().all(|v| *v == 0.0));
    assert_eq!(&audio[40..44], &[0.25; 4]);
}

#[test]
fn singleton_direct_address_never_bypasses_key_or_velocity_selection() {
    let (ir, host) = direct(
        vec![sample(vec![0.25; 8])],
        SampleMap::new(vec![selected_zone(SampleRef::new(0), 8)]),
        Authored {
            play_mode: PlayMode::OneShot,
            velocity_sensitivity: NormalizedValue::ZERO,
            ..PLAIN
        },
    );
    let plan = admitted(&ir, host);
    let (audio, misses) = render_reporting(
        &plan,
        &[
            notes(&plan, 60, 0.5, 0, 4),
            notes(&plan, 60, 0.0, 12, 4),
            notes(&plan, 60, 0.5, 24, 4),
            notes(&plan, 65, 0.5, 36, 4),
        ],
        2,
    );
    assert_eq!(misses, 2);
    for (at, actual) in audio.iter().enumerate() {
        assert_eq!(
            *actual,
            if at < 8 || (24..32).contains(&at) {
                0.25
            } else {
                0.0
            },
            "frame {at}"
        );
    }
}

#[test]
fn reverse_and_both_offset_one_boundaries_obey_the_crop_before_the_first_read() {
    for (direction, offset, expected) in [
        (
            PlayDirection::Reverse,
            0.0,
            vec![6.0, 5.0, 4.0, 3.0, 2.0, 1.0],
        ),
        (PlayDirection::Reverse, 0.25, vec![2.5, 1.5]),
        (PlayDirection::Reverse, 1.0, vec![]),
        (PlayDirection::Forward, 1.0, vec![]),
    ] {
        let (ir, host) = direct(
            vec![sample((0_u8..8).map(f32::from).collect())],
            SampleMap::new(vec![SampleZone::new(
                SampleRef::new(0),
                key(60),
                region(1, 7),
            )]),
            Authored {
                direction,
                start_offset: NormalizedValue::new(offset).unwrap(),
                pitch_tracking: crate::sample::PitchTracking::Fixed,
                velocity_sensitivity: NormalizedValue::ZERO,
                ..PLAIN
            },
        );
        let plan = admitted(&ir, host);
        let audio = render(&plan, &[notes(&plan, 60, 1.0, 0, 32)], 2);
        assert_eq!(&audio[..expected.len()], expected);
        assert!(audio[expected.len()..].iter().all(|v| *v == 0.0));
    }
}

#[test]
fn reverse_loop_uses_the_full_half_open_period_and_bounds_large_overshoot() {
    for cents in [0.0, 12_000.0] {
        let crop = region(2, 7);
        let looping = LoopRegion::new(SampleFrame::new(3), SampleFrame::new(6), crop).unwrap();
        let (ir, host) = direct(
            vec![sample((0_u8..8).map(f32::from).collect())],
            SampleMap::new(vec![
                SampleZone::new(SampleRef::new(0), key(60), crop).looping(looping),
            ]),
            Authored {
                direction: PlayDirection::Reverse,
                play_mode: PlayMode::Loop,
                fine_tune: crate::quantities::Cents::new(cents).unwrap(),
                pitch_tracking: crate::sample::PitchTracking::Fixed,
                velocity_sensitivity: NormalizedValue::ZERO,
                ..PLAIN
            },
        );
        let plan = admitted(&ir, host);
        let audio = render(&plan, &[notes(&plan, 60, 1.0, 0, 128)], 2);
        assert_eq!(audio[0], 6.0);
        for at in 1..128 {
            assert_eq!(
                audio[at],
                [5.0, 4.0, 3.0][(at - 1) % 3],
                "cents {cents}, frame {at}"
            );
        }
    }
}

#[test]
fn loop_offset_one_is_normalized_before_either_orientation_reads_a_crop_sentinel() {
    for (direction, expected) in [
        (PlayDirection::PingPong, [3.0, 4.0, 5.0, 4.0, 3.0, 4.0]),
        (PlayDirection::Forward, [4.0, 5.0, 3.0, 4.0, 5.0, 3.0]),
        (PlayDirection::Reverse, [4.0, 3.0, 5.0, 4.0, 3.0, 5.0]),
    ] {
        let crop = region(2, 7);
        let looping = LoopRegion::new(SampleFrame::new(3), SampleFrame::new(6), crop).unwrap();
        let (ir, host) = direct(
            vec![sample((0_u8..8).map(f32::from).collect())],
            SampleMap::new(vec![
                SampleZone::new(SampleRef::new(0), key(60), crop).looping(looping),
            ]),
            Authored {
                direction,
                play_mode: PlayMode::Loop,
                start_offset: NormalizedValue::FULL,
                pitch_tracking: crate::sample::PitchTracking::Fixed,
                velocity_sensitivity: NormalizedValue::ZERO,
                ..PLAIN
            },
        );
        let plan = admitted(&ir, host);
        let audio = render(&plan, &[notes(&plan, 60, 1.0, 0, 128)], 2);
        assert_eq!(&audio[..expected.len()], expected);
    }
}

#[test]
fn signed_pitch_writes_are_bounded_at_both_crop_edges_in_either_orientation() {
    for (direction, expected) in [
        (PlayDirection::Forward, [2.0, 3.0, 2.0]),
        (PlayDirection::Reverse, [6.0, 5.0, 6.0]),
    ] {
        let (ir, host) = direct(
            vec![sample((0_u8..8).map(f32::from).collect())],
            SampleMap::new(vec![SampleZone::new(
                SampleRef::new(0),
                key(60),
                region(2, 7),
            )]),
            Authored {
                direction,
                velocity_sensitivity: NormalizedValue::ZERO,
                ..PLAIN
            },
        );
        let plan = admitted(&ir, host);
        let pitch = plan
            .resolve_parameter(SAMPLER, crate::ir::parameters::SAMPLER_PITCH)
            .unwrap();
        let mut events = notes(&plan, 60, 1.0, 0, 32);
        events.push(PlanEvent::new(
            PlanPosition::new(1),
            CompiledPayload::SetParameter {
                slot: pitch,
                value: crate::quantities::ParameterValue::new(
                    -twelve_tet().frequency_of(key(60)).as_f32(),
                )
                .unwrap(),
            },
        ));
        let audio = render(&plan, &[events], 2);
        assert_eq!(&audio[..expected.len()], expected);
        assert!(audio[expected.len()..].iter().all(|v| *v == 0.0));
    }
}

#[test]
fn zero_pitch_pauses_the_reverse_pre_loop_tail_without_a_forward_wrap() {
    let crop = region(2, 9);
    let looping = LoopRegion::new(SampleFrame::new(3), SampleFrame::new(5), crop).unwrap();
    let (ir, host) = direct(
        vec![sample((0_u8..10).map(f32::from).collect())],
        SampleMap::new(vec![
            SampleZone::new(SampleRef::new(0), key(60), crop).looping(looping),
        ]),
        Authored {
            direction: PlayDirection::Reverse,
            play_mode: PlayMode::Loop,
            velocity_sensitivity: NormalizedValue::ZERO,
            ..PLAIN
        },
    );
    let plan = admitted(&ir, host);
    let mut events = notes(&plan, 60, 1.0, 0, 128);
    events.push(PlanEvent::new(
        PlanPosition::new(1),
        CompiledPayload::SetParameter {
            slot: plan
                .resolve_parameter(SAMPLER, crate::ir::parameters::SAMPLER_PITCH)
                .unwrap(),
            value: crate::quantities::ParameterValue::ZERO,
        },
    ));
    let audio = render(&plan, &[events], 2);
    assert_eq!(audio[0], 8.0);
    assert!(audio[1..].iter().all(|value| *value == 7.0));
}

#[test]
fn zero_pitch_holds_far_side_loop_starts_in_both_directions() {
    for (direction, offset, expected) in [
        (PlayDirection::Reverse, 0.25, 4.0),
        (PlayDirection::Forward, 0.875, 9.0),
    ] {
        let crop = region(2, 10);
        let looping = LoopRegion::new(SampleFrame::new(6), SampleFrame::new(8), crop).unwrap();
        let (ir, host) = direct(
            vec![sample((0_u8..12).map(f32::from).collect())],
            SampleMap::new(vec![
                SampleZone::new(SampleRef::new(0), key(60), crop).looping(looping),
            ]),
            Authored {
                direction,
                start_offset: NormalizedValue::new(offset).unwrap(),
                play_mode: PlayMode::Loop,
                velocity_sensitivity: NormalizedValue::ZERO,
                ..PLAIN
            },
        );
        let plan = admitted(&ir, host);
        let mut events = notes(&plan, 60, 1.0, 0, 128);
        events.push(PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::SetParameter {
                slot: plan
                    .resolve_parameter(SAMPLER, crate::ir::parameters::SAMPLER_PITCH)
                    .unwrap(),
                value: crate::quantities::ParameterValue::ZERO,
            },
        ));
        let audio = render(&plan, &[events], 2);
        assert!(
            audio.iter().all(|value| *value == expected),
            "{direction:?}: {audio:?}"
        );
    }
}

#[cfg(feature = "simulated-ingress")]
#[test]
fn direct_selected_sampler_survives_live_handoff_and_owns_retired_pcm_until_cold_drop() {
    use crate::{
        host::{
            ConnectionGeneration, EndpointId,
            input::{InputCapacity, InputLimits, SimulatedNoteInput},
            live::{
                AuditionId, AuditionOutcome, PreparedLivePlan, SwapOutcome, SwappingLiveStream,
            },
        },
        quantities::PreparedBytes,
        recording::notes::Midi1Input,
    };
    use std::sync::Arc;
    fn fixture() -> (GraphIr, HostProfile) {
        direct_for_source(
            vec![sample(vec![-0.5; 4096])],
            SampleMap::first_match(vec![SampleZone::new(
                SampleRef::new(0),
                key(60),
                region(0, 4096),
            )]),
            Authored {
                direction: PlayDirection::Reverse,
                velocity_sensitivity: NormalizedValue::ZERO,
                ..PLAIN
            },
            NoteProducerDeclaration {
                compiled: false,
                simultaneous_notes: HeldNoteCount::measured(1),
                simultaneous_holds: EventCount::measured(1),
            },
        )
    }
    fn source() -> ConnectionGeneration {
        SimulatedNoteInput::new(
            EndpointId::new("direct-note-sampler".into()).unwrap(),
            InputLimits {
                cells: InputCapacity::new(4).unwrap(),
                bytes: PreparedBytes::measured(65_536),
            },
        )
        .unwrap()
        .begin()
        .unwrap()
    }
    let source = source();
    let (ir, host) = fixture();
    let old = Arc::downgrade(&ir.samples()[0].frames);
    let mut live = SwappingLiveStream::prepare(
        &ir,
        host,
        SAMPLER,
        &[source],
        &[],
        EventCount::measured(16),
        PreparedBytes::measured(8_000_000),
    )
    .unwrap();
    drop(ir);
    let (candidate, candidate_host) = fixture();
    assert_eq!(candidate_host, host);
    assert!(!old.ptr_eq(&Arc::downgrade(&candidate.samples()[0].frames)));
    let mut cell = Some(
        PreparedLivePlan::prepare(
            &candidate,
            host,
            SAMPLER,
            &[source],
            &[],
            EventCount::measured(16),
            PreparedBytes::measured(4_000_000),
        )
        .unwrap(),
    );
    let candidate_id = cell.as_ref().unwrap().plan_id();
    drop(candidate);
    let onset = AuditionId::new(source, 1).unwrap();
    let mut pcm = [0.0; QUANTUM_FRAMES as usize];
    let mut sounded = pcm;
    let mut faded = pcm;
    let mut retired = None;
    let mut outcome = None;
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        live.render(
            AudioBlockMut::new(&mut pcm, QUANTUM_FRAMES as usize, ChannelLayout::Mono).unwrap(),
        )
        .unwrap();
        live.queue(
            onset,
            live.clock(),
            Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
        )
        .unwrap();
        live.render(
            AudioBlockMut::new(&mut sounded, QUANTUM_FRAMES as usize, ChannelLayout::Mono).unwrap(),
        )
        .unwrap();
        assert!(live.accept_prepared(&mut cell).unwrap());
        live.render(
            AudioBlockMut::new(&mut faded, QUANTUM_FRAMES as usize, ChannelLayout::Mono).unwrap(),
        )
        .unwrap();
        live.render(
            AudioBlockMut::new(&mut pcm, QUANTUM_FRAMES as usize, ChannelLayout::Mono).unwrap(),
        )
        .unwrap();
        outcome = live.take_outcome(onset);
        retired = live.take_retired();
    });
    assert_eq!(allocations, 0);
    assert_eq!(sounded, [-0.5; QUANTUM_FRAMES as usize]);
    assert!(faded[0] < 0.0);
    assert_eq!(faded.last(), Some(&0.0));
    assert!(matches!(outcome, Some(AuditionOutcome::Executed { .. })));
    assert!(
        matches!(live.swap_outcome(), Some(SwapOutcome::Installed { plan, .. }) if plan == candidate_id)
    );
    assert!(retired.is_some());
    drop(live);
    assert!(old.upgrade().is_some());
    drop(retired);
    assert!(old.upgrade().is_none());
}

#[test]
fn reflected_loops_preserve_fractional_overshoot_in_both_directions() {
    for (step, expected) in [
        (8.5, [2.0, 3.0, 3.5, 4.0, 3.5]),
        (-8.5, [2.0, 3.0, 2.5, 2.0, 2.5]),
    ] {
        let crop = region(2, 5);
        let looped = LoopRegion::new(SampleFrame::new(2), SampleFrame::new(5), crop).unwrap();
        let (ir, host) = direct(
            vec![sample((0_u8..8).map(f32::from).collect())],
            SampleMap::new(vec![
                SampleZone::new(SampleRef::new(0), key(60), crop).looping(looped),
            ]),
            Authored {
                direction: PlayDirection::PingPong,
                play_mode: PlayMode::Loop,
                velocity_sensitivity: NormalizedValue::ZERO,
                ..PLAIN
            },
        );
        let plan = admitted(&ir, host);
        let mut events = notes(&plan, 60, 1.0, 0, 32);
        events.push(PlanEvent::new(
            PlanPosition::new(1),
            CompiledPayload::SetParameter {
                slot: plan
                    .resolve_parameter(SAMPLER, crate::ir::parameters::SAMPLER_PITCH)
                    .unwrap(),
                value: crate::quantities::ParameterValue::new(
                    step * twelve_tet().frequency_of(key(60)).as_f32(),
                )
                .unwrap(),
            },
        ));
        let audio = render(&plan, &[events], 2);
        for (actual, expected) in audio.iter().zip(expected) {
            assert!(
                (actual - expected).abs() < 1e-5,
                "step {step}: {actual} vs {expected}"
            );
        }
    }
}

#[test]
fn loop_crop_tail_interpolates_adjacent_tail_frames_not_loop_start() {
    // Regression for A1.1 (ADR-0026 Phase 10B amendment): while reading fractional positions in
    // the initial crop tail `[loop_end, end)` in `PlayMode::Loop`, linear interpolation must
    // interpolate between `frames[index]` and `frames[index + 1]`, never `frames[loop_start]`.
    let frames: Vec<f32> = (0..32)
        .map(|i| if i == 8 { -100.0 } else { i as f32 })
        .collect();
    let crop = region(0, 32);
    let looped = LoopRegion::new(SampleFrame::new(8), SampleFrame::new(16), crop).unwrap();
    let (ir, host) = direct(
        vec![sample(frames.clone())],
        SampleMap::new(vec![
            SampleZone::new(SampleRef::new(0), key(60), crop).looping(looped),
        ]),
        Authored {
            direction: PlayDirection::Reverse,
            play_mode: PlayMode::Loop,
            velocity_sensitivity: NormalizedValue::ZERO,
            fine_tune: crate::quantities::Cents::new(50.0).unwrap(),
            ..PLAIN
        },
    );
    let plan = admitted(&ir, host);
    let rate = 2.0_f64.powf(50.0 / 1_200.0);
    let audio = render(&plan, &[notes(&plan, 60, 1.0, 0, 32)], 1);
    // Starting at `end - 1 = 31.0` moving backward by `rate (~1.0293)`:
    // frame 0: pos = 31.0 -> frames[31] = 31.0
    // frame 1: pos = 31.0 - rate (~29.9707) -> index=29, next=30 (NOT loop_start=8 which is -100!)
    let mut pos = 31.0_f64;
    for (k, &actual) in audio.iter().take(12).enumerate() {
        let index = pos.floor() as usize;
        let frac = (pos - pos.floor()) as f32;
        let next = (index + 1).min(31);
        let expected = frames[index] + (frames[next] - frames[index]) * frac;
        assert!(
            (actual - expected).abs() < 1e-4,
            "frame {k} at pos {pos}: actual={actual}, expected={expected}"
        );
        pos -= rate;
    }
}

#[test]
fn fixed_pitch_sampler_retriggered_after_same_quantum_reset_advances_immediately() {
    // Regression for A1.8: after a same-quantum `RESET`, a `PitchTracking::Fixed` sampler
    // retriggered via `SAMPLER_TRIGGER` without `SAMPLER_PITCH` must restore `fine_factor`
    // immediately instead of stalling at `rate = 0.0` for the remainder of the quantum.
    let frames: Vec<f32> = (0..64).map(|i| (i + 1) as f32 / 64.0).collect();
    let (ir, host) = direct(
        vec![sample(frames.clone())],
        SampleMap::new(vec![SampleZone::new(
            SampleRef::new(0),
            key(60),
            region(0, 64),
        )]),
        Authored {
            pitch_tracking: crate::sample::PitchTracking::Fixed,
            velocity_sensitivity: NormalizedValue::ZERO,
            ..PLAIN
        },
    );
    let plan = admitted(&ir, host);
    // Exercise the sampler kernel directly with RESET followed by SAMPLER_TRIGGER in the same
    // quantum (no SAMPLER_PITCH write).
    let prepared = &plan.prepared_nodes()[0];
    let mut state = crate::node::kernels::NodeState::initial(prepared);
    let mut buf = [0.0_f32; 64];
    let controls = [
        crate::node::kernels::TimedControl::parameter(
            crate::time::QuantumOffset::new(4).unwrap(),
            crate::node::kernels::ControlIndex::RESET,
            crate::quantities::ParameterValue::ZERO,
        ),
        crate::node::kernels::TimedControl::parameter(
            crate::time::QuantumOffset::new(8).unwrap(),
            crate::node::kernels::ControlIndex::new(0), // SAMPLER_TRIGGER
            crate::quantities::ParameterValue::ONE,
        ),
    ];
    let mut io = crate::node::kernels::NodeIo {
        assignments: crate::time::VoiceAssignments::default(),
        auxiliary: [None, None, None],
        out: &mut buf,
        channels: ChannelLayout::Mono,
        inputs: [crate::node::kernels::InputBuffer::Unpatched; crate::node::kernels::MAX_INPUTS],
        timeline: crate::time::QuantumTimeline::linear(Some(PlanPosition::ZERO)),
        controls: &controls,
        ramps: &[],
        history: &mut [],
        samples: plan.prepared_samples(),
        sampler_maps: plan.sampler_map_resources(),
        scripts: crate::script::ScriptResources {
            programs: &[],
            parameters: &[],
        },
    };
    crate::node::kernels::SAMPLER.run(prepared, &mut state, &mut io);
    assert_eq!(buf[8], frames[0]);
    assert_eq!(
        buf[9], frames[1],
        "Fixed-pitch sampler must advance on frame 9 after same-quantum RESET + trigger"
    );
    assert_eq!(buf[10], frames[2]);
}
