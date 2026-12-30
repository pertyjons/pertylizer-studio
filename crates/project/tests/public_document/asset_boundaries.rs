//! Authored sample-map growth and tuning references through the public root API.
use perty_core::{
    midi::MidiNote,
    units::{DeviceSampleRate, Hertz},
};
use perty_project::{
    assets::{
        CanonicalAsset, CanonicalAssets, PcmShape, SourceChannelCount, SourceFrameCount,
        SourceSampleRate,
    },
    authoring::{
        AllocationAuthority, AllocationBatch,
        revision::{OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect},
    },
    document::{DocumentError, InstrumentInstance, ProjectCandidate, ProjectDocument},
    editor::GraphLayout,
    graph::{GraphDefinition, GraphEndpoint, GraphNode, NodeDefinition},
    identity::{InstrumentId, PersistentId, TuningId},
    identity_table::{EntityIdentity, IdentityTableError},
    sampling::{
        KeyRange, SampleAsset, SampleMap, SampleVelocity, SampleZone, SampleZoneSettings,
        SamplingData, UnitValue, VelocityRange,
    },
    tuning::{
        KeyboardMapping, ReferenceFrequency, ScaleDefinition, ScaleDegree, ScaleInterval,
        TuningDefinition, TuningProvenance, TuningSelection,
    },
    values::PortKey,
};
use serde_json::{Value, json};
fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
    batch.allocate().unwrap()
}
pub(super) fn fixture() -> (ProjectDocument, CanonicalAssets) {
    let (original, assets) = super::tests::fixture();
    let mut data = original.candidate();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let override_tuning = TuningDefinition::new(
        mint(&mut batch),
        data.tunings[0].name().into(),
        ScaleDefinition::new(
            ScaleInterval::Ratio {
                numerator: 3.try_into().unwrap(),
                denominator: 1.try_into().unwrap(),
            },
            vec![
                ScaleInterval::Ratio {
                    numerator: 1.try_into().unwrap(),
                    denominator: 1.try_into().unwrap(),
                },
                ScaleInterval::Ratio {
                    numerator: 3.try_into().unwrap(),
                    denominator: 2.try_into().unwrap(),
                },
            ],
        )
        .unwrap(),
        KeyboardMapping::new(
            mint(&mut batch),
            std::array::from_fn(|key| ScaleDegree::new(i32::try_from(key).unwrap() - 69)),
        ),
        MidiNote::A4,
        ReferenceFrequency::try_from(Hertz::new(432.0).unwrap()).unwrap(),
        Some(
            TuningProvenance::new(
                Some("Authored Scala provenance\n".into()),
                Some("Authored KBM provenance\n".into()),
            )
            .unwrap(),
        ),
    )
    .unwrap();
    let override_id = override_tuning.id();
    data.tunings.push(override_tuning);
    let position = data
        .master
        .effects
        .nodes
        .iter()
        .position(|node| matches!(node.definition, NodeDefinition::Sampler(_)))
        .unwrap();
    let sampler = data.master.effects.nodes.remove(position);
    data.master.effect_order.retain(|id| *id != sampler.id);
    for explicit in [false, true] {
        let node = if explicit {
            GraphNode {
                id: mint(&mut batch),
                description: sampler.description.clone(),
                definition: sampler.definition.clone(),
            }
        } else {
            sampler.clone()
        };
        let node_id = node.id;
        let graph = GraphDefinition {
            id: mint(&mut batch),
            nodes: vec![node],
            edges: vec![],
            output: Some(GraphEndpoint {
                node: node_id,
                port: PortKey::try_from("out".to_owned()).unwrap(),
            }),
        };
        let selection = if explicit {
            TuningSelection::Definition {
                tuning: override_id,
            }
        } else {
            TuningSelection::ProjectDefault {}
        };
        let instrument:InstrumentInstance=serde_json::from_value(json!({
            "id":mint::<InstrumentId>(&mut batch),"name":"Same display name","description":"Authored voice configuration","category":"keys","color":null,
            "performance":{"midi_channel":{"omni":{}},"key_range":{"low":0,"high":127},"transpose":0.0,"max_voices":32,"allocation_mode":"polyphonic","stealing_strategy":"oldest","oversampling":"one","unison_detune":0.0,"unison_spread":0.0,"velocity_amp_sensitivity":1.0,"velocity_filter_sensitivity":0.0,"tuning":selection,"preview_octave":0,"glide_override":null,"sidechain":null},
            "trim":1.0,"patch":{"id":mint::<perty_project::identity::PatchId>(&mut batch),"metadata":{"name":"Sampler patch","version":"1","description":null,"notes":null,"author":null,"color":null,"tags":[]},"graph":graph,"output_trim":1.0},
            "channel":{"id":mint::<perty_project::identity::ChannelId>(&mut batch),"mix":{"volume":1.0,"pan":0.0,"mute":false},"inserts":{"id":mint::<perty_project::identity::GraphId>(&mut batch),"nodes":[],"edges":[],"output":null},"insert_order":[]}
        })).unwrap();
        let layout:GraphLayout=serde_json::from_value(json!({"id":mint::<perty_project::identity::EditorLayoutId>(&mut batch),"version":2,"scope":{"kind":"graph","graph":instrument.patch.graph.id},"nodes":[{"node":node_id,"position":{"x":17.0,"y":29.0}}],"groups":[],"viewport":null})).unwrap();
        data.editor.layouts.push(layout);
        data.instruments.push(instrument);
    }
    data.editor.focused_instrument = Some(data.instruments[0].id);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    (data.validate(&assets).unwrap(), assets)
}
fn unit(value: f32) -> UnitValue {
    UnitValue::try_from(value).unwrap()
}
fn velocity(value: f32) -> SampleVelocity {
    SampleVelocity::new(unit(value))
}
fn expanded(
    document: &ProjectDocument,
    velocity_split: bool,
    assets: &mut CanonicalAssets,
) -> ProjectCandidate {
    let mut data = document.candidate();
    let old = &data.sampling.maps()[0];
    let first = old.zones()[0];
    let settings = first.settings();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let pcm = assets
        .insert(
            CanonicalAsset::from_pcm(
                PcmShape::new(
                    SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
                    SourceChannelCount::try_from(1).unwrap(),
                    SourceFrameCount::try_from(8).unwrap(),
                ),
                &[1.0, -0.5, 0.25, -0.125, 0.0, 0.75, -0.25, 0.5],
            )
            .unwrap(),
        )
        .unwrap();
    let source = data
        .sampling
        .samples()
        .iter()
        .find(|sample| sample.id() == first.sample())
        .unwrap();
    assert_ne!(pcm, source.pcm());
    let second_sample = SampleAsset::new(
        mint(&mut batch),
        "Different PCM".into(),
        "Independent authored source".into(),
        pcm,
        source.defaults(),
        source.source().clone(),
    );
    let second_sample_id = second_sample.id();
    let mut samples = data.sampling.samples().to_vec();
    samples.push(second_sample);
    let mut zones = Vec::new();
    for second in [false, true] {
        let keys = if velocity_split {
            KeyRange::FULL
        } else if second {
            KeyRange::new(MidiNote::new(64).unwrap(), MidiNote::MAX).unwrap()
        } else {
            KeyRange::new(MidiNote::MIN, MidiNote::new(63).unwrap()).unwrap()
        };
        let velocities = if !velocity_split {
            VelocityRange::FULL
        } else if second {
            VelocityRange::new(velocity(0.5), SampleVelocity::MAX).unwrap()
        } else {
            VelocityRange::new(SampleVelocity::MIN, velocity(0.5)).unwrap()
        };
        zones.push(SampleZone::new(
            if second { mint(&mut batch) } else { first.id() },
            if second {
                second_sample_id
            } else {
                first.sample()
            },
            SampleZoneSettings::new(
                keys,
                velocities,
                settings.root_key(),
                settings.fine_tune(),
                settings.region(),
                settings.loop_region(),
                settings.gain(),
            )
            .unwrap(),
        ));
    }
    let map = SampleMap::new(old.id(), old.name().into(), old.selection(), zones).unwrap();
    data.sampling = SamplingData::new(samples, vec![map]).unwrap();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    data
}
#[test]
fn second_zone_preserves_instruments_and_editor_metadata() {
    for velocity_split in [false, true] {
        let (before, mut assets) = fixture();
        let original_assets = assets.clone();
        let old_map = &before.data().sampling.maps()[0];
        assert_eq!(old_map.zones().len(), 1);
        let data = expanded(&before, velocity_split, &mut assets);
        let second = data.sampling.maps()[0].zones()[1].id();
        let first = old_map.zones()[0].id();
        let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
        let mut owner = registry
            .open_with(before.candidate(), original_assets, |bytes| {
                bytes.fill(70);
                Ok(())
            })
            .unwrap();
        let staged = owner
            .prepare(owner.snapshot().revision().expected(), data, assets.clone())
            .unwrap();
        let publication = owner.commit(staged).unwrap();
        assert_eq!(publication.effect(), SnapshotEffect::Published);
        let after = publication.snapshot().document();
        assert_eq!(after.data().instruments, before.data().instruments);
        assert_eq!(after.data().editor, before.data().editor);
        assert_eq!(after.data().sampling.samples().len(), 2);
        let original_sample = &before.data().sampling.samples()[0];
        assert_eq!(
            after
                .data()
                .sampling
                .samples()
                .iter()
                .find(|sample| sample.id() == original_sample.id())
                .unwrap(),
            original_sample
        );
        let map = &after.data().sampling.maps()[0];
        assert_eq!(map.id(), old_map.id());
        assert_eq!(map.zones().len(), 2);
        assert_ne!(map.zones()[0].sample(), map.zones()[1].sample());
        assert_eq!(map.zones()[0].id(), first);
        for key in 0..=127 {
            for (magnitude, upper) in [
                (0.0, false),
                (0.5, false),
                (f32::from_bits(0.5f32.to_bits() + 1), true),
                (1.0, true),
            ] {
                let selected = map
                    .select_zone(MidiNote::new(key).unwrap(), velocity(magnitude))
                    .unwrap()
                    .id();
                let expected = if if velocity_split { upper } else { key >= 64 } {
                    second
                } else {
                    first
                };
                assert_eq!(selected, expected);
            }
        }
        let bytes = serde_json::to_vec(after).unwrap();
        let restored = serde_json::from_slice::<ProjectCandidate>(&bytes)
            .unwrap()
            .validate(&assets)
            .unwrap();
        assert_eq!(serde_json::to_vec(&restored).unwrap(), bytes);
        assert_eq!(restored.data().instruments, before.data().instruments);
        assert_eq!(restored.data().editor, before.data().editor);
    }
}
#[test]
fn overlapping_zone_order_is_authored_and_not_identity_order() {
    let (document, mut assets) = fixture();
    let mut data = expanded(&document, true, &mut assets);
    let old = &data.sampling.maps()[0];
    let first = old.zones()[0].id();
    let second = old.zones()[1].id();
    assert_eq!(
        old.select_zone(MidiNote::A4, velocity(0.5)).unwrap().id(),
        first
    );
    let map = SampleMap::new(
        old.id(),
        old.name().into(),
        old.selection(),
        old.zones().iter().rev().copied().collect(),
    )
    .unwrap();
    data.sampling = SamplingData::new(data.sampling.samples().to_vec(), vec![map]).unwrap();
    let after = data.validate(&assets).unwrap();
    assert_eq!(
        after.data().sampling.maps()[0]
            .select_zone(MidiNote::A4, velocity(0.5))
            .unwrap()
            .id(),
        second
    );
    let bytes = serde_json::to_vec(&after).unwrap();
    let restored = serde_json::from_slice::<ProjectCandidate>(&bytes)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(serde_json::to_vec(&restored).unwrap(), bytes);
    assert_eq!(restored.data().sampling.maps()[0].zones()[0].id(), second);
}
fn selected(document: &ProjectDocument, instance: InstrumentId) -> &TuningDefinition {
    let data = document.data();
    let instance = data
        .instruments
        .iter()
        .find(|instrument| instrument.id == instance)
        .unwrap();
    let id = match instance.performance.tuning {
        TuningSelection::ProjectDefault {} => data.default_tuning,
        TuningSelection::Definition { tuning } => tuning,
    };
    data.tunings
        .iter()
        .find(|definition| definition.id() == id)
        .unwrap()
}
#[test]
fn authored_tuning_selectors_round_trip_after_derived_tables_are_dropped() {
    let (document, assets) = fixture();
    let inherited = document.data().instruments[0].id;
    let explicit = document.data().instruments[1].id;
    let initial = document.data().default_tuning;
    let override_id = selected(&document, explicit).id();
    assert_ne!(initial, override_id);
    assert_eq!(
        selected(&document, inherited)
            .reference_frequency()
            .as_hertz()
            .as_f32(),
        440.0
    );
    assert_eq!(
        selected(&document, explicit)
            .reference_frequency()
            .as_hertz()
            .as_f32(),
        432.0
    );
    for default in [initial, override_id] {
        let mut data = document.candidate();
        data.default_tuning = default;
        data.tunings.reverse();
        data.instruments.reverse();
        let before = data.validate(&assets).unwrap();
        assert_eq!(selected(&before, inherited).id(), default);
        assert_eq!(selected(&before, explicit).id(), override_id);
        let tables: Vec<_> = before
            .data()
            .tunings
            .iter()
            .map(|tuning| (tuning.id(), tuning.derive_frequencies().unwrap()))
            .collect();
        let expected: Vec<_> = tables
            .iter()
            .map(|(id, table)| {
                (
                    *id,
                    (0..=127)
                        .map(|key| {
                            table
                                .frequency_at(MidiNote::new(key).unwrap())
                                .as_f32()
                                .to_bits()
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        drop(tables);
        let bytes = serde_json::to_vec(&before).unwrap();
        let restored = serde_json::from_slice::<ProjectCandidate>(&bytes)
            .unwrap()
            .validate(&assets)
            .unwrap();
        assert_eq!(serde_json::to_vec(&restored).unwrap(), bytes);
        assert_eq!(restored.data().tunings, before.data().tunings);
        assert_eq!(selected(&restored, inherited).id(), default);
        assert_eq!(selected(&restored, explicit).id(), override_id);
        for (id, bits) in expected {
            let definition = restored
                .data()
                .tunings
                .iter()
                .find(|tuning| tuning.id() == id)
                .unwrap();
            let rebuilt = definition.derive_frequencies().unwrap();
            assert_eq!(
                (0..=127)
                    .map(|key| rebuilt
                        .frequency_at(MidiNote::new(key).unwrap())
                        .as_f32()
                        .to_bits())
                    .collect::<Vec<_>>(),
                bits
            );
        }
        assert!(matches!(
            restored
                .data()
                .instruments
                .iter()
                .find(|i| i.id == inherited)
                .unwrap()
                .performance
                .tuning,
            TuningSelection::ProjectDefault {}
        ));
    }
}
#[test]
fn prepared_tuning_fields_and_missing_authored_references_are_refused() {
    let (document, assets) = fixture();
    let bytes = serde_json::to_vec(&document).unwrap();
    let original: Value = serde_json::from_slice(&bytes).unwrap();
    let fields: std::collections::BTreeSet<_> = original["tunings"][0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        [
            "id",
            "name",
            "scale",
            "mapping",
            "reference_key",
            "reference_frequency",
            "provenance"
        ]
        .into_iter()
        .collect()
    );
    for field in [
        "prepared_frequencies",
        "frequencies",
        "frequency_table",
        "cache",
    ] {
        let mut invalid = original.clone();
        invalid["tunings"][0][field] = json!(vec![440.0; 128]);
        assert!(
            serde_json::from_value::<ProjectCandidate>(invalid)
                .unwrap_err()
                .to_string()
                .contains("unknown field")
        );
    }
    let authority = AllocationAuthority::open(document.data().allocation.clone());
    let mut batch = authority.begin();
    let absent: TuningId = mint(&mut batch);
    for root in [false, true] {
        let mut data = document.candidate();
        data.allocation = batch.candidate_snapshot(&authority).unwrap();
        let field = if root {
            data.default_tuning = absent;
            "project.default_tuning"
        } else {
            data.instruments[1].performance.tuning = TuningSelection::Definition { tuning: absent };
            "instrument.tuning"
        };
        assert!(
            matches!(data.validate(&assets),Err(DocumentError::Reference{field:actual,error:IdentityTableError::Missing(id)}) if actual==field && id==EntityIdentity::of(absent))
        );
    }
}
