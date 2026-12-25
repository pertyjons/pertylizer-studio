//! Raw and effective note delay requests.
use super::*;

#[test]
fn note_delay_request_copy_retains_maximum_raw_values_and_checked_version() {
    use perty_project::{
        authoring::revision::{OpenInstanceCount, OpenInstanceRegistry},
        note_grid::*,
    };
    let (mut candidate, assets) = note_grid_fixture();
    candidate.note_graphs[0].nodes[10].config = NoteGridConfig::Delay {
        version: NoteDelayVersion,
        delay: DelayTickRequest::new(u32::MAX),
        repeats: DelayRepeatRequest::new(255),
        feedback: unit(0.5),
    };
    let document = candidate.validate(&assets).unwrap();
    let bytes = serde_json::to_vec(&document).unwrap();
    let restored = serde_json::from_slice::<ProjectCandidate>(&bytes)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(document, restored);
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(3));
    let owner = registry
        .open_with(restored.candidate(), assets, |bytes| {
            bytes.fill(1);
            Ok(())
        })
        .unwrap();
    let source = owner.snapshot();
    let copied = registry
        .copy_independent_with(
            source.clone(),
            &[],
            complete_copy_conformance::limits(),
            |bytes| {
                bytes.fill(42);
                Ok(())
            },
            |bytes| {
                bytes.fill(2);
                Ok(())
            },
        )
        .unwrap();
    let copied = copied.snapshot();
    assert_ne!(
        source.document().data().allocation.namespace(),
        copied.document().data().allocation.namespace()
    );
    for document in [source.document(), copied.document()] {
        let NoteGridConfig::Delay {
            version: NoteDelayVersion,
            delay,
            repeats,
            ..
        } = document.data().note_graphs[0].nodes[10].config
        else {
            panic!()
        };
        assert_eq!(delay.requested(), u32::MAX);
        assert_eq!(repeats.requested(), 255);
        assert_eq!(delay.effective_spacing(), None);
        assert_eq!(repeats.effective().get(), 16);
    }
    assert!(owner.is_current(&source));
}

#[test]
fn delay_occurrence_ordinals_use_effective_entitlement_instead_of_raw_request() {
    use perty_project::{note_grid::*, occurrence::*};
    for raw_spacing in [0, 1, 7680, 7681, u32::MAX] {
        let (document, assets, placement) = occurrence_fixture();
        let mut candidate = document.candidate();
        let node = candidate.note_graphs[0].nodes[10].id;
        candidate.note_graphs[0].nodes[10].config = NoteGridConfig::Delay {
            version: NoteDelayVersion,
            delay: DelayTickRequest::new(raw_spacing),
            repeats: DelayRepeatRequest::new(255),
            feedback: unit(1.0),
        };
        let document = candidate.validate(&assets).unwrap();
        let pattern = &document.data().patterns[0];
        let source = document
            .note_occurrence(
                placement,
                pattern.notes[0].id,
                PlacementPass::new(0),
                TransportPass::new(0),
            )
            .unwrap();
        for index in [0, 1, 16, 17, 255] {
            let step = EmissionStep::Node {
                host: NoteHost::Pattern(pattern.id),
                node,
                role: EmissionRole::DelayEcho(EmissionOrdinal::new(index)),
            };
            let emitted = document.append_note_emission(&source, step);
            if (1..=7680).contains(&raw_spacing) && (1..=16).contains(&index) {
                assert!(emitted.is_ok());
            } else {
                assert_eq!(emitted, Err(OccurrenceError::Ordinal));
            }
        }
    }
}
