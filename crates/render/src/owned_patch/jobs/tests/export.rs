//! WAV export.
use super::*;

#[test]
fn real_wav_export_keeps_pinned_pcm_and_records_actual_publication_and_sync() {
    for rate in [44_100, 48_000] {
        export_at_rate(SourceSampleRate::try_from(DeviceSampleRate::new(rate).unwrap()).unwrap());
    }
}

fn export_at_rate(rate: SourceSampleRate) {
    use perty_project::{
        assets::{CanonicalAsset, CanonicalAssets},
        sampling::{SampleAsset, SamplingData},
    };
    let (mut data, _) = fixture();
    let mut assets = CanonicalAssets::default();
    // One unchanged canonical 44.1-kHz source is rendered/exported at both
    // requested rates. The 48-kHz job derives its own disposable PCM image.
    let pcm = assets
        .insert(
            CanonicalAsset::from_pcm(
                PcmShape::new(
                    SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
                    SourceChannelCount::try_from(1).unwrap(),
                    SourceFrameCount::try_from(4096).unwrap(),
                ),
                &(0..4096)
                    .map(|frame| f32::from(u16::try_from(frame).unwrap()) / 4096.0)
                    .collect::<Vec<_>>(),
            )
            .unwrap(),
        )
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
    let mut service = service_from_candidate(data, assets);
    let snapshot = service.read().snapshot().clone();
    let canonical = snapshot
        .assets()
        .get(pcm, perty_project::assets::AssetEncoding::PcmF32LeV1)
        .unwrap()
        .bytes()
        .to_vec();
    let mut jobs = registry();
    let mut token = [0_u8; 16];
    getrandom::fill(&mut token).unwrap();
    let directory = std::env::temp_dir().join(format!(
        "pertylizer-native-wav-{:032x}",
        u128::from_le_bytes(token)
    ));
    std::fs::create_dir(&directory).unwrap();
    let destination = directory.join("render.wav");
    std::fs::write(&destination, b"previous output").unwrap();
    let mut mismatched = options(AudioJobKind::ExportWav);
    mismatched.shape = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::DVD_QUALITY).unwrap(),
        mismatched.shape.channels(),
        mismatched.shape.frames(),
    );
    mismatched.destination = Some(destination.clone());
    assert!(
        matches!(admit(&mut jobs, &service, snapshot.revision().expected(), mismatched), Err(JobError::Preparation(reason)) if reason.contains("compiler PCM profile mismatch"))
    );
    assert!(jobs.list().unwrap().is_empty());
    assert_eq!(std::fs::read(&destination).unwrap(), b"previous output");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&destination, std::fs::Permissions::from_mode(0o640)).unwrap();
    }
    let mut export_options = options(AudioJobKind::ExportWav);
    export_options.shape = PcmShape::new(
        rate,
        export_options.shape.channels(),
        export_options.shape.frames(),
    );
    export_options.limits.pcm_profile =
        perty_project::assets::PcmPreparationProfile::linear_clamped_v1(rate.as_device_rate())
            .unwrap();
    export_options.destination = Some(destination.clone());
    let export = admit(
        &mut jobs,
        &service,
        snapshot.revision().expected(),
        export_options,
    )
    .unwrap();
    let mut render_options = options(AudioJobKind::Render);
    render_options.shape = PcmShape::new(
        rate,
        render_options.shape.channels(),
        render_options.shape.frames(),
    );
    render_options.limits.pcm_profile =
        perty_project::assets::PcmPreparationProfile::linear_clamped_v1(rate.as_device_rate())
            .unwrap();
    let render = admit(
        &mut jobs,
        &service,
        snapshot.revision().expected(),
        render_options,
    )
    .unwrap();
    silence(&mut service);
    assert_eq!(std::fs::read(&destination).unwrap(), b"previous output");
    jobs.dispatch().unwrap();
    let observation = finish(&mut jobs, export);
    assert_eq!(
        observation.state,
        JobState::Succeeded,
        "{:?}",
        observation.diagnostics
    );
    assert_eq!(
        observation.publications[0].outcome,
        PublicationOutcome::Published
    );
    assert_eq!(
        observation.publications[0].durability,
        Some(PublicationDurability::Synced)
    );
    assert_eq!(
        observation.temporaries[0].outcome,
        TemporaryOutcome::Removed
    );
    jobs.dispatch().unwrap();
    assert_eq!(finish(&mut jobs, render).state, JobState::Succeeded);
    let exported = jobs.result(export).unwrap();
    let rendered = jobs.result(render).unwrap();
    let result = audio(&exported);
    assert_eq!(result.revision, snapshot.revision());
    assert_eq!(result.shape.rate(), rate);
    let NativeJobOutput::Export(artifact) = &result.output else {
        panic!()
    };
    let bytes = std::fs::read(&destination).unwrap();
    assert_eq!(artifact.bytes.get(), bytes.len());
    assert_eq!(
        artifact.digest,
        OutputDigest::from_sha256(Sha256::digest(&bytes).into())
    );
    assert_eq!(
        observation.publications[0].prepared_digest,
        Some(artifact.digest)
    );
    let mut wav = hound::WavReader::open(&destination).unwrap();
    assert_eq!(wav.spec().channels, 2);
    assert_eq!(wav.spec().sample_rate, rate.as_device_rate().as_u32());
    assert_eq!(wav.spec().bits_per_sample, 32);
    assert_eq!(wav.spec().sample_format, hound::SampleFormat::Float);
    let samples = wav
        .samples::<f32>()
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(samples.len(), 8192 * 2);
    let NativeJobOutput::Render(reference) = &audio(&rendered).output else {
        panic!()
    };
    assert!(samples.iter().eq(reference.iter()));
    assert!(samples.iter().any(|sample| *sample != 0.0));
    assert_eq!(result.digest, audio(&rendered).digest);
    let original = snapshot
        .assets()
        .get(pcm, perty_project::assets::AssetEncoding::PcmF32LeV1)
        .unwrap();
    assert_eq!(original.id(), pcm);
    assert_eq!(original.bytes(), canonical);
    assert_eq!(
        original.pcm_shape().unwrap().rate().as_device_rate(),
        DeviceSampleRate::CD_QUALITY
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&destination)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o640
        );
    }
    let export_token = exported.observation.token.unwrap();
    let render_token = rendered.observation.token.unwrap();
    drop(exported);
    drop(rendered);
    jobs.forget(export_token).unwrap();
    jobs.forget(render_token).unwrap();
    let mut cancelled = options(AudioJobKind::ExportNewWav);
    cancelled.shape = PcmShape::new(rate, cancelled.shape.channels(), cancelled.shape.frames());
    cancelled.limits.pcm_profile =
        perty_project::assets::PcmPreparationProfile::linear_clamped_v1(rate.as_device_rate())
            .unwrap();
    cancelled.destination = Some(destination.clone());
    let id = admit(
        &mut jobs,
        &service,
        service.read().snapshot().revision().expected(),
        cancelled,
    )
    .unwrap();
    assert_eq!(jobs.cancel(id).unwrap(), CancelOutcome::Requested);
    let cancelled = finish(&mut jobs, id);
    assert_eq!(cancelled.state, JobState::Cancelled);
    assert_eq!(std::fs::read(&destination).unwrap(), bytes);
    jobs.forget(cancelled.token.unwrap()).unwrap();
    drop(wav);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn preview_wav_preserves_float_headroom_and_rejects_nonfinite_samples()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut buffer = std::io::Cursor::new(Vec::new());
    let rate = DeviceSampleRate::CD_QUALITY;
    wav::write_preview(&mut buffer, rate, &[[1.25, -1.5]])?;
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
    assert!(wav::write_preview(std::io::Cursor::new(Vec::new()), rate, &[[0., f32::NAN]]).is_err());
    Ok(())
}
