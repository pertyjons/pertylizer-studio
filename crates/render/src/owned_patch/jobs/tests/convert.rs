//! Sample conversion beside rendering.
use super::*;

#[test]
fn conversion_and_render_share_the_registry_and_keep_original_assets_after_edits() {
    use conversion::WaveEncoding;
    for encoding in [
        WaveEncoding::Float32,
        WaveEncoding::Pcm16,
        WaveEncoding::Pcm24,
    ] {
        convert_wave_encoding(encoding);
    }
}

fn convert_wave_encoding(encoding: conversion::WaveEncoding) {
    use conversion::{WaveConversionRequest, WaveEncoding};
    use perty_project::{
        assets::{AssetEncoding, CanonicalAsset},
        sampling::{SampleAsset, SampleOrigin, SampleSource, SamplingData},
    };
    let mut bytes = std::io::Cursor::new(Vec::new());
    let (format, bits) = match encoding {
        WaveEncoding::Float32 => (hound::SampleFormat::Float, 32),
        WaveEncoding::Pcm16 => (hound::SampleFormat::Int, 16),
        WaveEncoding::Pcm24 => (hound::SampleFormat::Int, 24),
    };
    let mut writer = hound::WavWriter::new(
        &mut bytes,
        hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            sample_format: format,
            bits_per_sample: bits,
        },
    )
    .unwrap();
    for _ in 0..1024 {
        match encoding {
            WaveEncoding::Float32 => {
                for value in [0.0_f32, 1.0, -1.0, 0.5] {
                    writer.write_sample(value).unwrap();
                }
            }
            WaveEncoding::Pcm16 => {
                for value in [0_i16, i16::MAX, i16::MIN, 16_384] {
                    writer.write_sample(value).unwrap();
                }
            }
            WaveEncoding::Pcm24 => {
                for value in [0_i32, 8_388_607, -8_388_608, 4_194_304] {
                    writer.write_sample(value).unwrap();
                }
            }
        }
    }
    writer.finalize().unwrap();
    let original = bytes.into_inner();
    let values = match encoding {
        WaveEncoding::Float32 => [0.0_f32, 1.0, -1.0, 0.5],
        WaveEncoding::Pcm16 => [0.0, 1.0, -32_768.0 / 32_767.0, 16_384.0 / 32_767.0],
        WaveEncoding::Pcm24 => [
            0.0,
            1.0,
            -8_388_608.0 / 8_388_607.0,
            4_194_304.0 / 8_388_607.0,
        ],
    };
    let expected: Vec<f32> = values.into_iter().cycle().take(4096).collect();
    let (mut data, mut assets) = fixture();
    let shape = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::new(44_100).unwrap()).unwrap(),
        SourceChannelCount::try_from(1).unwrap(),
        SourceFrameCount::try_from(4096).unwrap(),
    );
    let pcm = assets
        .insert(CanonicalAsset::from_pcm(shape, &expected).unwrap())
        .unwrap();
    let source = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                original.clone().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let sample = &data.sampling.samples()[0];
    let sample = SampleAsset::new(
        sample.id(),
        sample.name().into(),
        sample.description().into(),
        pcm,
        sample.defaults(),
        SampleSource::new(SampleOrigin::Imported { path_hint: None }, Some(source)),
    );
    data.sampling = SamplingData::new(vec![sample], data.sampling.maps().to_vec()).unwrap();
    let mut service = service_from_candidate(data, assets);
    let snapshot = service.read().snapshot().clone();
    let mut jobs = registry();
    let mut request = WaveConversionRequest {
        source,
        source_bytes: JobBytes::new(100_000),
        pcm_bytes: JobBytes::new(100_000),
    };
    request.source_bytes = JobBytes::new(1);
    assert!(matches!(
        conversion::admit(&mut jobs, &service, snapshot.revision().expected(), request),
        Err(JobError::Limit("conversion source bytes"))
    ));
    assert!(jobs.list().unwrap().is_empty());
    request.source_bytes = JobBytes::new(100_000);
    let converted =
        conversion::admit(&mut jobs, &service, snapshot.revision().expected(), request).unwrap();
    let rendered = admit(
        &mut jobs,
        &service,
        snapshot.revision().expected(),
        options(AudioJobKind::Render),
    )
    .unwrap();
    assert_eq!(jobs.list().unwrap().len(), 2);
    silence(&mut service);
    let editing = service.read().snapshot().revision();
    jobs.dispatch().unwrap();
    assert_eq!(finish(&mut jobs, converted).state, JobState::Succeeded);
    jobs.dispatch().unwrap();
    assert_eq!(finish(&mut jobs, rendered).state, JobState::Succeeded);
    let result = jobs.result(converted).unwrap();
    let NativeJobResult::WaveConversion(payload) = result.payload.as_ref().unwrap().as_ref() else {
        panic!()
    };
    assert_eq!(payload.revision, snapshot.revision());
    assert_eq!(payload.original.asset().id(), source);
    assert_eq!(payload.original.asset().bytes(), original);
    assert_eq!(payload.encoding, encoding);
    assert_eq!(payload.shape, shape);
    assert_eq!(payload.pcm.id(), pcm);
    assert_eq!(
        payload.pcm.bytes(),
        snapshot
            .assets()
            .get(pcm, AssetEncoding::PcmF32LeV1)
            .unwrap()
            .bytes()
    );
    let render_result = jobs.result(rendered).unwrap();
    let NativeJobOutput::Render(samples) = &audio(&render_result).output else {
        panic!()
    };
    assert!(samples.iter().any(|sample| *sample != 0.0));
    assert_eq!(audio(&render_result).revision, snapshot.revision());
    assert_eq!(service.read().snapshot().revision(), editing);
    assert_eq!(service.read().runtime().audible(), None);
    let converted_token = result.observation.token.unwrap();
    let render_token = render_result.observation.token.unwrap();
    drop(result);
    drop(render_result);
    jobs.forget(converted_token).unwrap();
    jobs.forget(render_token).unwrap();
    let cancelled = conversion::admit(&mut jobs, &service, editing.expected(), request).unwrap();
    assert_eq!(jobs.cancel(cancelled).unwrap(), CancelOutcome::Requested);
    let cancelled = finish(&mut jobs, cancelled);
    assert_eq!(cancelled.state, JobState::Cancelled);
    jobs.forget(cancelled.token.unwrap()).unwrap();
}
