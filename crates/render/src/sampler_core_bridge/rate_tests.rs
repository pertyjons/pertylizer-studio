use super::*;
use crate::tests::owned_patch_cases::capture;
use perty_project::{
    authoring::AllocationAuthority,
    sampling::{
        SampleFrame as SourceFrame, SampleFrameLength, SampleLoop, SampleMap as AuthoredMap,
        SampleRegion as SourceRegion, SampleZone as AuthoredZone, SampleZoneSettings, SamplingData,
    },
};

fn host(rate: u32) -> HostProfile {
    HostProfile::harness(
        SampleRate::new(perty_core::DeviceSampleRate::new(rate).unwrap().as_f32()).unwrap(),
        perty_engine::time::FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .unwrap()
}

fn source_region(start: u64, end: u64) -> SourceRegion {
    SourceRegion::new(SourceFrame::new(start), SourceFrame::new(end)).unwrap()
}

#[test]
fn one_bank_keeps_rate_specific_images_and_quotes_actual_cold_and_warm_overlap() {
    let (snapshot, _, node) = storage_tests::fixture(2);
    let tuning = &snapshot.document().data().tunings[0];
    let mut bank = SamplerResourceBank::new(&snapshot, PreparedBytes::measured(4096));
    let original = snapshot.assets().clone();
    for rate in [44_100, 48_000, 96_000, 48_000, 44_100] {
        let target = host(rate);
        let before = bank.storage_backing_bytes().unwrap();
        let mut quote = None;
        let measured = allocation_counter::measure(|| {
            quote = Some(bank.storage_quote(&node, target).unwrap());
        });
        assert_eq!(measured.count_total, 0);
        let quote = quote.unwrap();
        let mut result = None;
        let measured = allocation_counter::measure(|| {
            result = Some(bank.prepare(&node, tuning, target).unwrap());
        });
        let result = result.unwrap();
        assert!(measured.bytes_max + before.get() <= quote.construction_backing_bound().get());
        let retained = storage::add(
            bank.storage_backing_bytes().unwrap(),
            result.map_backing_bytes().unwrap(),
        )
        .unwrap();
        assert!(retained.get() <= quote.retained_backing_bound().get());
        assert_eq!(
            measured.bytes_current + i64::try_from(before.get()).unwrap(),
            i64::try_from(retained.get()).unwrap()
        );
        let pcm = &bank.samples()[result.map.zones()[0].sample().index()];
        assert_eq!(pcm.rate(), target.capabilities().sample_rate());
        let expected = match rate {
            44_100 => 8,
            48_000 => 9,
            96_000 => 18,
            _ => unreachable!(),
        };
        assert_eq!(pcm.frames().len(), expected * 2);
        assert_eq!(result.map.zones()[0].region().end().as_index(), expected);
    }
    assert_eq!(bank.samples().len(), 3);
    assert_eq!(bank.used().get(), (8 + 9 + 18) * 2 * 4);
    for asset in original.iter() {
        let actual = snapshot.assets().get(asset.id(), asset.encoding()).unwrap();
        assert_eq!(actual.bytes(), asset.bytes());
    }
}

fn cropped(looping: bool) -> (ProjectSnapshot, SamplerDefinition) {
    let (snapshot, mut node, _) = storage_tests::fixture(1);
    let mut data = snapshot.document().candidate();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let map = &data.sampling.maps()[0];
    let original = map.zones()[0];
    let settings = |region, loop_region| {
        let previous = original.settings();
        SampleZoneSettings::new(
            previous.keys(),
            previous.velocities(),
            previous.root_key(),
            previous.fine_tune(),
            region,
            loop_region,
            previous.gain(),
        )
        .unwrap()
    };
    let zones = if looping {
        node.play_mode = perty_project::choices::SamplerPlayMode::Loop;
        vec![AuthoredZone::new(
            original.id(),
            original.sample(),
            settings(
                source_region(1, 7),
                Some(SampleLoop::new(
                    source_region(2, 3),
                    SampleFrameLength::new(0),
                )),
            ),
        )]
    } else {
        vec![
            AuthoredZone::new(
                original.id(),
                original.sample(),
                settings(source_region(0, 4), None),
            ),
            AuthoredZone::new(
                batch.allocate().unwrap(),
                original.sample(),
                settings(source_region(2, 6), None),
            ),
        ]
    };
    let map = AuthoredMap::new(map.id(), map.name().into(), map.selection(), zones).unwrap();
    data.sampling = SamplingData::new(data.sampling.samples().to_vec(), vec![map]).unwrap();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    (capture(data, snapshot.assets().clone()), node)
}

#[test]
fn differing_rate_crops_have_distinct_images_while_identical_rate_crops_share_exact_source() {
    let (snapshot, node) = cropped(false);
    let tuning = &snapshot.document().data().tunings[0];
    let mut bank = SamplerResourceBank::new(&snapshot, PreparedBytes::measured(4096));
    let native = bank.prepare(&node, tuning, host(44_100)).unwrap();
    assert_eq!(bank.samples().len(), 1);
    assert_eq!(
        (
            native.map.zones()[0].region().start().as_index(),
            native.map.zones()[0].region().end().as_index()
        ),
        (0, 4)
    );
    assert_eq!(
        (
            native.map.zones()[1].region().start().as_index(),
            native.map.zones()[1].region().end().as_index()
        ),
        (2, 6)
    );
    assert_eq!(
        native.map.zones()[0].sample(),
        native.map.zones()[1].sample()
    );
    let derived = bank.prepare(&node, tuning, host(48_000)).unwrap();
    assert_eq!(bank.samples().len(), 3);
    assert_ne!(
        derived.map.zones()[0].sample(),
        derived.map.zones()[1].sample()
    );
    for (zone, tail) in derived.map.zones().iter().zip([-0.75, 0.25]) {
        assert_eq!(zone.region().start().as_index(), 0);
        assert_eq!(zone.region().end().as_index(), 5);
        assert_eq!(
            bank.samples()[zone.sample().index()].frames().last(),
            Some(&tail)
        );
    }
    let cached = bank.prepare(&node, tuning, host(48_000)).unwrap();
    assert_eq!(cached.map, derived.map);
    assert_eq!(bank.samples().len(), 3);
}

#[test]
fn loop_projection_is_used_and_collapsed_loop_refusal_keeps_the_accepted_bank() {
    let (snapshot, node) = cropped(true);
    let tuning = &snapshot.document().data().tunings[0];
    let mut bank = SamplerResourceBank::new(&snapshot, PreparedBytes::measured(4096));
    let native = bank.prepare(&node, tuning, host(44_100)).unwrap();
    let native_zone = &native.map.zones()[0];
    assert_eq!(
        (
            native_zone.region().start().as_index(),
            native_zone.region().end().as_index()
        ),
        (1, 7)
    );
    let native_loop = native_zone.loop_region().unwrap();
    assert_eq!(
        (native_loop.start().as_index(), native_loop.end().as_index()),
        (2, 3)
    );
    let accepted = bank.prepare(&node, tuning, host(48_000)).unwrap();
    let zone = &accepted.map.zones()[0];
    assert_eq!(zone.region().end().as_index(), 7);
    let looping = zone.loop_region().unwrap();
    assert_eq!(
        (looping.start().as_index(), looping.end().as_index()),
        (2, 3)
    );
    let samples = bank.samples.clone();
    let keys = bank.assets.clone();
    let used = bank.used;
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            bank.prepare(&node, tuning, host(8_000)),
            Err(BridgeError::Preparation(
                PcmPreparationError::CollapsedRegion
            ))
        ));
    });
    assert_eq!(measured.bytes_current, 0);
    assert_eq!(bank.samples, samples);
    assert_eq!(bank.assets, keys);
    assert_eq!(bank.used, used);
}

#[test]
fn fractional_host_rate_refuses_before_bank_allocation_or_mutation() {
    let (snapshot, node, _) = storage_tests::fixture(1);
    let target = HostProfile::harness(
        SampleRate::new(44_100.5).unwrap(),
        perty_engine::time::FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .unwrap();
    let tuning = &snapshot.document().data().tunings[0];
    let mut bank = SamplerResourceBank::new(&snapshot, PreparedBytes::measured(4096));
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            bank.prepare(&node, tuning, target),
            Err(BridgeError::Unsupported("integer renderer rate"))
        ));
    });
    assert_eq!(measured.count_total, 0);
    assert!(bank.samples().is_empty());
    assert_eq!(bank.used().get(), 0);
}

#[test]
fn unrepresentable_core_frame_count_refuses_in_borrowed_shape_preflight() {
    use perty_project::assets::{SourceChannelCount, SourceFrameCount, SourceSampleRate};
    let shape = PcmShape::new(
        SourceSampleRate::try_from(perty_core::DeviceSampleRate::new(8_000).unwrap()).unwrap(),
        SourceChannelCount::try_from(1).unwrap(),
        SourceFrameCount::try_from(u64::from(u32::MAX) + 1).unwrap(),
    );
    let target = preparation_profile(host(8_000)).unwrap();
    let measured = allocation_counter::measure(|| {
        assert!(source_geometry(shape, source_region(0, 1), target).is_err());
    });
    assert_eq!(measured.count_total, 0);
}
