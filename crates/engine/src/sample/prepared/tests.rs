use super::*;
use crate::{
    node::kernels::{
        self, InputBuffer, MAX_INPUTS, NodeIo, NodeState, Playback, PreparedNode, SAMPLER_PITCH,
        SAMPLER_TRIGGER, TimedControl,
    },
    quantities::{ChannelLayout, NormalizedValue, ParameterValue, SampleRate, Velocity},
    sample::{PreparedSample, SampleFrame, SampleRef, SamplerPlayMode},
    time::{QUANTUM_FRAMES, QuantumOffset, QuantumTimeline},
};

fn owner() -> PlanId {
    crate::plan::issue_plan_id().expect("an issued owner")
}
fn authored() -> SampleZone {
    SampleZone::new(
        SampleRef::new(0),
        MidiNote::new(60).unwrap(),
        PlaybackRegion::new(SampleFrame::new(0), SampleFrame::new(2 * QUANTUM_FRAMES)).unwrap(),
    )
}
fn zone(plan: PlanId, sample: usize) -> PreparedSamplerZone {
    PreparedSamplerZone::prepare(
        SampleSlot::new(plan, sample),
        &authored(),
        Hertz::new(440.0).unwrap(),
    )
}
fn prepared(map: SamplerMapSlot) -> PreparedNode {
    PreparedNode::Sampler {
        direction: crate::sample::PlayDirection::Forward,
        pitch_tracking: crate::sample::PitchTracking::Follow,
        map,
        settings: crate::sample::SamplerSettings {
            level: crate::quantities::Gain::UNITY,
            velocity_sensitivity: NormalizedValue::FULL,
            start_offset: NormalizedValue::ZERO,
            fine_tune: crate::quantities::PitchCents::ZERO,
        },
        play_mode: SamplerPlayMode::OneShot,
        glide: crate::voice::PreparedPitchGlide::SNAP,
    }
}
fn controls() -> [TimedControl; 2] {
    [
        TimedControl::parameter(
            QuantumOffset::ZERO,
            SAMPLER_PITCH,
            ParameterValue::from_frequency(Hertz::new(440.0).unwrap()),
        ),
        TimedControl::parameter(QuantumOffset::ZERO, SAMPLER_TRIGGER, ParameterValue::ONE),
    ]
}
fn audio(value: f32) -> PreparedSample {
    PreparedSample::prepare(
        vec![value; 2 * QUANTUM_FRAMES as usize],
        ChannelLayout::Mono,
        SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap()
}

#[test]
fn resolver_checks_plan_map_zone_and_pcm_owner_before_returning_a_zone() {
    let plan = owner();
    let foreign = owner();
    let maps = [
        PreparedSamplerMap::from_zones(vec![zone(plan, 0), zone(plan, 1)].into_boxed_slice()),
        PreparedSamplerMap::singleton(zone(plan, 0)),
    ];
    let resources = SamplerMapResources::new(plan, &maps);
    let map = SamplerMapSlot::new(plan, 0);
    let first = SamplerCursor::initial(map);
    assert_eq!(
        resources.resolve_zone(map, first),
        Some(&maps[0].zones()[0])
    );
    let second = resources.cursor_for_zone(map, &maps[0].zones()[1]).unwrap();
    assert_eq!(
        resources.resolve_zone(map, second),
        Some(&maps[0].zones()[1])
    );
    assert!(
        resources
            .cursor_for_zone(map, &maps[1].zones()[0])
            .is_none()
    );
    assert!(
        SamplerMapResources::default()
            .resolve_zone(map, first)
            .is_none()
    );
    assert!(
        SamplerMapResources::new(foreign, &maps)
            .resolve_zone(map, first)
            .is_none()
    );
    let foreign_map = SamplerMapSlot::new(foreign, 0);
    assert!(
        resources
            .resolve_zone(foreign_map, SamplerCursor::initial(foreign_map))
            .is_none()
    );
    assert!(
        resources
            .resolve_zone(SamplerMapSlot::new(plan, 1), first)
            .is_none()
    );
    let missing = SamplerMapSlot::new(plan, maps.len());
    assert!(
        resources
            .resolve_zone(missing, SamplerCursor::initial(missing))
            .is_none()
    );
    let bad_cursor = SamplerCursor {
        map,
        zone: ZoneOrdinal(maps[0].zones().len()),
    };
    assert!(resources.resolve_zone(map, bad_cursor).is_none());
    let bad_pcm = [PreparedSamplerMap::singleton(zone(foreign, 0))];
    assert!(
        SamplerMapResources::new(plan, &bad_pcm)
            .resolve_zone(map, first)
            .is_none()
    );
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        assert!(resources.resolve_zone(map, first).is_some());
        assert!(resources.resolve_zone(map, second).is_some());
        assert!(resources.resolve_zone(map, bad_cursor).is_none());
    });
    assert_eq!(allocations, 0);
}

#[test]
fn the_same_fixed_player_reads_either_zone_without_allocating() {
    let plan = owner();
    let maps = [PreparedSamplerMap::from_zones(
        vec![zone(plan, 0), zone(plan, 1)].into_boxed_slice(),
    )];
    let resources = SamplerMapResources::new(plan, &maps);
    let map = SamplerMapSlot::new(plan, 0);
    let prepared = prepared(map);
    let samples = [audio(0.25), audio(0.75)];
    let controls = controls();
    for (index, expected) in [0.25, 0.75].into_iter().enumerate() {
        let selected = resources
            .cursor_for_zone(map, &maps[0].zones()[index])
            .unwrap();
        let mut state = NodeState::initial(&prepared);
        let NodeState::Sampler { cursor, .. } = &mut state else {
            panic!("sampler state");
        };
        *cursor = selected;
        let mut output = [0.0; QUANTUM_FRAMES as usize];
        let allocations = crate::tests::render_allocation::count_allocs(|| {
            kernels::sampler(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut output,
                    channels: ChannelLayout::Mono,
                    inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                    timeline: QuantumTimeline::linear(None),
                    controls: &controls,
                    slots: &[],
                    history: &mut [],
                    table: &[],
                    samples: &samples,
                    sampler_maps: resources,
                    scripts: Default::default(),
                },
            );
        });
        assert_eq!(allocations, 0);
        assert_eq!(output, [expected; QUANTUM_FRAMES as usize]);
        let NodeState::Sampler {
            cursor, playback, ..
        } = state
        else {
            panic!("sampler state");
        };
        assert_eq!(cursor, selected);
        assert_eq!(
            playback,
            Playback::Playing,
            "reset arrives before the region ends"
        );
        let reset = [TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::ControlIndex::RESET,
            ParameterValue::ZERO,
        )];
        let allocations = crate::tests::render_allocation::count_allocs(|| {
            kernels::sampler(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut output,
                    channels: ChannelLayout::Mono,
                    inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                    timeline: QuantumTimeline::linear(None),
                    controls: &reset,
                    slots: &[],
                    history: &mut [],
                    table: &[],
                    samples: &samples,
                    sampler_maps: resources,
                    scripts: Default::default(),
                },
            );
        });
        assert_eq!(allocations, 0);
        assert_eq!(output, [0.0; QUANTUM_FRAMES as usize]);
        let NodeState::Sampler { cursor, held, .. } = state else {
            panic!("sampler state");
        };
        assert_eq!(cursor, selected);
        assert!(!held);
    }
}

#[test]
fn unavailable_resources_silence_output_without_consuming_controls_or_changing_state() {
    let plan = owner();
    let foreign = owner();
    let maps = [PreparedSamplerMap::singleton(zone(plan, 0))];
    let missing_pcm = [PreparedSamplerMap::singleton(zone(plan, 1))];
    let map = SamplerMapSlot::new(plan, 0);
    let prepared = prepared(map);
    let samples = [audio(0.25)];
    let state = NodeState::Sampler {
        descending: false,
        seam_l: 0.0,
        seam_r: 0.0,
        seam_remaining: 0.0,
        cursor: SamplerCursor::initial(map),
        pitch: Hertz::new(440.0).unwrap(),
        glide: crate::voice::PitchGlideState::default(),
        position: 3.0,
        rate: 1.0,
        velocity: Velocity::saturating(0.5),
        playback: Playback::Playing,
        fade_remaining: 4,
        held: true,
    };
    let controls = [TimedControl::parameter(
        QuantumOffset::ZERO,
        kernels::ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    let cases = [
        (SamplerMapResources::default(), &samples[..]),
        (SamplerMapResources::new(foreign, &maps), &samples[..]),
        (SamplerMapResources::new(plan, &missing_pcm), &samples[..]),
        (SamplerMapResources::new(plan, &maps), &[][..]),
    ];
    for (resources, samples) in cases {
        let mut actual = state;
        let mut output = [1.0; QUANTUM_FRAMES as usize];
        let allocations = crate::tests::render_allocation::count_allocs(|| {
            kernels::sampler(
                &prepared,
                &mut actual,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut output,
                    channels: ChannelLayout::Mono,
                    inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                    timeline: QuantumTimeline::linear(None),
                    controls: &controls,
                    slots: &[],
                    history: &mut [],
                    table: &[],
                    samples,
                    sampler_maps: resources,
                    scripts: Default::default(),
                },
            );
        });
        assert_eq!(allocations, 0);
        assert_eq!(output, [0.0; QUANTUM_FRAMES as usize]);
        assert_eq!(actual, state);
    }
    // With valid resources RESET is consumed, silences playback, and retains the cursor.
    let mut actual = state;
    let mut output = [1.0; QUANTUM_FRAMES as usize];
    kernels::sampler(
        &prepared,
        &mut actual,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut output,
            channels: ChannelLayout::Mono,
            inputs: [InputBuffer::Unpatched; MAX_INPUTS],
            timeline: QuantumTimeline::linear(None),
            controls: &controls,
            slots: &[],
            history: &mut [],
            table: &[],
            samples: &samples,
            sampler_maps: SamplerMapResources::new(plan, &maps),
            scripts: Default::default(),
        },
    );
    assert_eq!(output, [0.0; QUANTUM_FRAMES as usize]);
    assert_ne!(actual, state);
    let NodeState::Sampler {
        cursor, playback, ..
    } = actual
    else {
        panic!("sampler state");
    };
    assert_eq!(cursor, SamplerCursor::initial(map));
    assert_eq!(playback, Playback::Idle);
}

#[test]
fn additional_layout_subtracts_only_its_own_legacy_sample_address() {
    let plan = owner();
    assert_eq!(
        PreparedSamplerMap::additional_bytes(None),
        PreparedBytes::NONE
    );
    let empty = SampleMap::new(vec![]);
    assert_eq!(
        PreparedSamplerMap::additional_bytes(Some(&empty)).get(),
        (size_of::<PreparedSamplerMap>() as u64).saturating_sub(size_of::<SampleSlot>() as u64)
    );
    let authored = authored();
    for count in [1, 2] {
        let authored_map = SampleMap::new(vec![authored; count]);
        let held = PreparedSamplerMap::from_zones(vec![zone(plan, 0); count].into_boxed_slice());
        assert_eq!(
            PreparedSamplerMap::additional_bytes(Some(&authored_map)).get()
                + size_of::<SampleSlot>() as u64,
            held.retained_bytes().get()
        );
    }
}

mod context_matrix;
