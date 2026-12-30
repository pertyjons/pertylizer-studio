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
    let output = Output::new();
    let destination = output.wav();
    let settings = || {
        let mut settings = options();
        settings.shape = PcmShape::new(rate, settings.shape.channels(), settings.shape.frames());
        settings.limits.pcm_profile =
            perty_project::assets::PcmPreparationProfile::linear_clamped_v1(rate.as_device_rate())
                .unwrap();
        settings
    };
    let export = admit(
        &mut jobs,
        &service,
        snapshot.revision().expected(),
        settings(),
        destination.clone(),
    )
    .unwrap();
    silence(&mut service);
    assert!(output.is_empty());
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
    let retained = jobs.result(export).unwrap();
    let result = retained.payload.as_ref().unwrap();
    assert_eq!(result.revision, snapshot.revision());
    assert_eq!(result.shape.rate(), rate);
    let bytes = std::fs::read(&destination).unwrap();
    assert_eq!(result.artifact.bytes.get(), bytes.len());
    assert_eq!(
        result.artifact.digest,
        OutputDigest::from_sha256(Sha256::digest(&bytes).into())
    );
    assert_eq!(
        observation.publications[0].prepared_digest,
        Some(result.artifact.digest)
    );
    let spec = hound::WavReader::open(&destination).unwrap().spec();
    assert_eq!(spec.channels, 2);
    assert_eq!(spec.sample_rate, rate.as_device_rate().as_u32());
    assert_eq!(spec.bits_per_sample, 32);
    assert_eq!(spec.sample_format, hound::SampleFormat::Float);
    let samples = samples(&destination);
    assert_eq!(samples.len(), 8192 * 2);
    assert!(samples.iter().any(|sample| *sample != 0.0));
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
    let token = retained.observation.token.unwrap();
    drop(retained);
    jobs.forget(token).unwrap();
    // The file is there already, so the next export leaves it alone.
    let id = admit(
        &mut jobs,
        &service,
        service.read().snapshot().revision().expected(),
        settings(),
        destination.clone(),
    )
    .unwrap();
    jobs.dispatch().unwrap();
    let refused = finish(&mut jobs, id);
    assert_eq!(refused.state, JobState::Failed);
    assert!(matches!(
        refused.publications[0].outcome,
        PublicationOutcome::Failed(_)
    ));
    assert_eq!(std::fs::read(&destination).unwrap(), bytes);
    assert_eq!(std::fs::read_dir(&output.0).unwrap().count(), 1);
    jobs.forget(refused.token.unwrap()).unwrap();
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
