use super::*;
use crate::sample::selection::{SelectionLimits, SelectionRequirements};

#[cfg(feature = "simulated-ingress")]
mod retirement;

fn fixture(mode: PlayMode) -> (GraphIr, HostProfile) {
    fixture_input(
        mode,
        NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(1),
            simultaneous_holds: EventCount::NONE,
        },
    )
}
fn fixture_input(mode: PlayMode, producer: NoteProducerDeclaration) -> (GraphIr, HostProfile) {
    fixture_with_stealing(mode, producer, StealingPolicy::None)
}
fn fixture_with_stealing(
    mode: PlayMode,
    producer: NoteProducerDeclaration,
    stealing: StealingPolicy,
) -> (GraphIr, HostProfile) {
    let first =
        zone(SampleRef::new(0), None).selected_by_keys(KeyRange::new(key(60), key(61)).unwrap());
    let second =
        zone(SampleRef::new(1), None).selected_by_keys(KeyRange::new(key(62), key(64)).unwrap());
    let map = SampleMap::first_match(vec![first, second]);
    let requirements = SelectionRequirements::for_map(&map).unwrap();
    let limits = SelectionLimits::new(
        requirements.zones(),
        requirements.work(),
        requirements.scratch(),
        requirements.prepared_map_bytes().unwrap(),
    )
    .unwrap();
    let samples = [0.25, -0.5].map(|value| {
        PreparedSample::prepare(
            vec![value; FRAMES],
            ChannelLayout::Mono,
            SampleRate::new(48_000.0).unwrap(),
        )
        .unwrap()
    });
    (
        voice_wired_with_polyphony(
            samples.into(),
            map,
            Authored {
                play_mode: mode,
                ..PLAIN
            },
            true,
            twelve_tet(),
            producer,
            stealing,
        ),
        profile().with_sampler_selection(limits),
    )
}
fn plan(mode: PlayMode) -> CompiledPlan {
    let (ir, profile) = fixture(mode);
    compile(&ir, &RenderConfig::new(profile))
        .into_plan()
        .unwrap()
}
#[test]
fn explicit_first_match_changes_zone_at_its_own_frame_and_a_miss_cuts_the_old_tail() {
    let plan = plan(PlayMode::Sustain);
    let output = render(
        &plan,
        &[
            note(&plan, 60, 0, 20),
            note(&plan, 62, 27, 20),
            note(&plan, 65, 52, 5),
            note(&plan, 60, 59, 20),
        ],
        2,
    );
    assert_eq!(&output[..20], &[0.25; 20]);
    assert_eq!(output[20], 0.25);
    assert_eq!(output[26], 0.25 * fade(SUSTAIN_FADE_FRAMES - 6));
    assert_eq!(&output[27..47], &[-0.5; 20]);
    assert_eq!(&output[52..59], &[0.0; 7]);
    assert_eq!(&output[59..79], &[0.25; 20]);
}
#[test]
fn first_match_requires_explicit_profile_admission_and_rejects_scalar_on_from_public_slots() {
    let (ir, _) = fixture(PlayMode::Sustain);
    assert!(
        compile(&ir, &RenderConfig::new(profile()))
            .into_plan()
            .is_err()
    );
    let plan = plan(PlayMode::Sustain);
    let trigger = plan
        .resolve_parameter(SAMPLER, crate::ir::parameters::SAMPLER_TRIGGER)
        .unwrap();
    let copied = plan
        .note_magnitudes()
        .iter()
        .find(|target| target.magnitude == crate::node::NoteMagnitude::Trigger)
        .unwrap()
        .parameter;
    assert_eq!(trigger, copied);
    for slot in [trigger, copied] {
        let bad = [PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::SetParameter {
                slot,
                value: crate::quantities::ParameterValue::ONE,
            },
        )];
        assert!(matches!(
            AdmittedCompiledStream::admit(&plan, &bad),
            Err(crate::schedule::CompiledStreamError::NoteContextWrite { .. })
        ));
        let zero = [PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::SetParameter {
                slot,
                value: crate::quantities::ParameterValue::ZERO,
            },
        )];
        let _accepted = AdmittedCompiledStream::admit(&plan, &zero).unwrap();
    }
}
#[test]
fn an_exclusive_seek_cuts_a_one_shot_even_after_its_note_was_released() {
    use crate::stream::ActivationRequest;
    let plan = plan(PlayMode::OneShot);
    let events = note(&plan, 62, 0, Q);
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&profile()).unwrap();
    let before = drive(&mut scheduler, &mut renderer, &mut arbiter, 4 * Q as usize);
    assert!(before.iter().any(|sample| *sample == -0.5));
    let activation = control
        .plan_activation(
            &stream,
            ActivationRequest {
                at: SampleTime::new(3 * Q),
                position: PlanPosition::new(20 * Q),
                loop_interval: None,
            },
        )
        .unwrap();
    scheduler.offer(&mut renderer, activation).unwrap();
    let after = drive(&mut scheduler, &mut renderer, &mut arbiter, 4 * Q as usize);
    assert!(after[Q as usize..].iter().all(|sample| *sample == 0.0));
}

#[test]
fn live_raw_nonzero_writes_refuse_before_output_or_player_mutation() {
    use crate::render::{EventEnvelope, EventPayload, TimedEvent, TimedEvents};
    let plan = plan(PlayMode::Sustain);
    let trigger = plan
        .resolve_parameter(SAMPLER, crate::ir::parameters::SAMPLER_TRIGGER)
        .unwrap();
    let (control, mut renderer) = StreamControl::open(plan, ORIGIN).unwrap();
    let events = [TimedEvent::new(
        EventEnvelope::new(
            control.epoch(),
            SampleTime::ZERO,
            crate::time::TimeSource::Hardware,
        ),
        EventPayload::SetParameter {
            slot: trigger,
            value: crate::quantities::ParameterValue::ONE,
        },
    )];
    let before = renderer.node_states().to_vec();
    let mut output = [0.125; 2 * QUANTUM_FRAMES as usize];
    let block = AudioBlockMut::new(
        &mut output,
        2 * QUANTUM_FRAMES as usize,
        ChannelLayout::Mono,
    )
    .unwrap();
    let result = renderer.render_observed(block, TimedEvents::new(&events), None);
    assert!(matches!(
        result,
        Err(crate::diagnostics::RenderError::NoteContextWrite { .. })
    ));
    assert_eq!(output, [0.125; 2 * QUANTUM_FRAMES as usize]);
    assert_eq!(renderer.node_states(), before);
}

#[cfg(feature = "simulated-ingress")]
#[test]
fn actual_live_ingress_selects_the_second_pcm_without_per_note_allocation() {
    use crate::{identity::ProducerId, ingress::PerformanceIngress};
    let (ir, host) = fixture_input(
        PlayMode::Sustain,
        NoteProducerDeclaration {
            compiled: false,
            simultaneous_notes: HeldNoteCount::measured(1),
            simultaneous_holds: EventCount::measured(1),
        },
    );
    let plan = compile(&ir, &RenderConfig::new(host)).into_plan().unwrap();
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
    let empty = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &empty).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&host).unwrap();
    let mut ingress =
        PerformanceIngress::prepare(&host, &plan, ProducerId::new(0), &renderer).unwrap();
    let first = control
        .offer_note_on(
            &mut ingress,
            SampleTime::ZERO,
            slot,
            key(60),
            Velocity::FULL,
        )
        .unwrap();
    control
        .offer_note_off(&mut ingress, SampleTime::new(20), first)
        .unwrap();
    let mut before = [0.0; 4 * QUANTUM_FRAMES as usize];
    let block = AudioBlockMut::new(
        &mut before,
        4 * QUANTUM_FRAMES as usize,
        ChannelLayout::Mono,
    )
    .unwrap();
    let count = crate::tests::render_allocation::count_allocs(|| {
        scheduler
            .render_with_ingress(&mut renderer, &mut arbiter, Some(&mut ingress), block)
            .unwrap()
    });
    assert_eq!(count, 0);
    assert_eq!(before[Q as usize], 0.25);
    let second = control
        .offer_note_on(
            &mut ingress,
            SampleTime::new(3 * Q + 7),
            slot,
            key(62),
            Velocity::FULL,
        )
        .unwrap();
    control
        .offer_note_off(&mut ingress, SampleTime::new(4 * Q + 7), second)
        .unwrap();
    let mut after = [0.0; 2 * QUANTUM_FRAMES as usize];
    let block =
        AudioBlockMut::new(&mut after, 2 * QUANTUM_FRAMES as usize, ChannelLayout::Mono).unwrap();
    let count = crate::tests::render_allocation::count_allocs(|| {
        scheduler
            .render_with_ingress(&mut renderer, &mut arbiter, Some(&mut ingress), block)
            .unwrap()
    });
    assert_eq!(count, 0);
    assert_eq!(after[Q as usize + 7], -0.5);
    assert_eq!(after[Q as usize + 8], -0.5 * fade(SUSTAIN_FADE_FRAMES - 1));
}

#[test]
fn selected_roots_node_and_zone_fine_tuning_and_fixed_pitch_reach_the_actual_player() {
    use crate::{quantities::Cents, sample::PitchTracking};
    let tuning = nineteen_tet();
    let frames = mono_frames();
    let map = SampleMap::first_match(vec![
        zone(SampleRef::new(0), None)
            .selected_by_keys(KeyRange::new(key(60), key(61)).unwrap())
            .tuned_by(Cents::new(-75.0).unwrap()),
        SampleZone::new(SampleRef::new(0), key(65), region(3, 3_000))
            .selected_by_keys(KeyRange::new(key(62), key(64)).unwrap())
            .tuned_by(Cents::new(50.0).unwrap()),
    ]);
    let required = SelectionRequirements::for_map(&map).unwrap();
    let host = profile().with_sampler_selection(
        SelectionLimits::new(
            required.zones(),
            required.work(),
            required.scratch(),
            required.prepared_map_bytes().unwrap(),
        )
        .unwrap(),
    );
    for tracking in [PitchTracking::Follow, PitchTracking::Fixed] {
        let ir = voice_wired(
            vec![mono_sample()],
            map.clone(),
            Authored {
                pitch_tracking: tracking,
                fine_tune: Cents::new(25.0).unwrap(),
                ..PLAIN
            },
            true,
            tuning.clone(),
        );
        let plan = compile(&ir, &RenderConfig::new(host)).into_plan().unwrap();
        let output = render(
            &plan,
            &[note(&plan, 60, 0, Q), note(&plan, 62, 2 * Q, 4 * Q)],
            6,
        );
        for (start, key_value, root, fine, region_start, region_end) in [
            (0, 60, 60, -50.0, 0, FRAMES),
            (2 * Q as usize, 62, 65, 75.0, 3, 3_000),
        ] {
            let factor = 2.0_f64.powf(fine / 1_200.0);
            let rate = match tracking {
                PitchTracking::Follow => {
                    f64::from(tuning.frequency_of(key(key_value)).as_f32())
                        / f64::from(tuning.frequency_of(key(root)).as_f32())
                        * factor
                }
                PitchTracking::Fixed => factor,
            };
            let mut position = region_start as f64;
            for frame in 0..Q as usize {
                assert_eq!(
                    output[start + frame],
                    v1_read(&frames, 1, region_end, None, position),
                    "{tracking:?}, selected key {key_value}, frame {frame}"
                );
                position += rate;
            }
        }
    }
}

#[test]
fn selected_map_budget_includes_resolved_zones_and_header_and_not_pcm_twice() {
    let (ir, host) = fixture(PlayMode::Sustain);
    let outcome = compile(&ir, &RenderConfig::new(host));
    let reported = outcome
        .report()
        .row(crate::report::ResourceField::SamplerSelectionPreparedBytes)
        .unwrap()
        .requested();
    let plan = outcome.into_plan().unwrap();
    let retained: u64 = plan
        .prepared_sampler_maps()
        .iter()
        .map(|map| map.retained_bytes().get())
        .sum();
    assert_eq!(
        reported,
        crate::report::ResourceAmount::Bytes(crate::quantities::PreparedBytes::measured(retained))
    );
    let pcm: u64 = plan
        .prepared_samples()
        .iter()
        .map(PreparedSample::prepared_bytes)
        .sum();
    assert_eq!(
        ir.sample_bytes() + ir.sampler_map_bytes().get(),
        pcm + retained
    );
}

#[test]
fn actual_compiled_selection_preserves_float_endpoints_first_priority_and_signed_zero() {
    let middle = Velocity::new(0.5).unwrap();
    let just_above = Velocity::new(f32::from_bits(0.5_f32.to_bits() + 1)).unwrap();
    let map = SampleMap::first_match(vec![
        zone(SampleRef::new(0), None)
            .selected_by_keys(KeyRange::new(key(60), key(61)).unwrap())
            .selected_by_velocities(
                VelocityRange::new(Velocity::new(-0.0).unwrap(), middle).unwrap(),
            ),
        zone(SampleRef::new(1), None)
            .selected_by_keys(KeyRange::new(key(60), key(64)).unwrap())
            .selected_by_velocities(
                VelocityRange::new(Velocity::new(0.25).unwrap(), Velocity::FULL).unwrap(),
            ),
    ]);
    let required = SelectionRequirements::for_map(&map).unwrap();
    let host = profile().with_sampler_selection(
        SelectionLimits::new(
            required.zones(),
            required.work(),
            required.scratch(),
            required.prepared_map_bytes().unwrap(),
        )
        .unwrap(),
    );
    let samples = [0.25, -0.5].map(|value| {
        PreparedSample::prepare(
            vec![value; FRAMES],
            ChannelLayout::Mono,
            SampleRate::new(48_000.0).unwrap(),
        )
        .unwrap()
    });
    let ir = voice_direct(
        samples.into(),
        map,
        Authored {
            velocity_sensitivity: NormalizedValue::ZERO,
            ..PLAIN
        },
    );
    let plan = compile(&ir, &RenderConfig::new(host)).into_plan().unwrap();
    let cases = [
        (60, Velocity::new(-0.0).unwrap(), 0.25),
        (61, middle, 0.25),
        (60, just_above, -0.5),
        (64, Velocity::FULL, -0.5),
        (65, Velocity::FULL, 0.0),
    ];
    let notes: Vec<_> = cases
        .iter()
        .enumerate()
        .map(|(index, (key, velocity, _))| {
            struck(
                &plan,
                *key,
                *velocity,
                u64::try_from(index).unwrap() * 16,
                8,
            )
        })
        .collect();
    let (output, misses) = render_reporting(&plan, &notes, 3);
    for (index, (_, _, value)) in cases.iter().enumerate() {
        assert_eq!(&output[index * 16..index * 16 + 8], &[*value; 8]);
    }
    assert_eq!(misses, 1);
}

#[test]
fn foreign_or_unknown_timed_context_silences_remainder_and_keeps_prior_valid_state() {
    use crate::{
        node::kernels::{
            InputBuffer, MAX_INPUTS, NodeIo, NodeState, PreparedNode, SAMPLER_PITCH,
            SAMPLER_TRIGGER, SAMPLER_VELOCITY, TimedControl, sampler,
        },
        quantities::ParameterValue,
        sample::prepared::{SamplerContext, SamplerMapSlot},
        time::QuantumOffset,
    };
    let plan = plan(PlayMode::OneShot);
    let other = self::plan(PlayMode::OneShot);
    let magnitude = plan
        .note_magnitudes()
        .iter()
        .find(|target| target.magnitude == crate::node::NoteMagnitude::Trigger)
        .unwrap();
    let prepared = &plan.prepared_nodes()[magnitude.prepared.slot().index()];
    let PreparedNode::Sampler { map, .. } = *prepared else {
        panic!("sampler record")
    };
    let selected = plan
        .sampler_map_resources()
        .select_context(map, key(62), Velocity::FULL)
        .unwrap();
    let foreign = other
        .sampler_map_resources()
        .select_context(SamplerMapSlot::new(other.id(), 0), key(62), Velocity::FULL)
        .unwrap();
    let controls = [
        TimedControl::sampler(QuantumOffset::ZERO, selected),
        TimedControl::parameter(
            QuantumOffset::ZERO,
            SAMPLER_PITCH,
            ParameterValue::from_frequency(twelve_tet().frequency_of(key(62))),
        ),
        TimedControl::parameter(QuantumOffset::ZERO, SAMPLER_VELOCITY, ParameterValue::ONE),
        TimedControl::parameter(QuantumOffset::ZERO, SAMPLER_TRIGGER, ParameterValue::ONE),
    ];
    let ramps = [1.0; 2 * QUANTUM_FRAMES as usize];
    let run = |state: &mut NodeState, output: &mut [f32], controls: &[TimedControl]| {
        let mut io = NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            sampler_maps: plan.sampler_map_resources(),
            out: output,
            channels: ChannelLayout::Mono,
            inputs: [InputBuffer::Unpatched; MAX_INPUTS],
            timeline: crate::time::QuantumTimeline::linear(None),
            controls,
            ramps: &ramps,
            samples: plan.prepared_samples(),
            scripts: crate::script::ScriptResources::default(),
            history: &mut [],
        };
        sampler(prepared, state, &mut io);
    };
    let mut expected = NodeState::initial(prepared);
    let mut prefix = [0.0; 3];
    run(&mut expected, &mut prefix, &controls);
    assert_eq!(prefix, [-0.5; 3]);
    for invalid in [
        foreign,
        SamplerContext::cut(SamplerMapSlot::new(plan.id(), usize::MAX)),
    ] {
        let mut timed = controls.to_vec();
        timed.push(TimedControl::sampler(
            QuantumOffset::new(3).unwrap(),
            invalid,
        ));
        let mut actual = NodeState::initial(prepared);
        let mut output = [0.125; QUANTUM_FRAMES as usize];
        let allocations =
            crate::tests::render_allocation::count_allocs(|| run(&mut actual, &mut output, &timed));
        assert_eq!(allocations, 0);
        assert_eq!(&output[..3], &prefix);
        assert!(output[3..].iter().all(|sample| *sample == 0.0));
        assert_eq!(
            actual, expected,
            "invalid context must retain all prior valid actions and frames"
        );
    }
}

#[test]
fn polyphonic_selected_zones_release_and_miss_independently_at_their_own_frames() {
    let (ir, host) = fixture_input(
        PlayMode::Sustain,
        NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(2),
            simultaneous_holds: EventCount::NONE,
        },
    );
    let plan = compile(&ir, &RenderConfig::new(host)).into_plan().unwrap();
    let (output, misses) = render_reporting(
        &plan,
        &[
            note(&plan, 60, 0, 40),
            note(&plan, 62, 8, 12),
            note(&plan, 65, 27, 8),
        ],
        2,
    );
    assert_eq!(&output[..8], &[0.25; 8]);
    assert_eq!(&output[8..20], &[-0.25; 12]);
    for frame in 20..27 {
        assert_eq!(
            output[frame],
            0.25 - 0.5 * fade(SUSTAIN_FADE_FRAMES - (frame - 20) as u32)
        );
    }
    assert_eq!(
        &output[27..40],
        &[0.25; 13],
        "a miss on the reused second instance must leave the first instance sounding"
    );
    assert_eq!(misses, 1);
}

#[test]
fn stealing_a_nonzero_selected_zone_resets_only_the_taken_player_and_old_release_cannot_end_its_successor()
 {
    let (ir, host) = fixture_with_stealing(
        PlayMode::Sustain,
        NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(1),
            simultaneous_holds: EventCount::NONE,
        },
        StealingPolicy::Oldest {
            fade: FrameCount::ZERO,
        },
    );
    let plan = compile(&ir, &RenderConfig::new(host)).into_plan().unwrap();
    let (output, misses) = render_reporting(
        &plan,
        &[
            note(&plan, 62, 0, 80),
            note(&plan, 60, 12, 8),
            note(&plan, 65, 27, 8),
            note(&plan, 63, 37, 90),
        ],
        3,
    );
    assert_eq!(&output[..12], &[-0.5; 12]);
    assert_eq!(&output[12..20], &[0.25; 8]);
    assert_eq!(&output[27..37], &[0.0; 10]);
    assert_eq!(
        &output[37..127],
        &[-0.5; 90],
        "the displaced key's old release must not stop the selected successor"
    );
    assert_eq!(misses, 1);
}
