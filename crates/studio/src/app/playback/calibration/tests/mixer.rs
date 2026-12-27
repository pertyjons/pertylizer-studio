//! Reproducible, silent Mixer performance trials on the PipeWire endpoint.
use super::*;
use crate::{
    app::mixer::{returns, strips::StripId},
    document::Error,
};
use perty_engine::{observe::Decimation, quantities::TapCount};
use perty_project::{
    authoring::operations::{ClipSource, PlaceClip, ProjectOperation, TrackTarget},
    automation::SongTick,
    document::TrackSendBinding,
    sampling::UnitValue,
};
use perty_render::owned_patch::jobs::ObservationTarget;

fn fixture() -> Result<ProjectSnapshot, Error> {
    let mut song = crate::app::arrangement_lab()?;
    let s = song.core.snapshot();
    let data = s.document().data();
    for track in &data.tracks {
        song.apply(ProjectOperation::PlaceClip(PlaceClip {
            source: ClipSource::Pattern {
                pattern: data.patterns[0].id,
                transpose: perty_core::Semitones::ZERO.try_into()?,
                gain: perty_core::Gain::UNITY.try_into()?,
            },
            track: TrackTarget::Existing(track.id()),
            start: SongTick::new(0),
            length_override: None,
            loop_mode: perty_project::timeline::LoopMode::Clip,
            node_bindings: Vec::new(),
        }))?;
    }
    song.apply(returns::draft(
        &song.core.snapshot(),
        Some(("reverb", "Room")),
    )?)?;
    let target = song.core.snapshot().document().data().returns[0].id;
    let strip = StripId::Track(data.tracks[0].id());
    song.apply(strip.set_sends(vec![TrackSendBinding {
        target,
        level: UnitValue::try_from(0.5)?,
        pre_fader: false,
        enabled: true,
    }]))?;
    Ok(song.core.snapshot())
}

#[test]
fn two_tracks_and_a_wet_return_have_signal() -> Result<(), Error> {
    let snapshot = fixture()?;
    let mut player =
        ArrangementPlayback::prepare(&snapshot, perty_core::DeviceSampleRate::DVD_QUALITY)?;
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
    let handle = raw.subscribe(plan.plan(), slot, Decimation::Raw)?;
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
