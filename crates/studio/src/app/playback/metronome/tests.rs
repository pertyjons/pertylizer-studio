use super::*;
use perty_core::units::DeviceSampleRate;
use perty_render::owned_patch::jobs::PatternLoopPlayback;

#[test]
fn clicks_start_on_every_beat_across_the_wrap() -> Result<(), crate::document::Error> {
    let snapshot = crate::app::tracker_lab()?.core.snapshot();
    let data = snapshot.document().data();
    let plan = PatternLoopPlayback::prepare_pattern(
        &snapshot,
        data.patterns[0].id,
        data.instruments[0].id,
        DeviceSampleRate::DVD_QUALITY,
    )?;
    let clock = plan.clock();
    let mut metronome = Metronome::new(clock)?;
    assert_eq!(metronome.beats.len(), 4);
    let frames = usize::try_from(clock.loop_frames().as_u64())?;
    // Blocks that do not divide the loop, starting on the last beat.
    let start = usize::try_from(metronome.beats[3])?;
    let mut audio = Vec::new();
    while audio.len() < 2 * 2 * frames {
        let mut block = [0.; 2 * 37];
        let at = (start + audio.len() / 2) % frames;
        metronome.mix(&mut block, FrameCount::new(at as u64), u64::MAX);
        audio.extend(block);
    }
    let silence = usize::try_from(DeviceSampleRate::DVD_QUALITY.as_u32() / 10)?;
    let mut quiet = silence;
    let mut starts = Vec::new();
    for (i, frame) in audio.as_chunks::<2>().0.iter().enumerate() {
        assert_eq!(frame[0], frame[1]);
        if frame[0] == 0. {
            quiet += 1;
        } else {
            if quiet >= silence {
                // A click begins with one zero sample.
                starts.push((start + i - 1) % frames);
            }
            quiet = 0;
        }
    }
    let beats: Vec<_> = [3, 0, 1, 2, 3, 0, 1, 2]
        .map(|b: usize| metronome.beats[b] as usize)
        .into();
    assert_eq!(starts[..8], beats);
    // Turned off, a click that sounds still ends, and no new one starts.
    let mut rest = vec![0.; 4 * frames];
    metronome.mix(&mut rest, FrameCount::ZERO, 0);
    assert!(rest[silence * 2..].iter().all(|v| *v == 0.));
    // A count-in that ends at the wrap within a block has no click on the beat after it.
    let mut block = [0.; 2 * 37];
    metronome.mix(&mut block, FrameCount::new(frames as u64 - 10), 10);
    assert!(block.iter().all(|v| *v == 0.));
    metronome.mix(&mut block, FrameCount::new(frames as u64 - 10), 11);
    assert!(block.iter().any(|v| *v != 0.));
    Ok(())
}
