//! Positions, levels and the end, with a simulated device queue.
use super::*;
use crate::app::playback::worker::transport::clock::REPORT_INTERVAL;

type TestResult = Result<(), JobError>;

const PERIOD: Duration = Duration::from_millis(5);

fn level(value: f32) -> [f32; BLOCK * 2] {
    [value; BLOCK * 2]
}

fn peaks(value: f32) -> Result<Peaks, JobError> {
    Peaks::measure(level(value).as_chunks::<2>().0)
}

#[test]
fn a_lagging_device_shows_the_block_being_heard() -> TestResult {
    let now = Instant::now();
    let mut clock = Clock::new(now, PERIOD);
    assert!(clock.due(now).is_none());
    for (tick, value) in [(0, 0.1), (10, 0.8), (20, 0.3), (30, 0.2)] {
        clock.submit(Some(SongTick::new(tick)), &level(value))?;
    }
    // All four blocks wait in the device, so the first one plays.
    assert_eq!(clock.heard(BLOCK * 4), 0);
    assert_eq!(clock.heard(BLOCK * 5), 0);
    clock.advance(clock.heard(BLOCK * 4));
    assert!(clock.due(now) == Some((SongTick::new(0), peaks(0.1)?)));
    // A block counts as heard when its last frame has left.
    clock.advance(BLOCK - 1);
    assert!(clock.due(now) == Some((SongTick::new(0), peaks(0.1)?)));
    clock.advance(clock.heard(BLOCK));
    // The levels are the loudest of the blocks passed since the last report.
    assert!(clock.due(now) == Some((SongTick::new(30), peaks(0.8)?)));
    // The last block stays until another one follows it.
    clock.advance(clock.heard(0));
    assert!(clock.due(now) == Some((SongTick::new(30), peaks(0.8)?)));
    Ok(())
}

#[test]
fn undelivered_levels_stay_for_the_next_report() -> TestResult {
    let now = Instant::now();
    let mut clock = Clock::new(now, PERIOD);
    for (tick, value) in [(0, 0.9), (10, 0.1)] {
        clock.submit(Some(SongTick::new(tick)), &level(value))?;
    }
    clock.advance(BLOCK);
    clock.reported(false, now);
    // The interval has started, whether or not the report was delivered.
    let next = now + REPORT_INTERVAL;
    assert!(clock.due(next - Duration::from_nanos(1)).is_none());
    assert!(clock.due(next) == Some((SongTick::new(10), peaks(0.9)?)));
    clock.report_soon(now);
    assert!(clock.due(now) == Some((SongTick::new(10), peaks(0.9)?)));
    clock.reported(true, now);
    assert!(clock.due(next) == Some((SongTick::new(10), peaks(0.1)?)));
    Ok(())
}

#[test]
fn the_end_waits_for_the_last_block_and_the_margin() -> TestResult {
    let now = Instant::now();
    let mut clock = Clock::new(now, PERIOD);
    let unasked = || unreachable!("the margin matters only after the end");
    clock.submit(Some(SongTick::new(0)), &level(0.5))?;
    assert!(!clock.ended() && !clock.drained(BLOCK, unasked)?);
    clock.end_with_next_block()?;
    clock.submit(Some(SongTick::new(10)), &level(0.5))?;
    assert!(clock.ended() && clock.due(now).is_none());
    // Silence follows the last block, which must be heard to its last frame.
    let margin = BLOCK + 1;
    clock.submit(None, &level(0.0))?;
    assert!(!clock.drained(BLOCK * 2 - 1, unasked)?);
    assert!(clock.drained(BLOCK * 2, || Ok(0))?);
    assert!(!clock.drained(BLOCK * 2, || Ok(margin))?);
    assert!(!clock.drained(BLOCK * 3, || Ok(margin))?);
    clock.submit(None, &level(0.0))?;
    assert!(clock.drained(clock.heard(BLOCK - 1), || Ok(margin))?);
    assert!(matches!(
        clock.drained(BLOCK * 2, || Err(JobError::State)),
        Err(JobError::State)
    ));
    Ok(())
}

#[test]
fn samples_that_are_no_numbers_stop_playback() {
    let now = Instant::now();
    let mut clock = Clock::new(now, PERIOD);
    let refused = clock.submit(Some(SongTick::new(0)), &level(f32::NAN));
    assert!(matches!(refused, Err(JobError::Execution { .. })));
}

#[test]
fn playback_without_a_device_hears_every_submitted_block() -> TestResult {
    let start = Instant::now();
    let mut clock = Clock::new(start, PERIOD);
    for blocks in 1..=3 {
        clock.submit(Some(SongTick::new(0)), &level(0.0))?;
        assert_eq!(clock.pace(), BLOCK * blocks);
    }
    assert!(start.elapsed() >= PERIOD * 3);
    Ok(())
}

#[test]
fn analysis_queue_excludes_padding_during_device_drain() -> TestResult {
    let mut clock = Clock::new(Instant::now(), PERIOD);
    clock.submit(Some(SongTick::new(0)), &level(0.5))?;
    assert_eq!(clock.queued_audio(clock.heard(9))?, FrameCount::new(9));
    clock.end_with_next_block()?;
    clock.submit(Some(SongTick::new(10)), &level(0.5))?;
    clock.submit(None, &level(0.))?;
    assert_eq!(
        clock.queued_audio(clock.heard(BLOCK + 9))?,
        FrameCount::new(9)
    );
    assert_eq!(clock.queued_audio(clock.heard(BLOCK))?, FrameCount::ZERO);
    assert_eq!(clock.queued_audio(clock.heard(0))?, FrameCount::ZERO);
    Ok(())
}

#[test]
fn meter_waits_for_the_device_and_retains_an_undelivered_window()
-> Result<(), crate::document::Error> {
    let snapshot = super::play::arranged()?.core.snapshot();
    let mut player = ArrangementPlayback::prepare(&snapshot, DeviceSampleRate::DVD_QUALITY)?;
    player.enable_meters()?;
    let mut clock = Clock::new(Instant::now(), PERIOD);
    let mut block = [0.; BLOCK * 2];
    let progress = player.render(&mut block, false)?;
    clock.submit(Some(progress.position), &block)?;
    clock.stage_meter(&mut player);
    let generation = SeekGeneration::default();
    assert!(clock.meter(BLOCK - 1, generation).is_none());
    for _ in 0..2 {
        assert!(
            matches!(clock.meter(BLOCK,generation),Some(Event::Meters(_,levels)) if levels.intervals[0].range.end.as_usize()==Some(BLOCK))
        );
    }
    clock.clear_meter();
    clock.end_with_next_block()?;
    let next = player.render(&mut block, false)?;
    clock.submit(Some(next.position), &block)?;
    clock.submit(None, &level(0.))?;
    clock.stage_meter(&mut player);
    assert!(clock.meter(BLOCK * 2, generation).is_some());
    clock.clear_meter();
    assert!(clock.meter(BLOCK, generation).is_none());
    player.stop()?;
    Ok(())
}
