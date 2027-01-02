use super::*;
use crate::dsp::NoiseState;
use crate::inserts::ConvolverDecay;
use crate::quantities::{Milliseconds, NormalizedValue};
#[test]
fn partitioned_stereo_impulses_follow_direct_ir_samples_and_linked_stereo_rms() {
    for dynamic in [0.0, 1.0] {
        for rate in [SampleRate::CD_QUALITY, SampleRate::DVD_QUALITY] {
            let settings = ConvolverSettings {
                source: crate::inserts::ConvolverSource::Generated(ImpulseResponse::Room),
                decay: ConvolverDecay::new(0.15).unwrap(),
                mix: NormalizedValue::MAX,
                pre_delay: Milliseconds::new(0.0).unwrap(),
                brightness: NormalizedValue::MAX,
                dynamic: NormalizedValue::new(dynamic).unwrap(),
            };
            let layout = Layout::new(settings, rate);
            let mut ir = vec![0.0; layout.bank_samples()];
            let mut history = vec![0.0; 2 * layout.frames()];
            assert!(initialize(settings, rate, layout, &[], &mut ir));
            let mut state = State::default();
            let mut audio = vec![0.0; 2 * (HALF * 6)];
            audio[0] = 1.0;
            audio[1] = -0.25;
            assert_eq!(
                allocation_counter::measure(|| {
                    for chunk in audio.chunks_mut(128) {
                        process(settings, rate, layout, &mut state, &ir, &mut history, chunk);
                    }
                })
                .count_total,
                0
            );
            let mut seed = NoiseState::DEFAULT;
            for (index, frame) in audio.as_chunks::<2>().0.iter().enumerate() {
                let expected = if let Some(i) = index.checked_sub(HALF - 1) {
                    let t = i as f32 / rate.as_f32();
                    let shape = if t < 0.05 {
                        if ((t * rate.as_f32()) as u32).is_multiple_of(8) {
                            1.5
                        } else {
                            0.3
                        }
                    } else {
                        1.0
                    };
                    let medium = seed.next_bipolar() * (-5.0 * t).exp() * shape;
                    let soft = medium * (0.7 * (-2.0 * i as f32 / rate.as_f32()).exp());
                    let weight = if i < HALF {
                        (((1.0_f32 + 0.25 * 0.25) / (2 * HALF) as f32).sqrt()) / 0.33
                    } else {
                        0.0
                    };
                    if dynamic > 0.0 {
                        soft * (1.0 - weight) + medium * weight
                    } else {
                        medium
                    }
                } else {
                    0.0
                };
                assert!(
                    (frame[0] - expected).abs() < 0.00001,
                    "{index}: {} vs {expected}",
                    frame[0]
                );
                assert!((frame[1] + 0.25 * expected).abs() < 0.00001);
            }
        }
    }
}

#[test]
fn reset_after_ring_wrap_matches_a_fresh_stream_with_pre_delay_and_filtering() {
    let settings = ConvolverSettings {
        source: crate::inserts::ConvolverSource::Generated(ImpulseResponse::Room),
        decay: ConvolverDecay::MIN,
        mix: NormalizedValue::MAX,
        dynamic: NormalizedValue::MAX,
        brightness: NormalizedValue::new(0.4).unwrap(),
        pre_delay: Milliseconds::new(3.0).unwrap(),
    };
    let rate = SampleRate::DVD_QUALITY;
    let layout = Layout::new(settings, rate);
    let mut ir = vec![0.0; layout.bank_samples()];
    let mut history = vec![0.0; 2 * layout.frames()];
    assert!(initialize(settings, rate, layout, &[], &mut ir));
    let mut fresh = history.clone();
    let mut state = State::default();
    let mut block = [0.8; 128];
    for _ in 0..100 {
        block.fill(0.8);
        process(
            settings,
            rate,
            layout,
            &mut state,
            &ir,
            &mut history,
            &mut block,
        );
    }
    state = State::default();
    let mut new_state = State::default();
    for i in 0..120 {
        block.fill(if i % 7 == 0 { 0.7 } else { -0.15 });
        let mut expected = block;
        process(
            settings,
            rate,
            layout,
            &mut state,
            &ir,
            &mut history,
            &mut block,
        );
        process(
            settings,
            rate,
            layout,
            &mut new_state,
            &ir,
            &mut fresh,
            &mut expected,
        );
        assert_eq!(block, expected);
    }
}

#[test]
#[ignore = "manual worst-case callback timing on the current machine"]
fn hall_dynamic_quantum_timing() {
    let settings = ConvolverSettings {
        source: crate::inserts::ConvolverSource::Generated(ImpulseResponse::Hall),
        decay: ConvolverDecay::FULL,
        mix: NormalizedValue::MAX,
        pre_delay: Milliseconds::new(0.0).unwrap(),
        brightness: NormalizedValue::MAX,
        dynamic: NormalizedValue::MAX,
    };
    let rate = SampleRate::DVD_QUALITY;
    let layout = Layout::new(settings, rate);
    let mut ir = vec![0.0; layout.bank_samples()];
    let mut history = vec![0.0; 2 * layout.frames()];
    assert!(initialize(settings, rate, layout, &[], &mut ir));
    let mut state = State::default();
    let mut durations = Vec::with_capacity(4096);
    let mut frame = [0.0; 128];
    for i in 0..6144 {
        frame.fill(if i % 2 == 0 { 0.35 } else { -0.25 });
        let start = std::time::Instant::now();
        process(
            settings,
            rate,
            layout,
            &mut state,
            &ir,
            &mut history,
            std::hint::black_box(&mut frame),
        );
        let elapsed = start.elapsed();
        if i >= 2048 {
            durations.push(elapsed);
        }
    }
    durations.sort();
    eprintln!(
        "Convolver Hall, dynamic, stereo 48 kHz, 64 frames: median {:?}, p99 {:?}, maximum {:?}",
        durations[2048], durations[4055], durations[4095]
    );
}
