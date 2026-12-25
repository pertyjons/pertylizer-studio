use super::*;

#[test]
fn every_field_appears_in_all_exactly_once() {
    // `index` is exhaustive, so a new variant fails the build. This is the
    // other half: a variant added to `index` but not to `ALL` would leave a
    // profile field with no report row, which is the failure `HOST-INV-006`
    // exists to prevent.
    let mut seen = [false; ResourceField::COUNT];
    for (position, field) in ResourceField::ALL.into_iter().enumerate() {
        let index = field.index();
        assert_eq!(
            index, position,
            "field index must be its canonical position"
        );
        assert!(
            !seen[index],
            "{field} shares index {index} with another field"
        );
        seen[index] = true;
    }
    assert!(
        seen.iter().all(|found| *found),
        "ResourceField::ALL does not cover every index in 0..{}",
        ResourceField::COUNT
    );
}

#[test]
fn field_names_are_unique() {
    for (index, field) in ResourceField::ALL.iter().enumerate() {
        for other in &ResourceField::ALL[index + 1..] {
            assert_ne!(
                field.name(),
                other.name(),
                "{field} and {other} share a name, so a diagnostic cannot tell them apart"
            );
        }
    }
}

#[test]
fn exactly_one_field_is_advisory() {
    let advisory: Vec<_> = ResourceField::ALL
        .into_iter()
        .filter(|field| field.is_advisory())
        .collect();
    assert_eq!(advisory, vec![ResourceField::PredictedQuantumCostRatio]);
}

#[test]
fn mismatched_units_are_reported_rather_than_compared() {
    let nodes = ResourceAmount::Nodes(NodeCount::measured(1));
    let bytes = ResourceAmount::Bytes(PreparedBytes::measured(1));
    assert_eq!(nodes.fits_within(bytes), Fit::UnitMismatch);
}

#[test]
fn a_request_within_its_allowance_fits() {
    let requested = ResourceAmount::Nodes(NodeCount::measured(3));
    let available = ResourceAmount::Nodes(NodeCount::measured(4));
    assert_eq!(requested.fits_within(available), Fit::Within);
    assert_eq!(available.fits_within(requested), Fit::Exceeds);
}

#[test]
fn a_declared_voice_count_is_measured_against_both_endpoints() {
    let low = VoiceCount::measured(1);
    let high = VoiceCount::measured(128);
    let range = ResourceAmount::VoiceRange(low, high);
    assert_eq!(
        ResourceAmount::Voices(VoiceCount::measured(64)).fits_within(range),
        Fit::Within
    );
    assert_eq!(
        ResourceAmount::Voices(VoiceCount::measured(129)).fits_within(range),
        Fit::Exceeds
    );
    // Zero means "no instrument", not "below the minimum".
    assert_eq!(
        ResourceAmount::Voices(VoiceCount::NONE).fits_within(range),
        Fit::Within
    );
}

#[test]
fn latency_names_its_contributors_and_sums_them() {
    let latency = LatencyAccounting::default()
        .with(LatencyContributor::RenderQuantumCarry, FrameCount::QUANTUM);
    assert_eq!(
        latency.frames_of(LatencyContributor::RenderQuantumCarry),
        Some(FrameCount::QUANTUM)
    );
    assert_eq!(latency.total(), Some(FrameCount::QUANTUM));
}
