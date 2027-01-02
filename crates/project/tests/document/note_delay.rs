//! Checked note delay bounds and emission ordinals.
use super::*;

#[test]
fn note_delay_bounds_round_trip_and_refuse_out_of_range() {
    use perty_project::note_grid::*;
    let (mut candidate, assets) = note_grid_fixture();
    candidate.note_graphs[0].nodes[10].config = NoteGridConfig::Delay {
        delay: DelayTicks::try_from(7680).unwrap(),
        repeats: DelayRepeats::try_from(16).unwrap(),
        feedback: unit(0.5),
    };
    let document = candidate.validate(&assets).unwrap();
    let bytes = serde_json::to_vec(&document).unwrap();
    let restored = serde_json::from_slice::<ProjectCandidate>(&bytes)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(document, restored);
    assert!(DelayTicks::try_from(7681).is_err());
    assert!(DelayRepeats::try_from(17).is_err());
}

#[test]
fn delay_occurrence_ordinals_match_bounded_delay_and_repeats() {
    use perty_project::{note_grid::*, occurrence::*};
    for spacing in [0, 1, 7680] {
        let (document, assets, placement) = occurrence_fixture();
        let mut candidate = document.candidate();
        let node = candidate.note_graphs[0].nodes[10].id;
        candidate.note_graphs[0].nodes[10].config = NoteGridConfig::Delay {
            delay: DelayTicks::try_from(spacing).unwrap(),
            repeats: DelayRepeats::try_from(16).unwrap(),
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
            if spacing > 0 && (1..=16).contains(&index) {
                assert!(emitted.is_ok());
            } else {
                assert_eq!(emitted, Err(OccurrenceError::Ordinal));
            }
        }
    }
}
