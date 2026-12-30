use super::*;
use crate::tests::host;
use perty_project::{
    assets::{CanonicalAsset, PcmShape, SourceChannelCount, SourceFrameCount, SourceSampleRate},
    authoring::{
        AllocationAuthority,
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    },
    identity::{SampleId, SampleMapId, SampleZoneId},
    sampling::{SampleAsset, SampleMap as AuthoredMap, SampleZone as AuthoredZone, SamplingData},
    test_fixtures::sample_map_fixture,
};
pub(super) fn fixture(channels: u32) -> (ProjectSnapshot, SamplerDefinition, SamplerDefinition) {
    let (mut data, mut assets) = sample_map_fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let sample = &data.sampling.samples()[0];
    let map = &data.sampling.maps()[0];
    let pcm = assets
        .insert(
            CanonicalAsset::from_pcm(
                PcmShape::new(
                    SourceSampleRate::try_from(perty_core::units::DeviceSampleRate::CD_QUALITY)
                        .unwrap(),
                    SourceChannelCount::try_from(channels).unwrap(),
                    SourceFrameCount::try_from(8).unwrap(),
                ),
                &vec![0.375; usize::try_from(channels * 8).unwrap()],
            )
            .unwrap(),
        )
        .unwrap();
    let second = SampleAsset::new(
        batch.allocate::<SampleId>().unwrap(),
        "Second PCM".into(),
        "Bank transaction".into(),
        pcm,
        sample.defaults(),
        sample.source().clone(),
    );
    let map2 = AuthoredMap::new(
        batch.allocate::<SampleMapId>().unwrap(),
        "Second map".into(),
        map.selection(),
        vec![AuthoredZone::new(
            batch.allocate::<SampleZoneId>().unwrap(),
            second.id(),
            map.zones()[0].settings(),
        )],
    )
    .unwrap();
    let second_map = map2.id();
    data.sampling =
        SamplingData::new(vec![sample.clone(), second], vec![map.clone(), map2]).unwrap();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open_with(data, assets, |bytes| {
            bytes.fill(41);
            Ok(())
        })
        .unwrap();
    let snapshot = owner.snapshot();
    let first = crate::tests::node(&snapshot).clone();
    let mut second = first.clone();
    second.map = second_map;
    (snapshot, first, second)
}

fn two_new_asset_map() -> (ProjectSnapshot, SamplerDefinition, SamplerDefinition) {
    let (snapshot, first, mut warm) = fixture(1);
    let mut data = snapshot.document().candidate();
    let mut assets = snapshot.assets().clone();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let pcm = assets
        .insert(
            CanonicalAsset::from_pcm(
                PcmShape::new(
                    SourceSampleRate::try_from(perty_core::units::DeviceSampleRate::CD_QUALITY)
                        .unwrap(),
                    SourceChannelCount::try_from(1).unwrap(),
                    SourceFrameCount::try_from(8).unwrap(),
                ),
                &[0.625; 8],
            )
            .unwrap(),
        )
        .unwrap();
    let source = &data.sampling.samples()[0];
    let old_map = &data.sampling.maps()[0];
    let existing = SampleAsset::new(
        batch.allocate().unwrap(),
        "Previously accepted PCM".into(),
        "Not used by the two-asset candidate".into(),
        pcm,
        source.defaults(),
        source.source().clone(),
    );
    let warm_map = AuthoredMap::new(
        batch.allocate().unwrap(),
        "Existing bank map".into(),
        old_map.selection(),
        vec![AuthoredZone::new(
            batch.allocate().unwrap(),
            existing.id(),
            old_map.zones()[0].settings(),
        )],
    )
    .unwrap();
    warm.map = warm_map.id();
    let combined = AuthoredMap::new(
        old_map.id(),
        old_map.name().into(),
        old_map.selection(),
        vec![
            old_map.zones()[0],
            AuthoredZone::new(
                batch.allocate().unwrap(),
                data.sampling.samples()[1].id(),
                old_map.zones()[0].settings(),
            ),
        ],
    )
    .unwrap();
    data.sampling = SamplingData::new(
        vec![source.clone(), data.sampling.samples()[1].clone(), existing],
        vec![combined, data.sampling.maps()[1].clone(), warm_map],
    )
    .unwrap();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = crate::tests::owned_patch_cases::capture(data, assets);
    (snapshot, first, warm)
}

#[test]
fn a_refused_sampler_leaves_the_bank_unchanged() {
    let (snapshot, candidate, existing) = two_new_asset_map();
    let tuning = &snapshot.document().data().tunings[0];
    // Room for the accepted payload and one of the two new ones.
    let mut bank = SamplerResourceBank::new(&snapshot, PreparedBytes::measured(64));
    let _accepted = bank.prepare(&existing, tuning, host()).unwrap();
    let (samples, assets, used) = (bank.samples.clone(), bank.assets.clone(), bank.used);
    assert!(matches!(
        bank.prepare(&candidate, tuning, host()),
        Err(BridgeError::Unsupported("PCM decode budget"))
    ));
    assert_eq!(
        (&bank.samples, &bank.assets, bank.used),
        (&samples, &assets, used)
    );
    bank.limit = PreparedBytes::measured(96);
    let accepted = bank.prepare(&candidate, tuning, host()).unwrap();
    assert_eq!(bank.used.get(), 96);
    for (index, zone) in accepted.map.zones().iter().enumerate() {
        assert_eq!(zone.sample().index(), 1 + index);
    }
}

#[test]
fn aliased_definitions_reuse_pcm_with_metadata_only_warm_preparation() {
    let (snapshot, first, second) = fixture(1);
    let mut data = snapshot.document().candidate();
    let first_sample = &data.sampling.samples()[0];
    let second_sample = &data.sampling.samples()[1];
    let alias = SampleAsset::new(
        second_sample.id(),
        second_sample.name().into(),
        second_sample.description().into(),
        first_sample.pcm(),
        second_sample.defaults(),
        second_sample.source().clone(),
    );
    data.sampling = SamplingData::new(
        vec![first_sample.clone(), alias],
        data.sampling.maps().to_vec(),
    )
    .unwrap();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open_with(data, snapshot.assets().clone(), |bytes| {
            bytes.fill(43);
            Ok(())
        })
        .unwrap();
    let snapshot = owner.snapshot();
    let tuning = &snapshot.document().data().tunings[0];
    let mut bank = SamplerResourceBank::new(&snapshot, PreparedBytes::measured(32));
    let _a = bank.prepare(&first, tuning, host()).unwrap();
    let retained = bank.samples()[0].clone();
    let content = bank.prepare(&second, tuning, host()).unwrap();
    assert_eq!(bank.samples().len(), 1);
    assert_eq!(bank.used(), PreparedBytes::measured(32));
    assert_eq!(content.map.zones()[0].sample(), SampleRef::new(0));
    assert!(std::ptr::eq(retained.frames(), bank.samples()[0].frames()));
}

/// An edit compiles beside the plan that plays, and must not hold its audio twice.
#[test]
fn two_plans_share_the_audio_that_one_of_them_still_holds() {
    let (snapshot, node, _) = fixture(1);
    let tuning = &snapshot.document().data().tunings[0];
    let prepare = || {
        let mut bank = SamplerResourceBank::new(&snapshot, PreparedBytes::measured(64));
        let _content = bank.prepare(&node, tuning, host()).unwrap();
        bank.samples()[0].clone()
    };
    let playing = prepare();
    let edited = prepare();
    assert!(std::ptr::eq(playing.frames(), edited.frames()));
}
