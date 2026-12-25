use super::*;
use perty_project::{
    assets::{AssetEncoding, AssetError, AssetId},
    authoring::{
        copy::{CopyIdentityPlan, CopyModelError, CopyReferenceError},
        revision::{
            DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, RevisionError,
            SnapshotEffect,
        },
    },
};
use std::collections::BTreeMap;
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(32))
}
fn open(
    registry: &mut OpenInstanceRegistry,
    token: u8,
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> DocumentRevisionOwner {
    registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(token);
            Ok(())
        })
        .unwrap()
}
fn mapped<I: PersistentId>(plan: &CopyIdentityPlan, id: I) -> I {
    plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap()
}
fn pcm(values: &[f32]) -> CanonicalAsset {
    CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
            SourceChannelCount::try_from(1).unwrap(),
            SourceFrameCount::try_from(u64::try_from(values.len()).unwrap()).unwrap(),
        ),
        values,
    )
    .unwrap()
}
fn keys(assets: &CanonicalAssets) -> BTreeMap<AssetId, AssetEncoding> {
    assets
        .iter()
        .map(|asset| (asset.id(), asset.encoding()))
        .collect()
}
pub(super) fn rich(
    original: &[u8],
) -> (ProjectCandidate, CanonicalAssets, [SampleId; 2], SampleId) {
    let (mut candidate, _) = fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let sample = candidate.sampling.samples()[0].id();
    let map = candidate.sampling.maps()[0].id();
    let old_zone = candidate.sampling.maps()[0].zones()[0].id();
    let second = mint(&mut batch);
    let excluded = mint(&mut batch);
    let new_zone = mint(&mut batch);
    let mut assets = CanonicalAssets::default();
    let audio = assets
        .insert(pcm(&[0.25, -0.25, 0.0, -0.0, 0.5, -0.5, 0.75, -0.75]))
        .unwrap();
    let original = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                original.to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let excluded_audio = assets.insert(pcm(&[0.75; 8])).unwrap();
    let region = SampleRegion::new(SampleFrame::new(0), SampleFrame::new(8)).unwrap();
    let loop_region = SampleLoop::new(
        SampleRegion::new(SampleFrame::new(1), SampleFrame::new(6)).unwrap(),
        SampleFrameLength::new(2),
    );
    let first = SampleAsset::new(
        sample,
        "Imported audio".into(),
        "Metadata and exact original bytes".into(),
        audio,
        SampleDefaults::new(Some(MidiNote::C4), Some(region), Some(loop_region)).unwrap(),
        SampleSource::new(
            SampleOrigin::Imported {
                path_hint: Some("../inert/not-opened.wav".into()),
            },
            Some(original),
        ),
    );
    let second_sample = SampleAsset::new(
        second,
        "Same PCM, another entity".into(),
        "Independent defaults".into(),
        audio,
        SampleDefaults::new(None, None, None).unwrap(),
        SampleSource::new(SampleOrigin::Generated {}, None),
    );
    let excluded_sample = SampleAsset::new(
        excluded,
        "Not selected".into(),
        "Must not transfer".into(),
        excluded_audio,
        SampleDefaults::new(None, None, None).unwrap(),
        SampleSource::new(SampleOrigin::Recorded {}, None),
    );
    let settings = SampleZoneSettings::new(
        KeyRange::FULL,
        VelocityRange::FULL,
        MidiNote::A4,
        ZoneFineTune::try_from(Cents::new(-12.5).unwrap()).unwrap(),
        region,
        Some(loop_region),
        ZoneGain::try_from(Gain::new(0.75).unwrap()).unwrap(),
    )
    .unwrap();
    let second_settings = SampleZoneSettings::new(
        KeyRange::FULL,
        VelocityRange::FULL,
        MidiNote::C4,
        ZoneFineTune::try_from(Cents::new(7.5).unwrap()).unwrap(),
        SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap(),
        None,
        ZoneGain::try_from(Gain::new(0.5).unwrap()).unwrap(),
    )
    .unwrap();
    let map = SampleMap::new(
        map,
        "Ordered overlapping zones".into(),
        ZoneSelection::FirstMatch,
        vec![
            SampleZone::new(new_zone, second, second_settings),
            SampleZone::new(old_zone, sample, settings),
        ],
    )
    .unwrap();
    candidate.sampling =
        SamplingData::new(vec![first, second_sample, excluded_sample], vec![map]).unwrap();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets, [sample, second], excluded)
}
fn change_pcm(mut candidate: ProjectCandidate, audio: AssetId, end: u64) -> ProjectCandidate {
    let sample = &candidate.sampling.samples()[0];
    let replacement = SampleAsset::new(
        sample.id(),
        sample.name().into(),
        sample.description().into(),
        audio,
        sample.defaults(),
        sample.source().clone(),
    );
    let maps = candidate
        .sampling
        .maps()
        .iter()
        .map(|map| {
            SampleMap::new(
                map.id(),
                map.name().into(),
                map.selection(),
                map.zones()
                    .iter()
                    .map(|zone| {
                        let settings = zone.settings();
                        SampleZone::new(
                            zone.id(),
                            zone.sample(),
                            SampleZoneSettings::new(
                                settings.keys(),
                                settings.velocities(),
                                settings.root_key(),
                                settings.fine_tune(),
                                SampleRegion::new(SampleFrame::new(0), SampleFrame::new(end))
                                    .unwrap(),
                                None,
                                settings.gain(),
                            )
                            .unwrap(),
                        )
                    })
                    .collect(),
            )
            .unwrap()
        })
        .collect();
    candidate.sampling = SamplingData::new(vec![replacement], maps).unwrap();
    candidate
}

#[test]
fn combined_instrument_map_and_samples_import_publishes_exact_payloads_and_survives_source_retirement()
 {
    let (candidate, assets, samples, excluded) = rich(b"original recording bytes");
    let mut sources = registry();
    let source_owner = open(&mut sources, 1, candidate, assets);
    let source = source_owner.snapshot();
    let data = source.document().data();
    let map = &data.sampling.maps()[0];
    let instrument = data.instruments[0].id;
    let (candidate, assets) = fixture();
    let mut destinations = registry();
    let mut destination = open(&mut destinations, 2, candidate, assets);
    let before = destination.snapshot();
    let selected = std::iter::once(EntityIdentity::of(instrument))
        .chain(
            data.editor
                .layouts
                .iter()
                .map(|layout| EntityIdentity::of(layout.id)),
        )
        .chain([
            EntityIdentity::of(map.id()),
            EntityIdentity::of(samples[0]),
            EntityIdentity::of(samples[1]),
        ])
        .collect::<Vec<_>>();
    let plan = destination
        .plan_copy_identities(source.clone(), selected)
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    bindings
        .bind(data.default_tuning, before.document().data().default_tuning)
        .unwrap();
    bindings
        .bind(data.returns[0].id, before.document().data().returns[0].id)
        .unwrap();
    let copied = plan.copy_sampling(&bindings).unwrap();
    let mut expected = keys(before.assets());
    let expected_samples: Vec<_> = data
        .sampling
        .samples()
        .iter()
        .filter(|sample| samples.contains(&sample.id()))
        .cloned()
        .collect();
    for sample in &expected_samples {
        expected.extend(sample.asset_references());
    }
    assert_eq!(keys(copied.assets()), expected);
    assert_eq!(expected.len(), 3);
    let excluded_asset = data
        .sampling
        .samples()
        .iter()
        .find(|sample| sample.id() == excluded)
        .unwrap()
        .pcm();
    assert!(!keys(copied.assets()).contains_key(&excluded_asset));
    let new_map = mapped(&plan, map.id());
    let new_samples = [mapped(&plan, samples[0]), mapped(&plan, samples[1])];
    let copied_map = copied
        .sampling()
        .maps()
        .iter()
        .find(|map| map.id() == new_map)
        .unwrap();
    assert_eq!(copied_map.name(), map.name());
    assert_eq!(copied_map.selection(), map.selection());
    assert_eq!(
        copied_map
            .zones()
            .iter()
            .map(|zone| zone.id())
            .collect::<Vec<_>>(),
        map.zones()
            .iter()
            .map(|zone| mapped(&plan, zone.id()))
            .collect::<Vec<_>>()
    );
    for (old, new) in map.zones().iter().zip(copied_map.zones()) {
        assert_eq!(new.sample(), mapped(&plan, old.sample()));
        assert_eq!(
            serde_json::to_string(&new.settings()).unwrap(),
            serde_json::to_string(&old.settings()).unwrap()
        );
    }
    assert_eq!(
        copied_map
            .select_zone(MidiNote::C4, SampleVelocity::new(unit(0.5)))
            .unwrap()
            .sample(),
        new_samples[1]
    );
    for old in &expected_samples {
        let new = copied
            .sampling()
            .samples()
            .iter()
            .find(|sample| sample.id() == mapped(&plan, old.id()))
            .unwrap();
        assert_eq!(new.name(), old.name());
        assert_eq!(new.description(), old.description());
        assert_eq!(new.pcm(), old.pcm());
        assert_eq!(new.defaults(), old.defaults());
        assert_eq!(new.source(), old.source());
    }
    let payloads: Vec<_> = expected_samples
        .iter()
        .flat_map(SampleAsset::asset_references)
        .map(|(id, encoding)| {
            (
                id,
                encoding,
                source.assets().get(id, encoding).unwrap().bytes().to_vec(),
            )
        })
        .collect();
    let instance = plan.copy_instrument(instrument, &bindings).unwrap();
    let new_instrument = instance.instrument().id;
    let (instance, layouts) = instance.into_parts();
    let (sampling, assets) = copied.into_parts();
    let mut candidate = before.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.sampling = sampling;
    candidate.instruments.push(instance);
    candidate.editor.layouts.extend(layouts);
    plan.check_destination(&destination).unwrap();
    let prepared = destination
        .prepare(before.revision().expected(), candidate, assets)
        .unwrap();
    let publication = destination.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let current = publication.snapshot();
    let table = current.document().identity_table().unwrap();
    for zone in current
        .document()
        .data()
        .sampling
        .maps()
        .iter()
        .find(|map| map.id() == new_map)
        .unwrap()
        .zones()
    {
        table
            .require_owner(zone.id(), EntityOwner::Entity(EntityIdentity::of(new_map)))
            .unwrap();
    }
    let sampler = current
        .document()
        .data()
        .instruments
        .iter()
        .find(|instance| instance.id == new_instrument)
        .unwrap()
        .patch
        .graph
        .nodes
        .iter()
        .find_map(|node| {
            if let NodeDefinition::Sampler(sampler) = &node.definition {
                Some(sampler)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(sampler.map, new_map);
    for id in new_samples {
        table.require(id).unwrap();
    }
    assert_eq!(keys(current.assets()), expected);
    drop(bindings);
    drop(plan);
    drop(source);
    drop(source_owner);
    for (id, encoding, bytes) in payloads {
        assert_eq!(
            destination
                .snapshot()
                .assets()
                .get(id, encoding)
                .unwrap()
                .bytes(),
            bytes
        );
    }
}

#[test]
fn map_only_import_requires_both_bindings_and_refuses_short_targets_without_clamping() {
    for short in [false, true] {
        let (candidate, assets, samples, _) = rich(b"source bytes");
        let mut sources = registry();
        let source_owner = open(&mut sources, 4, candidate, assets);
        let source = source_owner.snapshot();
        let map = source.document().data().sampling.maps()[0].id();
        let (mut candidate, mut assets) = fixture();
        if short {
            let audio = assets.insert(pcm(&[0.0; 2])).unwrap();
            candidate = change_pcm(candidate, audio, 2);
        }
        let mut destinations = registry();
        let mut destination = open(&mut destinations, 4, candidate, assets);
        let before = destination.snapshot();
        assert_eq!(source.revision(), before.revision());
        let plan = destination
            .plan_copy_identities(source.clone(), [EntityIdentity::of(map)])
            .unwrap();
        let mut bindings = plan.model_bindings().unwrap();
        assert!(
            matches!(plan.copy_sampling(&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(found))) if found==EntityIdentity::of(samples[1]))
        );
        let target = before.document().data().sampling.samples()[0].id();
        bindings.bind(samples[1], target).unwrap();
        assert!(
            matches!(plan.copy_sampling(&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(found))) if found==EntityIdentity::of(samples[0]))
        );
        bindings.bind(samples[0], target).unwrap();
        if short {
            assert!(matches!(
                plan.copy_sampling(&bindings),
                Err(CopyModelError::Sampling(SamplingError::RegionOutsideSource))
            ));
            assert!(destination.is_current(&before));
        } else {
            let copied = plan.copy_sampling(&bindings).unwrap();
            assert_eq!(keys(copied.assets()), keys(before.assets()));
            assert_eq!(
                copied.sampling().samples(),
                before.document().data().sampling.samples()
            );
            let new_map = mapped(&plan, map);
            assert!(
                copied
                    .sampling()
                    .maps()
                    .iter()
                    .find(|map| map.id() == new_map)
                    .unwrap()
                    .zones()
                    .iter()
                    .all(|zone| zone.sample() == target)
            );
            let (sampling, assets) = copied.into_parts();
            let mut candidate = before.document().candidate();
            candidate.allocation = plan.candidate_allocation().clone();
            candidate.sampling = sampling;
            plan.check_destination(&destination).unwrap();
            let prepared = destination
                .prepare(before.revision().expected(), candidate, assets)
                .unwrap();
            let publication = destination.commit(prepared).unwrap();
            assert_eq!(publication.effect(), SnapshotEffect::Published);
        }
    }
}

#[test]
fn in_document_sample_duplication_reuses_canonical_content_without_retargeting_original_maps() {
    let (candidate, assets) = fixture();
    let mut registry = registry();
    let mut owner = open(&mut registry, 6, candidate, assets);
    let source = owner.snapshot();
    let old = &source.document().data().sampling.samples()[0];
    let plan = owner
        .plan_copy_identities(source.clone(), [EntityIdentity::of(old.id())])
        .unwrap();
    let copied = plan.copy_sampling(&plan.model_bindings().unwrap()).unwrap();
    assert_eq!(keys(copied.assets()), keys(source.assets()));
    assert_eq!(
        copied.sampling().maps(),
        source.document().data().sampling.maps()
    );
    let new_sample = copied
        .sampling()
        .samples()
        .iter()
        .find(|sample| sample.id() == mapped(&plan, old.id()))
        .unwrap();
    assert_ne!(new_sample.id(), old.id());
    assert_eq!(new_sample.pcm(), old.pcm());
    assert_eq!(new_sample.source(), old.source());
    let (sampling, assets) = copied.into_parts();
    let mut candidate = source.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.sampling = sampling;
    plan.check_destination(&owner).unwrap();
    let prepared = owner
        .prepare(source.revision().expected(), candidate, assets)
        .unwrap();
    let publication = owner.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    assert_eq!(publication.snapshot().assets().iter().count(), 1);
}

#[test]
fn same_bytes_with_different_current_encoding_refuse_sampling_preparation() {
    let (candidate, assets) = fixture();
    let mut destinations = registry();
    let destination = open(&mut destinations, 8, candidate, assets);
    let before = destination.snapshot();
    let old_pcm = before.document().data().sampling.samples()[0].pcm();
    let bytes = before
        .assets()
        .get(old_pcm, AssetEncoding::PcmF32LeV1)
        .unwrap()
        .bytes()
        .to_vec();
    let (candidate, assets, samples, _) = rich(&bytes);
    let mut sources = registry();
    let source_owner = open(&mut sources, 9, candidate, assets);
    let source = source_owner.snapshot();
    let plan = destination
        .plan_copy_identities(source, [EntityIdentity::of(samples[0])])
        .unwrap();
    assert!(
        matches!(plan.copy_sampling(&plan.model_bindings().unwrap()),Err(CopyModelError::Asset(AssetError::EncodingMismatch{id,..})) if id==old_pcm)
    );
    assert!(destination.is_current(&before));
}

#[test]
fn retired_only_encoding_conflict_is_refused_by_owner_lifetime_admission() {
    let (candidate, assets) = fixture();
    let mut destinations = registry();
    let mut destination = open(&mut destinations, 11, candidate, assets);
    let old = destination.snapshot();
    let old_pcm = old.document().data().sampling.samples()[0].pcm();
    let bytes = old
        .assets()
        .get(old_pcm, AssetEncoding::PcmF32LeV1)
        .unwrap()
        .bytes()
        .to_vec();
    let mut assets = old.assets().clone();
    let audio = assets.insert(pcm(&[0.75; 8])).unwrap();
    let candidate = change_pcm(old.document().candidate(), audio, 8);
    let prepared = destination
        .prepare(old.revision().expected(), candidate, assets)
        .unwrap();
    let changed = destination.commit(prepared).unwrap();
    assert_eq!(changed.effect(), SnapshotEffect::Published);
    drop(old);
    drop(changed);
    let before = destination.snapshot();
    assert!(
        before
            .assets()
            .get(old_pcm, AssetEncoding::PcmF32LeV1)
            .is_err()
    );
    let (candidate, assets, samples, _) = rich(&bytes);
    let mut sources = registry();
    let source_owner = open(&mut sources, 12, candidate, assets);
    let plan = destination
        .plan_copy_identities(source_owner.snapshot(), [EntityIdentity::of(samples[0])])
        .unwrap();
    let copied = plan.copy_sampling(&plan.model_bindings().unwrap()).unwrap();
    assert_eq!(
        copied
            .assets()
            .get(old_pcm, AssetEncoding::SourceBytesV1)
            .unwrap()
            .bytes(),
        bytes
    );
    let (sampling, assets) = copied.into_parts();
    let mut candidate = before.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.sampling = sampling;
    plan.check_destination(&destination).unwrap();
    assert!(
        matches!(destination.prepare(before.revision().expected(),candidate,assets),Err(RevisionError::Asset(AssetError::EncodingMismatch{id,..})) if id==old_pcm)
    );
    assert!(destination.is_current(&before));
}

#[test]
fn zone_only_selection_refuses_while_empty_selection_and_foreign_context_stay_explicit() {
    let (candidate, assets, _, _) = rich(b"original");
    let mut sources = registry();
    let source_owner = open(&mut sources, 14, candidate, assets);
    let source = source_owner.snapshot();
    let zone = source.document().data().sampling.maps()[0].zones()[0].id();
    let (candidate, assets) = fixture();
    let mut destinations = registry();
    let destination = open(&mut destinations, 15, candidate, assets);
    let before = destination.snapshot();
    let partial = destination
        .plan_copy_identities(source.clone(), [EntityIdentity::of(zone)])
        .unwrap();
    assert!(
        matches!(partial.copy_sampling(&partial.model_bindings().unwrap()),Err(CopyModelError::SamplingSelection(found)) if found==EntityIdentity::of(mapped(&partial,zone)))
    );
    let empty = destination
        .plan_copy_identities(source.clone(), [])
        .unwrap();
    let copied = empty
        .copy_sampling(&empty.model_bindings().unwrap())
        .unwrap();
    assert_eq!(copied.sampling(), &before.document().data().sampling);
    assert_eq!(keys(copied.assets()), keys(before.assets()));
    assert_eq!(
        empty.candidate_allocation(),
        &before.document().data().allocation
    );
    let other = destination.plan_copy_identities(source, []).unwrap();
    assert!(matches!(
        empty.copy_sampling(&other.model_bindings().unwrap()),
        Err(CopyModelError::Reference(
            CopyReferenceError::ForeignBindings
        ))
    ));
    assert!(destination.is_current(&before));
}
#[test]
fn in_document_map_copy_retains_unselected_samples_and_remaps_selected_samples() {
    for select_first in [false, true] {
        let (candidate, assets, samples, _) = rich(b"original source");
        let mut registry = registry();
        let mut owner = open(&mut registry, 17, candidate, assets);
        let source = owner.snapshot();
        let original = &source.document().data().sampling.maps()[0];
        let mut selected = vec![EntityIdentity::of(original.id())];
        if select_first {
            selected.push(EntityIdentity::of(samples[0]));
        }
        let plan = owner
            .plan_copy_identities(source.clone(), selected)
            .unwrap();
        let bindings = plan.model_bindings().unwrap();
        let copied = plan.copy_sampling(&bindings).unwrap();
        let new_map = mapped(&plan, original.id());
        let map = copied
            .sampling()
            .maps()
            .iter()
            .find(|map| map.id() == new_map)
            .unwrap();
        for (old, new) in original.zones().iter().zip(map.zones()) {
            let expected = if select_first && old.sample() == samples[0] {
                mapped(&plan, old.sample())
            } else {
                old.sample()
            };
            assert_eq!(new.sample(), expected);
            assert_eq!(new.settings(), old.settings());
        }
        assert_eq!(map.zones().len(), original.zones().len());
        assert_eq!(keys(copied.assets()), keys(source.assets()));
        assert_eq!(
            copied.sampling().samples().len(),
            source.document().data().sampling.samples().len() + usize::from(select_first)
        );
        let expected_map = map.clone();
        let (sampling, assets) = copied.into_parts();
        let mut candidate = source.document().candidate();
        candidate.allocation = plan.candidate_allocation().clone();
        candidate.sampling = sampling;
        plan.check_destination(&owner).unwrap();
        let prepared = owner
            .prepare(source.revision().expected(), candidate, assets)
            .unwrap();
        let publication = owner.commit(prepared).unwrap();
        assert_eq!(publication.effect(), SnapshotEffect::Published);
        let published = publication
            .snapshot()
            .document()
            .data()
            .sampling
            .maps()
            .iter()
            .find(|map| map.id() == new_map)
            .unwrap();
        assert_eq!(published.zones()[0].sample(), samples[1]);
        assert_eq!(published, &expected_map);
        assert_eq!(
            publication
                .snapshot()
                .document()
                .data()
                .sampling
                .samples()
                .len(),
            source.document().data().sampling.samples().len() + usize::from(select_first)
        );
        if select_first {
            publication
                .snapshot()
                .document()
                .identity_table()
                .unwrap()
                .require(mapped(&plan, samples[0]))
                .unwrap();
        }
    }
}

#[test]
fn separately_constructed_equal_pcm_keeps_the_existing_destination_payload() {
    let (candidate, assets) = fixture();
    let mut sources = registry();
    let source_owner = open(&mut sources, 19, candidate, assets);
    let source = source_owner.snapshot();
    let sample = &source.document().data().sampling.samples()[0];
    let (candidate, assets) = fixture();
    let mut destinations = registry();
    let mut destination = open(&mut destinations, 20, candidate, assets);
    let before = destination.snapshot();
    let pcm_id = sample.pcm();
    let source_asset = source
        .assets()
        .get(pcm_id, AssetEncoding::PcmF32LeV1)
        .unwrap();
    let destination_asset = before
        .assets()
        .get(pcm_id, AssetEncoding::PcmF32LeV1)
        .unwrap();
    assert!(!std::ptr::eq(source_asset, destination_asset));
    assert_eq!(source_asset.bytes(), destination_asset.bytes());
    let plan = destination
        .plan_copy_identities(source.clone(), [EntityIdentity::of(sample.id())])
        .unwrap();
    let copied = plan.copy_sampling(&plan.model_bindings().unwrap()).unwrap();
    assert_eq!(keys(copied.assets()), keys(before.assets()));
    assert!(std::ptr::eq(
        copied
            .assets()
            .get(pcm_id, AssetEncoding::PcmF32LeV1)
            .unwrap(),
        destination_asset
    ));
    assert_eq!(copied.sampling().samples().len(), 2);
    let (sampling, assets) = copied.into_parts();
    let mut candidate = before.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.sampling = sampling;
    plan.check_destination(&destination).unwrap();
    let prepared = destination
        .prepare(before.revision().expected(), candidate, assets)
        .unwrap();
    let publication = destination.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    assert_eq!(publication.snapshot().assets().iter().count(), 1);
    assert_eq!(
        publication
            .snapshot()
            .document()
            .data()
            .sampling
            .samples()
            .len(),
        2
    );
    assert!(std::ptr::eq(
        publication
            .snapshot()
            .assets()
            .get(pcm_id, AssetEncoding::PcmF32LeV1)
            .unwrap(),
        destination_asset
    ));
}
