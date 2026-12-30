use perty_core::{
    midi::MidiNote,
    units::{Cents, Hertz},
};
use perty_project::{
    identity::{AllocationState, KeyboardMappingId, TuningId},
    identity_table::{EntityIdentity, EntityOwner, IdentityTable, IdentityTableError},
    tuning::{
        KeyboardMapping, ReferenceFrequency, ScaleCents, ScaleDefinition, ScaleDegree,
        ScaleInterval, TuningDefinition, TuningError, TuningProvenance, TuningSelection,
    },
};
use serde_json::{Value, json};

fn cents(value: f32) -> ScaleInterval {
    ScaleInterval::Cents {
        value: ScaleCents::try_from(Cents::new(value).unwrap()).unwrap(),
    }
}

fn ratio(numerator: u32, denominator: u32) -> ScaleInterval {
    ScaleInterval::Ratio {
        numerator: numerator.try_into().unwrap(),
        denominator: denominator.try_into().unwrap(),
    }
}

fn mapping() -> KeyboardMapping {
    KeyboardMapping::new(
        KeyboardMappingId::try_from(2).unwrap(),
        std::array::from_fn(|key| ScaleDegree::new(i32::try_from(key).unwrap() - 69)),
    )
}

fn tuning(scale: ScaleDefinition, mapping: KeyboardMapping) -> TuningDefinition {
    TuningDefinition::new(
        TuningId::try_from(1).unwrap(),
        "Authored non-12-TET".into(),
        scale,
        mapping,
        MidiNote::A4,
        ReferenceFrequency::try_from(Hertz::A4).unwrap(),
        Some(
            TuningProvenance::new(
                Some("! Source comments and unreduced fractions stay intact\n6/4".into()),
                None,
            )
            .unwrap(),
        ),
    )
    .unwrap()
}

fn example() -> TuningDefinition {
    tuning(
        ScaleDefinition::new(ratio(2, 1), vec![ratio(1, 1), ratio(5, 4), ratio(6, 4)]).unwrap(),
        mapping(),
    )
}

fn assert_hz(actual: Hertz, expected: f32) {
    assert!((actual.as_f32() - expected).abs() < expected * 0.000_002);
}

#[test]
fn authored_ratios_mapping_and_source_round_trip_without_prepared_tables() {
    let original = example();
    let encoded = serde_json::to_string(&original).unwrap();
    let restored: TuningDefinition = serde_json::from_str(&encoded).unwrap();
    assert_eq!(restored, original);
    assert_eq!(restored.name(), "Authored non-12-TET");
    assert_eq!(restored.reference_key(), MidiNote::A4);
    assert_eq!(restored.reference_frequency().as_hertz(), Hertz::A4);
    assert_eq!(restored.provenance().unwrap().keyboard_mapping_text(), None);
    assert!(
        restored
            .provenance()
            .unwrap()
            .scala_text()
            .unwrap()
            .contains("6/4")
    );
    assert_eq!(serde_json::to_string(&restored).unwrap(), encoded);
    let value: Value = serde_json::from_str(&encoded).unwrap();
    assert_eq!(value["scale"]["degrees"][2]["numerator"], 6);
    assert_eq!(value["scale"]["degrees"][2]["denominator"], 4);
    assert_eq!(value["mapping"]["degrees"][0], -69);
    assert!(value.get("frequencies").is_none());
    for (key, hz) in [
        (69, 440.0),
        (70, 550.0),
        (71, 660.0),
        (72, 880.0),
        (68, 330.0),
    ] {
        assert_hz(
            restored.frequency_at(MidiNote::new(key).unwrap()).unwrap(),
            hz,
        );
    }
}

#[test]
fn cents_and_non_octave_periods_have_explicit_authored_semantics() {
    let edo19 = tuning(
        ScaleDefinition::new(
            cents(1200.0),
            (0..19_u8)
                .map(|step| cents(f32::from(step) * (1200.0 / 19.0)))
                .collect(),
        )
        .unwrap(),
        mapping(),
    );
    assert_hz(
        edo19.frequency_at(MidiNote::new(70).unwrap()).unwrap(),
        440.0 * 2.0_f32.powf(1.0 / 19.0),
    );
    let tritave = tuning(
        ScaleDefinition::new(ratio(3, 1), vec![ratio(1, 1)]).unwrap(),
        mapping(),
    );
    assert_hz(
        tritave.frequency_at(MidiNote::new(70).unwrap()).unwrap(),
        1320.0,
    );
    assert_hz(
        tritave.frequency_at(MidiNote::new(68).unwrap()).unwrap(),
        440.0 / 3.0,
    );
    let encoded = serde_json::to_string(&edo19).unwrap();
    assert_eq!(
        serde_json::from_str::<TuningDefinition>(&encoded).unwrap(),
        edo19
    );
}

#[test]
fn partial_or_oversized_mapping_is_never_completed_implicitly() {
    let complete = serde_json::to_value(mapping()).unwrap();
    for count in [0, 1, 127, 129] {
        let mut value = complete.clone();
        value["degrees"] = json!(vec![0; count]);
        assert!(serde_json::from_value::<KeyboardMapping>(value).is_err());
    }
    let mut value = complete;
    value["degrees"][0] = Value::Null;
    assert!(serde_json::from_value::<KeyboardMapping>(value).is_err());
}

#[test]
fn invalid_numeric_values_and_scale_order_are_rejected() {
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(Cents::new(value).is_err());
    }
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(Hertz::new(value).is_err());
    }
    for value in [0.0, -1.0] {
        assert!(ReferenceFrequency::try_from(Hertz::new(value).unwrap()).is_err());
    }
    assert_eq!(
        ScaleDefinition::new(ratio(2, 1), vec![]),
        Err(TuningError::EmptyScale)
    );
    for (period, degrees) in [
        (ratio(1, 1), vec![cents(0.0)]),
        (cents(-1200.0), vec![cents(0.0)]),
        (ratio(2, 1), vec![cents(100.0)]),
        (ratio(2, 1), vec![cents(0.0), cents(0.0)]),
        (ratio(2, 1), vec![cents(0.0), cents(500.0), cents(400.0)]),
        (ratio(2, 1), vec![cents(0.0), cents(1200.0)]),
    ] {
        assert!(ScaleDefinition::new(period, degrees).is_err());
    }
    for invalid in [
        r#"{"kind":"ratio","numerator":0,"denominator":1}"#,
        r#"{"kind":"ratio","numerator":1,"denominator":0}"#,
        r#"{"kind":"cents","value":null}"#,
    ] {
        assert!(serde_json::from_str::<ScaleInterval>(invalid).is_err());
    }
}

#[test]
fn closed_tuning_schema_rejects_unknown_missing_duplicate_and_invalid_fields() {
    let complete = serde_json::to_value(example()).unwrap();
    for field in [
        "id",
        "name",
        "scale",
        "mapping",
        "reference_key",
        "reference_frequency",
        "provenance",
    ] {
        let mut value = complete.clone();
        value.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<TuningDefinition>(value).is_err(),
            "{field}"
        );
    }
    for path in ["", "/scale", "/mapping", "/provenance", "/scale/degrees/0"] {
        let mut value = complete.clone();
        value
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unknown".into(), json!(1));
        assert!(
            serde_json::from_value::<TuningDefinition>(value).is_err(),
            "{path}"
        );
    }
    for (path, invalid) in [
        ("/id", json!(1)),
        ("/mapping/id", json!("0")),
        ("/reference_key", json!(128)),
        ("/reference_frequency", json!(0)),
        ("/mapping/degrees/0", json!(1.5)),
    ] {
        let mut value = complete.clone();
        *value.pointer_mut(path).unwrap() = invalid;
        assert!(
            serde_json::from_value::<TuningDefinition>(value).is_err(),
            "{path}"
        );
    }
    let encoded = serde_json::to_string(&complete).unwrap();
    let duplicate = encoded.replacen('{', r#"{"id":"99","#, 1);
    assert!(serde_json::from_str::<TuningDefinition>(&duplicate).is_err());
    let mut missing_source = complete;
    missing_source["provenance"]
        .as_object_mut()
        .unwrap()
        .remove("keyboard_mapping_text");
    assert!(serde_json::from_value::<TuningDefinition>(missing_source).is_err());
}

#[test]
fn explicit_instance_selection_round_trips_and_rejects_extra_fields() {
    for selection in [
        TuningSelection::ProjectDefault {},
        TuningSelection::Definition {
            tuning: TuningId::try_from(42).unwrap(),
        },
    ] {
        let encoded = serde_json::to_string(&selection).unwrap();
        assert_eq!(
            serde_json::from_str::<TuningSelection>(&encoded).unwrap(),
            selection
        );
    }
    for invalid in [
        r#"{"kind":"project_default","unknown":1}"#,
        r#"{"kind":"definition"}"#,
        r#"{"kind":"definition","tuning":null}"#,
        r#"{"kind":"definition","tuning":"1","unknown":1}"#,
        r#"{"kind":"definition","tuning":"1","tuning":"2"}"#,
    ] {
        assert!(
            serde_json::from_str::<TuningSelection>(invalid).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn full_table_derivation_failure_preserves_authored_definitions() {
    let huge = tuning(
        ScaleDefinition::new(cents(f32::MAX), vec![cents(0.0)]).unwrap(),
        mapping(),
    );
    let unrelated = example();
    let unrelated_before = serde_json::to_string(&unrelated).unwrap();
    let before = serde_json::to_string(&huge).unwrap();
    assert!(matches!(
        huge.derive_frequencies(),
        Err(TuningError::UnusableFrequency { .. })
    ));
    assert_eq!(serde_json::to_string(&huge).unwrap(), before);
    assert_hz(huge.frequency_at(MidiNote::A4).unwrap(), 440.0);
    assert_eq!(serde_json::to_string(&unrelated).unwrap(), unrelated_before);
    let frequencies = unrelated.derive_frequencies().unwrap();
    assert_hz(frequencies.frequency_at(MidiNote::A4), 440.0);
}

#[test]
fn nearby_degrees_at_a_distant_reference_do_not_lose_their_interval() {
    let mut degrees = [ScaleDegree::new(i32::MAX - 1); 128];
    degrees[70] = ScaleDegree::new(i32::MAX);
    let distant = tuning(
        ScaleDefinition::new(cents(1.0e30), vec![cents(0.0), ratio(3, 2)]).unwrap(),
        KeyboardMapping::new(KeyboardMappingId::try_from(2).unwrap(), degrees),
    );
    assert_hz(
        distant.frequency_at(MidiNote::new(70).unwrap()).unwrap(),
        660.0,
    );
}

#[test]
fn rational_degree_and_period_order_does_not_depend_on_float_rounding() {
    let low = ratio(u32::MAX, u32::MAX - 1);
    let high = ratio(u32::MAX - 1, u32::MAX - 2);
    let close_degrees = ScaleDefinition::new(ratio(2, 1), vec![ratio(1, 1), low, high]).unwrap();
    let close_period = ScaleDefinition::new(high, vec![ratio(1, 1), low]).unwrap();
    assert_eq!(close_degrees.degrees().len(), 3);
    let encoded = serde_json::to_string(&close_period).unwrap();
    assert_eq!(
        serde_json::from_str::<ScaleDefinition>(&encoded).unwrap(),
        close_period
    );
    assert_eq!(
        ScaleDefinition::new(ratio(2, 1), vec![ratio(1, 1), high, low]),
        Err(TuningError::InvalidDegreeOrder)
    );
    assert_eq!(
        ScaleDefinition::new(low, vec![ratio(1, 1), high]),
        Err(TuningError::InvalidDegreeOrder)
    );
}

#[test]
fn absent_provenance_has_one_explicit_form() {
    assert_eq!(
        TuningProvenance::new(None, None),
        Err(TuningError::EmptyProvenance)
    );
    let mut value = serde_json::to_value(example()).unwrap();
    value["provenance"] = json!({"scala_text":null,"keyboard_mapping_text":null});
    let error = serde_json::from_value::<TuningDefinition>(value.clone()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("absent tuning provenance must be null")
    );
    value["provenance"] = Value::Null;
    let absent = serde_json::from_value::<TuningDefinition>(value).unwrap();
    assert_eq!(absent.provenance(), None);
    assert_eq!(
        serde_json::to_value(&absent).unwrap()["provenance"],
        Value::Null
    );
    let empty_source = TuningProvenance::new(Some(String::new()), None).unwrap();
    assert_eq!(empty_source.scala_text(), Some(""));
    let encoded = serde_json::to_string(&empty_source).unwrap();
    assert_eq!(
        serde_json::from_str::<TuningProvenance>(&encoded).unwrap(),
        empty_source
    );
}

#[test]
fn mixed_ratio_and_cents_boundaries_use_the_fixed_math_profile() {
    // Nearest f32 values below and above 1200*log2(3/2), approximately
    // 701.955000865 cents. A source-ratio period compares against the authored
    // cents values; no tolerance admits a degree on or beyond the period.
    let below = f32::from_bits(0x442f_7d1e);
    let above = f32::from_bits(0x442f_7d1f);
    let accepted = ScaleDefinition::new(ratio(3, 2), vec![cents(0.0), cents(below)]).unwrap();
    let encoded = serde_json::to_string(&accepted).unwrap();
    assert_eq!(
        serde_json::from_str::<ScaleDefinition>(&encoded).unwrap(),
        accepted
    );
    assert_eq!(
        ScaleDefinition::new(ratio(3, 2), vec![cents(0.0), cents(above)]),
        Err(TuningError::InvalidDegreeOrder)
    );
    assert_eq!(
        ScaleDefinition::new(ratio(2, 1), vec![cents(0.0), cents(1200.0)]),
        Err(TuningError::InvalidDegreeOrder)
    );
    assert_eq!(
        ScaleDefinition::new(cents(1200.0), vec![ratio(1, 1), ratio(2, 1)]),
        Err(TuningError::InvalidDegreeOrder)
    );
}

#[test]
fn keyboard_mapping_is_owned_by_one_tuning_with_global_identity_checks() {
    let first = example();
    let allocation: AllocationState = serde_json::from_str(
        r#"{"namespace":"00000000000000000000000000000001","high_water":"10"}"#,
    )
    .unwrap();
    let table = IdentityTable::validate(&allocation, first.identity_declarations()).unwrap();
    table
        .require_owner(
            first.mapping().id(),
            EntityOwner::Entity(EntityIdentity::of(first.id())),
        )
        .unwrap();
    let mut overlap = serde_json::to_value(&first).unwrap();
    overlap["id"] = json!("2");
    assert!(
        serde_json::from_value::<TuningDefinition>(overlap)
            .unwrap_err()
            .to_string()
            .contains("reuse one ordinal")
    );
    let mut second = serde_json::to_value(&first).unwrap();
    second["id"] = json!("3");
    let second: TuningDefinition = serde_json::from_value(second).unwrap();
    assert!(matches!(
        IdentityTable::validate(
            &allocation,
            first
                .identity_declarations()
                .into_iter()
                .chain(second.identity_declarations())
        ),
        Err(IdentityTableError::Duplicate { .. })
    ));
}

#[test]
fn nested_required_and_duplicate_fields_are_checked_before_publication() {
    let complete = serde_json::to_value(example()).unwrap();
    for (parent, field) in [
        ("/scale", "period"),
        ("/scale", "degrees"),
        ("/mapping", "id"),
        ("/mapping", "degrees"),
        ("/scale/period", "numerator"),
        ("/scale/period", "denominator"),
        ("/scale/period", "kind"),
    ] {
        let mut value = complete.clone();
        value
            .pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(
            serde_json::from_value::<TuningDefinition>(value).is_err(),
            "{parent}/{field}"
        );
    }
    let encoded = serde_json::to_string(&example()).unwrap();
    for (needle, replacement) in [
        (
            r#""period":"#,
            r#""period":{"kind":"ratio","numerator":2,"denominator":1},"period":"#,
        ),
        (r#""mapping":{"id":"#, r#""mapping":{"id":"17","id":"#),
        (r#""numerator":"#, r#""numerator":3,"numerator":"#),
        (r#""scala_text":"#, r#""scala_text":null,"scala_text":"#),
    ] {
        assert!(encoded.contains(needle));
        let duplicate = encoded.replacen(needle, replacement, 1);
        let error = serde_json::from_str::<TuningDefinition>(&duplicate).unwrap_err();
        assert!(error.to_string().contains("duplicate field"), "{error}");
    }
    let mut unmapped = complete;
    unmapped["mapping"]["degrees"][60] = json!("x");
    assert!(serde_json::from_value::<TuningDefinition>(unmapped).is_err());
}

#[test]
fn every_shared_builtin_has_a_canonical_definition_and_all_128_pitches() {
    use perty_engine::quantities::MidiNote as EngineMidiNote;
    use perty_engine::tuning::TuningTable;
    use perty_project::tuning::TuningPreset;
    assert_eq!(TuningPreset::ALL.len(), 5, "review new builtin definitions");
    for preset in TuningPreset::ALL {
        let native = TuningDefinition::from_builtin(
            preset,
            TuningId::try_from(1).unwrap(),
            KeyboardMappingId::try_from(2).unwrap(),
        )
        .unwrap();
        assert_eq!(native.name(), preset.name());
        assert!(native.provenance().is_none());
        assert_eq!(native.reference_key(), MidiNote::A4);
        assert_eq!(native.frequency_at(MidiNote::A4).unwrap(), Hertz::A4);
        let expected = match preset {
            TuningPreset::EqualTemperament => TuningTable::equal_temperament(),
            TuningPreset::JustIntonation => TuningTable::just_intonation(),
            TuningPreset::Pythagorean => TuningTable::pythagorean(),
            TuningPreset::ET19 => TuningTable::equal_temperament_19(),
            TuningPreset::ET31 => TuningTable::equal_temperament_31(),
        };
        let derived = native.derive_frequencies().unwrap();
        for raw in 0..=127_u8 {
            let key = MidiNote::new(raw).unwrap();
            let engine_key = EngineMidiNote::new(raw).unwrap();
            assert_hz(
                derived.frequency_at(key),
                expected.note_to_freq(engine_key).as_f32(),
            );
        }
        let encoded = serde_json::to_string(&native).unwrap();
        let restored: TuningDefinition = serde_json::from_str(&encoded).unwrap();
        assert_eq!(native, restored);
        assert_eq!(
            native.derive_frequencies().unwrap(),
            restored.derive_frequencies().unwrap()
        );
        assert!(!encoded.contains("frequencies"));
        let count = match preset {
            TuningPreset::ET19 => 19,
            TuningPreset::ET31 => 31,
            _ => 12,
        };
        assert_eq!(native.scale().degrees().len(), count);
        if matches!(
            preset,
            TuningPreset::JustIntonation | TuningPreset::Pythagorean
        ) {
            assert_eq!(
                native.mapping().degree_at(MidiNote::new(60).unwrap()),
                ScaleDegree::new(60)
            );
            assert!(
                native
                    .scale()
                    .degrees()
                    .iter()
                    .all(|degree| matches!(degree, ScaleInterval::Ratio { .. }))
            );
        }
    }
}

#[test]
fn builtin_constructor_preserves_the_existing_fresh_root_default_and_rejects_overlapping_ids() {
    use perty_project::tuning::TuningPreset;
    let root = perty_project::authoring::save::prepare_fresh_project_root(
        perty_project::identity::ProjectNamespace::from_bytes([233; 16]),
    )
    .unwrap();
    let existing = &root.candidate.tunings[0];
    let builtin = TuningDefinition::from_builtin(
        TuningPreset::EqualTemperament,
        existing.id(),
        existing.mapping().id(),
    )
    .unwrap();
    assert_eq!(&builtin, existing);
    assert_eq!(
        serde_json::to_string(&builtin).unwrap(),
        serde_json::to_string(existing).unwrap()
    );
    for preset in TuningPreset::ALL {
        assert!(matches!(
            TuningDefinition::from_builtin(
                preset,
                TuningId::try_from(1).unwrap(),
                KeyboardMappingId::try_from(1).unwrap()
            ),
            Err(TuningError::IdentityOverlap { .. })
        ));
    }
}
