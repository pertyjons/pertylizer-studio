//! Project clock integration and refusals.
use super::*;

fn clock_fixture(default: f64, changes: &[(u64, f64, TempoShape)]) -> ProjectDocument {
    let (document, assets, _) = occurrence_fixture();
    let mut candidate = document.candidate();
    candidate.transport.default_tempo = TempoBpm::try_from(default).unwrap();
    candidate.transport.tempo_changes = changes
        .iter()
        .map(|&(tick, bpm, shape)| TempoChange {
            at: SongTick::new(tick),
            bpm: TempoBpm::try_from(bpm).unwrap(),
            shape,
        })
        .collect();
    candidate.validate(&assets).unwrap()
}
fn clock_point(tick: i128) -> ProjectClockPoint {
    ProjectClockPoint::at_tick(SignedSongTick::new(tick)).unwrap()
}
fn project_clock(document: &ProjectDocument) -> PreparedProjectNoteClock {
    document
        .prepare_project_note_clock(NoteClockSegmentCount::new(32))
        .unwrap()
}

#[test]
fn project_clock_constant_tempo_and_signed_half_ticks() {
    let clock = project_clock(&clock_fixture(120.0, &[]));
    assert_eq!(clock.segment_count().get(), 1);
    for (tick, seconds) in [(0, 0.0), (960, 0.5), (-960, -0.5)] {
        assert_eq!(
            clock.seconds_at(clock_point(tick)).unwrap().as_f64(),
            seconds
        );
    }
    for (point, seconds) in [
        (
            ProjectClockPoint::after_half(SignedSongTick::new(0)).unwrap(),
            1.0 / 3840.0,
        ),
        (
            ProjectClockPoint::before_half(SignedSongTick::new(0)).unwrap(),
            -1.0 / 3840.0,
        ),
    ] {
        assert_eq!(clock.seconds_at(point).unwrap().as_f64(), seconds);
        assert_eq!(clock.tempo_at(point).unwrap().as_f64(), 120.0);
    }
}

#[test]
fn project_clock_zero_override_preserves_baseline_before_zero() {
    let clock = project_clock(&clock_fixture(
        120.0,
        &[(0, 60.0, TempoShape::Step), (960, 240.0, TempoShape::Step)],
    ));
    assert_eq!(clock.segment_count().get(), 2);
    for (tick, seconds) in [(-480, -0.25), (480, 0.5), (1440, 1.125)] {
        assert_eq!(
            clock.seconds_at(clock_point(tick)).unwrap().as_f64(),
            seconds
        );
    }
    assert_eq!(clock.tempo_at(clock_point(0)).unwrap().as_f64(), 60.0);
    assert_eq!(
        clock
            .tempo_at(ProjectClockPoint::before_half(SignedSongTick::new(0)).unwrap())
            .unwrap()
            .as_f64(),
        120.0
    );
    let delayed = project_clock(&clock_fixture(120.0, &[(960, 60.0, TempoShape::Step)]));
    assert_eq!(delayed.seconds_at(clock_point(960)).unwrap().as_f64(), 0.5);
    assert_eq!(delayed.seconds_at(clock_point(1440)).unwrap().as_f64(), 1.0);
}

#[test]
fn project_clock_integrates_period_ramps_and_holds_trailing_ramps() {
    let clock = project_clock(&clock_fixture(
        120.0,
        &[
            (0, 120.0, TempoShape::LinearPeriod),
            (1920, 60.0, TempoShape::Step),
        ],
    ));
    for (tick, seconds) in [(960, 0.625), (1920, 1.5), (2400, 2.0)] {
        assert_eq!(
            clock.seconds_at(clock_point(tick)).unwrap().as_f64(),
            seconds
        );
    }
    assert_eq!(clock.tempo_at(clock_point(960)).unwrap().as_f64(), 80.0);
    let trailing = project_clock(&clock_fixture(
        120.0,
        &[(960, 60.0, TempoShape::LinearPeriod)],
    ));
    assert_eq!(
        trailing.seconds_at(clock_point(1920)).unwrap().as_f64(),
        1.5
    );
}

#[test]
fn project_clock_flat_ramps_match_steps_at_integer_and_half_ticks() {
    let ramp = project_clock(&clock_fixture(
        137.0,
        &[
            (0, 137.0, TempoShape::LinearPeriod),
            (8107, 137.0, TempoShape::Step),
        ],
    ));
    let step = project_clock(&clock_fixture(
        137.0,
        &[
            (0, 137.0, TempoShape::Step),
            (8107, 137.0, TempoShape::Step),
        ],
    ));
    for tick in (-10..10_000).step_by(37) {
        for point in [
            clock_point(tick),
            ProjectClockPoint::after_half(SignedSongTick::new(tick)).unwrap(),
        ] {
            assert_eq!(
                ramp.seconds_at(point).unwrap().as_f64().to_bits(),
                step.seconds_at(point).unwrap().as_f64().to_bits()
            );
        }
    }
}

#[test]
fn project_clock_points_refuse_inexact_coordinates_without_wrapping() {
    let bound = 1_i128 << 52;
    assert_eq!(clock_point(bound).as_ticks_f64(), 4_503_599_627_370_496.0);
    assert_eq!(clock_point(-bound).as_ticks_f64(), -4_503_599_627_370_496.0);
    for tick in [bound + 1, -bound - 1, i128::MIN, i128::MAX] {
        assert!(matches!(
            ProjectClockPoint::at_tick(SignedSongTick::new(tick)),
            Err(NoteClockError::Position { .. })
        ));
    }
    assert!(ProjectClockPoint::after_half(SignedSongTick::new(bound)).is_err());
    assert!(ProjectClockPoint::before_half(SignedSongTick::new(-bound)).is_err());
    assert_eq!(
        ProjectClockPoint::before_half(SignedSongTick::new(bound))
            .unwrap()
            .as_ticks_f64(),
        4_503_599_627_370_495.5
    );
}

#[test]
fn project_clock_refusals_preserve_authored_data() {
    let document = clock_fixture(
        120.0,
        &[
            (960, 90.0, TempoShape::Step),
            (1920, 60.0, TempoShape::Step),
        ],
    );
    let before = serde_json::to_value(document.candidate()).unwrap();
    assert_eq!(
        document.prepare_project_note_clock(NoteClockSegmentCount::new(2)),
        Err(NoteClockError::Capacity {
            required: NoteClockSegmentCount::new(3),
            capacity: NoteClockSegmentCount::new(2),
        })
    );
    assert_eq!(serde_json::to_value(document.candidate()).unwrap(), before);
    let outside = clock_fixture(120.0, &[((1_u64 << 52) + 1, 90.0, TempoShape::Step)]);
    assert!(matches!(
        outside.prepare_project_note_clock(NoteClockSegmentCount::new(2)),
        Err(NoteClockError::Position { .. })
    ));
    let slow = project_clock(&clock_fixture(3.34e-307, &[]));
    assert!(matches!(
        slow.seconds_at(clock_point(1_i128 << 52)),
        Err(NoteClockError::Time { .. })
    ));
}

#[test]
fn project_clock_detects_collapsed_and_reversed_intervals() {
    let clock = project_clock(&clock_fixture(3.34e-307, &[(960, 1e100, TempoShape::Step)]));
    let start = clock_point(960);
    let end = clock_point(961);
    assert_eq!(
        clock.interval_seconds(start, end),
        Err(NoteClockError::Collapsed { start, end })
    );
    assert_eq!(
        clock.interval_seconds(end, start),
        Err(NoteClockError::Reversed {
            start: end,
            end: start
        })
    );
    assert_eq!(clock.interval_seconds(start, start).unwrap().as_f64(), 0.0);
}

#[test]
fn project_clock_conforms_to_sound_core_at_three_sample_rates() {
    use perty_engine::{
        quantities::SampleRate,
        tempo::{Bpm, MusicalTick, TempoChange as EngineChange, TempoMap},
    };
    let cases: &[&[(u64, f64, TempoShape)]] = &[
        &[],
        &[(0, 79.0, TempoShape::Step)],
        &[
            (321, 71.3, TempoShape::LinearPeriod),
            (2987, 223.9, TempoShape::Step),
            (4001, 117.1, TempoShape::LinearPeriod),
            (7593, 63.7, TempoShape::LinearPeriod),
        ],
        &[
            (0, 137.0, TempoShape::LinearPeriod),
            (8107, 137.0, TempoShape::Step),
        ],
    ];
    for changes in cases {
        let document = clock_fixture(137.0, changes);
        let clock = project_clock(&document);
        let engine_changes: Vec<_> = changes
            .iter()
            .map(|&(tick, bpm, shape)| {
                let at = MusicalTick::new(tick);
                let bpm = Bpm::new(bpm).unwrap();
                match shape {
                    TempoShape::Step => EngineChange::step(at, bpm),
                    TempoShape::LinearPeriod => EngineChange::ramp(at, bpm),
                }
            })
            .collect();
        for rate in [44_100.0_f32, 48_000.0, 96_000.0] {
            let engine = TempoMap::new(
                Bpm::new(137.0).unwrap(),
                &engine_changes,
                SampleRate::new(rate).unwrap(),
            )
            .unwrap();
            let ticks = (0..10_000_u64)
                .step_by(37)
                .chain(changes.iter().map(|c| c.0));
            for tick in ticks {
                let point = clock_point(i128::from(tick));
                let frames = (clock.seconds_at(point).unwrap().as_f64() * f64::from(rate)).round();
                let expected =
                    u32::try_from(engine.position_of(MusicalTick::new(tick)).unwrap().as_u64())
                        .unwrap();
                assert_eq!(
                    frames,
                    f64::from(expected),
                    "tick={tick} rate={rate} changes={changes:?}"
                );
                assert_eq!(
                    clock.tempo_at(point).unwrap().as_f64().to_bits(),
                    engine.tempo_at(MusicalTick::new(tick)).as_f64().to_bits()
                );
            }
        }
    }
}
