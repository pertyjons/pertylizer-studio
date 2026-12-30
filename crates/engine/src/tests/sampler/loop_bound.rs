//! Reachable finite pitch extremes must not make callback work depend on loop crossings.

use super::*;
use crate::{
    ir::parameters,
    quantities::{Cents, Hertz, ParameterValue},
};

fn fixture(loop_start: u32, loop_end: u32, cents: f32) -> CompiledPlan {
    let bounds = region(0, FRAMES as u32);
    let looping = LoopRegion::new(
        SampleFrame::new(loop_start),
        SampleFrame::new(loop_end),
        bounds,
    )
    .unwrap();
    admit(&voice_direct(
        vec![mono_sample()],
        SampleMap::new(vec![
            zone(SampleRef::new(0), Some(looping)).tuned_by(Cents::new(cents).unwrap()),
        ]),
        Authored {
            play_mode: SamplerPlayMode::Loop,
            ..PLAIN
        },
    ))
}

fn pitch(plan: &CompiledPlan, at: u64, hz: f32) -> PlanEvent {
    PlanEvent::new(
        PlanPosition::new(at),
        CompiledPayload::SetParameter {
            slot: plan
                .resolve_parameter(SAMPLER, parameters::SAMPLER_PITCH)
                .unwrap(),
            value: ParameterValue::from_frequency(Hertz::new(hz).unwrap()),
        },
    )
}

#[test]
fn admitted_pitch_can_make_the_old_loop_subtraction_stop_progressing() {
    let plan = fixture(100, 250, 0.0);
    let mut events = note(&plan, 60, 0, 2 * Q);
    events.push(pitch(&plan, 1, f32::MAX));
    events.sort_by_key(|event| event.position());
    let _admitted =
        AdmittedCompiledStream::admit(&plan, &events).expect("the extreme write is admitted");
    let rate = f64::from(f32::MAX) / f64::from(twelve_tet().frequency_of(key(60)).as_f32());
    assert!(rate.is_finite() && rate > 250.0);
    assert_eq!(
        rate - 150.0,
        rate,
        "the old while loop cannot make progress"
    );
}

#[test]
fn extreme_compiled_pitch_wraps_and_recovers_without_allocating() {
    let ordinary_hz = twelve_tet().frequency_of(key(60)).as_f32();
    for (start, end, cents, fast_hz) in [
        (0, 1, 0.0, f32::MAX),
        (100, 250, -12_000.0, f32::MAX),
        (100, 250, 12_000.0, f32::MAX),
        (100, 250, 0.0, ordinary_hz * 1024.25),
    ] {
        let plan = fixture(start, end, cents);
        let mut events = note(&plan, 60, 0, 2 * Q);
        events.extend([pitch(&plan, 1, fast_hz), pitch(&plan, Q + 7, ordinary_hz)]);
        events.sort_by_key(|event| event.position());
        let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
        let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
        let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
        let mut arbiter = PublicationArbiter::prepare(&profile()).unwrap();
        let mut output = vec![0.0; 12 * Q as usize];
        for chunk in output.chunks_mut(BLOCK) {
            let count = chunk.len();
            let block = AudioBlockMut::new(chunk, count, ChannelLayout::Mono).unwrap();
            let allocations = crate::tests::render_allocation::count_allocs(|| {
                scheduler
                    .render(&mut renderer, &mut arbiter, block)
                    .unwrap();
            });
            assert_eq!(allocations, 0);
        }
        let root = f64::from(twelve_tet().frequency_of(key(60)).as_f32());
        let fine = 2.0_f64.powf(f64::from(cents) / 1_200.0);
        let mut position = 0.0;
        let frames = mono_frames();
        let span = f64::from(end - start);
        for (frame, actual) in output[Q as usize..].iter().copied().enumerate() {
            let fade_end = 2 * Q as usize + SUSTAIN_FADE_FRAMES as usize;
            let expected = if frame < fade_end {
                let read = v1_read(
                    &frames,
                    1,
                    FRAMES,
                    Some((start as usize, end as usize)),
                    position,
                );
                if frame < 2 * Q as usize {
                    read
                } else {
                    read * fade(SUSTAIN_FADE_FRAMES - (frame - 2 * Q as usize) as u32)
                }
            } else {
                0.0
            };
            assert_eq!(
                actual, expected,
                "loop {start}..{end}, cents {cents}, frame {frame}"
            );
            let rate = if (1..Q as usize + 7).contains(&frame) {
                f64::from(fast_hz) / root * fine
            } else {
                fine
            };
            position += rate;
            if position >= f64::from(end) {
                // Independent modular oracle. These spans/rates retain exact subtraction
                // below the extreme, where the remainder has no low position bits left.
                position = f64::from(start) + (position - f64::from(start)) % span;
                if position >= f64::from(end) {
                    position = f64::from(start);
                }
            }
        }
        assert_eq!(renderer.diagnostics().notes_outside_zone(), 0);
    }
}
