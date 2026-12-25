use std::collections::BTreeSet;

use perty_core::{Cents, DeviceSampleRate, Gain, MidiNote};
use perty_project::{
    assets::{
        AssetEncoding, AssetError, AssetId, CanonicalAsset, CanonicalAssets, PcmShape,
        SourceChannelCount, SourceFrameCount, SourceSampleRate,
    },
    identity::{AllocationState, SampleId, SampleMapId, SampleZoneId},
    identity_table::{EntityIdentity, EntityOwner, IdentityTable, IdentityTableError},
    sampling::{
        KeyRange, SampleAsset, SampleDefaults, SampleFrame, SampleFrameLength, SampleLoop,
        SampleMap, SampleOrigin, SampleRegion, SampleSource, SampleVelocity, SampleZone,
        SampleZoneSettings, SamplingData, SamplingError, UnitValue, VelocityRange, ZoneFineTune,
        ZoneGain, ZoneSelection,
    },
};
use serde_json::{Value, json};

fn allocation() -> AllocationState {
    serde_json::from_str(r#"{"namespace":"00000000000000000000000000000001","high_water":"20"}"#)
        .unwrap()
}

fn region(start: u64, end: u64) -> SampleRegion {
    SampleRegion::new(SampleFrame::new(start), SampleFrame::new(end)).unwrap()
}

fn vel(value: f32) -> SampleVelocity {
    SampleVelocity::new(UnitValue::try_from(value).unwrap())
}

fn settings(keys: KeyRange, velocities: VelocityRange) -> SampleZoneSettings {
    SampleZoneSettings::new(
        keys,
        velocities,
        MidiNote::C4,
        ZoneFineTune::try_from(Cents::new(12.5).unwrap()).unwrap(),
        region(0, 8),
        Some(SampleLoop::new(region(3, 5), SampleFrameLength::new(1))),
        ZoneGain::try_from(Gain::UNITY).unwrap(),
    )
    .unwrap()
}

fn fixture() -> (SamplingData, CanonicalAssets) {
    let mut assets = CanonicalAssets::default();
    let shape = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
        SourceChannelCount::try_from(1).unwrap(),
        SourceFrameCount::try_from(8).unwrap(),
    );
    let pcm = assets
        .insert(CanonicalAsset::from_pcm(shape, &[0.0; 8]).unwrap())
        .unwrap();
    let original = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                b"inert original source".to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let first = SampleAsset::new(
        SampleId::try_from(1).unwrap(),
        "First metadata".into(),
        "Original take".into(),
        pcm,
        SampleDefaults::new(
            Some(MidiNote::A4),
            Some(region(0, 8)),
            Some(SampleLoop::new(region(2, 6), SampleFrameLength::new(2))),
        )
        .unwrap(),
        SampleSource::new(
            SampleOrigin::Imported {
                path_hint: Some("../../inert-original.wav".into()),
            },
            Some(original),
        ),
    );
    let second = SampleAsset::new(
        SampleId::try_from(2).unwrap(),
        "Independent metadata".into(),
        "Same bytes, another sample entity".into(),
        pcm,
        SampleDefaults::new(None, None, None).unwrap(),
        SampleSource::new(SampleOrigin::Generated {}, None),
    );
    let low = SampleZone::new(
        SampleZoneId::try_from(4).unwrap(),
        first.id(),
        settings(
            KeyRange::new(MidiNote::MIN, MidiNote::new(63).unwrap()).unwrap(),
            VelocityRange::new(SampleVelocity::MIN, vel(0.5)).unwrap(),
        ),
    );
    let high = SampleZone::new(
        SampleZoneId::try_from(5).unwrap(),
        second.id(),
        settings(
            KeyRange::new(MidiNote::new(64).unwrap(), MidiNote::MAX).unwrap(),
            VelocityRange::new(vel(0.5), SampleVelocity::MAX).unwrap(),
        ),
    );
    let map = SampleMap::new(
        SampleMapId::try_from(3).unwrap(),
        "Two ranges".into(),
        ZoneSelection::FirstMatch,
        vec![low, high],
    )
    .unwrap();
    (
        SamplingData::new(vec![second, first], vec![map]).unwrap(),
        assets,
    )
}

#[test]
fn one_zone_and_multizone_use_the_same_model_and_preserve_metadata_round_trip() {
    let (data, assets) = fixture();
    data.validate(&allocation(), &assets).unwrap();
    let encoded = serde_json::to_string(&data).unwrap();
    let restored: SamplingData = serde_json::from_str(&encoded).unwrap();
    restored.validate(&allocation(), &assets).unwrap();
    assert_eq!(restored, data);
    assert_eq!(serde_json::to_string(&restored).unwrap(), encoded);
    let map = &restored.maps()[0];
    for (key, velocity, expected) in [
        (60, 0.25, Some(4)),
        (72, 0.75, Some(5)),
        (63, 0.5, Some(4)),
        (64, 0.5, Some(5)),
        (60, 0.75, None),
        (72, 0.25, None),
    ] {
        assert_eq!(
            map.select_zone(MidiNote::new(key).unwrap(), vel(velocity))
                .map(|zone| zone.id().as_u64()),
            expected
        );
    }
    let single = SampleMap::new(
        map.id(),
        map.name().into(),
        map.selection(),
        vec![map.zones()[0]],
    )
    .unwrap();
    let one = SamplingData::new(data.samples().to_vec(), vec![single]).unwrap();
    one.validate(&allocation(), &assets).unwrap();
    assert_eq!(one.maps()[0].zones()[0], data.maps()[0].zones()[0]);
    assert_eq!(
        one.maps()[0].select_zone(MidiNote::new(72).unwrap(), vel(0.75)),
        None
    );
    let first = &restored.samples()[0];
    let second = &restored.samples()[1];
    assert_ne!(first.id(), second.id());
    assert_eq!(first.pcm(), second.pcm());
    assert_ne!(first.name(), second.name());
    assert_ne!(first.description(), second.description());
    assert_eq!(first.defaults().root_key(), Some(MidiNote::A4));
    assert_eq!(
        first.defaults().loop_region().unwrap().crossfade().as_u64(),
        2
    );
    assert_eq!(
        map.zones()[0]
            .settings()
            .loop_region()
            .unwrap()
            .crossfade()
            .as_u64(),
        1
    );
    assert_eq!(second.defaults().root_key(), None);
    assert_eq!(
        first.source().origin(),
        &SampleOrigin::Imported {
            path_hint: Some("../../inert-original.wav".into())
        }
    );
    assert_eq!(
        data.asset_references()
            .map(|(id, _)| id)
            .collect::<BTreeSet<_>>()
            .len(),
        2
    );
    assert!(!encoded.contains("prepared"));
}

#[test]
fn pool_order_is_canonical_but_overlapping_zone_priority_is_authored() {
    let (data, assets) = fixture();
    let second_map = SampleMap::new(
        SampleMapId::try_from(10).unwrap(),
        "Empty selects silence".into(),
        ZoneSelection::FirstMatch,
        vec![],
    )
    .unwrap();
    let forward = SamplingData::new(
        data.samples().to_vec(),
        vec![data.maps()[0].clone(), second_map.clone()],
    )
    .unwrap();
    let reverse = SamplingData::new(
        data.samples().iter().rev().cloned().collect(),
        vec![second_map, data.maps()[0].clone()],
    )
    .unwrap();
    assert_eq!(
        serde_json::to_string(&forward).unwrap(),
        serde_json::to_string(&reverse).unwrap()
    );
    forward.validate(&allocation(), &assets).unwrap();
    assert_eq!(
        forward.maps()[1].select_zone(MidiNote::C4, SampleVelocity::MAX),
        None
    );
    let map = &data.maps()[0];
    let shared = settings(KeyRange::FULL, VelocityRange::FULL);
    let first = SampleZone::new(map.zones()[0].id(), map.zones()[0].sample(), shared);
    let second = SampleZone::new(map.zones()[1].id(), map.zones()[1].sample(), shared);
    let order_a = SampleMap::new(
        map.id(),
        map.name().into(),
        ZoneSelection::FirstMatch,
        vec![first, second],
    )
    .unwrap();
    let order_b = SampleMap::new(
        map.id(),
        map.name().into(),
        ZoneSelection::FirstMatch,
        vec![second, first],
    )
    .unwrap();
    assert_eq!(
        order_a
            .select_zone(MidiNote::C4, SampleVelocity::MAX)
            .unwrap()
            .id(),
        first.id()
    );
    assert_eq!(
        order_b
            .select_zone(MidiNote::C4, SampleVelocity::MAX)
            .unwrap()
            .id(),
        second.id()
    );
    assert_eq!(order_b.zones()[0].sample(), second.sample());
}

#[test]
fn asset_closure_and_bounds_use_verified_bytes_and_never_mutate_the_original() {
    let (data, assets) = fixture();
    let before = serde_json::to_string(&data).unwrap();
    let zero: AssetId = format!("sha256:{}", "0".repeat(64)).parse().unwrap();
    let mut missing = serde_json::to_value(&data).unwrap();
    missing["samples"][0]["pcm"] = json!(zero);
    let missing: SamplingData = serde_json::from_value(missing).unwrap();
    assert!(matches!(
        missing.validate(&allocation(), &assets),
        Err(SamplingError::Asset(AssetError::Missing(_)))
    ));
    let mut wrong_encoding = serde_json::to_value(&data).unwrap();
    wrong_encoding["samples"][0]["pcm"] =
        json!(data.samples()[0].source().original_bytes().unwrap());
    let wrong_encoding: SamplingData = serde_json::from_value(wrong_encoding).unwrap();
    assert!(matches!(
        wrong_encoding.validate(&allocation(), &assets),
        Err(SamplingError::Asset(AssetError::EncodingMismatch { .. }))
    ));
    for path in [
        "/samples/0/defaults/crop/end",
        "/maps/0/zones/0/settings/region/end",
    ] {
        let mut outside = serde_json::to_value(&data).unwrap();
        *outside.pointer_mut(path).unwrap() = json!(9);
        let outside: SamplingData = serde_json::from_value(outside).unwrap();
        assert!(matches!(
            outside.validate(&allocation(), &assets),
            Err(SamplingError::RegionOutsideSource)
        ));
    }
    let mut missing_original = serde_json::to_value(&data).unwrap();
    missing_original["samples"][0]["source"]["original_bytes"] = json!(zero);
    let missing_original: SamplingData = serde_json::from_value(missing_original).unwrap();
    assert!(matches!(
        missing_original.validate(&allocation(), &assets),
        Err(SamplingError::Asset(AssetError::Missing(_)))
    ));
    assert_eq!(serde_json::to_string(&data).unwrap(), before);
    data.validate(&allocation(), &assets).unwrap();
}

#[test]
fn identity_census_preserves_zone_owners_and_refuses_missing_wrong_kind_or_reused_ids() {
    let (data, assets) = fixture();
    let table = IdentityTable::validate(&allocation(), data.identity_declarations()).unwrap();
    let map = &data.maps()[0];
    for zone in map.zones() {
        table
            .require_owner(zone.id(), EntityOwner::Entity(EntityIdentity::of(map.id())))
            .unwrap();
    }
    for (id, kind_mismatch) in [("3", true), ("19", false)] {
        let mut invalid = serde_json::to_value(&data).unwrap();
        invalid["maps"][0]["zones"][0]["sample"] = json!(id);
        let invalid: SamplingData = serde_json::from_value(invalid).unwrap();
        let error = invalid.validate(&allocation(), &assets).unwrap_err();
        if kind_mismatch {
            assert!(matches!(
                error,
                SamplingError::Identity(IdentityTableError::KindMismatch { .. })
            ));
        } else {
            assert!(matches!(
                error,
                SamplingError::Identity(IdentityTableError::Missing(_))
            ));
        }
    }
    let mut duplicate = serde_json::to_value(&data).unwrap();
    duplicate["maps"][0]["zones"][0]["id"] = json!("1");
    assert!(
        serde_json::from_value::<SamplingData>(duplicate)
            .unwrap_err()
            .to_string()
            .contains("declared more than once")
    );
    let mut too_high = serde_json::to_value(&data).unwrap();
    too_high["maps"][0]["zones"][0]["id"] = json!("21");
    let too_high: SamplingData = serde_json::from_value(too_high).unwrap();
    assert!(matches!(
        too_high.validate(&allocation(), &assets),
        Err(SamplingError::Identity(
            IdentityTableError::BeyondHighWater(_)
        ))
    ));
    let mut within_map = serde_json::to_value(map).unwrap();
    within_map["zones"][0]["id"] = json!("3");
    assert!(serde_json::from_value::<SampleMap>(within_map).is_err());
}

#[test]
fn region_loop_range_and_numeric_invariants_refuse_without_clamping() {
    assert!(matches!(
        SampleRegion::new(SampleFrame::new(1), SampleFrame::new(1)),
        Err(SamplingError::EmptyRegion)
    ));
    assert!(matches!(
        SampleRegion::new(SampleFrame::new(2), SampleFrame::new(1)),
        Err(SamplingError::EmptyRegion)
    ));
    let outside = SampleLoop::new(region(2, 6), SampleFrameLength::new(0));
    assert!(matches!(
        SampleDefaults::new(None, Some(region(0, 4)), Some(outside)),
        Err(SamplingError::LoopOutsideRegion)
    ));
    assert!(matches!(
        SampleZoneSettings::new(
            KeyRange::FULL,
            VelocityRange::FULL,
            MidiNote::C4,
            ZoneFineTune::try_from(Cents::ZERO).unwrap(),
            region(0, 4),
            Some(outside),
            ZoneGain::try_from(Gain::UNITY).unwrap()
        ),
        Err(SamplingError::LoopOutsideRegion)
    ));
    assert!(matches!(
        KeyRange::new(MidiNote::MAX, MidiNote::MIN),
        Err(SamplingError::InvertedRange)
    ));
    assert!(matches!(
        VelocityRange::new(SampleVelocity::MAX, SampleVelocity::MIN),
        Err(SamplingError::InvertedRange)
    ));
    for raw in [-1.0, 1.01, f32::NAN, f32::INFINITY] {
        assert!(matches!(
            UnitValue::try_from(raw),
            Err(SamplingError::InvalidUnitValue)
        ));
    }
    for raw in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(Gain::new(raw).is_err());
        assert!(Cents::new(raw).is_err());
    }
    // Signed finite linear gain retains phase-inverting intent, like GainFactor.
    assert_eq!(
        ZoneGain::try_from(Gain::new(-1.0).unwrap())
            .unwrap()
            .as_gain(),
        Gain::new(-1.0).unwrap()
    );
    for invalid in ["-0.1", "1.1", "null", r#""0.5""#] {
        assert!(serde_json::from_str::<UnitValue>(invalid).is_err());
    }
}

#[test]
fn persisted_velocity_validates_before_binary32_rounding_and_uses_one_zero_form() {
    for invalid in [
        "1.00000002",
        "-1e-50",
        "1e-50",
        "1.0000000000000001",
        "1.00000000000000000000000000001",
        "1e-400",
        "-1e-400",
        "1e170141183460469231731687303715884105728",
        "1e-170141183460469231731687303715884105728",
    ] {
        let error = serde_json::from_str::<SampleVelocity>(invalid).unwrap_err();
        assert!(
            error.to_string().contains("finite and within"),
            "{invalid}: {error}"
        );
    }
    for raw in [0.0, 0.1, f32::from_bits(1), 0.5, 1.0] {
        let original = SampleVelocity::new(UnitValue::try_from(raw).unwrap());
        let text = serde_json::to_string(&original).unwrap();
        assert_eq!(
            serde_json::from_str::<SampleVelocity>(&text).unwrap(),
            original,
            "{text}"
        );
    }
    let negative_zero: SampleVelocity = serde_json::from_str("-0.0").unwrap();
    let positive_zero: SampleVelocity = serde_json::from_str("0.0").unwrap();
    assert_eq!(negative_zero, positive_zero);
    assert_eq!(
        negative_zero.as_unit().as_normalized().as_f32().to_bits(),
        0.0_f32.to_bits()
    );
    assert_eq!(
        serde_json::to_string(&negative_zero).unwrap(),
        serde_json::to_string(&positive_zero).unwrap()
    );
    let constructed = UnitValue::try_from(-0.0).unwrap();
    assert_eq!(
        constructed.as_normalized().as_f32().to_bits(),
        0.0_f32.to_bits()
    );
    for (text, expected) in [
        ("1", 1.0),
        ("10e-1", 1.0),
        ("0.01e2", 1.0),
        ("1000E-3", 1.0),
        ("0e99999999999999999999999999999999999999999999999999", 0.0),
        ("-0.000e-999999999999999999999999999999999999999", 0.0),
    ] {
        let value: SampleVelocity = serde_json::from_str(text).unwrap();
        assert_eq!(value.as_unit().as_normalized().as_f32(), expected, "{text}");
    }
    let just_below_one: SampleVelocity =
        serde_json::from_str("0.99999999999999999999999999999").unwrap();
    assert_eq!(just_below_one, SampleVelocity::MAX);
    let (data, _) = fixture();
    let encoded = serde_json::to_string(&data).unwrap();
    assert!(encoded.contains(r#""high":0.5"#));
    for raw in ["1.0000000000000001", "-1e-400", "1e-400"] {
        let invalid = encoded.replacen(r#""high":0.5"#, &format!(r#""high":{raw}"#), 1);
        assert!(
            serde_json::from_str::<SamplingData>(&invalid).is_err(),
            "{raw}"
        );
    }
}

#[test]
fn exact_decimal_unit_bounds_match_an_independent_integer_oracle() {
    for coefficient in 0..=2000 {
        let expected = coefficient <= 1000;
        for text in [
            format!("{coefficient}e-3"),
            format!("{coefficient}.0E-003"),
            format!("{}.{:03}", coefficient / 1000, coefficient % 1000),
        ] {
            assert_eq!(
                serde_json::from_str::<SampleVelocity>(&text).is_ok(),
                expected,
                "{text}"
            );
        }
    }
    // This decimal is just above the exact midpoint 0.5000000298023223876953125.
    // A decimal->f64->f32 double rounding incorrectly chooses 0.5 here.
    let above_midpoint: SampleVelocity = serde_json::from_str("0.5000000298023224").unwrap();
    assert_eq!(
        above_midpoint.as_unit().as_normalized().as_f32().to_bits(),
        0x3f00_0001
    );
}

#[test]
fn finite_authored_gain_and_tuning_keep_signed_bits_in_equality_and_storage() {
    let gain = ZoneGain::try_from(Gain::new(-0.0).unwrap()).unwrap();
    let tune = ZoneFineTune::try_from(Cents::new(-0.0).unwrap()).unwrap();
    assert_ne!(gain, ZoneGain::try_from(Gain::SILENT).unwrap());
    assert_ne!(tune, ZoneFineTune::try_from(Cents::ZERO).unwrap());
    assert_eq!(
        serde_json::from_str::<ZoneGain>(&serde_json::to_string(&gain).unwrap()).unwrap(),
        gain
    );
    assert_eq!(
        serde_json::from_str::<ZoneFineTune>(&serde_json::to_string(&tune).unwrap()).unwrap(),
        tune
    );
    let (original, _) = fixture();
    let mut value = serde_json::to_value(original).unwrap();
    value["maps"][0]["zones"][0]["settings"]["gain"] = json!(-0.0);
    value["maps"][0]["zones"][0]["settings"]["fine_tune"] = json!(-0.0);
    let negative: SamplingData = serde_json::from_value(value.clone()).unwrap();
    value["maps"][0]["zones"][0]["settings"]["gain"] = json!(0.0);
    value["maps"][0]["zones"][0]["settings"]["fine_tune"] = json!(0.0);
    let positive: SamplingData = serde_json::from_value(value).unwrap();
    assert_ne!(negative, positive);
    assert_ne!(
        serde_json::to_string(&negative).unwrap(),
        serde_json::to_string(&positive).unwrap()
    );
}

#[test]
fn crossfade_intent_longer_than_a_loop_round_trips_without_activating_dsp() {
    // V1's library test stores 64 crossfade frames on a 60-frame loop. Its
    // player reads only the loop endpoints. Source inspection is not execution
    // qualification for a new V2 crossfade effect.
    let stored = SampleLoop::new(region(20, 80), SampleFrameLength::new(64));
    assert!(stored.crossfade() > stored.region().length());
    let text = serde_json::to_string(&stored).unwrap();
    assert_eq!(serde_json::from_str::<SampleLoop>(&text).unwrap(), stored);
    let (original, assets) = fixture();
    let mut value = serde_json::to_value(&original).unwrap();
    value["samples"][0]["defaults"]["loop_region"]["crossfade"] = json!(64);
    value["maps"][0]["zones"][0]["settings"]["loop_region"]["crossfade"] = json!(64);
    let retained: SamplingData = serde_json::from_value(value).unwrap();
    retained.validate(&allocation(), &assets).unwrap();
    assert_eq!(
        retained.samples()[0]
            .defaults()
            .loop_region()
            .unwrap()
            .crossfade()
            .as_u64(),
        64
    );
    assert_eq!(
        retained.maps()[0].zones()[0]
            .settings()
            .loop_region()
            .unwrap()
            .crossfade()
            .as_u64(),
        64
    );
}

#[test]
fn every_closed_sampling_object_rejects_unknown_and_missing_fields() {
    let (data, _) = fixture();
    let complete = serde_json::to_value(data).unwrap();
    for path in [
        "",
        "/samples/0",
        "/samples/0/defaults",
        "/samples/0/source",
        "/samples/0/source/origin",
        "/maps/0",
        "/maps/0/zones/0",
        "/maps/0/zones/0/settings",
        "/maps/0/zones/0/settings/keys",
        "/maps/0/zones/0/settings/velocities",
        "/maps/0/zones/0/settings/region",
        "/maps/0/zones/0/settings/loop_region",
        "/maps/0/zones/0/settings/loop_region/region",
    ] {
        let object = complete.pointer(path).unwrap().as_object().unwrap();
        for field in object.keys() {
            let mut missing = complete.clone();
            missing
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(
                serde_json::from_value::<SamplingData>(missing).is_err(),
                "missing {path}/{field}"
            );
        }
        let mut unknown = complete.clone();
        unknown
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unknown".into(), json!(1));
        let error = serde_json::from_value::<SamplingData>(unknown).unwrap_err();
        assert!(
            error.to_string().contains("unknown field"),
            "{path}: {error}"
        );
    }
}

#[test]
fn duplicate_keys_invalid_numbers_and_old_id_encodings_refuse() {
    let (data, _) = fixture();
    let complete = serde_json::to_value(&data).unwrap();
    for (path, invalid) in [
        ("/samples/0/id", json!(1)),
        ("/maps/0/zones/0/id", json!("0")),
        ("/maps/0/zones/0/settings/keys/high", json!(128)),
        ("/maps/0/zones/0/settings/velocities/high", json!(1.1)),
        ("/maps/0/zones/0/settings/region/start", json!(-1)),
        ("/maps/0/zones/0/settings/region/end", json!(0)),
        ("/maps/0/zones/0/settings/gain", Value::Null),
        ("/maps/0/selection", json!("all_matches")),
    ] {
        let mut value = complete.clone();
        *value.pointer_mut(path).unwrap() = invalid;
        assert!(
            serde_json::from_value::<SamplingData>(value).is_err(),
            "{path}"
        );
    }
    let encoded = serde_json::to_string(&data).unwrap();
    for (needle, replacement) in [
        (r#""root_key":"#, r#""root_key":null,"root_key":"#),
        (
            r#""original_bytes":"#,
            r#""original_bytes":null,"original_bytes":"#,
        ),
        (
            r#""selection":"#,
            r#""selection":"first_match","selection":"#,
        ),
        (r#""crossfade":"#, r#""crossfade":0,"crossfade":"#),
        (r#""low":"#, r#""low":0,"low":"#),
    ] {
        assert!(encoded.contains(needle));
        let invalid = encoded.replacen(needle, replacement, 1);
        assert!(
            serde_json::from_str::<SamplingData>(&invalid)
                .unwrap_err()
                .to_string()
                .contains("duplicate field")
        );
    }
    for invalid in [
        r#"{"kind":"recorded","unknown":1}"#,
        r#"{"kind":"generated","unknown":1}"#,
        r#"{"kind":"imported"}"#,
    ] {
        assert!(serde_json::from_str::<SampleOrigin>(invalid).is_err());
    }
}

#[test]
fn empty_and_single_zone_map_checks_do_not_allocate_scratch_trees() {
    let (data, _) = fixture();
    let zone = data.maps()[0].zones()[0];
    let mut one_zone = Some(vec![zone]);
    let mut duplicate_zone = Some(vec![zone]);
    let fresh = SampleMapId::try_from(400).unwrap();
    let same_as_zone = SampleMapId::try_from(zone.id().as_u64()).unwrap();
    let measured = allocation_counter::measure(|| {
        let empty =
            SampleMap::new(fresh, String::new(), ZoneSelection::FirstMatch, vec![]).unwrap();
        let single = SampleMap::new(
            fresh,
            String::new(),
            ZoneSelection::FirstMatch,
            one_zone.take().unwrap(),
        )
        .unwrap();
        assert!(empty.zones().is_empty());
        assert_eq!(single.zones(), &[zone]);
        assert!(matches!(
            SampleMap::new(
                same_as_zone,
                String::new(),
                ZoneSelection::FirstMatch,
                duplicate_zone.take().unwrap()
            ),
            Err(SamplingError::DuplicateIdentity(_))
        ));
    });
    assert_eq!(measured.count_total, 0);
}
