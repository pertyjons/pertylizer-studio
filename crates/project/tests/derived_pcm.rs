//! Actual source-region preparation. Core rendering is a synthetic voice consumer.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/derived_pcm_render.rs"]
mod renderer;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;

use perty_core::DeviceSampleRate;
use perty_project::{
    assets::{
        AssetEncoding, CanonicalAsset, CanonicalAssetLease, PcmPreparationError,
        PcmPreparationLimits, PcmPreparationProfile, PcmPreparationQuote, PcmPreparationWork,
        PcmShape, SourceChannelCount, SourceFrameCount, SourceSampleRate, prepare_derived_pcm,
    },
    format::SemanticProjectDigest,
    sampling::{SampleFrame, SampleRegion},
    snapshot_storage::SnapshotStorageBytes,
};

fn region(start: u64, end: u64) -> SampleRegion {
    SampleRegion::new(SampleFrame::new(start), SampleFrame::new(end)).unwrap()
}
fn profile(rate: u32) -> PcmPreparationProfile {
    PcmPreparationProfile::linear_clamped_v1(DeviceSampleRate::new(rate).unwrap()).unwrap()
}
fn source(rate: u32, channels: u32, values: &[f32]) -> CanonicalAssetLease {
    CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(DeviceSampleRate::new(rate).unwrap()).unwrap(),
            SourceChannelCount::try_from(channels).unwrap(),
            SourceFrameCount::try_from(u64::try_from(values.len()).unwrap() / u64::from(channels))
                .unwrap(),
        ),
        values,
    )
    .unwrap()
    .into_lease()
}
fn limits() -> PcmPreparationLimits {
    PcmPreparationLimits {
        storage: SnapshotStorageBytes::new(16_000_000),
        work: PcmPreparationWork::new(1_000_000),
    }
}

#[test]
fn stereo_interpolation_uses_selected_region_and_clamped_tail_without_outside_audio() {
    let source = source(4, 2, &[99.0, -99.0, 0.0, 10.0, 2.0, 14.0, -99.0, 99.0]);
    let data = prepare_derived_pcm(&source, region(1, 3), profile(8), limits()).unwrap();
    assert_eq!(data.frames().as_usize(), 4);
    assert_eq!(
        data.interleaved(),
        &[0.0, 10.0, 1.0, 12.0, 2.0, 14.0, 2.0, 14.0]
    );
    assert_eq!(data.key().source(), source.asset().id());
    assert_eq!(data.key().region(), region(1, 3));
    assert_eq!(data.key().profile(), profile(8));
    assert_ne!(
        data.key(),
        prepare_derived_pcm(&source, region(0, 2), profile(8), limits())
            .unwrap()
            .key()
    );
    assert_ne!(
        data.key(),
        prepare_derived_pcm(&source, region(1, 3), profile(4), limits())
            .unwrap()
            .key()
    );
}

#[test]
fn identity_grid_and_upsampled_grid_preserve_exact_source_bits_and_extremes_stay_finite() {
    let values = [f32::MAX, -f32::MAX, -0.0, f32::from_bits(1)];
    let source = source(4, 1, &values);
    let same = prepare_derived_pcm(&source, region(0, 4), profile(4), limits()).unwrap();
    assert_eq!(
        same.interleaved()
            .iter()
            .map(|v| v.to_bits())
            .collect::<Vec<_>>(),
        values.map(f32::to_bits)
    );
    let double = prepare_derived_pcm(&source, region(0, 4), profile(8), limits()).unwrap();
    assert!(double.interleaved().iter().all(|v| v.is_finite()));
    assert_eq!(
        double
            .interleaved()
            .iter()
            .step_by(2)
            .map(|v| v.to_bits())
            .collect::<Vec<_>>(),
        values.map(f32::to_bits)
    );
}

#[test]
fn nonintegral_and_downsample_geometry_are_integer_ceil_and_never_rewrite_source() {
    let source = source(4, 1, &[0.0, 2.0, 4.0]);
    let bytes = source.asset().bytes().to_vec();
    let seven = prepare_derived_pcm(&source, region(0, 3), profile(7), limits()).unwrap();
    assert_eq!(seven.frames().as_usize(), 6);
    assert_eq!(seven.interleaved()[0], 0.0);
    assert_eq!(seven.interleaved()[1], 8.0 / 7.0);
    assert_eq!(seven.interleaved()[5], 4.0);
    let two = prepare_derived_pcm(&source, region(0, 3), profile(2), limits()).unwrap();
    assert_eq!(two.interleaved(), &[0.0, 4.0]);
    assert_eq!(source.asset().bytes(), bytes);
}

#[test]
fn ordinary_storage_and_work_refusals_allocate_nothing_and_exact_quote_admits() {
    let source = source(4, 1, &[0.0, 1.0, 2.0, 3.0]);
    let selected = region(0, 4);
    let target = profile(8);
    let quote =
        PcmPreparationQuote::for_source(source.asset().pcm_shape().unwrap(), selected, target)
            .unwrap();
    for (index, grant) in [
        PcmPreparationLimits {
            storage: SnapshotStorageBytes::new(quote.storage_bytes().as_u64() - 1),
            work: quote.work(),
        },
        PcmPreparationLimits {
            storage: quote.storage_bytes(),
            work: PcmPreparationWork::new(quote.work().get() - 1),
        },
    ]
    .into_iter()
    .enumerate()
    {
        let measured = allocation_counter::measure(|| {
            assert!(matches!(
                (index, prepare_derived_pcm(&source, selected, target, grant)),
                (0, Err(PcmPreparationError::StorageLimit { .. }))
                    | (1, Err(PcmPreparationError::WorkLimit { .. }))
            ));
        });
        assert_eq!(measured.count_total, 0);
    }
    let data = prepare_derived_pcm(
        &source,
        selected,
        target,
        PcmPreparationLimits {
            storage: quote.storage_bytes(),
            work: quote.work(),
        },
    )
    .unwrap();
    assert_eq!(data.storage_bytes(), quote.storage_bytes());
    assert_eq!(data.interleaved().len(), quote.values().as_usize());
}

#[test]
fn invalid_rate_region_encoding_and_overflow_refuse() {
    assert!(DeviceSampleRate::new(0).is_err());
    let pcm = source(4, 1, &[0.0]);
    assert!(matches!(
        prepare_derived_pcm(&pcm, region(0, 2), profile(4), limits()),
        Err(PcmPreparationError::Geometry)
    ));
    let opaque = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        b"opaque".to_vec().into_boxed_slice(),
    )
    .unwrap()
    .into_lease();
    assert!(matches!(
        prepare_derived_pcm(&opaque, region(0, 1), profile(4), limits()),
        Err(PcmPreparationError::Encoding)
    ));
    let huge = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::new(1).unwrap()).unwrap(),
        SourceChannelCount::try_from(u32::MAX).unwrap(),
        SourceFrameCount::try_from(u64::MAX).unwrap(),
    );
    assert!(PcmPreparationQuote::for_source(huge, region(0, u64::MAX), profile(u32::MAX)).is_err());
}

#[test]
fn one_canonical_asset_and_native_digest_survive_preparation_and_actual_core_render_at_two_rates() {
    let (candidate, assets) = sample_map_fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let digest = SemanticProjectDigest::of(&document).unwrap();
    let id = document.data().sampling.samples()[0].pcm();
    let lease = assets.lease(id, AssetEncoding::PcmF32LeV1).unwrap();
    let original = lease.asset().bytes().to_vec();
    let selected = document.data().sampling.maps()[0].zones()[0]
        .settings()
        .region();
    let first = prepare_derived_pcm(&lease, selected, profile(44_100), limits()).unwrap();
    let second = prepare_derived_pcm(&lease, selected, profile(48_000), limits()).unwrap();
    assert_ne!(first.key(), second.key());
    assert_eq!(
        (first.frames().as_usize(), second.frames().as_usize()),
        (8, 9)
    );
    let cache = std::collections::HashMap::from([(first.key(), &first), (second.key(), &second)]);
    assert_eq!(cache.len(), 2);
    for key in [first.key(), second.key()] {
        let data = cache[&key];
        assert!(data.can_reuse_for(&lease, selected, key.profile()).unwrap());
        assert_eq!(data.source().asset().id(), id);
        assert_eq!(data.source().asset().bytes(), original);
        let rendered = renderer::render(data);
        assert_eq!(&rendered[..data.frames().as_usize()], data.interleaved());
        assert!(rendered.iter().any(|value| *value != 0.0));
        assert!(
            rendered[data.frames().as_usize()..]
                .iter()
                .all(|value| *value == 0.0)
        );
    }
    assert_eq!(SemanticProjectDigest::of(&document).unwrap(), digest);
    assert_eq!(
        assets.get(id, AssetEncoding::PcmF32LeV1).unwrap().bytes(),
        original
    );
}
