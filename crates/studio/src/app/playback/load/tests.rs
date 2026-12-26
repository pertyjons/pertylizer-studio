use super::*;

#[test]
fn render_times_are_compared_with_the_length_of_a_block() -> Result<(), &'static str> {
    let load = Load::default();
    assert!(load.read(FrameCount::ZERO).is_none());
    let period = Duration::from_millis(4);
    for block in 0..200_u64 {
        let micros = match block {
            50 => 9_000,
            60 => 4_100,
            _ => 1_000,
        };
        load.record(Duration::from_micros(micros), period);
    }
    let read = load.read(FrameCount::new(1)).ok_or("blocks")?;
    assert_eq!((read.blocks, read.late), (200, 2));
    assert_eq!(read.last, Duration::from_millis(1));
    assert_eq!(read.longest, Duration::from_millis(9));
    assert_eq!(read.longest_at, Duration::from_millis(200));
    assert!((read.percent(read.longest) - 225.).abs() < 1e-9);
    // 198 of 200 blocks took 25%.
    assert_eq!(read.most, Some(25));
    assert_eq!(read.missing, FrameCount::new(1));
    assert!(
        read.text(true)
            .ends_with("Too slow 2 blocks\nMissing 1 frames")
    );
    assert!(read.text(false).ends_with("No audio output"));
    Ok(())
}

#[test]
fn the_last_step_starts_above_twice_the_length_of_a_block() {
    let most = |time| {
        let load = Load::default();
        load.record(time, Duration::from_millis(4));
        load.read(FrameCount::ZERO).and_then(|read| read.most)
    };
    assert_eq!(most(Duration::from_millis(8)), Some(200));
    assert_eq!(most(Duration::from_micros(8_001)), None);
    assert_eq!(most(Duration::ZERO), Some(5));
}

#[test]
fn a_reading_never_mixes_two_blocks() {
    let load = Load::default();
    let time = Duration::from_millis(6);
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            for _ in 0..200_000 {
                load.record(time, Duration::from_millis(4));
            }
        });
        while !writer.is_finished() {
            if let Some(read) = load.read(FrameCount::ZERO) {
                assert_eq!((read.late, read.mean), (read.blocks, time));
            }
        }
    });
}
