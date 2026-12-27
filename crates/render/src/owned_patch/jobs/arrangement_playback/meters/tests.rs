use super::*;
use perty_engine::observe::Decimation;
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
