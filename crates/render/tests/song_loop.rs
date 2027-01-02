//! Going around in a part of the song.
use perty_core::units::DeviceSampleRate;
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
    automation::SongTick,
    transport::TransportLoop,
};
use perty_render::owned_patch::jobs::{ArrangementPlayback, ReplaceAttempt, ReplacementStatus};
use std::{collections::BTreeMap, io::Cursor};

type Checked<T> = Result<T, Box<dyn std::error::Error>>;

const RATE: DeviceSampleRate = DeviceSampleRate::DVD_QUALITY;
const QUARTER: u64 = SongTick::TICKS_PER_QUARTER;
const BLOCK: usize = 240;

/// The same song at each of these tempos.
fn songs<const N: usize>(tempos: [f64; N]) -> Checked<[ProjectSnapshot; N]> {
    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native project".into());
    };
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(N));
    let mut open = Vec::new();
    for tempo in tempos {
        let mut data = document.clone().into_candidate();
        data.transport.tempo_changes.clear();
        data.transport.default_tempo = tempo.try_into()?;
        open.push(registry.open(data, assets.clone())?.snapshot());
    }
    open.try_into().map_err(|_| "songs".into())
}

fn region(start: u64, end: u64) -> Option<TransportLoop> {
    Some(TransportLoop {
        start: SongTick::new(start),
        end: SongTick::new(end),
        enabled: true,
    })
}

/// Plays `frames`, and returns the sound and where each block ends.
fn play(playback: &mut ArrangementPlayback, frames: usize) -> Checked<(Vec<f32>, Vec<u64>)> {
    let (mut sound, mut places) = (Vec::new(), Vec::new());
    let mut block = [0.; BLOCK * 2];
    while sound.len() < frames * 2 {
        let progress = playback.render(&mut block, false)?;
        assert!(!progress.finished);
        sound.extend_from_slice(&block);
        places.push(progress.position.as_u64());
    }
    Ok((sound, places))
}

fn turns(places: &[u64]) -> usize {
    places.windows(2).filter(|pair| pair[1] < pair[0]).count()
}

#[test]
fn a_loop_turns_on_its_exact_frames() -> Checked<()> {
    // A beat is not a whole number of quanta at this tempo.
    let [song] = songs([117.])?;
    let (start, end) = (QUARTER, 3 * QUARTER);
    let mut playback = ArrangementPlayback::prepare_looped(&song, RATE, region(start, end))?;
    assert!(playback.end_tick().as_u64() > end);
    let pass = (2. * 48_000. * 60. / 117_f64).round() as usize;
    assert_ne!(pass % 64, 0);
    let (sound, places) = play(&mut playback, 64 + 4 * pass)?;
    assert!(places.iter().all(|at| (start..=end).contains(at)));
    assert_eq!(turns(&places), 4);
    // The second and the third pass begin with the same tails.
    let of = |index: usize, late: usize| {
        let from = (64 + index * pass + late) * 2;
        &sound[from..from + 4096 * 2]
    };
    let away = |a: &[f32], b: &[f32]| {
        let pairs = a.iter().zip(b);
        pairs.map(|(a, b)| (a - b).abs()).fold(0_f32, f32::max)
    };
    let (exact, late) = (away(of(1, 0), of(2, 0)), away(of(1, 0), of(2, 1)));
    assert!(exact < 1e-3 && late > exact * 10., "{exact} {late}");
    Ok(playback.stop()?)
}

#[test]
fn a_seek_leaves_the_loop_and_another_loop_takes_playback_back() -> Checked<()> {
    let [song] = songs([120.])?;
    let mut playback = ArrangementPlayback::prepare_looped(&song, RATE, region(0, QUARTER))?;
    let beat = 24_000;
    let _ = play(&mut playback, beat / 2)?;
    playback.seek(SongTick::new(2 * QUARTER))?;
    let _ = play(&mut playback, BLOCK)?;
    let (_, places) = play(&mut playback, beat / 2)?;
    assert!(places.is_sorted() && places[0] >= 2 * QUARTER, "{places:?}");

    playback.set_loop(region(QUARTER / 2, QUARTER));
    let (_, places) = play(&mut playback, 2 * beat)?;
    assert!(places.iter().all(|at| *at <= QUARTER), "{places:?}");
    assert!(turns(&places) >= 3);

    // Without it, the song plays on from there to its end.
    playback.set_loop(None);
    let mut block = [0.; BLOCK * 2];
    let mut last = 0;
    loop {
        let progress = playback.render(&mut block, false)?;
        assert!(progress.position.as_u64() >= last);
        last = progress.position.as_u64();
        if progress.finished {
            break;
        }
    }
    assert_eq!(last, playback.end_tick().as_u64());
    Ok(playback.stop()?)
}

#[test]
fn another_loop_can_come_before_a_jump_is_heard() -> Checked<()> {
    let [song] = songs([120.])?;
    let (early, late) = (region(0, QUARTER), region(2 * QUARTER, 3 * QUARTER));
    // As it starts.
    let mut playback = ArrangementPlayback::prepare_looped(&song, RATE, late)?;
    playback.set_loop(early);
    let (_, places) = play(&mut playback, 24_000)?;
    assert!(places[1..].iter().all(|at| *at <= QUARTER), "{places:?}");
    // After a seek, at every place in a quantum.
    for frames in 1..=64 {
        playback.set_loop(None);
        playback.seek(SongTick::new(2 * QUARTER))?;
        let _ = playback.render(&mut vec![0.; frames * 2], false)?;
        playback.set_loop(early);
        let (_, places) = play(&mut playback, 2 * BLOCK)?;
        assert!(places[1] <= QUARTER, "{frames} {places:?}");
    }
    Ok(playback.stop()?)
}

#[test]
fn a_seek_reaches_a_loop_after_the_last_clip() -> Checked<()> {
    let [song] = songs([120.])?;
    let end = ArrangementPlayback::prepare(&song, RATE)?
        .end_tick()
        .as_u64();
    let around = region(end - QUARTER, end + 3 * QUARTER);
    let mut playback = ArrangementPlayback::prepare_looped(&song, RATE, around)?;
    let _ = play(&mut playback, BLOCK)?;
    let target = SongTick::new(end + 2 * QUARTER);
    assert!(target < playback.reach());
    playback.seek(target)?;
    let _ = play(&mut playback, BLOCK)?;
    let (_, places) = play(&mut playback, BLOCK)?;
    assert!(places[0] >= target.as_u64(), "{places:?}");
    Ok(playback.stop()?)
}

#[test]
fn a_loop_can_lie_after_the_last_clip() -> Checked<()> {
    let [song] = songs([120.])?;
    let end = ArrangementPlayback::prepare(&song, RATE)?
        .end_tick()
        .as_u64();
    for (start, stop) in [
        (end - QUARTER, end + QUARTER),
        (end, end + 2 * QUARTER),
        (end + QUARTER, end + 3 * QUARTER),
    ] {
        let mut playback = ArrangementPlayback::prepare_looped(&song, RATE, region(start, stop))?;
        let (_, places) = play(&mut playback, 64 + 2 * 48_000)?;
        assert_eq!(turns(&places), 2);
        assert!(places.iter().all(|at| (start..=stop).contains(at)));
        let last = places.iter().max().ok_or("places")?;
        assert!((stop - 20..=stop).contains(last));
        playback.stop()?;
    }
    Ok(())
}

#[test]
fn a_loop_that_is_off_or_a_single_tick_is_left_out() -> Checked<()> {
    let [song] = songs([120.])?;
    for around in [
        region(QUARTER, QUARTER + 1),
        region(0, QUARTER).map(|region| TransportLoop {
            enabled: false,
            ..region
        }),
    ] {
        let mut playback = ArrangementPlayback::prepare_looped(&song, RATE, around)?;
        let frames = usize::try_from(playback.end_frame().as_u64())?;
        let (_, places) = play(&mut playback, frames - BLOCK)?;
        assert!(places[0] < QUARTER && places.is_sorted());
        playback.stop()?;
    }
    Ok(())
}

#[test]
fn another_plan_goes_around_in_the_same_bars() -> Checked<()> {
    let [song, slow] = songs([120., 75.])?;
    let (start, end) = (QUARTER, 2 * QUARTER);
    // The new plan can arrive anywhere, also right before the loop turns.
    for frames in [12_000, 23_760, 23_960, 24_000] {
        let mut playback = ArrangementPlayback::prepare_looped(&song, RATE, region(start, end))?;
        let _ = play(&mut playback, frames)?;
        let mut block = [0.; 32 * 2];
        while playback.replace_running(&slow, &BTreeMap::new())? == ReplaceAttempt::Busy {
            let _ = playback.render(&mut block, false)?;
        }
        let (mut installed, mut before) = (false, 0);
        for _ in 0..8 {
            let progress = playback.render(&mut block, false)?;
            assert!((start..=end).contains(&progress.position.as_u64()));
            before = progress.position.as_u64();
            installed |= progress.replacement == Some(ReplacementStatus::Installed);
        }
        assert!(installed, "{frames}");
        // A beat is 38 400 frames now.
        let (_, mut places) = play(&mut playback, 3 * 38_400)?;
        places.insert(0, before);
        assert!(places.iter().all(|at| (start..=end).contains(at)));
        assert_eq!(turns(&places), 3, "{frames}");
        playback.stop()?;
    }
    Ok(())
}
