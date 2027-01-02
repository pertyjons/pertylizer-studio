//! Production conversion root: actual 12-TET, unpublished central allocation.
use perty_core::midi::MidiNote;
use perty_project::{
    assets::CanonicalAssets,
    authoring::save::prepare_fresh_project_root,
    identity::{PersistentId, ProjectNamespace, TrackId},
};

#[test]
fn fresh_root_has_twelve_degrees_and_correct_pitch_across_every_midi_key() {
    let root = prepare_fresh_project_root(ProjectNamespace::from_bytes([71; 16])).unwrap();
    let native = root
        .candidate
        .validate(&CanonicalAssets::default())
        .unwrap();
    assert_eq!(
        native.data().allocation.namespace(),
        ProjectNamespace::from_bytes([71; 16])
    );
    assert_eq!(native.data().tunings.len(), 1);
    assert_eq!(native.data().allocation.high_water().as_u64(), 4);
    let tuning = &native.data().tunings[0];
    let perty_project::tuning::ScaleInterval::Cents { value: period } = tuning.scale().period()
    else {
        panic!("cents period")
    };
    assert_eq!(period.as_cents().as_f32(), 1200.0);
    assert_eq!(native.data().default_tuning, tuning.id());
    assert_eq!(tuning.scale().degrees().len(), 12);
    for (index, interval) in tuning.scale().degrees().iter().enumerate() {
        let perty_project::tuning::ScaleInterval::Cents { value } = interval else {
            panic!("cents degree")
        };
        assert_eq!(
            value.as_cents().as_f32(),
            f32::from(u16::try_from(index).unwrap()) * 100.0
        );
    }
    assert_eq!(tuning.reference_key(), MidiNote::A4);
    assert_eq!(tuning.reference_frequency().as_hertz().as_f32(), 440.0);
    for key in 0_u8..128 {
        let note = MidiNote::new(key).unwrap();
        assert_eq!(
            tuning.mapping().degree_at(note).as_i32(),
            i32::from(key) - 69
        );
        let actual = f64::from(tuning.frequency_at(note).unwrap().as_f32());
        let expected = 440.0 * 2_f64.powf((f64::from(key) - 69.0) / 12.0);
        assert!(
            (actual / expected - 1.0).abs() < 0.000_001,
            "key {key}: {actual} != {expected}"
        );
    }
    assert_eq!(
        native.data().seed,
        perty_project::values::ProjectSeed::DEFAULT
    );
    assert!(native.data().editor.focused_instrument.is_none());
    assert!(native.data().instruments.is_empty());
    assert!(native.data().tracks.is_empty());
    assert!(native.data().patterns.is_empty());
}

#[test]
fn root_allocations_are_unique_and_the_original_uncommitted_batch_continues() {
    let mut root = prepare_fresh_project_root(ProjectNamespace::from_bytes([72; 16])).unwrap();
    let ids = [
        root.candidate.default_tuning.ordinal(),
        root.candidate.tunings[0].mapping().id().ordinal(),
        root.candidate.master.id.ordinal(),
        root.candidate.master.effects.id.ordinal(),
    ];
    assert_eq!(
        ids.into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4
    );
    assert_eq!(root.authority.snapshot().high_water().as_u64(), 0);
    let next: TrackId = root.allocation.allocate().unwrap();
    assert!(ids.iter().all(|id| *id < next.ordinal()));
    root.candidate.allocation = root.allocation.candidate_snapshot(&root.authority).unwrap();
    assert_eq!(root.authority.snapshot().high_water().as_u64(), 0);
    let native = root
        .candidate
        .validate(&CanonicalAssets::default())
        .unwrap();
    assert_eq!(
        native.data().allocation.high_water().as_u64(),
        next.ordinal().as_u64()
    );
    root.allocation.commit(&mut root.authority).unwrap();
    assert_eq!(root.authority.snapshot(), &native.data().allocation);
}
