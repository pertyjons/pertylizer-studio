//! Normal-consumer witnesses for the native, non-serializable editor model.
use perty_project::{
    assets::{CanonicalAsset, CanonicalAssets, PcmShape},
    authoring::{
        AllocationAuthority,
        revision::{
            DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot,
        },
        sample_map_editor::{SampleMapAction, SampleMapEditor, SampleMapEditorError},
    },
    identity::{SampleId, SampleMapId, SampleZoneId},
    sampling::{SampleAsset, SampleMap, SampleZone, SampleZoneSettings, SamplingData},
};
fn open() -> (OpenInstanceRegistry, DocumentRevisionOwner) {
    let (document, assets) = super::asset_boundaries::fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(3));
    let owner = registry
        .open_with(document.candidate(), assets, |b| {
            b.fill(61);
            Ok(())
        })
        .unwrap();
    (registry, owner)
}
fn publish(
    owner: &mut DocumentRevisionOwner,
    candidate: perty_project::document::ProjectCandidate,
    assets: CanonicalAssets,
) -> ProjectSnapshot {
    let expected = owner.snapshot().revision().expected();
    let prepared = owner.prepare(expected, candidate, assets).unwrap();
    owner.commit(prepared).unwrap().snapshot().clone()
}
fn replace_map(owner: &mut DocumentRevisionOwner, zones: Vec<SampleZone>) -> ProjectSnapshot {
    let before = owner.snapshot();
    let mut candidate = before.document().candidate();
    let map = &candidate.sampling.maps()[0];
    let next = SampleMap::new(map.id(), map.name().to_owned(), map.selection(), zones).unwrap();
    candidate.sampling =
        SamplingData::new(candidate.sampling.samples().to_vec(), vec![next]).unwrap();
    publish(owner, candidate, before.assets().clone())
}
fn two_zones(owner: &mut DocumentRevisionOwner) -> (SampleZoneId, SampleZoneId) {
    let before = owner.snapshot();
    let mut candidate = before.document().candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let map = &candidate.sampling.maps()[0];
    let old = map.zones()[0];
    let id: SampleZoneId = batch.allocate().unwrap();
    let added = SampleZone::new(id, old.sample(), old.settings());
    let next = SampleMap::new(
        map.id(),
        map.name().to_owned(),
        map.selection(),
        vec![old, added],
    )
    .unwrap();
    candidate.sampling =
        SamplingData::new(candidate.sampling.samples().to_vec(), vec![next]).unwrap();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let _snapshot = publish(owner, candidate, before.assets().clone());
    (old.id(), id)
}
#[test]
fn one_and_two_zone_views_borrow_the_same_model_and_selection_follows_identity() {
    let (_registry, mut owner) = open();
    let mut editor = SampleMapEditor::default();
    let original = owner.snapshot();
    let map = original.document().data().sampling.maps()[0].id();
    let metadata = original.document().data().editor.clone();
    let bytes = serde_json::to_vec(original.document()).unwrap();
    let view = editor.view(&original, map).unwrap();
    assert_eq!(view.rows().len(), 1);
    assert_eq!(view.selected(), None);
    assert!(view.waveform().unwrap().is_none());
    let first = view.rows().next().unwrap().id();
    let choose = view.selection(Some(first)).unwrap();
    editor.select(&original, &choose).unwrap();
    let selected = editor.view(&original, map).unwrap();
    let old_wave = selected.waveform().unwrap().unwrap();
    assert_eq!(old_wave.zone().id(), first);
    let request = selected
        .intent(SampleMapAction::Append {
            sample: old_wave.zone().sample(),
            settings: old_wave.zone().settings(),
        })
        .unwrap();
    assert_eq!(request.expected(), original.revision().expected());
    assert_eq!(request.map(), map);
    assert_eq!(
        serde_json::to_vec(owner.snapshot().document()).unwrap(),
        bytes
    );
    let (_, second) = two_zones(&mut owner);
    let current = owner.snapshot();
    let view = editor.view(&current, map).unwrap();
    assert_eq!(
        view.rows().map(|z| z.id()).collect::<Vec<_>>(),
        vec![first, second]
    );
    assert_eq!(view.selected(), Some(first));
    assert_eq!(current.document().data().editor, metadata);
    assert_eq!(
        current.document().data().instruments,
        original.document().data().instruments
    );
    let reordered = replace_map(&mut owner, view.rows().copied().rev().collect());
    let view = editor.view(&reordered, map).unwrap();
    assert_eq!(
        view.rows().map(|z| z.id()).collect::<Vec<_>>(),
        vec![second, first]
    );
    assert_eq!(view.selected(), Some(first));
    assert_eq!(view.waveform().unwrap().unwrap().zone().id(), first);
    let removed = replace_map(&mut owner, vec![*view.rows().next().unwrap()]);
    let view = editor.view(&removed, map).unwrap();
    assert_eq!(
        view.rows().map(|z| z.id()).collect::<Vec<_>>(),
        vec![second]
    );
    assert_eq!(view.selected(), None);
    assert!(view.waveform().unwrap().is_none());
    let empty = replace_map(&mut owner, vec![]);
    let view = editor.view(&empty, map).unwrap();
    assert_eq!(view.rows().len(), 0);
    assert_eq!(view.selected(), None);
}
#[test]
fn stale_frames_and_equal_ids_in_another_open_lifetime_cannot_select_a_zone() {
    let (mut registry, mut owner) = open();
    let mut editor = SampleMapEditor::default();
    let before = owner.snapshot();
    let map = before.document().data().sampling.maps()[0].id();
    let view = editor.view(&before, map).unwrap();
    let zone = view.rows().next().unwrap().id();
    let select = view.selection(Some(zone)).unwrap();
    let clear = view.selection(None).unwrap();
    editor.select(&before, &select).unwrap();
    let mut changed = before.document().candidate();
    changed.metadata.name = "Later revision".into();
    let after = publish(&mut owner, changed, before.assets().clone());
    assert_eq!(editor.view(&after, map).unwrap().selected(), Some(zone));
    assert!(matches!(
        editor.select(&before, &clear),
        Err(SampleMapEditorError::StaleSelection)
    ));
    assert_eq!(editor.view(&after, map).unwrap().selected(), Some(zone));
    let reopened = registry
        .open_with(after.document().candidate(), after.assets().clone(), |b| {
            b.fill(62);
            Ok(())
        })
        .unwrap();
    let other = reopened.snapshot();
    assert_eq!(
        other.document().data().allocation.namespace(),
        after.document().data().allocation.namespace()
    );
    assert_ne!(other.revision().instance(), after.revision().instance());
    let view = editor.view(&other, map).unwrap();
    assert_eq!(view.selected(), None);
    let current = view.selection(Some(zone)).unwrap();
    editor.select(&other, &current).unwrap();
    assert!(matches!(
        editor.select(&before, &select),
        Err(SampleMapEditorError::StaleSelection)
    ));
    assert_eq!(editor.view(&other, map).unwrap().selected(), Some(zone));
}
#[test]
fn editor_requests_check_map_membership_order_and_actual_pcm_bounds() {
    let (_registry, mut owner) = open();
    let (first, second) = two_zones(&mut owner);
    let snapshot = owner.snapshot();
    let map = snapshot.document().data().sampling.maps()[0].id();
    let mut editor = SampleMapEditor::default();
    let view = editor.view(&snapshot, map).unwrap();
    let row = *view.rows().next().unwrap();
    let authority = AllocationAuthority::open(snapshot.document().data().allocation.clone());
    let mut batch = authority.begin();
    let absent: SampleZoneId = batch.allocate().unwrap();
    let missing_sample: SampleId = batch.allocate().unwrap();
    assert!(
        matches!(view.selection(Some(absent)),Err(SampleMapEditorError::MissingZone {zone,..}) if zone==absent)
    );
    for action in [
        SampleMapAction::Remove { zone: absent },
        SampleMapAction::MoveBefore {
            zone: first,
            before: Some(absent),
        },
        SampleMapAction::SetZone {
            zone: absent,
            sample: row.sample(),
            settings: row.settings(),
        },
    ] {
        assert!(
            matches!(view.intent(action),Err(SampleMapEditorError::MissingZone {zone,..}) if zone==absent)
        );
    }
    assert!(matches!(
        view.intent(SampleMapAction::MoveBefore {
            zone: first,
            before: Some(first)
        }),
        Err(SampleMapEditorError::OrderTarget)
    ));
    assert!(
        matches!(view.intent(SampleMapAction::Append {sample:missing_sample,settings:row.settings()}),Err(SampleMapEditorError::MissingSample(id)) if id==missing_sample)
    );
    let mut value = serde_json::to_value(row.settings()).unwrap();
    value["region"]["end"] = serde_json::json!(u64::MAX);
    let outside: SampleZoneSettings = serde_json::from_value(value).unwrap();
    assert!(matches!(
        view.intent(SampleMapAction::Append {
            sample: row.sample(),
            settings: outside
        }),
        Err(SampleMapEditorError::Sampling(_))
    ));
    for action in [
        SampleMapAction::SetZone {
            zone: first,
            sample: row.sample(),
            settings: row.settings(),
        },
        SampleMapAction::Remove { zone: first },
        SampleMapAction::MoveBefore {
            zone: first,
            before: Some(second),
        },
        SampleMapAction::MoveBefore {
            zone: second,
            before: None,
        },
    ] {
        assert_eq!(view.intent(action).unwrap().action(), action);
    }
    let before = serde_json::to_vec(snapshot.document()).unwrap();
    assert_eq!(
        serde_json::to_vec(owner.snapshot().document()).unwrap(),
        before
    );
}
#[test]
fn waveform_uses_current_binding_and_a_single_immutable_lease_outlives_the_capture() {
    let (old_wave, new_wave, original_bytes) = {
        let (_registry, mut owner) = open();
        let before = owner.snapshot();
        let mut editor = SampleMapEditor::default();
        let map = before.document().data().sampling.maps()[0].id();
        let zone = before.document().data().sampling.maps()[0].zones()[0];
        let choose = editor
            .view(&before, map)
            .unwrap()
            .selection(Some(zone.id()))
            .unwrap();
        editor.select(&before, &choose).unwrap();
        let old = editor
            .view(&before, map)
            .unwrap()
            .waveform()
            .unwrap()
            .unwrap();
        let original_bytes = old.asset().bytes().to_vec();
        let shape: PcmShape = old.asset().pcm_shape().unwrap();
        let mut assets = before.assets().clone();
        let pcm = assets
            .insert(CanonicalAsset::from_pcm(shape, &[0.875; 8]).unwrap())
            .unwrap();
        let mut candidate = before.document().candidate();
        let sample = &candidate.sampling.samples()[0];
        let replacement = SampleAsset::new(
            sample.id(),
            sample.name().to_owned(),
            sample.description().to_owned(),
            pcm,
            sample.defaults(),
            sample.source().clone(),
        );
        let samples = candidate
            .sampling
            .samples()
            .iter()
            .map(|s| {
                if s.id() == replacement.id() {
                    replacement.clone()
                } else {
                    s.clone()
                }
            })
            .collect();
        candidate.sampling =
            SamplingData::new(samples, candidate.sampling.maps().to_vec()).unwrap();
        let after = publish(&mut owner, candidate, assets);
        let new = editor
            .view(&after, map)
            .unwrap()
            .waveform()
            .unwrap()
            .unwrap();
        assert_eq!(new.zone().id(), old.zone().id());
        assert_eq!(new.zone().sample(), old.zone().sample());
        assert_ne!(new.asset().id(), old.asset().id());
        assert_ne!(new.asset().bytes(), old.asset().bytes());
        (old, new, original_bytes)
    };
    assert_eq!(old_wave.asset().bytes(), original_bytes);
    assert_ne!(old_wave.asset().id(), new_wave.asset().id());
}
#[test]
fn changing_map_context_or_removing_the_map_clears_selection_without_reusing_ids() {
    let (_registry, mut owner) = open();
    let before = owner.snapshot();
    let mut editor = SampleMapEditor::default();
    let old = &before.document().data().sampling.maps()[0];
    let map = old.id();
    let first = old.zones()[0];
    let choose = editor
        .view(&before, map)
        .unwrap()
        .selection(Some(first.id()))
        .unwrap();
    editor.select(&before, &choose).unwrap();
    let mut candidate = before.document().candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let other: SampleMapId = batch.allocate().unwrap();
    let zone: SampleZoneId = batch.allocate().unwrap();
    let added = SampleMap::new(
        other,
        old.name().to_owned(),
        old.selection(),
        vec![SampleZone::new(zone, first.sample(), first.settings())],
    )
    .unwrap();
    candidate.sampling = SamplingData::new(
        candidate.sampling.samples().to_vec(),
        vec![old.clone(), added],
    )
    .unwrap();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let after = publish(&mut owner, candidate, before.assets().clone());
    let view = editor.view(&after, other).unwrap();
    assert_eq!(view.selected(), None);
    assert!(
        matches!(view.selection(Some(first.id())),Err(SampleMapEditorError::MissingZone {map:id,..}) if id==other)
    );
    let choose = view.selection(Some(zone)).unwrap();
    editor.select(&after, &choose).unwrap();
    let mut candidate = after.document().candidate();
    candidate.sampling =
        SamplingData::new(candidate.sampling.samples().to_vec(), vec![old.clone()]).unwrap();
    let removed = publish(&mut owner, candidate, after.assets().clone());
    assert!(
        matches!(editor.view(&removed,other),Err(SampleMapEditorError::MissingMap(id)) if id==other)
    );
    assert_eq!(editor.view(&removed, map).unwrap().selected(), None);
}
