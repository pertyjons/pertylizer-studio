use super::*;
use crate::{
    node::kernels::{
        self, InputBuffer, MAX_INPUTS, NodeIo, NodeState, PreparedNode, SAMPLER_PITCH,
        SAMPLER_TRIGGER, TimedControl,
    },
    quantities::{Cents, ChannelLayout, NormalizedValue, ParameterValue, SampleRate},
    sample::{PreparedSample, SampleFrame, SampleRef, SamplerPlayMode},
    time::{QUANTUM_FRAMES, QuantumOffset, QuantumTimeline},
    tuning::PreparedTuning,
};

struct PitchFixture {
    owner: PlanId,
    map: SamplerMapSlot,
    prepared: PreparedNode,
    maps: [PreparedSamplerMap; 1],
    samples: [PreparedSample; 2],
    pcm: [Vec<f32>; 2],
    roots: [Hertz; 2],
}

fn fixture() -> PitchFixture {
    let owner = crate::plan::issue_plan_id().unwrap();
    let tuning =
        PreparedTuning::prepare(&crate::tuning::TuningTable::equal_temperament_19()).unwrap();
    let keys = [MidiNote::new(60).unwrap(), MidiNote::new(72).unwrap()];
    let roots = keys.map(|key| tuning.frequency_of(key));
    let bounds =
        PlaybackRegion::new(SampleFrame::new(0), SampleFrame::new(4 * QUANTUM_FRAMES)).unwrap();
    let zones = [
        SampleZone::new(SampleRef::new(0), keys[0], bounds),
        SampleZone::new(SampleRef::new(1), keys[1], bounds).tuned_by(Cents::new(1_200.0).unwrap()),
    ];
    let maps = [PreparedSamplerMap::from_zones(
        zones
            .iter()
            .enumerate()
            .map(|(index, zone)| {
                PreparedSamplerZone::prepare(SampleSlot::new(owner, index), zone, roots[index])
            })
            .collect(),
    )];
    let map = SamplerMapSlot::new(owner, 0);
    let prepared = PreparedNode::Sampler {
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
    };
    let pcm = [
        (0..4 * QUANTUM_FRAMES)
            .map(|n| n as f32 / 1_024.0)
            .collect::<Vec<_>>(),
        (0..4 * QUANTUM_FRAMES)
            .map(|n| n as f32 / 512.0 - 1.0)
            .collect(),
    ];
    let samples = pcm.clone().map(|frames| {
        PreparedSample::prepare(
            frames,
            ChannelLayout::Mono,
            SampleRate::new(48_000.0).unwrap(),
        )
        .unwrap()
    });
    PitchFixture {
        owner,
        map,
        prepared,
        maps,
        samples,
        pcm,
        roots,
    }
}

fn run(
    fixture: &PitchFixture,
    state: &mut NodeState,
    controls: &[TimedControl],
) -> [f32; QUANTUM_FRAMES as usize] {
    let mut output = [0.0; QUANTUM_FRAMES as usize];
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        kernels::sampler(
            &fixture.prepared,
            state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: &mut output,
                channels: ChannelLayout::Mono,
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                timeline: QuantumTimeline::linear(None),
                controls,
                slots: &[],
                samples: &fixture.samples,
                sampler_maps: SamplerMapResources::new(fixture.owner, &fixture.maps),
                scripts: Default::default(),
                history: &mut [],
                table: &[],
            },
        );
    });
    assert_eq!(allocations, 0);
    output
}

#[test]
fn rebinding_a_zone_rederives_rate_from_effective_pitch_without_another_pitch_write() {
    let fixture = fixture();
    let pitch = fixture.roots[0];
    let resources = SamplerMapResources::new(fixture.owner, &fixture.maps);
    let controls = [
        TimedControl::parameter(
            QuantumOffset::ZERO,
            SAMPLER_PITCH,
            ParameterValue::from_frequency(pitch),
        ),
        TimedControl::parameter(QuantumOffset::ZERO, SAMPLER_TRIGGER, ParameterValue::ONE),
    ];
    let mut state = NodeState::initial(&fixture.prepared);
    let mut position = 0.0_f64;
    for (quantum, selected) in [0, 1, 0].into_iter().enumerate() {
        let cursor = resources
            .cursor_for_zone(fixture.map, &fixture.maps[0].zones()[selected])
            .unwrap();
        let NodeState::Sampler {
            cursor: current, ..
        } = &mut state
        else {
            panic!("sampler state");
        };
        *current = cursor;
        let output = run(
            &fixture,
            &mut state,
            if quantum == 0 { &controls } else { &[] },
        );
        let rate = f64::from(pitch.as_f32()) / f64::from(fixture.roots[selected].as_f32())
            * if selected == 0 { 1.0 } else { 2.0 };
        for (frame, actual) in output.into_iter().enumerate() {
            let whole = position.floor() as usize;
            let fraction = (position - position.floor()) as f32;
            let frames = &fixture.pcm[selected];
            let expected = frames[whole] + (frames[whole + 1] - frames[whole]) * fraction;
            assert_eq!(
                actual, expected,
                "quantum {quantum}, zone {selected}, frame {frame}"
            );
            position += rate;
        }
        let NodeState::Sampler {
            position: actual,
            rate: actual_rate,
            ..
        } = state
        else {
            panic!("sampler state");
        };
        assert_eq!(actual, position);
        assert_eq!(actual_rate, rate);
    }
}

#[test]
fn only_reset_clears_the_effective_pitch_and_its_derived_rate() {
    let fixture = fixture();
    let mut state = NodeState::initial(&fixture.prepared);
    assert_eq!(
        state.control_value(SAMPLER_PITCH),
        Some(ParameterValue::ZERO)
    );
    let pitch = fixture.roots[1];
    let pitch_write = [TimedControl::parameter(
        QuantumOffset::new(7).unwrap(),
        SAMPLER_PITCH,
        ParameterValue::from_frequency(pitch),
    )];
    assert_eq!(
        run(&fixture, &mut state, &pitch_write),
        [0.0; QUANTUM_FRAMES as usize]
    );
    for controls in [
        &[][..],
        &[TimedControl::parameter(
            QuantumOffset::new(3).unwrap(),
            SAMPLER_TRIGGER,
            ParameterValue::ONE,
        )][..],
        &[TimedControl::parameter(
            QuantumOffset::new(5).unwrap(),
            SAMPLER_TRIGGER,
            ParameterValue::ZERO,
        )][..],
    ] {
        let _ = run(&fixture, &mut state, controls);
        assert_eq!(
            state.control_value(SAMPLER_PITCH),
            Some(ParameterValue::from_frequency(pitch))
        );
    }
    let reset = [TimedControl::parameter(
        QuantumOffset::new(11).unwrap(),
        kernels::ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    let output = run(&fixture, &mut state, &reset);
    assert!(output[..11].iter().any(|value| *value != 0.0));
    assert_eq!(output[11..], [0.0; QUANTUM_FRAMES as usize - 11]);
    let NodeState::Sampler {
        pitch,
        position,
        rate,
        held,
        ..
    } = state
    else {
        panic!("sampler state");
    };
    assert_eq!(pitch, Hertz::ZERO);
    assert_eq!(position, 0.0);
    assert_eq!(rate, 0.0);
    assert!(!held);
    assert_eq!(
        run(&fixture, &mut state, &[]),
        [0.0; QUANTUM_FRAMES as usize]
    );
    assert_eq!(
        state.control_value(SAMPLER_PITCH),
        Some(ParameterValue::ZERO)
    );
}
