//! Canonical one-zone map and real sampler node for the native GUI witness.
use perty_core::{
    midi::MidiNote,
    units::{Cents, DeviceSampleRate, Gain},
};
use perty_project::{
    assets::{
        CanonicalAsset, CanonicalAssets, PcmShape, SourceChannelCount, SourceFrameCount,
        SourceSampleRate,
    },
    authoring::{AllocationAuthority, AllocationBatch},
    document::ProjectCandidate,
    graph::{GraphEndpoint, GraphNode, NodeDefinition},
    identity::PersistentId,
    sampling::{
        KeyRange, SampleAsset, SampleDefaults, SampleFrame, SampleMap, SampleOrigin, SampleRegion,
        SampleSource, SampleVelocity, SampleZone, SampleZoneSettings, SamplingData, UnitValue,
        VelocityRange, ZoneFineTune, ZoneGain, ZoneSelection,
    },
    values::PortKey,
};
fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
    batch.allocate().unwrap()
}
pub fn fixture() -> (ProjectCandidate, CanonicalAssets) {
    let (mut data, mut assets) = super::canonical_fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let shape = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
        SourceChannelCount::try_from(1).unwrap(),
        SourceFrameCount::try_from(8).unwrap(),
    );
    let pcm = assets
        .insert(
            CanonicalAsset::from_pcm(shape, &[0.125, -0.25, 0.5, -0.75, 0.0, 0.25, -0.5, 1.0])
                .unwrap(),
        )
        .unwrap();
    let sample = SampleAsset::new(
        mint(&mut batch),
        "Source".into(),
        "Authored sample".into(),
        pcm,
        SampleDefaults::new(None, None, None).unwrap(),
        SampleSource::new(SampleOrigin::Generated {}, None),
    );
    let settings = SampleZoneSettings::new(
        KeyRange::new(MidiNote::MIN, MidiNote::MAX).unwrap(),
        VelocityRange::new(
            SampleVelocity::new(UnitValue::try_from(0.0).unwrap()),
            SampleVelocity::new(UnitValue::try_from(1.0).unwrap()),
        )
        .unwrap(),
        MidiNote::A4,
        ZoneFineTune::try_from(Cents::ZERO).unwrap(),
        SampleRegion::new(SampleFrame::new(0), SampleFrame::new(8)).unwrap(),
        None,
        ZoneGain::try_from(Gain::UNITY).unwrap(),
    )
    .unwrap();
    let map = SampleMap::new(
        mint(&mut batch),
        "Editable map".into(),
        ZoneSelection::FirstMatch,
        vec![SampleZone::new(mint(&mut batch), sample.id(), settings)],
    )
    .unwrap();
    let node = mint(&mut batch);
    let definition:NodeDefinition=serde_json::from_value(serde_json::json!({"sampler":{"map":map.id(),"pitch_tracking":true,"level":1.0,"play_mode":"OneShot","direction":"Forward","velocity_sensitivity":1.0,"fine_tune":0.0,"start_offset":0.0}})).unwrap();
    data.master.effects.nodes.push(GraphNode {
        id: node,
        description: "Native sampler inspector".into(),
        definition,
    });
    data.master.effects.output = Some(GraphEndpoint {
        node,
        port: PortKey::try_from("out".to_owned()).unwrap(),
    });
    data.master.effect_order.push(node);
    data.editor.layouts.push(serde_json::from_value(serde_json::json!({"id":mint::<perty_project::identity::EditorLayoutId>(&mut batch),"version":2,"scope":{"kind":"graph","graph":data.master.effects.id},"nodes":[{"node":node,"position":{"x":17.0,"y":29.0}}],"groups":[],"viewport":null})).unwrap());
    data.sampling = SamplingData::new(vec![sample], vec![map]).unwrap();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let _validated = data.clone().validate(&assets).unwrap();
    (data, assets)
}
