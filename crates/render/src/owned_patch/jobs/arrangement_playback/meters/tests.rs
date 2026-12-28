use super::*;
use perty_engine::observe::{Decimation, TelemetryHandle};
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::revision::{OpenInstanceCount, OpenInstanceRegistry},
};

#[test]
fn invalid_samples_poison_one_side_until_reset() {
    let mut peak = StereoPeak::default();
    peak.include(&[0.2, 0., f32::NAN, -1.5, 0.7, 0.1]);
    assert_eq!(peak.sides(), [None, Some(Amplitude::new(1.5).unwrap())]);
    peak.include(&[0., f32::INFINITY]);
    assert_eq!(peak.sides(), [None, None]);
}

#[test]
fn mixer_matches_raw_analyze_frames_without_changing_output()
-> Result<(), Box<dyn std::error::Error>> {
    let source =
        include_bytes!("../../../../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native".into());
    };
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let song = registry.open(document.into_candidate(), assets)?.snapshot();
    for rate in [
        DeviceSampleRate::DVD_QUALITY,
        DeviceSampleRate::STUDIO_QUALITY,
    ] {
        let mut a = ArrangementPlayback::prepare(&song, rate)?;
        let mut b = ArrangementPlayback::prepare(&song, rate)?;
        let (target, slot) = a
            .observation()
            .targets()
            .find(|(t, _)| matches!(t, ObservationTarget::TrackChannel { .. }))
            .ok_or("track")?;
        let target = target.clone();
        let mut raw = a.enable_telemetry(TapCount::limit(2)?)?;
        let handle = raw.subscribe(a.plan(), slot, Decimation::Raw)?;
        let mut control = b.enable_telemetry(TapCount::limit(2)?)?;
        let other = control.subscribe(
            b.plan(),
            b.observation().resolve(&target).ok_or("tap")?,
            Decimation::Raw,
        )?;
        a.enable_meters()?;
        let mut pcm = vec![0.; 128];
        let mut at = 0;
        for frames in [1, 63, 240, 512, 7, 2031, 1024, 65, 123] {
            let mut observed = vec![0.; frames * 2];
            let mut reference = observed.clone();
            assert_eq!(
                a.render(&mut observed, false)?,
                b.render(&mut reference, false)?
            );
            assert_eq!(observed, reference);
            let mut samples = [0.; 8192];
            let mut comparison = [0.; 8192];
            let n = raw
                .read(handle, &mut samples)
                .ok_or("read")?
                .frames
                .as_usize()
                .ok_or("frames")?;
            assert_eq!(
                control
                    .read(other, &mut comparison)
                    .ok_or("control")?
                    .frames
                    .as_usize(),
                Some(n)
            );
            assert_eq!(samples, comparison);
            pcm.extend_from_slice(&samples[..2 * n]);
            let levels = a.mixer_levels().ok_or("levels")?;
            assert_eq!(levels.unavailable, None);
            assert_eq!(levels.intervals[0].range.start.as_usize(), Some(at));
            assert_eq!(levels.intervals[0].range.end.as_usize(), Some(at + frames));
            for (peak, audio) in [
                (
                    levels.sources[&target].peak,
                    &pcm[2 * at..2 * (at + frames)],
                ),
                (levels.master, &observed[..]),
            ] {
                for (side, value) in peak.sides().iter().enumerate() {
                    let max = audio
                        .iter()
                        .skip(side)
                        .step_by(2)
                        .map(|v| v.abs())
                        .fold(0., f32::max);
                    assert_eq!(value.ok_or("invalid")?.as_f32().to_bits(), max.to_bits());
                }
            }
            at += frames;
            a.clear_mixer_levels();
        }
        assert!(pcm.iter().any(|v| *v != 0.));
        a.stop()?;
        b.stop()?;
    }
    Ok(())
}

#[test]
fn short_tail_excludes_padding_and_wrap_does_not_replay_it()
-> Result<(), Box<dyn std::error::Error>> {
    let source =
        include_bytes!("../../../../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native".into());
    };
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let song = registry.open(document.into_candidate(), assets)?.snapshot();
    for repeat in [false, true] {
        let mut a = ArrangementPlayback::prepare(&song, DeviceSampleRate::DVD_QUALITY)?;
        a.end_frame = FrameCount::new(2049);
        a.enable_meters()?;
        let mut first = [0.; (2048 + 64) * 2];
        let _progress = a.render(&mut first, repeat)?;
        a.clear_mixer_levels();
        let mut last = [0.; 2];
        let progress = a.render(&mut last, repeat)?;
        assert_eq!(progress.finished, !repeat);
        let levels = a.mixer_levels().ok_or("tail")?;
        assert_eq!(levels.unavailable, None);
        assert_eq!(
            levels.intervals[0].range,
            FrameCount::new(2112)..FrameCount::new(2113)
        );
        assert_eq!(
            levels.master.sides(),
            last.map(|v| Amplitude::new(v.abs()).ok())
        );
        if !repeat {
            a.clear_mixer_levels();
        }
        let mut next = [0.; 128];
        let _progress = a.render(&mut next, repeat)?;
        if repeat {
            let levels = a.mixer_levels().ok_or("next")?;
            assert_eq!(levels.unavailable, None);
            assert_eq!(
                levels.intervals[0].range,
                FrameCount::new(2112)..FrameCount::new(2113)
            );
            assert_eq!(
                levels.intervals[1].range,
                FrameCount::new(2176)..FrameCount::new(2240)
            );
            assert_eq!(levels.intervals[1].origin, levels.intervals[1].range.start);
        } else {
            assert!(a.mixer_levels().is_none());
        }
        a.stop()?;
    }
    Ok(())
}

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn song() -> Result<ProjectSnapshot, Box<dyn std::error::Error>> {
    let source =
        include_bytes!("../../../../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native".into());
    };
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    Ok(registry.open(document.into_candidate(), assets)?.snapshot())
}

/// Plays with meters while recording a channel tap on its own.
struct Recorded {
    player: ArrangementPlayback,
    target: ObservationTarget,
    raw: TelemetryConsumer,
    handle: TelemetryHandle,
    /// Every rendered channel frame. Output lags by one quantum of silence.
    channel: Vec<f32>,
    /// Every frame returned for playback, and where it lies in the session.
    output: Vec<f32>,
}

impl Recorded {
    fn new(song: &ProjectSnapshot) -> Result<Self, Box<dyn std::error::Error>> {
        let mut player = ArrangementPlayback::prepare(song, DeviceSampleRate::DVD_QUALITY)?;
        let (target, slot) = player
            .observation()
            .targets()
            .find(|(t, _)| matches!(t, ObservationTarget::TrackChannel { .. }))
            .map(|(t, slot)| (t.clone(), slot))
            .ok_or("track")?;
        let mut raw = player.enable_telemetry(TapCount::limit(2)?)?;
        let handle = raw.subscribe(player.plan(), slot, Decimation::Raw)?;
        player.enable_meters()?;
        Ok(Self {
            player,
            target,
            raw,
            handle,
            channel: vec![0.; 2 * QUANTUM_FRAMES as usize],
            output: Vec::new(),
        })
    }

    fn render(&mut self, frames: usize, repeat: bool) -> Result<ArrangementProgress, JobError> {
        let mut block = vec![0.; frames * 2];
        let progress = self.player.render(&mut block, repeat)?;
        self.output.extend_from_slice(&block);
        let mut samples = [0.; 8192];
        let read = self
            .raw
            .read(self.handle, &mut samples)
            .ok_or(JobError::State)?;
        assert_eq!(read.dropped, FrameCount::ZERO);
        let read = read.frames.as_usize().ok_or(JobError::State)?;
        self.channel.extend_from_slice(&samples[..2 * read]);
        Ok(progress)
    }
}

fn loudest(pcm: &[f32]) -> StereoPeak {
    let mut peak = StereoPeak::default();
    peak.include(pcm);
    peak
}

fn frames(range: &std::ops::Range<FrameCount>) -> std::ops::Range<usize> {
    2 * range.start.as_usize().unwrap()..2 * range.end.as_usize().unwrap()
}

#[test]
fn louder_padding_stays_out_of_master_and_channel_on_every_pass() -> TestResult {
    let song = song()?;
    let mut reference = Recorded::new(&song)?;
    let _progress = reference.render(4096, false)?;
    // End inside a quantum whose discarded rest is louder than all before it.
    let quantum = 2 * QUANTUM_FRAMES as usize;
    let end = (200..4032_usize)
        .find(|end| {
            let rest = 2 * end..(2 * end).next_multiple_of(quantum);
            let louder = |pcm: &[f32]| {
                let pcm = &pcm[quantum..];
                let sides = |pcm| loudest(pcm).sides().map(|v| v.map(Amplitude::as_f32));
                let (before, after) = (sides(&pcm[..2 * end]), sides(&pcm[rest.clone()]));
                before[0] > Some(0.) && after[0] > before[0] && after[1] > before[1]
            };
            louder(&reference.output) && louder(&reference.channel)
        })
        .ok_or("no louder padding")?;
    reference.player.stop()?;

    for repeat in [false, true] {
        let mut take = Recorded::new(&song)?;
        take.player.end_frame = FrameCount::new(u64::try_from(end)?);
        let mut windows = 0;
        let mut wraps = 0;
        // The output index has no frames for the padding, unlike the intervals.
        let mut heard = 0;
        for round in 0..600 {
            let progress = take.render(23, repeat)?;
            if round % 7 != 0 && !progress.finished {
                continue;
            }
            let Some(levels) = take.player.mixer_levels() else {
                break;
            };
            assert_eq!(levels.unavailable, None);
            let mut channel = StereoPeak::default();
            let mut master = StereoPeak::default();
            for interval in &levels.intervals {
                let range = frames(&interval.range);
                channel.include(&take.channel[range.clone()]);
                master.include(&take.output[heard..heard + range.len()]);
                heard += range.len();
                assert!(interval.range.end.as_u64() <= interval.origin.as_u64() + end as u64);
            }
            assert_eq!(levels.master, master);
            assert_eq!(levels.sources[&take.target].peak, channel);
            wraps += levels.intervals.len() - 1;
            windows += 1;
            take.player.clear_mixer_levels();
            if progress.finished {
                break;
            }
        }
        assert!(windows > 1);
        assert_eq!(wraps > 2, repeat);
        take.player.stop()?;
    }
    Ok(())
}

#[test]
fn a_crossfade_keeps_every_master_peak_and_withholds_its_channels() -> TestResult {
    let song = song()?;
    let mut take = Recorded::new(&song)?;
    let _progress = take.render(4096, true)?;
    take.player.clear_mixer_levels();
    let start = take.output.len();
    // Unread frames, the swap and the first frames of the new plan.
    let _progress = take.render(256, true)?;
    let attempt = take.player.replace_running(&song, &BTreeMap::new())?;
    assert_eq!(attempt, ReplaceAttempt::Queued);
    let progress = take.render(256, true)?;
    assert_eq!(progress.replacement, Some(ReplacementStatus::Installed));
    let levels = take.player.mixer_levels().ok_or("levels")?;
    assert_eq!(levels.unavailable.as_deref(), Some(TRANSITION));
    assert!(!levels.master_gap);
    assert_eq!(levels.master, loudest(&take.output[start..]));
    assert_eq!(
        levels
            .intervals
            .iter()
            .map(|i| frames(&i.range).len())
            .sum::<usize>(),
        take.output.len() - start,
        "no frame of the transition is missing"
    );

    // The next window describes the new plan only, channels included.
    take.player.clear_mixer_levels();
    // The swap ends held notes, so listen until the next one.
    let blocks = 2 * take.player.end_frame().as_u64() / 512;
    let mut sounded = false;
    for _ in 0..blocks {
        let (output, channel) = (take.output.len(), take.channel.len());
        let _progress = take.render(512, false)?;
        let Some(levels) = take.player.mixer_levels() else {
            break;
        };
        assert_eq!(levels.unavailable, None);
        assert_eq!(levels.master, loudest(&take.output[output..]));
        let reading = levels.sources[&take.target].peak;
        if take.player.finished {
            break;
        }
        assert_eq!(reading, loudest(&take.channel[channel..]));
        sounded |= reading.sides()[0] > Some(Amplitude::SILENT);
        take.player.clear_mixer_levels();
        if sounded {
            break;
        }
    }
    assert!(sounded, "the new plan was never heard");
    take.player.stop()?;
    Ok(())
}

#[test]
fn a_seek_during_a_swap_is_pending_until_it_reaches_the_output() -> TestResult {
    let song = song()?;
    let mut take = Recorded::new(&song)?;
    assert!(take.player.enable_meters().is_err(), "already enabled");
    let _progress = take.render(4096, true)?;
    assert!(!take.player.seek_pending());
    let attempt = take.player.replace_running(&song, &BTreeMap::new())?;
    assert_eq!(attempt, ReplaceAttempt::Queued);
    take.player.seek(SongTick::new(0))?;
    assert!(take.player.seek_pending());
    // Shorter than the crossfade, so the jump still waits.
    let _progress = take.render(16, true)?;
    assert!(take.player.seek_pending());
    let _progress = take.render(512, true)?;
    assert!(!take.player.seek_pending());
    let levels = take.player.mixer_levels().ok_or("levels")?;
    let origin = take.player.observation_origin();
    assert!(levels.intervals.iter().all(|i| i.origin == origin));
    take.player.stop()?;
    Ok(())
}

#[test]
fn exhausted_capacity_leaves_the_master_through_a_swap() -> TestResult {
    let song = song()?;
    let mut player = ArrangementPlayback::prepare(&song, DeviceSampleRate::DVD_QUALITY)?;
    player.telemetry_taps = Some(player.host.limits().observation().max_observation_taps());
    player.enable_meters()?;
    let mut block = [0.; 8192];
    for swap in [false, true] {
        if swap {
            let attempt = player.replace_running(&song, &BTreeMap::new())?;
            assert_eq!(attempt, ReplaceAttempt::Queued);
        }
        let _progress = player.render(&mut block, true)?;
        let levels = player.mixer_levels().ok_or("levels")?;
        assert!(
            levels
                .unavailable
                .is_some_and(|reason| reason.contains("Mixer tap capacity"))
        );
        assert!(levels.sources.is_empty() && !levels.master_gap);
        assert_eq!(levels.master, loudest(&block));
        player.clear_mixer_levels();
    }
    player.stop()?;
    Ok(())
}

/// The reason that channels were missing before a swap lasts for that window only.
#[test]
fn a_swap_keeps_the_reason_from_the_window_it_interrupts() -> TestResult {
    let song = song()?;
    let limited = "Mixer tap capacity";
    for (short, dropped, unread, expected) in [
        (true, false, true, limited),
        (true, true, true, limited),
        (false, true, true, GAP),
        (true, false, false, TRANSITION),
        (false, false, true, TRANSITION),
    ] {
        let mut player = ArrangementPlayback::prepare(&song, DeviceSampleRate::DVD_QUALITY)?;
        if short {
            player.telemetry_taps = Some(player.host.limits().observation().max_observation_taps());
        }
        player.enable_meters()?;
        player.telemetry_taps = None;
        let _progress = player.render(&mut [0.; 512], true)?;
        if !unread {
            player.clear_mixer_levels();
        }
        player.meters.as_mut().ok_or("meters")?.gap |= dropped;
        // Install directly, so that no frame of the old plan follows the read.
        let prepared = Meters::prepare(&player.host, &player.plan, &player.observation, None);
        player.install_meters(prepared);
        let _progress = player.render(&mut [0.; 512], true)?;
        let levels = player.mixer_levels().ok_or("levels")?;
        let reason = levels.unavailable.ok_or("reason")?;
        assert!(reason.contains(expected), "{reason}, not {expected}");
        player.clear_mixer_levels();
        let _progress = player.render(&mut [0.; 512], true)?;
        assert_eq!(player.mixer_levels().ok_or("levels")?.unavailable, None);
        player.stop()?;
    }
    Ok(())
}

#[test]
fn a_stalled_reader_of_short_passes_learns_about_the_gap() -> TestResult {
    let song = song()?;
    let mut player = ArrangementPlayback::prepare(&song, DeviceSampleRate::DVD_QUALITY)?;
    player.end_frame = FrameCount::new(64);
    player.enable_meters()?;
    let _progress = player.render(&mut [0.; 128 * 20], true)?;
    let levels = player.mixer_levels().ok_or("levels")?;
    assert!(!levels.master_gap && levels.unavailable.is_none());
    let _progress = player.render(&mut [0.; 128 * 20], true)?;
    let levels = player.mixer_levels().ok_or("levels")?;
    assert!(levels.master_gap && levels.unavailable.is_some());
    player.clear_mixer_levels();
    let _progress = player.render(&mut [0.; 128], true)?;
    assert!(!player.mixer_levels().ok_or("levels")?.master_gap);
    player.stop()?;
    Ok(())
}

#[test]
fn joined_windows_keep_peaks_gaps_and_the_later_sources() -> TestResult {
    let mut take = Recorded::new(&song()?)?;
    let _progress = take.render(4096, true)?;
    let mut loud = take.player.mixer_levels().ok_or("levels")?;
    let mut quiet = loud.clone();
    quiet.master = StereoPeak::default();
    for reading in quiet.sources.values_mut() {
        reading.peak = StereoPeak::default();
    }
    let expected = loud.clone();
    let mut joined = loud.clone();
    joined.append(&quiet);
    assert_eq!(joined.master, expected.master);
    assert_eq!(joined.sources, expected.sources);
    assert_eq!(joined.intervals.len(), 2 * expected.intervals.len());
    // A removed source does not come back, and gaps are never forgotten.
    quiet.sources.remove(&take.target);
    loud.master_gap = true;
    loud.unavailable = Some("Meter gap".into());
    loud.append(&quiet);
    assert!(!loud.sources.contains_key(&take.target));
    assert!(loud.master_gap && loud.unavailable.is_some());
    // A swap hides neither a gap nor missing capacity, before it or after it.
    loud.retire_sources();
    assert_eq!(loud.unavailable.as_deref(), Some(GAP));
    let mut swapped = quiet.clone();
    swapped.retire_sources();
    assert_eq!(swapped.unavailable.as_deref(), Some(TRANSITION));
    let mut later = quiet.clone();
    later.unavailable = Some("capacity".into());
    swapped.append(&later);
    swapped.mark_gap();
    assert_eq!(swapped.unavailable.as_deref(), Some("capacity"));
    assert!(swapped.master_gap);
    // An invalid side stays invalid.
    let mut invalid = quiet.clone();
    invalid.master = StereoPeak([None, Some(Amplitude::SILENT)]);
    invalid.append(&expected);
    assert_eq!(invalid.master.sides()[0], None);
    assert_eq!(invalid.master.sides()[1], expected.master.sides()[1]);
    take.player.stop()?;
    Ok(())
}
