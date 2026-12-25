//! Exact source-phase membership, independent of floating-point interpolation.
use perty_core::DeviceSampleRate;
use perty_project::{
    assets::{
        CanonicalAsset, DerivedPcmFrame, DerivedPcmRegion, PcmPreparationError,
        PcmPreparationGeometry, PcmPreparationLimits, PcmPreparationProfile, PcmPreparationQuote,
        PcmPreparationWork, PcmShape, SourceChannelCount, SourceFrameCount, SourceSampleRate,
        prepare_derived_pcm,
    },
    sampling::{SampleFrame, SampleRegion},
    snapshot_storage::SnapshotStorageBytes,
};

fn region(start: u64, end: u64) -> SampleRegion {
    SampleRegion::new(SampleFrame::new(start), SampleFrame::new(end)).unwrap()
}
fn derived(start: usize, end: usize) -> DerivedPcmRegion {
    DerivedPcmRegion::new(DerivedPcmFrame::new(start), DerivedPcmFrame::new(end)).unwrap()
}
fn shape(rate: u32, frames: u64) -> PcmShape {
    PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::new(rate).unwrap()).unwrap(),
        SourceChannelCount::try_from(2).unwrap(),
        SourceFrameCount::try_from(frames).unwrap(),
    )
}
fn profile(rate: u32) -> PcmPreparationProfile {
    PcmPreparationProfile::linear_clamped_v1(DeviceSampleRate::new(rate).unwrap()).unwrap()
}

#[test]
fn every_projected_interval_matches_exact_rational_source_phase_membership() {
    // The oracle enumerates output phases and asks membership directly. It does
    // not implement ceiling division or use the projection under test.
    for source_rate in 1..=8 {
        for target_rate in 1..=8 {
            for origin in [0, 3, (1_u64 << 54) + 1] {
                let selected = region(origin, origin + 7);
                let geometry = PcmPreparationGeometry::for_source(
                    shape(source_rate, selected.end().as_u64()),
                    selected,
                    profile(target_rate),
                )
                .unwrap();
                // The bound 56 is independent of the computed geometry and is
                // sufficient for every rate pair in this sweep.
                let expected_frames = (0_u64..=56)
                    .filter(|frame| frame * u64::from(source_rate) < 7 * u64::from(target_rate))
                    .count();
                assert_eq!(geometry.frames().as_usize(), expected_frames);
                for start in 0..7 {
                    for end in start + 1..=7 {
                        let mut expected = Vec::new();
                        for frame in 0..expected_frames {
                            let phase = u128::try_from(frame).unwrap() * u128::from(source_rate);
                            if phase >= u128::from(start) * u128::from(target_rate)
                                && phase < u128::from(end) * u128::from(target_rate)
                            {
                                expected.push(frame);
                            }
                        }
                        let projected =
                            geometry.project_region(region(origin + start, origin + end));
                        if expected.is_empty() {
                            assert!(matches!(
                                projected,
                                Err(PcmPreparationError::CollapsedRegion)
                            ));
                        } else {
                            let projected = projected.unwrap();
                            assert_eq!(
                                (projected.start().as_usize()..projected.end().as_usize())
                                    .collect::<Vec<_>>(),
                                expected,
                                "source {source_rate}, target {target_rate}, origin {origin}, {start}..{end}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn quote_and_projected_crop_share_one_exact_grid_and_refuse_outside_boundaries() {
    let shape = shape(44_100, 200);
    let crop = region(17, 117);
    let target = profile(48_000);
    let geometry = PcmPreparationGeometry::for_source(shape, crop, target).unwrap();
    let mut quote = None;
    let measured = allocation_counter::measure(|| {
        quote = Some(PcmPreparationQuote::for_source(shape, crop, target).unwrap());
        assert_eq!(geometry.project_region(crop).unwrap(), derived(0, 109));
        assert_eq!(
            geometry.project_region(region(18, 116)).unwrap(),
            derived(2, 108)
        );
        for boundary in [16, 118, u64::MAX] {
            assert!(matches!(
                geometry.project_boundary(SampleFrame::new(boundary)),
                Err(PcmPreparationError::Geometry)
            ));
        }
        for outside in [region(16, 18), region(116, 118)] {
            assert!(matches!(
                geometry.project_region(outside),
                Err(PcmPreparationError::Geometry)
            ));
        }
    });
    assert_eq!(measured.count_total, 0);
    let quote = quote.unwrap();
    assert_eq!(quote.geometry(), geometry);
    assert_eq!(quote.frames(), geometry.frames());
    assert_eq!(quote.values().as_usize(), 109 * 2);
    assert_eq!(geometry.source_region(), crop);
    assert_eq!(geometry.profile(), target);
}

#[test]
fn downsampling_refuses_collapsed_loops_and_overflow_without_widening_or_clamping() {
    let geometry =
        PcmPreparationGeometry::for_source(shape(8, 12), region(4, 12), profile(2)).unwrap();
    assert_eq!(
        geometry.project_region(region(4, 12)).unwrap(),
        derived(0, 2)
    );
    assert_eq!(
        geometry.project_region(region(4, 5)).unwrap(),
        derived(0, 1)
    );
    assert!(matches!(
        geometry.project_region(region(5, 8)),
        Err(PcmPreparationError::CollapsedRegion)
    ));
    assert_eq!(
        geometry.project_region(region(8, 12)).unwrap(),
        derived(1, 2)
    );
    assert!(matches!(
        PcmPreparationGeometry::for_source(shape(1, u64::MAX), region(0, u64::MAX), profile(2)),
        Err(PcmPreparationError::Geometry)
    ));
    assert!(matches!(
        PcmPreparationGeometry::for_source(shape(4, 12), region(4, 13), profile(4)),
        Err(PcmPreparationError::Geometry)
    ));
}

#[test]
fn actual_stereo_ramp_evaluation_and_its_owned_geometry_share_the_rational_grid() {
    let values: Vec<_> = (0..12)
        .flat_map(|frame| {
            let value = f32::from(u8::try_from(frame).unwrap());
            [value, -value]
        })
        .collect();
    for source_rate in 1..=8 {
        let lease = CanonicalAsset::from_pcm(shape(source_rate, 12), &values)
            .unwrap()
            .into_lease();
        for target_rate in 1..=8 {
            for origin in 1..=3 {
                let selected = region(origin, origin + 7);
                let data = prepare_derived_pcm(
                    &lease,
                    selected,
                    profile(target_rate),
                    PcmPreparationLimits {
                        storage: SnapshotStorageBytes::new(16_384),
                        work: PcmPreparationWork::new(112),
                    },
                )
                .unwrap();
                let geometry = data.geometry();
                let selected_output = geometry.project_region(selected).unwrap();
                assert_eq!(selected_output.length(), data.frames());
                assert_eq!(geometry.source_region(), selected);
                assert_eq!(geometry.profile(), data.profile());
                let expected_frames = (0_u64..=56)
                    .filter(|frame| frame * u64::from(source_rate) < 7 * u64::from(target_rate))
                    .count();
                assert_eq!(data.interleaved().len(), expected_frames * 2);
                for (frame, actual) in data.interleaved().as_chunks::<2>().0.iter().enumerate() {
                    let numerator = origin * u64::from(target_rate)
                        + u64::try_from(frame).unwrap() * u64::from(source_rate);
                    let position = f32::from(u16::try_from(numerator).unwrap())
                        / f32::from(u8::try_from(target_rate).unwrap());
                    let expected = position.min(f32::from(u8::try_from(origin + 6).unwrap()));
                    assert_eq!(actual, &[expected, -expected]);
                }
            }
        }
    }
    assert!(DerivedPcmRegion::new(DerivedPcmFrame::new(2), DerivedPcmFrame::new(2)).is_err());
    assert!(DerivedPcmRegion::new(DerivedPcmFrame::new(3), DerivedPcmFrame::new(2)).is_err());
}
