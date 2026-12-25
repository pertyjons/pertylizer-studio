use super::*;
use crate::{
    quantities::SampleRate,
    recording::pcm::{PcmCaptureStatus, tests::*},
    tempo::{Bpm, MusicalTick, TempoChange},
    time::{FrameDelta, PlanPosition},
};
fn interval(end: u64) -> ProjectionInterval {
    ProjectionInterval::new(MusicalTick::ZERO, MusicalTick::new(end)).unwrap()
}
fn tempo(rate: f32) -> TempoMap {
    TempoMap::new(
        Bpm::new(120.0).unwrap(),
        &[],
        SampleRate::new(rate).unwrap(),
    )
    .unwrap()
}
fn input() -> PcmProjectionInput {
    PcmProjectionInput::new(tempo(48_000.0), interval(20))
}

#[test]
fn retained_step_ramp_projection_matches_every_original_frame_under_render_partitions() {
    for partition in [1, 37, 64, 512] {
        let (mut control, mut audio) = setup();
        let mut req = request();
        req.end = SampleTime::new(399);
        let mut map = TempoMap::new(
            Bpm::new(120.0).unwrap(),
            &[
                TempoChange::step(MusicalTick::new(4), Bpm::new(60.0).unwrap()),
                TempoChange::ramp(MusicalTick::new(7), Bpm::new(60.0).unwrap()),
                TempoChange::step(MusicalTick::new(13), Bpm::new(180.0).unwrap()),
            ],
            req.format.rate,
        )
        .unwrap();
        let oracle = (0..=20)
            .map(|n| {
                let tick = MusicalTick::new(n);
                (tick, map.position_of(tick).unwrap())
            })
            .collect::<Vec<_>>();
        let data = original();
        let capture = control
            .prepare_projected_pcm_capture(
                req,
                &data,
                PcmProjectionInput::new(map.clone(), interval(20)),
                limits(1_000_000, 1024),
            )
            .unwrap();
        assert!(matches!(
            capture.projection(),
            Err(PcmCaptureError::Incomplete)
        ));
        attach(&mut audio, capture);
        play(&mut control, &mut audio, SampleTime::ZERO);
        // Replacing a caller's map cannot change the cold-owned capture context.
        map = tempo(48_000.0);
        assert_ne!(map.position_of(MusicalTick::new(10)).unwrap(), oracle[10].1);
        let mut remaining = 512;
        while remaining != 0 {
            let n = remaining.min(partition);
            let _output = render(&mut audio, n);
            remaining -= n;
        }
        let capture = audio.pcm_capture().unwrap();
        let mut checked = false;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                let view = capture.projection().unwrap();
                for frame in req.start.as_u64()..=req.end.as_u64() {
                    let expected = oracle
                        .iter()
                        .min_by_key(|(tick, position)| {
                            (position.as_u64().abs_diff(frame), tick.as_u64())
                        })
                        .unwrap();
                    let actual = view.project(SampleTime::new(frame)).unwrap();
                    assert_eq!(actual.nominal(), SampleTime::new(frame));
                    assert_eq!(actual.projected().tick(), expected.0);
                    assert_eq!(
                        actual.projected().error(),
                        expected.1.difference(PlanPosition::new(frame)).unwrap()
                    );
                }
                assert_eq!(view.start(), view.project(req.start).unwrap());
                assert_eq!(view.end(), view.project(req.end).unwrap());
                assert_eq!(
                    view.tempo().position_of(MusicalTick::new(10)).unwrap(),
                    oracle[10].1
                );
                checked = true;
            }),
            0
        );
        assert!(checked);
        let view = capture.projection().unwrap();
        assert_eq!(
            view.samples()
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            data[32..772]
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn nonzero_play_anchor_preserves_original_endpoints_and_signed_residuals() {
    let (mut control, mut audio) = setup();
    let mut req = request();
    req.source_at = SampleTime::new(128);
    req.start = SampleTime::new(129);
    req.end = SampleTime::new(277);
    req.anchor = StreamAnchor::new(SampleTime::new(128), PlanPosition::ZERO);
    let capture = control
        .prepare_projected_pcm_capture(req, &original(), input(), limits(1_000_000, 1024))
        .unwrap();
    attach(&mut audio, capture);
    play(&mut control, &mut audio, SampleTime::new(128));
    let _output = render(&mut audio, 512);
    let view = audio.pcm_capture().unwrap().projection().unwrap();
    assert_eq!(view.anchor(), req.anchor);
    assert_eq!(view.start().nominal(), req.start);
    assert_eq!(view.end().nominal(), req.end);
    assert_eq!(view.start().projected().tick(), MusicalTick::ZERO);
    assert_eq!(view.start().projected().error(), FrameDelta::new(-1));
    assert_eq!(view.end().projected().tick(), MusicalTick::new(6));
    assert_eq!(view.end().projected().error(), FrameDelta::new(1));
    assert_eq!(view.samples().len(), 296);
    assert!(matches!(
        view.project(SampleTime::new(128)),
        Err(PcmCaptureError::Projection(
            FrameProjectionError::OutsideMapping { .. }
        ))
    ));
}

#[test]
fn projection_does_not_invent_tick_duration_or_truncate_original_pcm() {
    let (mut control, mut audio) = setup();
    let mut req = request();
    req.start = SampleTime::new(20);
    req.end = SampleTime::new(21);
    let capture = control
        .prepare_projected_pcm_capture(req, &original(), input(), limits(1_000_000, 1024))
        .unwrap();
    attach(&mut audio, capture);
    play(&mut control, &mut audio, SampleTime::ZERO);
    let _output = render(&mut audio, 128);
    let view = audio.pcm_capture().unwrap().projection().unwrap();
    assert_eq!(
        view.start().projected().tick(),
        view.end().projected().tick()
    );
    assert_eq!(view.samples().len(), 2);
    assert_eq!(view.start().nominal(), req.start);
    assert_eq!(view.end().nominal(), req.end);
}

#[test]
fn map_table_and_raw_storage_share_the_aggregate_byte_grant_until_owner_drop() {
    let (mut control, _) = setup();
    let req = request();
    let data = original();
    let raw = control
        .prepare_pcm_capture(req, &data, limits(1_000_000, 1024))
        .unwrap();
    let raw_bytes = raw.bytes_reserved().get();
    drop(raw);
    let mapped = control
        .prepare_projected_pcm_capture(req, &data, input(), limits(1_000_000, 1024))
        .unwrap();
    assert!(mapped.bytes_reserved().get() > raw_bytes);
    let exact = control.pcm_capture_usage().unwrap().unwrap().bytes.get();
    drop(mapped);
    let mapped = control
        .prepare_projected_pcm_capture(req, &data, input(), limits(exact, 1024))
        .unwrap();
    drop(mapped);
    let before = control.pcm_capture_usage().unwrap().unwrap();
    assert!(matches!(
        control.prepare_projected_pcm_capture(req, &data, input(), limits(exact - 1, 1024)),
        Err(PcmCaptureError::Storage(
            super::super::CaptureError::ByteBudget { .. }
        ))
    ));
    assert_eq!(control.pcm_capture_usage().unwrap().unwrap(), before);
}

#[test]
fn wrong_rate_excess_ticks_and_outside_table_refuse_without_new_entitlement() {
    let (mut control, _) = setup();
    let req = request();
    let data = original();
    let existing = control
        .prepare_pcm_capture(req, &data, limits(1_000_000, 1024))
        .unwrap();
    let before = control.pcm_capture_usage().unwrap().unwrap();
    assert!(matches!(
        control.prepare_projected_pcm_capture(
            req,
            &data,
            PcmProjectionInput::new(tempo(44_100.0), interval(20)),
            limits(1_000_000, 1024)
        ),
        Err(PcmCaptureError::ProjectionRate)
    ));
    assert!(matches!(
        control.prepare_projected_pcm_capture(
            req,
            &data,
            PcmProjectionInput::new(tempo(48_000.0), interval(2000)),
            limits(1_000_000, 1024)
        ),
        Err(PcmCaptureError::Projection(
            FrameProjectionError::TickBudget { .. }
        ))
    ));
    assert!(matches!(
        control.prepare_projected_pcm_capture(
            req,
            &data,
            PcmProjectionInput::new(tempo(48_000.0), interval(1)),
            limits(1_000_000, 1024)
        ),
        Err(PcmCaptureError::Projection(
            FrameProjectionError::OutsideTable { .. }
        ))
    ));
    assert_eq!(control.pcm_capture_usage().unwrap().unwrap(), before);
    drop(existing);
}

#[test]
fn raw_complete_capture_has_no_invented_projection() {
    let (mut control, mut audio) = setup();
    let capture = control
        .prepare_pcm_capture(request(), &original(), limits(1_000_000, 1024))
        .unwrap();
    attach(&mut audio, capture);
    play(&mut control, &mut audio, SampleTime::ZERO);
    let _output = render(&mut audio, 512);
    assert_eq!(
        audio.pcm_capture().unwrap().status(),
        PcmCaptureStatus::Complete
    );
    assert!(matches!(
        audio.pcm_capture().unwrap().projection(),
        Err(PcmCaptureError::MissingProjection)
    ));
}
