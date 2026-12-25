//! Requested and effective octave ranges.
use super::*;

fn requested_octave_config(
    mode: &str,
    rate: Value,
    raw: u8,
    velocity: perty_project::note_grid::ArpVelocity,
) -> perty_project::note_grid::NoteGridConfig {
    use perty_project::note_grid::{ArpOctaveRequest, NoteGridConfig};
    let mut config = arp_config(mode, rate);
    let NoteGridConfig::Arpeggiator(ref mut arp) = config else {
        panic!()
    };
    arp.octaves = ArpOctaveRequest::new(raw);
    arp.velocity = velocity;
    config
}

#[test]
fn requested_octaves_execute_like_the_effective_native_count_in_all_modes() {
    use perty_project::note_grid::ArpVelocity;
    for mode in [
        "up",
        "down",
        "up_down",
        "down_up",
        "as_played",
        "random",
        "chord",
        "custom",
    ] {
        let baselines: Vec<_> = (1..=4)
            .map(|raw| {
                let (document, _, placement) = arp_fixture(vec![requested_octave_config(
                    mode,
                    json!({"ticks":10}),
                    raw,
                    ArpVelocity::AsPlayed,
                )]);
                arpeggiate(&document, placement, 0, 240).unwrap()
            })
            .collect();
        for raw in u8::MIN..=u8::MAX {
            let (document, _, placement) = arp_fixture(vec![requested_octave_config(
                mode,
                json!({"ticks":10}),
                raw,
                ArpVelocity::AsPlayed,
            )]);
            let actual = arpeggiate(&document, placement, 0, 240).unwrap();
            let expected = &baselines[usize::from(raw.clamp(1, 4) - 1)];
            assert_eq!(actual, *expected, "mode={mode}, request={raw}");
        }
    }
}

#[test]
fn requested_octave_aliases_keep_physical_and_named_clock_articulation() {
    use perty_project::note_grid::{ArpVelocity, NoteGridConfig};
    for mode in [
        "up",
        "down",
        "up_down",
        "down_up",
        "as_played",
        "random",
        "chord",
        "custom",
    ] {
        for velocity in [
            ArpVelocity::AsPlayed,
            ArpVelocity::RampUp,
            ArpVelocity::RampDown,
        ] {
            for (rate, end) in [
                (json!("thirty_second"), 2880),
                (json!({"milli_hertz":10000}), 3840),
            ] {
                for raw in [0_u8, 1, 2, 4, 5, 255] {
                    let mut config = requested_octave_config(mode, rate.clone(), raw, velocity);
                    let NoteGridConfig::Arpeggiator(ref mut arp) = config else {
                        panic!()
                    };
                    arp.gate = unit(0.7);
                    arp.swing = unit(0.25);
                    arp.legato = true;
                    arp.continuous_phase = true;
                    let mut baseline = config.clone();
                    let NoteGridConfig::Arpeggiator(ref mut arp) = baseline else {
                        panic!()
                    };
                    arp.octaves = perty_project::note_grid::ArpOctaveRequest::new(raw.clamp(1, 4));
                    let (document, _, placement) = arp_fixture(vec![config]);
                    let (expected, _, expected_placement) = arp_fixture(vec![baseline]);
                    let render = |document: &ProjectDocument, placement| {
                        use perty_project::{
                            note_generation::GeneratorWindow, note_transforms::NoteTransformWork,
                            occurrence::*,
                        };
                        let mut limits = transform_limits();
                        // The longer clock windows need an explicit larger test
                        // work budget; both compared candidates use the same cap.
                        limits.work = NoteTransformWork::new(1_000_000);
                        document
                            .prepare_arpeggiated_note_transforms(
                                placement,
                                PlacementPass::new(0),
                                TransportPass::new(0),
                                GeneratorWindow::new(
                                    LocalNoteTick::new(0),
                                    LocalNoteTick::new(end),
                                )
                                .unwrap(),
                                limits,
                                NoteClockSegmentCount::new(32),
                            )
                            .unwrap()
                    };
                    assert_eq!(
                        render(&document, placement),
                        render(&expected, expected_placement),
                        "{mode} {velocity:?} {rate} request={raw}"
                    );
                }
            }
        }
    }
}

#[test]
fn requested_octaves_survive_validated_root_reload_and_independent_owned_copy() {
    use perty_project::{
        authoring::revision::{OpenInstanceCount, OpenInstanceRegistry},
        note_grid::{ArpVelocity, NoteGridConfig},
    };
    for raw in u8::MIN..=u8::MAX {
        let (document, assets, _) = arp_fixture(vec![requested_octave_config(
            "up",
            json!({"ticks":10}),
            raw,
            ArpVelocity::AsPlayed,
        )]);
        let bytes = serde_json::to_vec(&document).unwrap();
        let candidate: ProjectCandidate = serde_json::from_slice(&bytes).unwrap();
        let reloaded = candidate.validate(&assets).unwrap();
        assert_eq!(document, reloaded);
        let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(3));
        let owner = registry
            .open_with(reloaded.candidate(), assets, |b| {
                b.fill(1);
                Ok(())
            })
            .unwrap();
        let source = owner.snapshot();
        let copied = registry
            .copy_independent_with(
                source.clone(),
                &[],
                complete_copy_conformance::limits(),
                |b| {
                    b.fill(42);
                    Ok(())
                },
                |b| {
                    b.fill(2);
                    Ok(())
                },
            )
            .unwrap();
        let snapshot = copied.snapshot();
        assert_ne!(
            source.document().data().allocation.namespace(),
            snapshot.document().data().allocation.namespace()
        );
        assert_ne!(
            source.document().data().note_graphs[0].id,
            snapshot.document().data().note_graphs[0].id
        );
        for root in [source.document(), snapshot.document()] {
            let NoteGridConfig::Arpeggiator(ref arp) = root.data().note_graphs[0].nodes[0].config
            else {
                panic!()
            };
            assert_eq!(arp.octaves.requested(), raw);
        }
        assert!(owner.is_current(&source));
    }
}
