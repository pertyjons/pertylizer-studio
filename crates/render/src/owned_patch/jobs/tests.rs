use super::*;
use crate::tests::owned_patch_cases::{fixture, limits, profile};
use perty_core::units::DeviceSampleRate;
use perty_engine::host::session::{SessionCommandCapacity, SessionLimits};
use perty_project::{
    assets::{
        CanonicalAsset, CanonicalAssets, SourceChannelCount, SourceFrameCount, SourceSampleRate,
    },
    sampling::{SampleAsset, SamplingData},
};
use std::cell::Cell;

const FRAMES: u64 = 8192;

fn options() -> RenderRequest {
    RenderRequest {
        frames: FrameCount::new(FRAMES),
        source_stop: SongTick::new(1000),
        limits: limits(),
        mix: MixPolicy::FloatHeadroom,
        transfers: SessionTransferLimits {
            session: SessionLimits {
                commands: SessionCommandCapacity::new(4).unwrap(),
                command_bytes: PreparedBytes::limit(64_000).unwrap(),
            },
            control_bytes: PreparedBytes::limit(1_000_000).unwrap(),
        },
    }
}

fn snapshot() -> ProjectSnapshot {
    let (data, assets) = fixture();
    crate::tests::owned_patch_cases::capture(data, assets)
}

#[test]
fn offline_rendering_runs_on_an_offline_host_and_refuses_other_rates() {
    let (_, host, limits) = offline_export::settings(DeviceSampleRate::CD_QUALITY).unwrap();
    assert_eq!(limits.pcm, options::SAMPLE_BYTES);
    assert!(host.limits().memory().prepared_immutable_bytes() > limits.pcm);
    assert_eq!(
        host.capabilities().source(),
        perty_engine::profile::CapabilitySource::Offline
    );
    for rate in [4_000, 384_000] {
        let rate = DeviceSampleRate::new(rate).unwrap();
        let Err(JobError::Preparation(reason)) = offline_export::settings(rate) else {
            panic!("{rate:?} was not refused")
        };
        assert!(reason.contains("LIMIT-0004"));
        assert!(reason.contains(&rate.as_u32().to_string()) && reason.contains("8000..=192000"));
    }
}

#[test]
fn a_render_is_the_compiled_program_after_one_silent_quantum() {
    let snapshot = snapshot();
    let rendered = render::render(&snapshot, profile(), &options(), None, |_| true)
        .unwrap()
        .unwrap();
    let placements = selected_sources(&snapshot, &options()).unwrap();
    let program = compile(
        &snapshot,
        &placements,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    assert_eq!(rendered.missing, missing(program.dispositions()));
    let count = usize::try_from(FRAMES).unwrap();
    assert_eq!(rendered.samples.len(), count * 2);
    let (silence, sound) = rendered
        .samples
        .split_at(usize::try_from(perty_engine::time::QUANTUM_FRAMES).unwrap() * 2);
    assert!(silence.iter().all(|sample| *sample == 0.0));
    assert!(sound.iter().any(|sample| *sample != 0.0));
    let reference = crate::tests::owned_patch_cases::render(&program, count);
    assert!(sound.iter().eq(reference.iter()));
}

#[test]
fn an_export_reports_its_progress_and_stops_when_told() {
    let snapshot = snapshot();
    let rate = DeviceSampleRate::DVD_QUALITY;
    let end = arrangement_end(&snapshot).unwrap();
    let last = Cell::new(0);
    let export = ArrangementExport::render(&snapshot, rate, end, |percent| {
        assert!(percent >= last.get() && percent < 100);
        last.set(percent);
        true
    })
    .unwrap()
    .unwrap();
    assert!(last.get() > 50);
    assert!(export.stereo().iter().flatten().any(|v| *v != 0.));
    for stop in [0, 50] {
        let stopped = ArrangementExport::render(&snapshot, rate, end, |percent| percent < stop);
        assert!(stopped.unwrap().is_none());
    }
    for end in [0, u64::from(u32::MAX)] {
        assert!(matches!(
            ArrangementExport::render(&snapshot, rate, SongTick::new(end), |_| true),
            Err(JobError::Preparation(_))
        ));
    }
}

/// One canonical 44.1 kHz sample plays at both output rates and is not changed.
#[test]
fn an_export_converts_a_sample_to_the_output_rate() {
    let (mut data, _) = fixture();
    let mut assets = CanonicalAssets::default();
    let shape = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
        SourceChannelCount::try_from(1).unwrap(),
        SourceFrameCount::try_from(4096).unwrap(),
    );
    let ramp: Vec<_> = (0..4096_u16)
        .map(|frame| f32::from(frame) / 4096.0)
        .collect();
    let pcm = assets
        .insert(CanonicalAsset::from_pcm(shape, &ramp).unwrap())
        .unwrap();
    let source = &data.sampling.samples()[0];
    let sample = SampleAsset::new(
        source.id(),
        source.name().into(),
        source.description().into(),
        pcm,
        source.defaults(),
        source.source().clone(),
    );
    data.sampling = SamplingData::new(vec![sample], data.sampling.maps().to_vec()).unwrap();
    let snapshot = crate::tests::owned_patch_cases::capture(data, assets);
    let end = arrangement_end(&snapshot).unwrap();
    let lengths = [DeviceSampleRate::CD_QUALITY, DeviceSampleRate::DVD_QUALITY].map(|rate| {
        let export = ArrangementExport::render(&snapshot, rate, end, |_| true)
            .unwrap()
            .unwrap();
        assert!(export.stereo().iter().flatten().any(|v| *v != 0.));
        export.stereo().len()
    });
    assert_eq!(lengths[0] * 480 / 441, lengths[1]);
}

#[test]
fn occupied_repeat_passes_match_explicit_requests_and_limit_refuses() {
    use perty_project::{authoring::AllocationAuthority, notes::TickSpan, timeline::LoopMode};
    let (mut data, assets) = fixture();
    let length = data.patterns[0].length.as_u64();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let Placement::Pattern(first) = &mut data.placements[0] else {
        panic!()
    };
    first.loop_mode = LoopMode::Repeat;
    first.length_override = Some(TickSpan::new(length * 2));
    let first_id = first.id;
    let mut second = first.clone();
    second.id = batch.allocate().unwrap();
    second.start = SongTick::new(length * 3);
    second.loop_mode = LoopMode::Clip;
    second.length_override = None;
    let second_id = second.id;
    data.placements.push(Placement::Pattern(second));
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = crate::tests::owned_patch_cases::capture(data, assets);
    let mut settings = options();
    settings.source_stop = SongTick::new(length * 8);
    let expected = [
        PlacementSourceRequest::new(
            first_id,
            PlacementPass::new(0),
            TransportPass::new(0),
            settings.source_stop,
        ),
        PlacementSourceRequest::new(
            first_id,
            PlacementPass::new(1),
            TransportPass::new(0),
            settings.source_stop,
        ),
        PlacementSourceRequest::new(
            second_id,
            PlacementPass::new(0),
            TransportPass::new(0),
            settings.source_stop,
        ),
    ];
    assert_eq!(selected_sources(&snapshot, &settings).unwrap(), expected);
    settings.limits.passes = SourcePassCount::new(2);
    assert!(matches!(
        selected_sources(&snapshot, &settings),
        Err(JobError::Limit("offline placement passes"))
    ));
}

#[test]
fn a_wav_keeps_float_headroom_and_rejects_nonfinite_samples()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut buffer = std::io::Cursor::new(Vec::new());
    let rate = DeviceSampleRate::CD_QUALITY;
    wav::write(&mut buffer, rate, &[[1.25, -1.5]], || true)?;
    buffer.set_position(0);
    let mut reader = hound::WavReader::new(buffer)?;
    assert_eq!(reader.spec().sample_rate, rate.as_u32());
    assert_eq!(reader.spec().channels, 2);
    assert_eq!(
        reader
            .samples::<f32>()
            .collect::<std::result::Result<Vec<_>, _>>()?,
        [1.25, -1.5]
    );
    let stopped = wav::write(std::io::Cursor::new(Vec::new()), rate, &[[0.; 2]], || false);
    assert!(matches!(stopped, Err(JobError::Cancelled)));
    assert!(
        wav::write(
            std::io::Cursor::new(Vec::new()),
            rate,
            &[[0., f32::NAN]],
            || true
        )
        .is_err()
    );
    Ok(())
}
