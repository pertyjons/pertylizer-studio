//! Reproducible, silent Mixer performance trials on the PipeWire endpoint.
use super::*;
use crate::{
    app::mixer::{returns, strips::StripId},
    document::Error,
};
use perty_engine::quantities::TapCount;
use perty_project::{
    authoring::operations::{ClipSource, PlaceClip, ProjectOperation, TrackTarget},
    automation::SongTick,
    document::TrackSendBinding,
    sampling::UnitValue,
};
use perty_render::owned_patch::jobs::ObservationTarget;

fn fixture() -> Result<ProjectSnapshot, Error> {
    routed(Some(("reverb", "Room")), 0.5, true)
}

fn routed(
    effect: Option<(&str, &str)>,
    level: f32,
    enabled: bool,
) -> Result<ProjectSnapshot, Error> {
    with_tracks(effect, level, enabled, false)
}

fn with_tracks(
    effect: Option<(&str, &str)>,
    level: f32,
    enabled: bool,
    shared: bool,
) -> Result<ProjectSnapshot, Error> {
    let mut song = crate::app::arrangement_lab()?;
    let s = song.core.snapshot();
    let data = s.document().data();
    for track in &data.tracks {
        song.apply(ProjectOperation::PlaceClip(PlaceClip {
            source: ClipSource::Pattern {
                pattern: data.patterns[0].id,
                transpose: perty_core::units::Semitones::ZERO.try_into()?,
                gain: perty_core::units::Gain::UNITY.try_into()?,
            },
            track: TrackTarget::Existing(track.id()),
            start: SongTick::new(0),
            length_override: None,
            loop_mode: perty_project::timeline::LoopMode::Clip,
            node_bindings: Vec::new(),
        }))?;
    }
    song.apply(returns::draft(&song.core.snapshot(), effect)?)?;
    let target = song.core.snapshot().document().data().returns[0].id;
    let strip = StripId::Track(data.tracks[0].id());
    song.apply(strip.set_sends(vec![TrackSendBinding {
        target,
        level: UnitValue::try_from(level)?,
        pre_fader: false,
        enabled,
    }]))?;
    if shared {
        let perty_project::document::Track::Instrument(first) = &data.tracks[0] else {
            return Err("track".into());
        };
        let second = data.tracks[1].id();
        let other = StripId::Track(second);
        song.apply(other.set_sends(strip.sends(&song.core.snapshot())?))?;
        song.apply(other.set_mix(first.mix.clone()))?;
        song.apply(ProjectOperation::Track(
            perty_project::authoring::operations::TrackEdit::BindInstrument {
                track: second,
                instrument: first.instrument,
            },
        ))?;
    }
    Ok(song.core.snapshot())
}

#[test]
fn two_tracks_and_a_wet_return_have_signal() -> Result<(), Error> {
    let snapshot = fixture()?;
    let mut player =
        ArrangementPlayback::prepare(&snapshot, perty_core::units::DeviceSampleRate::DVD_QUALITY)?;
    player.enable_meters()?;
    for _ in 0..100 {
        let _progress = player.render(&mut [0.; BLOCK * 2], true)?;
    }
    let levels = player.mixer_levels().ok_or("no readings")?;
    assert_eq!(levels.unavailable, None);
    let channels = levels
        .sources
        .iter()
        .filter(|(target, _)| {
            matches!(
                target,
                ObservationTarget::TrackChannel { .. } | ObservationTarget::ReturnBus { .. }
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(channels.len(), 3);
    for (_, reading) in channels {
        assert!(
            reading
                .peak
                .sides()
                .iter()
                .all(|v| v.is_some_and(|p| p.as_f32() > 0.))
        );
    }
    player.stop()?;
    Ok(())
}

#[test]
#[ignore = "13 minutes of silent PipeWire output, run on an idle host with --release"]
fn paired_mixer_trials() -> Result<(), Error> {
    let _guard = crate::app::playback::DEVICE_TEST.lock().unwrap();
    let project = fixture()?;
    let mut passed = true;
    for rate in [Rate::Hz48000, Rate::Hz96000] {
        let request = Output {
            endpoint: Endpoint::PipeWire,
            rate,
            period: Period::Frames512,
        };
        for pair in 1..=3 {
            for enabled in [false, true] {
                passed &= trial(&project, request, pair, enabled)?;
            }
        }
    }
    assert!(passed);
    Ok(())
}

fn trial(
    project: &ProjectSnapshot,
    request: Output,
    pair: usize,
    enabled: bool,
) -> Result<bool, Error> {
    let rate = request.rate.value().ok_or("rate")?;
    let mut plan = ArrangementPlayback::prepare(project, rate)?;
    let target = ObservationTarget::MasterBus {
        bus: project.document().data().master.id,
    };
    let slot = plan.observation().resolve(&target).ok_or("master")?;
    let mut raw = plan.enable_telemetry(TapCount::limit(2)?)?;
    let handle = raw.subscribe(plan.plan(), slot)?;
    if enabled {
        plan.enable_meters()?;
    }
    let gate = Arc::new(Gate::default().trial(request));
    let mut sink = Device::open(gate.clone(), Generation::FIRST)?;
    let period = Duration::from_secs_f64(BLOCK_FRAMES.as_u64() as f64 / rate.as_f64());
    let mut times = Vec::with_capacity(26000);
    let mut refreshes = 0;
    let mut gaps = 0;
    let mut missing = None;
    let mut due = Instant::now();
    let hz = u64::from(rate.as_u32());
    let began = due;
    let mut pcm = [0.; BLOCK * 2];
    while gate.consumed().as_u64() < hz * 65 {
        if began.elapsed() > Duration::from_secs(90) {
            return Err("trial timeout".into());
        }
        let measuring = gate.consumed().as_u64() >= hz * 5;
        let start = Instant::now();
        let _progress = plan.render(&mut pcm, true)?;
        let elapsed = start.elapsed();
        let read = raw
            .read(handle, &mut [0.; BLOCK * 2])
            .ok_or("lost master")?;
        if measuring {
            missing.get_or_insert(gate.missing());
            times.push(elapsed);
            gaps += usize::from(
                read.dropped != FrameCount::ZERO || read.ended || read.frames != BLOCK_FRAMES,
            );
        }
        if enabled && start >= due {
            let levels = plan.mixer_levels().ok_or("window")?;
            if measuring {
                gaps += usize::from(levels.unavailable.is_some());
                refreshes += 1;
            }
            plan.clear_mixer_levels();
            due += Duration::from_millis(50);
        }
        sink.observe_block(elapsed, period, gate.missing())?;
        sink.publish(&[0.; BLOCK * 2])?;
    }
    let lost = gate.missing().as_u64() - missing.ok_or("no measurement")?.as_u64();
    let settings = sink.description();
    let admitted = gate.observed() == FrameCount::new(512);
    sink.finish()?;
    plan.stop()?;
    times.sort_unstable();
    let p99 = times[(times.len() * 99).div_ceil(100) - 1];
    eprintln!(
        "{settings} pair={pair} meters={enabled} p99={p99:?} budget={period:?} refreshes={refreshes} lost={lost} gaps={gaps}"
    );
    Ok(admitted && lost == 0 && gaps == 0 && p99 < period)
}

#[test]
fn linear_send_changes_only_the_return() -> Result<(), Error> {
    let peaks = |level, enabled| -> Result<_, Error> {
        let s = routed(None, level, enabled)?;
        let mut player =
            ArrangementPlayback::prepare(&s, perty_core::units::DeviceSampleRate::DVD_QUALITY)?;
        player.enable_meters()?;
        for _ in 0..100 {
            let _progress = player.render(&mut [0.; BLOCK * 2], true)?;
        }
        let levels = player.mixer_levels().ok_or("no readings")?;
        let read = |target| {
            levels
                .sources
                .iter()
                .find(|(t, _)| **t == target)
                .and_then(|(_, r)| r.peak.sides()[0])
                .map(|v| v.as_f32())
                .ok_or("no signal data")
        };
        let track = read(ObservationTarget::TrackChannel {
            track: s.document().data().tracks[0].id(),
        })?;
        let wet = read(ObservationTarget::ReturnBus {
            bus: s.document().data().returns[0].id,
        })?;
        player.stop()?;
        Ok((track, wet))
    };
    let (source, full) = peaks(1., true)?;
    let (same, half) = peaks(0.5, true)?;
    assert_eq!(source, same);
    assert!((20. * (half / full).log10() + 6.02).abs() < 0.1);
    assert_eq!(peaks(1., false)?, (source, 0.));
    Ok(())
}

/// Halving the send of a running arrangement reaches the level that a project
/// with that value plays, on the return only.
#[test]
fn a_live_send_edit_changes_the_running_return() -> Result<(), Error> {
    use perty_render::owned_patch::jobs::{LiveParameterTarget, ParameterValue};
    let full = routed(None, 1., true)?;
    let half = routed(None, 0.5, true)?;
    let data = full.document().data();
    let track = ObservationTarget::TrackChannel {
        track: data.tracks[0].id(),
    };
    let wet = ObservationTarget::ReturnBus {
        bus: data.returns[0].id,
    };
    let rate = perty_core::units::DeviceSampleRate::DVD_QUALITY;
    let mut live = ArrangementPlayback::prepare(&full, rate)?;
    let mut fixed = ArrangementPlayback::prepare(&half, rate)?;
    live.enable_meters()?;
    fixed.enable_meters()?;
    let target = live
        .live_targets()
        .find(|t| matches!(t, LiveParameterTarget::TrackSend { .. }))
        .cloned()
        .ok_or("live send")?;
    let mut ratios = Vec::new();
    for edited in [false, true] {
        if edited {
            let _version = live.set_parameter(&target, ParameterValue::new(0.5)?)?;
        }
        let mut peaks = Vec::new();
        for player in [&mut live, &mut fixed] {
            for block in 0..60 {
                // Leave the first blocks to the change itself.
                if block == 20 {
                    player.clear_mixer_levels();
                }
                let _progress = player.render(&mut [0.; BLOCK * 2], true)?;
            }
            let levels = player.mixer_levels().ok_or("levels")?;
            let read = |t| -> Result<f32, Error> {
                let reading = levels.sources.get(t).ok_or("source")?;
                Ok(reading.peak.sides()[0].ok_or("peak")?.as_f32())
            };
            peaks.push((read(&track)?, read(&wet)?));
            player.clear_mixer_levels();
        }
        assert_eq!(peaks[0].0, peaks[1].0, "the source is unchanged");
        ratios.push(20. * (peaks[0].1 / peaks[1].1).log10());
    }
    assert!((ratios[0] - 6.02).abs() < 0.1, "{ratios:?}");
    assert!(ratios[1].abs() < 0.1, "{ratios:?}");
    live.stop()?;
    fixed.stop()?;
    Ok(())
}

#[test]
fn a_send_is_a_live_target_whether_or_not_the_instrument_is_shared() -> Result<(), Error> {
    use perty_render::owned_patch::jobs::LiveParameterTarget;
    for shared in [false, true] {
        let s = with_tracks(None, 0.5, true, shared)?;
        let player =
            ArrangementPlayback::prepare(&s, perty_core::units::DeviceSampleRate::DVD_QUALITY)?;
        assert!(
            player
                .live_targets()
                .any(|t| matches!(t, LiveParameterTarget::TrackSend { .. }))
        );
        player.stop()?;
    }
    Ok(())
}

/// Two tracks, one after the other or together, panned apart, with one return.
fn mixed(second_bar: u64, pans: [f32; 2], muted: bool) -> Result<ProjectSnapshot, Error> {
    use perty_project::{authoring::operations::RoutingEdit, timeline::Placement, values::Pan};
    let base = fixture()?;
    let mut candidate = base.document().candidate();
    let second = candidate.tracks[1].id();
    for placement in &mut candidate.placements {
        if let Placement::Pattern(clip) = placement
            && clip.track == second
        {
            clip.start = SongTick::new(second_bar * 4 * SongTick::TICKS_PER_QUARTER);
        }
    }
    let mut song = crate::song::Song::of(candidate)?;
    for (index, pan) in pans.into_iter().enumerate() {
        let snapshot = song.core.snapshot();
        let strip = StripId::Track(snapshot.document().data().tracks[index].id());
        let mut mix = strip.mix(&snapshot)?.clone();
        mix.pan = Pan::try_from(pan)?;
        mix.mute = muted && index == 0;
        song.apply(strip.set_mix(mix))?;
    }
    let master = song.core.snapshot().document().data().master.id;
    song.apply(ProjectOperation::Routing(RoutingEdit::SetMasterVolume {
        master,
        volume: perty_project::values::LinearGain::try_from(perty_core::units::Gain::new(0.4)?)?,
    }))?;
    Ok(song.core.snapshot())
}

#[test]
fn all_metered_strips_match_their_separate_raw_recordings() -> Result<(), Error> {
    for rate in [
        perty_core::units::DeviceSampleRate::DVD_QUALITY,
        perty_core::units::DeviceSampleRate::STUDIO_QUALITY,
    ] {
        let _peaks = compare(&fixture()?, rate, 0..100)?;
    }
    Ok(())
}

#[test]
fn separate_and_overlapping_panned_notes_match_their_recordings() -> Result<(), Error> {
    let rate = perty_core::units::DeviceSampleRate::DVD_QUALITY;
    let bar = 2 * usize::try_from(rate.as_u32())? / BLOCK;
    // The second track rests in the first bar and plays alone in the second.
    let apart = mixed(1, [-1., 1.], false)?;
    let [first, second, wet, _] = compare(&apart, rate, 0..100)?;
    assert!(first[0] > 0. && wet[0] > 0.);
    assert_eq!(second, [0., 0.]);
    let [_, second, ..] = compare(&apart, rate, bar + 1..bar + 101)?;
    assert!(second[1] > 0.);

    let together = mixed(0, [-1., 1.], false)?;
    let [first, second, _, master] = compare(&together, rate, 0..100)?;
    assert!(first[0] > 10. * first[1] && second[1] > 10. * second[0]);
    let unity = {
        let mut song = crate::song::Song::of(together.document().candidate())?;
        let id = together.document().data().master.id;
        song.apply(ProjectOperation::Routing(
            perty_project::authoring::operations::RoutingEdit::SetMasterVolume {
                master: id,
                volume: perty_project::values::LinearGain::try_from(perty_core::units::Gain::new(
                    0.8,
                )?)?,
            },
        ))?;
        song.core.snapshot()
    };
    let [louder_first, _, _, louder] = compare(&unity, rate, 0..100)?;
    assert_eq!(louder_first, first, "the master gain follows the channels");
    assert!(louder[0] > master[0] && louder[1] > master[1]);

    let [muted, sounding, ..] = compare(&mixed(0, [-1., 1.], true)?, rate, 0..100)?;
    assert_eq!(muted, [0., 0.]);
    assert_eq!(sounding, second);
    Ok(())
}

/// Checks both tracks, the return and master against recordings of their own,
/// over exactly the given blocks. Returns their peaks in that order.
fn compare(
    s: &ProjectSnapshot,
    rate: perty_core::units::DeviceSampleRate,
    blocks: std::ops::Range<usize>,
) -> Result<[[f32; 2]; 4], Error> {
    let mut measured = ArrangementPlayback::prepare(s, rate)?;
    measured.enable_meters()?;
    let mut output = vec![0.; BLOCK * 2 * blocks.end];
    for (index, block) in output
        .as_chunks_mut::<{ BLOCK * 2 }>()
        .0
        .iter_mut()
        .enumerate()
    {
        if index == blocks.start {
            measured.clear_mixer_levels();
        }
        let _progress = measured.render(block, false)?;
    }
    let range = BLOCK * 2 * blocks.start..output.len();
    let loudest = |pcm: &[f32]| {
        [0, 1].map(|side| {
            let side = pcm[range.clone()].iter().skip(side).step_by(2);
            side.map(|v| v.abs()).fold(0., f32::max)
        })
    };
    let levels = measured.mixer_levels().ok_or("levels")?;
    assert_eq!(levels.unavailable, None);
    let mut peaks = [[0.; 2]; 4];
    peaks[3] = loudest(&output);
    let read = |peak: perty_render::owned_patch::jobs::arrangement_playback::StereoPeak| {
        peak.sides().map(|side| side.map(|v| v.as_f32().to_bits()))
    };
    let bits = |peaks: [f32; 2]| peaks.map(|v| Some(v.to_bits()));
    assert_eq!(read(levels.master), bits(peaks[3]), "master");
    let data = s.document().data();
    for (index, target) in [
        ObservationTarget::TrackChannel {
            track: data.tracks[0].id(),
        },
        ObservationTarget::TrackChannel {
            track: data.tracks[1].id(),
        },
        ObservationTarget::ReturnBus {
            bus: data.returns[0].id,
        },
    ]
    .iter()
    .enumerate()
    {
        let reading = levels.sources.get(target).ok_or("missing meter source")?;
        let mut reference = ArrangementPlayback::prepare(s, rate)?;
        let slot = reference.observation().resolve(target).ok_or("tap")?;
        let mut raw = reference.enable_telemetry(TapCount::limit(2)?)?;
        let handle = raw.subscribe(reference.plan(), slot)?;
        // The first output quantum is silence while the renderer fills its carry.
        let mut captured = vec![0.; 128];
        for block in output.as_chunks::<{ BLOCK * 2 }>().0 {
            let mut pcm = [0.; BLOCK * 2];
            let _progress = reference.render(&mut pcm, false)?;
            assert_eq!(*block, pcm);
            let mut samples = [0.; BLOCK * 2];
            let report = raw.read(handle, &mut samples).ok_or("tap unavailable")?;
            assert_eq!(report.dropped, FrameCount::ZERO);
            captured.extend_from_slice(&samples[..2 * report.frames.as_usize().ok_or("length")?]);
        }
        peaks[index] = loudest(&captured);
        assert_eq!(read(reading.peak), bits(peaks[index]), "{target:?}");
        reference.stop()?;
    }
    measured.stop()?;
    Ok(peaks)
}
